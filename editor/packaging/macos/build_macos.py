#!/usr/bin/env python3
"""Builds the macOS F-Office.app bundle, Info.plist, and .icns icon container.

Pure Python (standard library only): works identically on macOS and Linux CI without requiring
Apple's iconutil binary. Reads squircle-padded PNG icons from editor/packaging/macos/icons/ by
default (including 1024x1024 ic10 Retina).
"""

from __future__ import annotations

import argparse
import gzip
import importlib.util
import io
import os
import plistlib
import shutil
import struct
import sys
import tarfile
from pathlib import Path

MACOS_DIR = Path(__file__).resolve().parent
MACOS_ICONS_DIR = MACOS_DIR / "icons"
MACOS_PREVIEW_ICONS_DIR = MACOS_DIR / "icons-preview"
LINUX_ICONS_DIR = MACOS_DIR.parent / "linux" / "icons" / "hicolor"

_CHANNELS_PATH = MACOS_DIR.parent / "channels.py"
_CH_SPEC = importlib.util.spec_from_file_location("f_office_channels", _CHANNELS_PATH)
assert _CH_SPEC is not None and _CH_SPEC.loader is not None
_CHANNELS = importlib.util.module_from_spec(_CH_SPEC)
sys.modules[_CH_SPEC.name] = _CHANNELS
_CH_SPEC.loader.exec_module(_CHANNELS)

_STABLE = _CHANNELS.load_channel("stable")
BUNDLE_NAME = _STABLE.app_name
BUNDLE_ID = _STABLE.bundle_id
EXECUTABLE_NAME = _STABLE.macos_executable
CLI_EXECUTABLE_NAME = _STABLE.macos_cli_executable
ICON_FILE_STEM = _STABLE.macos_icon_stem
MIN_MACOS_VERSION = "12.0"
DEFAULT_EPOCH = 1766246400

# Modern Apple ICNS PNG chunk types (macOS 10.7+): standard + Retina @2x sizes (including ic10 1024px).
ICNS_PNG_CHUNKS: list[tuple[bytes, int]] = [
    (b"icp4", 16),    # 16x16
    (b"icp5", 32),    # 32x32
    (b"icp6", 64),    # 64x64
    (b"ic07", 128),   # 128x128
    (b"ic08", 256),   # 256x256
    (b"ic09", 512),   # 512x512
    (b"ic10", 1024),  # 512x512@2x (Retina)
    (b"ic11", 32),    # 16x16@2x
    (b"ic12", 64),    # 32x32@2x
    (b"ic13", 256),   # 128x128@2x
    (b"ic14", 512),   # 256x256@2x
]


def normalize_version(version: str) -> str:
    cleaned = version.strip().lstrip("v")
    if not cleaned or not cleaned[0].isdigit():
        raise ValueError(f"invalid macOS bundle version: {version!r}")
    return cleaned


def build_info_plist_dict(
    version: str,
    build_version: str | None = None,
    template_path: Path = MACOS_DIR / "Info.plist.in",
    *,
    channel: str = "stable",
) -> dict[str, object]:
    """Loads Info.plist.in and populates all channel and version fields cleanly from channels.toml."""
    spec = _CHANNELS.load_channel(channel)
    short_ver = normalize_version(version)
    bundle_ver = normalize_version(build_version) if build_version else short_ver
    plist = plistlib.loads(template_path.read_bytes())
    plist["CFBundleDisplayName"] = spec.app_name
    plist["CFBundleName"] = spec.app_name
    plist["CFBundleIdentifier"] = spec.bundle_id
    plist["CFBundleExecutable"] = spec.macos_executable
    plist["CFBundleIconFile"] = spec.macos_icon_stem
    plist["CFBundleShortVersionString"] = short_ver
    plist["CFBundleVersion"] = bundle_ver
    for doc_type in plist.get("CFBundleDocumentTypes", []):
        if isinstance(doc_type, dict):
            doc_type["CFBundleTypeIconFile"] = spec.macos_icon_stem
            doc_type["LSHandlerRank"] = spec.macos_ls_handler_rank
    for uti in plist.get("UTImportedTypeDeclarations", []):
        if isinstance(uti, dict):
            uti["UTTypeIconFile"] = spec.macos_icon_stem
    for url_type in plist.get("CFBundleURLTypes", []):
        if isinstance(url_type, dict):
            url_type["CFBundleURLName"] = spec.bundle_id
    return plist


