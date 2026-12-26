#!/usr/bin/env python3
"""Reproducible Linux .deb (Debian/Ubuntu) and .rpm (Fedora) package builder for F-Office.

Packages the compiled F-Office desktop binary (installed as /usr/libexec/f-office-desktop)
and optional headless foffice CLI/MCP binary (installed as /usr/bin/foffice) together with
its freedesktop launcher entry (.desktop), hicolor SVG/PNG icons, .docx/.doc MIME registration,
package repository definition, and public GPG keyring.

Uses pure Python plus gpg (for optional RPM OpenPGP signatures), so it builds reproducible
.deb and .rpm packages on any Linux or macOS host without requiring rpmbuild.
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import importlib.util
import io
import os
import struct
import subprocess
import sys
import tarfile
import tempfile
from dataclasses import dataclass
from pathlib import Path
from typing import Iterable

ASSETS_DIR = Path(__file__).resolve().parent
_CHANNELS_PATH = ASSETS_DIR.parent / "channels.py"
_CH_SPEC = importlib.util.spec_from_file_location("f_office_channels", _CHANNELS_PATH)
assert _CH_SPEC is not None and _CH_SPEC.loader is not None
_CHANNELS = importlib.util.module_from_spec(_CH_SPEC)
sys.modules[_CH_SPEC.name] = _CHANNELS
_CH_SPEC.loader.exec_module(_CHANNELS)

_STABLE = _CHANNELS.load_channel("stable")
PACKAGE_NAME = _STABLE.linux_package
MAINTAINER = "F-Office <packages@f-office.org>"
HOMEPAGE = "https://f-office.org"
LICENSE = "MIT"
SUMMARY = "A drop-in replacement for Microsoft Word."
DESCRIPTION = (
    "F-Office is a drop-in replacement for Microsoft Word with local-first .docx\n"
    " editing, tracked changes, redline comparison, and PDF export."
)
DEFAULT_APT_REPO_URL = _STABLE.linux_apt_repo_url
DEFAULT_RPM_REPO_URL = _STABLE.linux_rpm_repo_url
DEFAULT_RPM_GPGKEY_URL = _STABLE.linux_rpm_gpgkey_url
DEFAULT_EPOCH = 1766246400  # Deterministic fallback SOURCE_DATE_EPOCH (2025-12-20T16:00:00Z)

ICON_SIZES = (16, 24, 32, 48, 64, 128, 256, 512)

DEB_ARCH_MAP = {
    "x86_64": "amd64",
    "amd64": "amd64",
    "aarch64": "arm64",
    "arm64": "arm64",
}

RPM_ARCH_MAP = {
    "x86_64": ("x86_64", 1, "x86-64"),
    "amd64": ("x86_64", 1, "x86-64"),
    "aarch64": ("aarch64", 19, "aarch-64"),
    "arm64": ("aarch64", 19, "aarch-64"),
}

POST_HOOK_SCRIPT = """#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi
"""

# RPM header magic and data types.
RPM_HEADER_MAGIC = b"\x8e\xad\xe8\x01\x00\x00\x00\x00"
RPM_TYPE_INT16 = 3
RPM_TYPE_INT32 = 4
RPM_TYPE_STRING = 6
RPM_TYPE_BIN = 7
RPM_TYPE_STRING_ARRAY = 8
RPM_TYPE_I18NSTRING = 9

# RPM dependency sense flags.
RPMSENSE_LESS = 0x02
RPMSENSE_EQUAL = 0x08
RPMSENSE_PREREQ = 0x40
RPMSENSE_INTERP = 0x100
RPMSENSE_RPMLIB = 0x1000000

# RPM file flags.
RPMFILE_CONFIG = 1 << 0
RPMFILE_NOREPLACE = 1 << 4


@dataclass(frozen=True)
class PackageFile:
    """One regular file installed by a Linux package."""

    install_path: str  # Absolute path starting with '/'
    data: bytes
    mode: int  # Permission bits, e.g. 0o755 or 0o644
    is_config: bool = False


def normalize_version(version: str) -> str:
    """Validates a package version string (digits, dots, and optional prerelease)."""
    cleaned = version.strip().lstrip("v")
    if not cleaned or not cleaned[0].isdigit():
        raise ValueError(f"invalid package version: {version!r}")
    for ch in cleaned:
        if not (ch.isalnum() or ch in ".-~+"):
            raise ValueError(f"invalid character {ch!r} in version {version!r}")
    return cleaned


def source_date_epoch() -> int:
    """Returns SOURCE_DATE_EPOCH when set, else a deterministic default timestamp."""
    raw = os.environ.get("SOURCE_DATE_EPOCH")
    if raw:
        return int(raw)
    return DEFAULT_EPOCH


def dearmor_gpg_key(key_bytes: bytes) -> bytes:
    """Converts an ASCII-armored OpenPGP public key to binary keyring format if needed."""
    if b"-----BEGIN PGP PUBLIC KEY BLOCK-----" not in key_bytes:
        return key_bytes
    proc = subprocess.run(
        ["gpg", "--dearmor"],
        input=key_bytes,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if proc.returncode != 0 or not proc.stdout:
        stderr = proc.stderr.decode("utf-8", errors="replace").strip()
        raise RuntimeError(f"gpg --dearmor failed: {stderr}")
    return proc.stdout


def armor_gpg_key(key_bytes: bytes) -> bytes:
    """Converts a binary OpenPGP public key to ASCII-armored format if needed."""
    if b"-----BEGIN PGP PUBLIC KEY BLOCK-----" in key_bytes:
        return key_bytes
    proc = subprocess.run(
        ["gpg", "--enarmor"],
        input=key_bytes,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if proc.returncode != 0 or not proc.stdout:
        stderr = proc.stderr.decode("utf-8", errors="replace").strip()
        raise RuntimeError(f"gpg --enarmor failed: {stderr}")
    return proc.stdout.replace(
        b"-----BEGIN PGP ARMORED FILE-----", b"-----BEGIN PGP PUBLIC KEY BLOCK-----"
    ).replace(
        b"-----END PGP ARMORED FILE-----", b"-----END PGP PUBLIC KEY BLOCK-----"
    )


def render_desktop_entry(channel: str = "stable") -> bytes:
    """Renders the freedesktop `.desktop` launcher entry for `channel` from `channels.toml`."""
    spec = _CHANNELS.load_channel(channel)
    return (
        f"[Desktop Entry]\n"
        f"Version=1.5\n"
        f"Type=Application\n"
        f"Name={spec.app_name}\n"
        f"GenericName=Word Processor\n"
        f"Comment=A drop-in replacement for Microsoft Word.\n"
        f"Exec={spec.linux_desktop_bin} %U\n"
        f"Icon={spec.linux_desktop_id}\n"
        f"Terminal=false\n"
        f"Categories=Office;WordProcessor;\n"
        f"MimeType=application/vnd.openxmlformats-officedocument.wordprocessingml.document;application/msword;x-scheme-handler/f-office;\n"
        f"StartupNotify=true\n"
        f"StartupWMClass={spec.linux_desktop_id}\n"
        f"Keywords=docx;word;document;office;redline;editor;\n"
    ).encode("utf-8")


def render_apt_sources(
    apt_repo_url: str | None = None,
    *,
    channel: str = "stable",
) -> bytes:
    """Renders the DEB822 `/etc/apt/sources.list.d/<pkg>.sources` file for `channel`."""
    spec = _CHANNELS.load_channel(channel)
    uri = spec.linux_apt_repo_url if apt_repo_url is None else apt_repo_url
    return (
        f"Types: deb\n"
        f"URIs: {uri}\n"
        f"Suites: stable\n"
        f"Components: main\n"
        f"Architectures: amd64 arm64\n"
        f"Signed-By: {spec.linux_apt_keyring}\n"
    ).encode("utf-8")


def render_rpm_repo(
    rpm_repo_url: str | None = None,
    rpm_gpgkey_url: str | None = None,
    *,
    channel: str = "stable",
) -> bytes:
    """Renders the `/etc/yum.repos.d/<pkg>.repo` file for `channel`."""
    spec = _CHANNELS.load_channel(channel)
    baseurl = spec.linux_rpm_repo_url if rpm_repo_url is None else rpm_repo_url
    gpgkey = spec.linux_rpm_gpgkey_url if rpm_gpgkey_url is None else rpm_gpgkey_url
    return (
        f"[{spec.linux_package}]\n"
        f"name={spec.app_name}\n"
        f"baseurl={baseurl}\n"
        f"enabled=1\n"
        f"gpgcheck=1\n"
        f"repo_gpgcheck=1\n"
        f"gpgkey={gpgkey}\n"
    ).encode("utf-8")


def collect_common_files(
    binary_path: Path,
    assets_dir: Path = ASSETS_DIR,
    *,
    channel: str = "stable",
    cli_binary_path: Path | None = None,
) -> list[PackageFile]:
    """Collects channel-isolated desktop binary, optional CLI binary, .desktop entry, and icons."""
    spec = _CHANNELS.load_channel(channel)
    binary_data = binary_path.read_bytes()
    if not binary_data:
        raise ValueError(f"binary is empty: {binary_path}")

    desktop_id = spec.linux_desktop_id
    files = [
        PackageFile(spec.linux_desktop_bin, binary_data, 0o755),
        PackageFile(
            f"/usr/share/applications/{desktop_id}.desktop",
            render_desktop_entry(spec.id),
            0o644,
        ),
    ]
    if cli_binary_path is not None:
        cli_data = cli_binary_path.read_bytes()
        if not cli_data:
            raise ValueError(f"CLI binary is empty: {cli_binary_path}")
        files.append(PackageFile(spec.linux_cli_bin, cli_data, 0o755))

    svg_path = assets_dir / "icons" / "hicolor" / "scalable" / "apps" / f"{desktop_id}.svg"
    files.append(
        PackageFile(
            f"/usr/share/icons/hicolor/scalable/apps/{desktop_id}.svg",
            svg_path.read_bytes(),
            0o644,
        )
    )
    for size in ICON_SIZES:
        icon_path = assets_dir / "icons" / "hicolor" / f"{size}x{size}" / "apps" / f"{desktop_id}.png"
        files.append(
            PackageFile(
                f"/usr/share/icons/hicolor/{size}x{size}/apps/{desktop_id}.png",
                icon_path.read_bytes(),
                0o644,
            )
        )
    return files


def _make_tar_gz(entries: Iterable[tuple[str, bytes, int]], mtime: int) -> bytes:
    """Builds a deterministic gzip-compressed ustar tar archive with root:root ownership."""
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w", format=tarfile.GNU_FORMAT) as tf:
        dirs_added: set[str] = set()
        sorted_entries = sorted(entries, key=lambda item: item[0])
        for rel_path, data, mode in sorted_entries:
            clean = rel_path.lstrip("/")
            parts = clean.split("/")
            for depth in range(1, len(parts)):
                parent = "/".join(parts[:depth])
                if parent not in dirs_added:
                    dirs_added.add(parent)
                    dinfo = tarfile.TarInfo(name=f"./{parent}/")
                    dinfo.type = tarfile.DIRTYPE
                    dinfo.mode = 0o755
                    dinfo.uid = 0
                    dinfo.gid = 0
                    dinfo.uname = "root"
                    dinfo.gname = "root"
                    dinfo.mtime = mtime
                    tf.addfile(dinfo)
            info = tarfile.TarInfo(name=f"./{clean}")
            info.size = len(data)
            info.mode = mode
            info.uid = 0
            info.gid = 0
            info.uname = "root"
            info.gname = "root"
            info.mtime = mtime
            tf.addfile(info, io.BytesIO(data))
    out = io.BytesIO()
    with gzip.GzipFile(filename="", mode="wb", fileobj=out, compresslevel=9, mtime=0) as gz:
        gz.write(raw.getvalue())
    return out.getvalue()


def _pack_ar_archive(members: list[tuple[str, bytes]], mtime: int) -> bytes:
    """Packs members into a standard GNU/BSD ar archive (the outer container of a .deb)."""
    out = bytearray(b"!<arch>\n")
    for name, payload in members:
        header = (
            f"{name:<16}"
            f"{mtime:<12d}"
            f"{0:<6d}"
            f"{0:<6d}"
            f"{0o100644:<8o}"
            f"{len(payload):<10d}"
            f"`\n"
        ).encode("ascii")
        if len(header) != 60:
            raise ValueError(f"invalid ar header length for {name}: {len(header)}")
        out.extend(header)
        out.extend(payload)
        if len(payload) % 2 == 1:
            out.extend(b"\n")
    return bytes(out)


def build_deb(
    binary_path: Path,
    version: str,
    arch: str,
    public_key_path: Path,
    output_path: Path,
    *,
    channel: str = "stable",
    cli_binary_path: Path | None = None,
    apt_repo_url: str | None = None,
    assets_dir: Path = ASSETS_DIR,
    mtime: int | None = None,
) -> Path:
    """Builds a reproducible Debian/Ubuntu .deb package for `channel`."""
    spec = _CHANNELS.load_channel(channel)
    deb_version = normalize_version(version).replace("-", "~")
    deb_arch = DEB_ARCH_MAP.get(arch)
    if not deb_arch:
        raise ValueError(f"unsupported Debian architecture: {arch!r}")
    stamp = source_date_epoch() if mtime is None else mtime

    keyring_bytes = dearmor_gpg_key(public_key_path.read_bytes())
    files = collect_common_files(
        binary_path,
        assets_dir=assets_dir,
        channel=spec.id,
        cli_binary_path=cli_binary_path,
    )
    files.extend(
        [
            PackageFile(
                spec.linux_apt_sources,
                render_apt_sources(apt_repo_url, channel=spec.id),
                0o644,
                is_config=True,
            ),
            PackageFile(spec.linux_apt_keyring, keyring_bytes, 0o644),
        ]
    )
    files.sort(key=lambda item: item.install_path)

    installed_kb = max(1, (sum(len(f.data) for f in files) + 1023) // 1024)
    summary = f"{SUMMARY} ({spec.app_name})" if spec.id == "preview" else SUMMARY
    control_text = (
        f"Package: {spec.linux_package}\n"
        f"Version: {deb_version}\n"
        f"Architecture: {deb_arch}\n"
        f"Maintainer: {MAINTAINER}\n"
        f"Installed-Size: {installed_kb}\n"
        f"Depends: libc6, libfontconfig1, libxkbcommon0, libxkbcommon-x11-0, libxcb1, libwayland-client0, ca-certificates\n"
        f"Section: editors\n"
        f"Priority: optional\n"
        f"Homepage: {HOMEPAGE}\n"
        f"Description: {summary}\n"
        f" {DESCRIPTION}\n"
    ).encode("utf-8")

    conffiles_text = "".join(
        f"{f.install_path}\n" for f in files if f.is_config
    ).encode("utf-8")
    md5sums_text = "".join(
        f"{hashlib.md5(f.data).hexdigest()}  {f.install_path.lstrip('/')}\n" for f in files
    ).encode("utf-8")
    hook_bytes = POST_HOOK_SCRIPT.encode("utf-8")

    control_tar_gz = _make_tar_gz(
        [
            ("control", control_text, 0o644),
            ("conffiles", conffiles_text, 0o644),
            ("md5sums", md5sums_text, 0o644),
            ("postinst", hook_bytes, 0o755),
            ("postrm", hook_bytes, 0o755),
        ],
        mtime=stamp,
    )
    data_tar_gz = _make_tar_gz(
        [(f.install_path.lstrip("/"), f.data, f.mode) for f in files],
        mtime=stamp,
    )
    deb_bytes = _pack_ar_archive(
        [
            ("debian-binary", b"2.0\n"),
            ("control.tar.gz", control_tar_gz),
            ("data.tar.gz", data_tar_gz),
        ],
        mtime=stamp,
    )

    output_path.parent.mkdir(parents=True, exist_ok=True)
    output_path.write_bytes(deb_bytes)
    return output_path


def _align(buf: bytearray, alignment: int) -> None:
    rem = len(buf) % alignment
    if rem:
        buf.extend(b"\x00" * (alignment - rem))


def _encode_rpm_header(
    entries: list[tuple[int, int, object]],
    *,
    region_tag: int,
) -> bytes:
    """Encodes an RPM v4 immutable header block (region tag 62 for signature, 63 for main)."""
    sorted_entries = sorted(entries, key=lambda item: item[0])
    index_records: list[tuple[int, int, int, int]] = []
    store = bytearray()

    for tag, rpm_type, value in sorted_entries:
        if rpm_type == RPM_TYPE_INT16:
            _align(store, 2)
            offset = len(store)
            vals = value if isinstance(value, list) else [value]
            for item in vals:
                store.extend(struct.pack(">H", int(item)))
            index_records.append((tag, rpm_type, offset, len(vals)))
        elif rpm_type == RPM_TYPE_INT32:
            _align(store, 4)
            offset = len(store)
            vals = value if isinstance(value, list) else [value]
            for item in vals:
                store.extend(struct.pack(">I", int(item)))
            index_records.append((tag, rpm_type, offset, len(vals)))
        elif rpm_type == RPM_TYPE_STRING:
            offset = len(store)
            encoded = str(value).encode("utf-8") + b"\x00"
            store.extend(encoded)
            index_records.append((tag, rpm_type, offset, 1))
        elif rpm_type in (RPM_TYPE_STRING_ARRAY, RPM_TYPE_I18NSTRING):
            offset = len(store)
            vals = value if isinstance(value, list) else [value]
            for item in vals:
                store.extend(str(item).encode("utf-8") + b"\x00")
            index_records.append((tag, rpm_type, offset, len(vals)))
        elif rpm_type == RPM_TYPE_BIN:
            offset = len(store)
            raw = bytes(value)  # type: ignore[arg-type]
            store.extend(raw)
            index_records.append((tag, rpm_type, offset, len(raw)))
        else:
            raise ValueError(f"unsupported RPM header type {rpm_type}")

    # Append immutable region trailer (16 bytes pointing backwards over all index entries).
    total_index_entries = len(index_records) + 1
    trailer_offset = len(store)
    store.extend(
        struct.pack(">iiii", region_tag, RPM_TYPE_BIN, -(total_index_entries * 16), 16)
    )
    all_records = [(region_tag, RPM_TYPE_BIN, trailer_offset, 16)] + index_records

    out = bytearray(RPM_HEADER_MAGIC)
    out.extend(struct.pack(">II", len(all_records), len(store)))
    for tag, rpm_type, offset, count in all_records:
        out.extend(struct.pack(">IIII", tag, rpm_type, offset, count))
    out.extend(store)
    return bytes(out)


def _build_cpio_newc(files: list[PackageFile], mtime: int) -> bytes:
    """Builds an SVR4 newc (070701) cpio archive with ./ prefixed paths."""
    out = bytearray()
    for inode, pkg_file in enumerate(files, start=1):
        cpio_name = f".{pkg_file.install_path}".encode("utf-8") + b"\x00"
        mode = 0o100000 | pkg_file.mode
        header = (
            f"070701"
            f"{inode:08x}"
            f"{mode:08x}"
            f"{0:08x}"
            f"{0:08x}"
            f"{1:08x}"
            f"{mtime:08x}"
            f"{len(pkg_file.data):08x}"
            f"{0:08x}"
            f"{0:08x}"
            f"{0:08x}"
            f"{0:08x}"
            f"{len(cpio_name):08x}"
            f"{0:08x}"
        ).encode("ascii")
        out.extend(header)
        out.extend(cpio_name)
        _align(out, 4)
        out.extend(pkg_file.data)
        _align(out, 4)

    trailer_name = b"TRAILER!!!\x00"
    trailer = (
        f"070701"
        f"{0:08x}{0:08x}{0:08x}{0:08x}{1:08x}{0:08x}{0:08x}"
        f"{0:08x}{0:08x}{0:08x}{0:08x}{len(trailer_name):08x}{0:08x}"
    ).encode("ascii")
    out.extend(trailer)
    out.extend(trailer_name)
    _align(out, 4)
    return bytes(out)


def _gpg_detach_sign(
    payload: bytes,
    gpg_key: str,
    gpg_homedir: Path | None,
    *,
    armor: bool = False,
) -> bytes:
    """Produces a detached SHA-256 OpenPGP signature over payload using gpg."""
    cmd = [
        "gpg",
        "--batch",
        "--yes",
        "--pinentry-mode",
        "loopback",
        "--digest-algo",
        "SHA256",
        "--local-user",
        gpg_key,
        "--detach-sign",
    ]
    if armor:
        cmd.append("--armor")
    env = os.environ.copy()
    if gpg_homedir is not None:
        env["GNUPGHOME"] = str(gpg_homedir)
    proc = subprocess.run(
        cmd,
        input=payload,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=env,
        check=False,
    )
    if proc.returncode != 0 or not proc.stdout:
        stderr = proc.stderr.decode("utf-8", errors="replace").strip()
        raise RuntimeError(f"gpg detach-sign failed: {stderr}")
    return proc.stdout


def build_rpm(
    binary_path: Path,
    version: str,
    arch: str,
    public_key_path: Path,
    output_path: Path,
    *,
    channel: str = "stable",
    cli_binary_path: Path | None = None,
    release: str = "1",
    rpm_repo_url: str | None = None,
    rpm_gpgkey_url: str | None = None,
    gpg_key: str | None = None,
    gpg_homedir: Path | None = None,
    assets_dir: Path = ASSETS_DIR,
    mtime: int | None = None,
) -> Path:
    """Builds a reproducible RPM v4 binary package for `channel`, optionally OpenPGP-signed."""
    spec = _CHANNELS.load_channel(channel)
    pkg_name = spec.linux_package
    rpm_version = normalize_version(version).replace("-", "~")
    arch_info = RPM_ARCH_MAP.get(arch)
    if not arch_info:
        raise ValueError(f"unsupported RPM architecture: {arch!r}")
    rpm_arch, rpm_arch_num, rpm_isa = arch_info
    stamp = source_date_epoch() if mtime is None else mtime

    armored_key = armor_gpg_key(public_key_path.read_bytes())
    files = collect_common_files(
        binary_path,
        assets_dir=assets_dir,
        channel=spec.id,
        cli_binary_path=cli_binary_path,
    )
    files.extend(
        [
            PackageFile(
                spec.linux_rpm_repo,
                render_rpm_repo(rpm_repo_url, rpm_gpgkey_url, channel=spec.id),
                0o644,
                is_config=True,
            ),
            PackageFile(spec.linux_rpm_gpg_key, armored_key, 0o644),
        ]
    )
    files.sort(key=lambda item: item.install_path)

    cpio_bytes = _build_cpio_newc(files, mtime=stamp)
    payload_buf = io.BytesIO()
    with gzip.GzipFile(filename="", mode="wb", fileobj=payload_buf, compresslevel=9, mtime=0) as gz:
        gz.write(cpio_bytes)
    compressed_payload = payload_buf.getvalue()

    # Build directory table + per-file metadata arrays.
    dir_names: list[str] = []
    dir_lookup: dict[str, int] = {}
    dir_indexes: list[int] = []
    base_names: list[str] = []
    file_sizes: list[int] = []
    file_modes: list[int] = []
    file_rdevs: list[int] = []
    file_mtimes: list[int] = []
    file_digests: list[str] = []
    file_linktos: list[str] = []
    file_flags: list[int] = []
    file_usernames: list[str] = []
    file_groupnames: list[str] = []
    file_devices: list[int] = []
    file_inodes: list[int] = []
    file_langs: list[str] = []

    for inode, f in enumerate(files, start=1):
        parent = str(Path(f.install_path).parent)
        if not parent.endswith("/"):
            parent += "/"
        if parent not in dir_lookup:
            dir_lookup[parent] = len(dir_names)
            dir_names.append(parent)
        dir_indexes.append(dir_lookup[parent])
        base_names.append(Path(f.install_path).name)
        file_sizes.append(len(f.data))
        file_modes.append(0o100000 | f.mode)
        file_rdevs.append(0)
        file_mtimes.append(stamp)
        file_digests.append(hashlib.sha256(f.data).hexdigest())
        file_linktos.append("")
        file_flags.append((RPMFILE_CONFIG | RPMFILE_NOREPLACE) if f.is_config else 0)
        file_usernames.append("root")
        file_groupnames.append("root")
        file_devices.append(1)
        file_inodes.append(inode)
        file_langs.append("")

    evr = f"{rpm_version}-{release}"
    provide_names = [
        pkg_name,
        f"{pkg_name}({rpm_isa})",
        "application()",
        f"application({spec.linux_desktop_id}.desktop)",
        "mimehandler(application/vnd.openxmlformats-officedocument.wordprocessingml.document)",
        "mimehandler(application/msword)",
    ]
    provide_flags = [RPMSENSE_EQUAL, RPMSENSE_EQUAL, 0, 0, 0, 0]
    provide_versions = [evr, evr, "", "", "", ""]

    require_names = [
        "/bin/sh",
        "ca-certificates",
        "rpmlib(CompressedFileNames)",
        "rpmlib(FileDigests)",
        "rpmlib(PayloadFilesHavePrefix)",
    ]
    require_flags = [
        RPMSENSE_INTERP | RPMSENSE_PREREQ,
        0,
        RPMSENSE_RPMLIB | RPMSENSE_LESS | RPMSENSE_EQUAL,
        RPMSENSE_RPMLIB | RPMSENSE_LESS | RPMSENSE_EQUAL,
        RPMSENSE_RPMLIB | RPMSENSE_LESS | RPMSENSE_EQUAL,
    ]
    require_versions = ["", "", "3.0.4-1", "4.6.0-1", "4.0-1"]

    rpm_summary = f"{SUMMARY} ({spec.app_name})" if spec.id == "preview" else SUMMARY
    main_entries: list[tuple[int, int, object]] = [
        (100, RPM_TYPE_STRING_ARRAY, ["C"]),  # HEADERI18NTABLE
        (1000, RPM_TYPE_STRING, pkg_name),  # NAME
        (1001, RPM_TYPE_STRING, rpm_version),  # VERSION
        (1002, RPM_TYPE_STRING, release),  # RELEASE
        (1004, RPM_TYPE_I18NSTRING, [rpm_summary]),  # SUMMARY
        (1005, RPM_TYPE_I18NSTRING, [DESCRIPTION.replace("\n ", " ")]),  # DESCRIPTION
        (1006, RPM_TYPE_INT32, stamp),  # BUILDTIME
        (1007, RPM_TYPE_STRING, "f-office-builder"),  # BUILDHOST
        (1009, RPM_TYPE_INT32, sum(file_sizes)),  # SIZE
        (1014, RPM_TYPE_STRING, LICENSE),  # LICENSE
        (1016, RPM_TYPE_I18NSTRING, ["Applications/Productivity"]),  # GROUP
        (1020, RPM_TYPE_STRING, HOMEPAGE),  # URL
        (1021, RPM_TYPE_STRING, "linux"),  # OS
        (1022, RPM_TYPE_STRING, rpm_arch),  # ARCH
        (1024, RPM_TYPE_STRING, POST_HOOK_SCRIPT),  # POSTIN
        (1026, RPM_TYPE_STRING, POST_HOOK_SCRIPT),  # POSTUN
        (1028, RPM_TYPE_INT32, file_sizes),  # FILESIZES
        (1030, RPM_TYPE_INT16, file_modes),  # FILEMODES
        (1033, RPM_TYPE_INT16, file_rdevs),  # FILERDEVS
        (1034, RPM_TYPE_INT32, file_mtimes),  # FILEMTIMES
        (1035, RPM_TYPE_STRING_ARRAY, file_digests),  # FILEDIGESTS
        (1036, RPM_TYPE_STRING_ARRAY, file_linktos),  # FILELINKTOS
        (1037, RPM_TYPE_INT32, file_flags),  # FILEFLAGS
        (1039, RPM_TYPE_STRING_ARRAY, file_usernames),  # FILEUSERNAME
        (1040, RPM_TYPE_STRING_ARRAY, file_groupnames),  # FILEGROUPNAME
        (1047, RPM_TYPE_STRING_ARRAY, provide_names),  # PROVIDENAME
        (1048, RPM_TYPE_INT32, require_flags),  # REQUIREFLAGS
        (1049, RPM_TYPE_STRING_ARRAY, require_names),  # REQUIRENAME
        (1050, RPM_TYPE_STRING_ARRAY, require_versions),  # REQUIREVERSION
        (1064, RPM_TYPE_STRING, "4.18.0"),  # RPMVERSION
        (1086, RPM_TYPE_STRING, "/bin/sh"),  # POSTINPROG
        (1088, RPM_TYPE_STRING, "/bin/sh"),  # POSTUNPROG
        (1095, RPM_TYPE_INT32, file_devices),  # FILEDEVICES
        (1096, RPM_TYPE_INT32, file_inodes),  # FILEINODES
        (1097, RPM_TYPE_STRING_ARRAY, file_langs),  # FILELANGS
        (1112, RPM_TYPE_INT32, provide_flags),  # PROVIDEFLAGS
        (1113, RPM_TYPE_STRING_ARRAY, provide_versions),  # PROVIDEVERSION
        (1116, RPM_TYPE_INT32, dir_indexes),  # DIRINDEXES
        (1117, RPM_TYPE_STRING_ARRAY, base_names),  # BASENAMES
        (1118, RPM_TYPE_STRING_ARRAY, dir_names),  # DIRNAMES
        (1124, RPM_TYPE_STRING, "cpio"),  # PAYLOADFORMAT
        (1125, RPM_TYPE_STRING, "gzip"),  # PAYLOADCOMPRESSOR
        (1126, RPM_TYPE_STRING, "9"),  # PAYLOADFLAGS
        (5011, RPM_TYPE_INT32, 8),  # FILEDIGESTALGO (8 = SHA256)
        (5092, RPM_TYPE_STRING_ARRAY, [hashlib.sha256(compressed_payload).hexdigest()]),  # PAYLOADSHA256
        (5093, RPM_TYPE_INT32, 8),  # PAYLOADSHA256ALGO (8 = SHA256)
        (5094, RPM_TYPE_STRING_ARRAY, [hashlib.sha256(cpio_bytes).hexdigest()]),  # PAYLOADSHA256ALT
    ]
    main_header = _encode_rpm_header(main_entries, region_tag=63)
    header_and_payload = main_header + compressed_payload

    sig_entries: list[tuple[int, int, object]] = [
        (269, RPM_TYPE_STRING, hashlib.sha1(main_header).hexdigest()),  # SHA1HEADER
        (273, RPM_TYPE_STRING, hashlib.sha256(main_header).hexdigest()),  # SHA256HEADER
        (1000, RPM_TYPE_INT32, len(header_and_payload)),  # RPMSIGTAG_SIZE
        (1004, RPM_TYPE_BIN, hashlib.md5(header_and_payload).digest()),  # RPMSIGTAG_MD5
        (1007, RPM_TYPE_INT32, len(cpio_bytes)),  # RPMSIGTAG_PAYLOADSIZE
    ]
    if gpg_key is not None:
        header_sig = _gpg_detach_sign(main_header, gpg_key, gpg_homedir, armor=False)
        full_sig = _gpg_detach_sign(header_and_payload, gpg_key, gpg_homedir, armor=False)
        sig_entries.append((268, RPM_TYPE_BIN, header_sig))  # RPMSIGTAG_RSA
        sig_entries.append((1002, RPM_TYPE_BIN, full_sig))  # RPMSIGTAG_PGP

    sig_header = bytearray(_encode_rpm_header(sig_entries, region_tag=62))
    _align(sig_header, 8)

    lead_name = f"{pkg_name}-{rpm_version}-{release}".encode("utf-8")[:65].ljust(66, b"\x00")
    lead = struct.pack(
        ">4sBBHH66sHH16s",
        b"\xed\xab\xee\xdb",
        3,  # major
        0,  # minor
        0,  # type = binary
        rpm_arch_num,
        lead_name,
        1,  # os = Linux
        5,  # signature type = Header
        b"\x00" * 16,
    )
    if len(lead) != 96:
        raise ValueError(f"RPM lead must be 96 bytes, got {len(lead)}")

    output_path.parent.mkdir(parents=True, exist_ok=True)
    output_path.write_bytes(lead + bytes(sig_header) + header_and_payload)
    return output_path


def parse_rpm_sections(rpm_bytes: bytes) -> dict[str, object]:
    """Parses an RPM v4 binary package into its signature header, main header, and payload."""
    if len(rpm_bytes) < 96 or rpm_bytes[:4] != b"\xed\xab\xee\xdb":
        raise ValueError("not an RPM package")

    def _read_header(offset: int) -> tuple[dict[int, tuple[int, bytes, int]], int]:
        if rpm_bytes[offset : offset + 8] != RPM_HEADER_MAGIC:
            raise ValueError(f"missing RPM header magic at offset {offset}")
        nindex, hsize = struct.unpack(">II", rpm_bytes[offset + 8 : offset + 16])
        index_start = offset + 16
        store_start = index_start + nindex * 16
        store_end = store_start + hsize
        if store_end > len(rpm_bytes):
            raise ValueError("truncated RPM header")
        store = rpm_bytes[store_start:store_end]
        tags: dict[int, tuple[int, bytes, int]] = {}
        for idx in range(nindex):
            tag, rtype, rel_off, count = struct.unpack(
                ">IIII", rpm_bytes[index_start + idx * 16 : index_start + (idx + 1) * 16]
            )
            tags[tag] = (rtype, store[rel_off:], count)
        return tags, store_end

    sig_tags, sig_end = _read_header(96)
    main_start = sig_end + ((8 - (sig_end % 8)) % 8)
    main_tags, payload_start = _read_header(main_start)
    return {
        "sig_tags": sig_tags,
        "main_tags": main_tags,
        "main_start": main_start,
        "payload_start": payload_start,
        "main_header": rpm_bytes[main_start:payload_start],
        "payload": rpm_bytes[payload_start:],
    }


def _read_rpm_str(tags: dict[int, tuple[int, bytes, int]], tag: int, default: str = "") -> str:
    entry = tags.get(tag)
    if entry is None:
        return default
    _, raw, _ = entry
    end = raw.find(b"\x00")
    return (raw if end < 0 else raw[:end]).decode("utf-8")


def _read_rpm_str_array(tags: dict[int, tuple[int, bytes, int]], tag: int) -> list[str]:
    entry = tags.get(tag)
    if entry is None:
        return []
    _, raw, count = entry
    out: list[str] = []
    pos = 0
    for _ in range(count):
        end = raw.find(b"\x00", pos)
        if end < 0:
            break
        out.append(raw[pos:end].decode("utf-8"))
        pos = end + 1
    return out


def _read_rpm_int32_array(tags: dict[int, tuple[int, bytes, int]], tag: int) -> list[int]:
    entry = tags.get(tag)
    if entry is None:
        return []
    _, raw, count = entry
    return [struct.unpack(">I", raw[i * 4 : (i + 1) * 4])[0] for i in range(count)]


def _read_rpm_bin(tags: dict[int, tuple[int, bytes, int]], tag: int) -> bytes | None:
    entry = tags.get(tag)
    if entry is None:
        return None
    _, raw, count = entry
    return raw[:count]


def inspect_rpm(rpm_path: Path) -> dict[str, object]:
    """Extracts metadata, file list, and signature info from an RPM v4 package."""
    rpm_bytes = rpm_path.read_bytes()
    sections = parse_rpm_sections(rpm_bytes)
    sig_tags = sections["sig_tags"]
    main_tags = sections["main_tags"]
    assert isinstance(sig_tags, dict)
    assert isinstance(main_tags, dict)

    dir_names = _read_rpm_str_array(main_tags, 1118)
    base_names = _read_rpm_str_array(main_tags, 1117)
    dir_indexes = _read_rpm_int32_array(main_tags, 1116)
    files = [f"{dir_names[idx]}{base}" for idx, base in zip(dir_indexes, base_names)]

    return {
        "name": _read_rpm_str(main_tags, 1000),
        "version": _read_rpm_str(main_tags, 1001),
        "release": _read_rpm_str(main_tags, 1002),
        "summary": _read_rpm_str(main_tags, 1004),
        "description": _read_rpm_str(main_tags, 1005),
        "buildtime": (_read_rpm_int32_array(main_tags, 1006) or [0])[0],
        "buildhost": _read_rpm_str(main_tags, 1007),
        "size": (_read_rpm_int32_array(main_tags, 1009) or [0])[0],
        "license": _read_rpm_str(main_tags, 1014),
        "group": _read_rpm_str(main_tags, 1016),
        "url": _read_rpm_str(main_tags, 1020),
        "arch": _read_rpm_str(main_tags, 1022),
        "files": files,
        "provides": list(
            zip(
                _read_rpm_str_array(main_tags, 1047),
                _read_rpm_int32_array(main_tags, 1112),
                _read_rpm_str_array(main_tags, 1113),
            )
        ),
        "requires": list(
            zip(
                _read_rpm_str_array(main_tags, 1049),
                _read_rpm_int32_array(main_tags, 1048),
                _read_rpm_str_array(main_tags, 1050),
            )
        ),
        "header_start": sections["main_start"],
        "header_end": sections["payload_start"],
        "sha256_header": _read_rpm_str(sig_tags, 273),
        "rsa_sig": _read_rpm_bin(sig_tags, 268),
        "pgp_sig": _read_rpm_bin(sig_tags, 1002),
        "payload_sha256": (_read_rpm_str_array(main_tags, 5092) or [""])[0],
        "payload_size": (_read_rpm_int32_array(sig_tags, 1007) or [0])[0],
        "main_header": sections["main_header"],
        "payload": sections["payload"],
    }


def verify_rpm_signature(rpm_path: Path, keyring_path: Path) -> None:
    """Verifies an RPM's header SHA-256, payload SHA-256, and OpenPGP signatures via gpgv."""
    info = inspect_rpm(rpm_path)
    main_header = info["main_header"]
    payload = info["payload"]
    assert isinstance(main_header, bytes)
    assert isinstance(payload, bytes)

    actual_header_sha = hashlib.sha256(main_header).hexdigest()
    if actual_header_sha != info["sha256_header"]:
        raise ValueError("RPM header SHA-256 mismatch (corrupt or tampered header)")

    actual_payload_sha = hashlib.sha256(payload).hexdigest()
    if actual_payload_sha != info["payload_sha256"]:
        raise ValueError("RPM payload SHA-256 mismatch (corrupt or tampered payload)")

    rsa_sig = info["rsa_sig"]
    pgp_sig = info["pgp_sig"]
    if not isinstance(rsa_sig, bytes) or not isinstance(pgp_sig, bytes):
        raise ValueError("RPM is missing OpenPGP signatures")

    binary_keyring = dearmor_gpg_key(keyring_path.read_bytes())
    with tempfile.TemporaryDirectory(prefix="f-office-rpm-verify-") as tmp:
        tmp_dir = Path(tmp)
        kr = tmp_dir / "keyring.gpg"
        kr.write_bytes(binary_keyring)

        for label, sig_bytes, data_bytes in [
            ("header", rsa_sig, main_header),
            ("header+payload", pgp_sig, main_header + payload),
        ]:
            sig_file = tmp_dir / f"{label}.sig"
            data_file = tmp_dir / f"{label}.bin"
            sig_file.write_bytes(sig_bytes)
            data_file.write_bytes(data_bytes)
            proc = subprocess.run(
                ["gpgv", "--keyring", str(kr), str(sig_file), str(data_file)],
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                check=False,
            )
            if proc.returncode != 0:
                stderr = proc.stderr.decode("utf-8", errors="replace").strip()
                raise ValueError(f"RPM {label} GPG signature verification failed: {stderr}")