def render_info_plist(
    version: str,
    build_version: str | None = None,
    *,
    channel: str = "stable",
) -> bytes:
    """Renders Info.plist XML bytes for `channel`."""
    return plistlib.dumps(
        build_info_plist_dict(version, build_version=build_version, channel=channel),
        fmt=plistlib.FMT_XML,
        sort_keys=True,
    )


def _resolve_icon_png(icons_dir: Path, size: int) -> Path:
    """Finds the PNG for `size` in macOS flat layout (`icon_<N>x<N>.png`) or hicolor layout."""
    flat = icons_dir / f"icon_{size}x{size}.png"
    if flat.is_file():
        return flat
    hicolor = icons_dir / f"{size}x{size}" / "apps" / "f-office.png"
    if hicolor.is_file():
        return hicolor
    return flat


def build_icns(icons_dir: Path = MACOS_ICONS_DIR) -> bytes:
    """Packs macOS squircle PNG icons into a valid Apple ICNS container (with 1024px ic10)."""
    chunks = bytearray()
    for tag, size in ICNS_PNG_CHUNKS:
        png_path = _resolve_icon_png(icons_dir, size)
        png_bytes = png_path.read_bytes()
        if png_bytes[:8] != b"\x89PNG\r\n\x1a\n":
            raise ValueError(f"not a PNG image: {png_path}")
        width, height = struct.unpack(">II", png_bytes[16:24])
        if (width, height) != (size, size):
            raise ValueError(
                f"expected {size}x{size} PNG at {png_path}, got {width}x{height}"
            )
        chunk_len = 8 + len(png_bytes)
        chunks.extend(tag)
        chunks.extend(struct.pack(">I", chunk_len))
        chunks.extend(png_bytes)

    total_len = 8 + len(chunks)
    return b"icns" + struct.pack(">I", total_len) + bytes(chunks)


def build_app_bundle(
    binary_path: Path,
    version: str,
    out_dir: Path,
    *,
    channel: str = "stable",
    cli_binary_path: Path | None = None,
    build_version: str | None = None,
    icons_dir: Path | None = None,
) -> Path:
    """Assembles `<AppName>.app` inside out_dir from `channels.toml` and returns its path."""
    spec = _CHANNELS.load_channel(channel)
    resolved_icons_dir = icons_dir if icons_dir is not None else (MACOS_DIR / spec.macos_icons_dir)
    binary_bytes = binary_path.read_bytes()
    if not binary_bytes:
        raise ValueError(f"empty binary: {binary_path}")

    cli_bytes: bytes | None = None
    if cli_binary_path is not None:
        cli_bytes = cli_binary_path.read_bytes()
        if not cli_bytes:
            raise ValueError(f"empty CLI binary: {cli_binary_path}")

    app_dir = out_dir / spec.macos_app_bundle
    if app_dir.exists():
        shutil.rmtree(app_dir)

    contents = app_dir / "Contents"
    macos_dir = contents / "MacOS"
    resources_dir = contents / "Resources"
    macos_dir.mkdir(parents=True, exist_ok=True)
    resources_dir.mkdir(parents=True, exist_ok=True)

    (contents / "Info.plist").write_bytes(
        render_info_plist(version, build_version=build_version, channel=spec.id)
    )
    (contents / "PkgInfo").write_bytes(b"APPL????")

    exec_path = macos_dir / spec.macos_executable
    exec_path.write_bytes(binary_bytes)
    os.chmod(exec_path, 0o755)

    if cli_bytes is not None:
        cli_exec_path = macos_dir / spec.macos_cli_executable
        cli_exec_path.write_bytes(cli_bytes)
        os.chmod(cli_exec_path, 0o755)

    icns_path = resources_dir / f"{spec.macos_icon_stem}.icns"
    icns_path.write_bytes(build_icns(icons_dir=resolved_icons_dir))
    return app_dir


def verify_signed_and_stapled_bundle(app_dir: Path) -> None:
    """Ensures an .app bundle has the expected executable, code signature, and stapled ticket."""
    if not app_dir.is_dir():
        raise ValueError(f"app bundle directory not found: {app_dir}")
    info_plist_path = app_dir / "Contents" / "Info.plist"
    exec_name = EXECUTABLE_NAME
    if info_plist_path.is_file():
        plist = plistlib.loads(info_plist_path.read_bytes())
        if isinstance(plist.get("CFBundleExecutable"), str) and plist["CFBundleExecutable"]:
            exec_name = plist["CFBundleExecutable"]
    required = [
        info_plist_path,
        app_dir / "Contents" / "MacOS" / exec_name,
        app_dir / "Contents" / "_CodeSignature" / "CodeResources",
        app_dir / "Contents" / "CodeResources",
    ]
    missing = [str(p.relative_to(app_dir)) for p in required if not p.is_file()]
    if missing:
        raise ValueError(
            f"refusing to pack unsigned or un-stapled bundle {app_dir}: missing {', '.join(missing)}"
        )


def build_update_archive(app_dir: Path, archive_path: Path, *, mtime: int = DEFAULT_EPOCH) -> Path:
    """Packs F-Office.app into a deterministic .tar.gz archive for the signed updater."""
    raw = io.BytesIO()
    base = app_dir.parent
    all_paths = sorted(app_dir.rglob("*"), key=lambda p: p.as_posix())
    with tarfile.open(fileobj=raw, mode="w", format=tarfile.GNU_FORMAT) as tf:
        for path in [app_dir, *all_paths]:
            rel = path.relative_to(base).as_posix()
            info = tarfile.TarInfo(name=rel)
            info.uid = 0
            info.gid = 0
            info.uname = "root"
            info.gname = "wheel"
            info.mtime = mtime
            if path.is_symlink():
                info.type = tarfile.SYMTYPE
                info.linkname = os.readlink(path)
                info.mode = 0o777
                tf.addfile(info)
            elif path.is_dir():
                info.type = tarfile.DIRTYPE
                info.mode = 0o755
                tf.addfile(info)
            else:
                data = path.read_bytes()
                info.size = len(data)
                info.mode = 0o755 if os.access(path, os.X_OK) else 0o644
                tf.addfile(info, io.BytesIO(data))

    out = io.BytesIO()
    with gzip.GzipFile(filename="", mode="wb", fileobj=out, compresslevel=9, mtime=0) as gz:
        gz.write(raw.getvalue())
    archive_path.parent.mkdir(parents=True, exist_ok=True)
    archive_path.write_bytes(out.getvalue())
    return archive_path


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=None, help="Compiled macOS f-office binary")
    parser.add_argument(
        "--cli-binary",
        type=Path,
        default=None,
        help="Optional compiled headless foffice CLI/MCP sibling binary (bundled into Contents/MacOS/foffice)",
    )
    parser.add_argument(
        "--channel",
        choices=_CHANNELS.VALID_CHANNELS,
        default=os.environ.get("F_OFFICE_CHANNEL", "stable"),
        help="Release channel metadata to embed (stable or preview; defaults to F_OFFICE_CHANNEL or stable)",
    )
    parser.add_argument("--version", default=None, help="Bundle short version (e.g. 0.12.3)")
    parser.add_argument("--build-version", default=None, help="Optional CFBundleVersion")
    parser.add_argument("--out-dir", type=Path, default=None, help="Directory to create F-Office.app")
    parser.add_argument(
        "--pack-only",
        type=Path,
        default=None,
        help="Pack an already-signed, notarized, and stapled F-Office.app into --archive",
    )
    parser.add_argument("--archive", type=Path, default=None, help="Output .tar.gz update archive")
    parser.add_argument(
        "--allow-unsigned",
        action="store_true",
        help="Allow packing an unsigned/un-stapled bundle (offline development/testing only)",
    )
    args = parser.parse_args()

    if args.pack_only is not None:
        if (
            args.binary is not None
            or args.cli_binary is not None
            or args.version is not None
            or args.out_dir is not None
        ):
            parser.error(
                "--pack-only cannot be combined with --binary, --cli-binary, --version, or --out-dir"
            )
        if args.archive is None:
            parser.error("--pack-only requires --archive")
        if not args.allow_unsigned:
            verify_signed_and_stapled_bundle(args.pack_only)
        build_update_archive(args.pack_only, args.archive)
        print(f"packed {args.archive}")
        return 0

    if args.binary is None or args.version is None or args.out_dir is None:
        parser.error("either --pack-only or all of --binary, --version, and --out-dir are required")

    if args.archive is not None and not args.allow_unsigned:
        parser.error(
            "refusing to pack an unsigned bundle with --binary --archive; run sign_and_notarize.sh "
            "first and then --pack-only (or pass --allow-unsigned for offline testing)"
        )

    app_dir = build_app_bundle(
        args.binary,
        args.version,
        args.out_dir,
        channel=args.channel,
        cli_binary_path=args.cli_binary,
        build_version=args.build_version,
    )
    print(f"built {app_dir}")
    if args.archive is not None:
        build_update_archive(app_dir, args.archive)
        print(f"packed {args.archive}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