def build_tarball(
    binary_path: Path,
    version: str,
    arch: str,
    out_path: Path,
    *,
    channel: str = "stable",
) -> Path:
    """Builds a deterministic standalone Linux desktop `.tar.gz` archive for self-updates."""
    normalize_version(version)
    if arch not in RPM_ARCH_MAP:
        raise ValueError(f"unsupported Linux architecture: {arch!r}")
    spec = _CHANNELS.load_channel(channel)
    binary_data = binary_path.read_bytes()
    if not binary_data:
        raise ValueError(f"binary is empty: {binary_path}")
    bin_name = Path(spec.linux_desktop_bin).name
    entries: list[tuple[str, bytes, int]] = [(bin_name, binary_data, 0o755)]
    repo_root = ASSETS_DIR.parent.parent.parent
    for doc_name in ("LICENSE", "NOTICE", "README.md"):
        doc_path = repo_root / doc_name
        if doc_path.is_file():
            entries.append((doc_name, doc_path.read_bytes(), 0o644))
    archive_bytes = _make_tar_gz(entries, source_date_epoch())
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_bytes(archive_bytes)
    return out_path


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path, help="Compiled f-office desktop binary")
    parser.add_argument(
        "--cli-binary",
        type=Path,
        default=None,
        help="Optional compiled headless foffice CLI/MCP binary (installed as /usr/bin/foffice)",
    )
    parser.add_argument(
        "--channel",
        choices=_CHANNELS.VALID_CHANNELS,
        default=os.environ.get("F_OFFICE_CHANNEL", "stable"),
        help="Release channel metadata (stable or preview; defaults to F_OFFICE_CHANNEL or stable)",
    )
    parser.add_argument("--version", required=True, help="Package version (e.g. 0.12.3)")
    parser.add_argument("--arch", required=True, help="Target arch (amd64/x86_64 or arm64/aarch64)")
    parser.add_argument("--public-key", required=True, type=Path, help="Public GPG key (.asc or .gpg)")
    parser.add_argument("--out-dir", required=True, type=Path, help="Output directory for packages")
    parser.add_argument("--release", default="1", help="RPM release number (default: 1)")
    parser.add_argument("--apt-repo-url", default=None)
    parser.add_argument("--rpm-repo-url", default=None)
    parser.add_argument("--rpm-gpgkey-url", default=None)
    parser.add_argument("--gpg-key", default=None, help="GPG key ID/fingerprint for signing the RPM")
    parser.add_argument("--gpg-homedir", type=Path, default=None, help="Optional GNUPGHOME directory")
    parser.add_argument(
        "--format",
        choices=("both", "deb", "rpm", "tarball", "all"),
        default="both",
        help="Package format(s) to build",
    )
    parser.add_argument(
        "--tarball",
        action="store_true",
        help="Also emit standalone Linux desktop updater tarball (<prefix>-<ver>-linux-<arch>.tar.gz)",
    )
    args = parser.parse_args()

    spec = _CHANNELS.load_channel(args.channel)
    ver = normalize_version(args.version)
    pkg_ver = ver.replace("-", "~")
    if args.format in ("both", "all", "deb"):
        deb_arch = DEB_ARCH_MAP[args.arch]
        deb_out = args.out_dir / f"{spec.linux_package}_{pkg_ver}_{deb_arch}.deb"
        build_deb(
            args.binary,
            ver,
            args.arch,
            args.public_key,
            deb_out,
            channel=spec.id,
            cli_binary_path=args.cli_binary,
            apt_repo_url=args.apt_repo_url,
        )
        print(f"built {deb_out}")

    if args.format in ("both", "all", "rpm"):
        rpm_arch = RPM_ARCH_MAP[args.arch][0]
        rpm_out = args.out_dir / f"{spec.linux_package}-{pkg_ver}-{args.release}.{rpm_arch}.rpm"
        build_rpm(
            args.binary,
            ver,
            args.arch,
            args.public_key,
            rpm_out,
            channel=spec.id,
            cli_binary_path=args.cli_binary,
            release=args.release,
            rpm_repo_url=args.rpm_repo_url,
            rpm_gpgkey_url=args.rpm_gpgkey_url,
            gpg_key=args.gpg_key,
            gpg_homedir=args.gpg_homedir,
        )
        print(f"built {rpm_out}")

    if args.tarball or args.format in ("tarball", "all"):
        tar_arch = RPM_ARCH_MAP[args.arch][0]
        tar_out = args.out_dir / f"{spec.macos_dmg_prefix}-{ver}-linux-{tar_arch}.tar.gz"
        build_tarball(
            args.binary,
            ver,
            tar_arch,
            tar_out,
            channel=spec.id,
        )
        print(f"built {tar_out}")

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
