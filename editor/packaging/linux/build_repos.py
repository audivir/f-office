#!/usr/bin/env python3
"""Builds and verifies GPG-signed apt (Debian/Ubuntu) and dnf (Fedora) repositories for F-Office.

Follows the atomic-publish invariant:
1. Stage all packages, metadata indexes, and GPG signatures in a hidden staging directory.
2. Verify every package checksum, every metadata index checksum, and every GPG signature
   (Release.gpg, InRelease, RPM OpenPGP signatures, and repomd.xml.asc) via gpgv.
3. Only after 100% of verification checks succeed, atomically swap the staged repository into
   the destination directory (leaving any previous published repository untouched on failure).
"""

from __future__ import annotations

import argparse
import email.utils
import gzip
import hashlib
import importlib.util
import io
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import xml.etree.ElementTree as ET
from pathlib import Path

_PACKAGER_PATH = Path(__file__).resolve().with_name("build_packages.py")
_SPEC = importlib.util.spec_from_file_location("f_office_build_packages", _PACKAGER_PATH)
assert _SPEC is not None and _SPEC.loader is not None
_PKG = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = _PKG
_SPEC.loader.exec_module(_PKG)

RPM_FLAG_LABELS = {
    0x02: "LT",
    0x04: "GT",
    0x08: "EQ",
    0x0A: "LE",
    0x0C: "GE",
}


def _gpg_env(gpg_homedir: Path | None) -> dict[str, str]:
    env = os.environ.copy()
    if gpg_homedir is not None:
        env["GNUPGHOME"] = str(gpg_homedir)
    return env


def export_public_keys(
    gpg_key: str,
    gpg_homedir: Path | None,
) -> tuple[bytes, bytes]:
    """Exports (binary_keyring_bytes, armored_public_key_bytes) for gpg_key."""
    env = _gpg_env(gpg_homedir)
    bin_proc = subprocess.run(
        ["gpg", "--batch", "--export", gpg_key],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=env,
        check=False,
    )
    if bin_proc.returncode != 0 or not bin_proc.stdout:
        stderr = bin_proc.stderr.decode("utf-8", errors="replace").strip()
        raise RuntimeError(f"gpg --export (binary) failed: {stderr}")

    asc_proc = subprocess.run(
        ["gpg", "--batch", "--armor", "--export", gpg_key],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=env,
        check=False,
    )
    if asc_proc.returncode != 0 or not asc_proc.stdout:
        stderr = asc_proc.stderr.decode("utf-8", errors="replace").strip()
        raise RuntimeError(f"gpg --export (armor) failed: {stderr}")
    return bin_proc.stdout, asc_proc.stdout


def _gpg_sign(
    payload: bytes,
    gpg_key: str,
    gpg_homedir: Path | None,
    *,
    clearsign: bool = False,
) -> bytes:
    mode = "--clearsign" if clearsign else "--detach-sign"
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
        "--armor",
        mode,
    ]
    proc = subprocess.run(
        cmd,
        input=payload,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=_gpg_env(gpg_homedir),
        check=False,
    )
    if proc.returncode != 0 or not proc.stdout:
        stderr = proc.stderr.decode("utf-8", errors="replace").strip()
        raise RuntimeError(f"gpg {mode} failed: {stderr}")
    return proc.stdout


def _gpgv_verify(keyring: Path, sig_or_clear: Path, data: Path | None = None) -> None:
    cmd = ["gpgv", "--keyring", str(keyring), str(sig_or_clear)]
    if data is not None:
        cmd.append(str(data))
    proc = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=False)
    if proc.returncode != 0:
        stderr = proc.stderr.decode("utf-8", errors="replace").strip()
        raise ValueError(f"gpgv verification failed for {sig_or_clear.name}: {stderr}")


def _extract_deb_control(deb_path: Path) -> tuple[str, dict[str, str]]:
    """Reads DEBIAN/control directly from an ar-packed .deb archive."""
    raw = deb_path.read_bytes()
    if not raw.startswith(b"!<arch>\n"):
        raise ValueError(f"not a valid .deb ar archive: {deb_path}")
    pos = 8
    control_tar_bytes: bytes | None = None
    control_tar_name = ""
    while pos + 60 <= len(raw):
        header = raw[pos : pos + 60]
        pos += 60
        name = header[:16].decode("ascii").strip().rstrip("/")
        size = int(header[48:58].decode("ascii").strip())
        payload = raw[pos : pos + size]
        pos += size + (size % 2)
        if name.startswith("control.tar"):
            control_tar_bytes = payload
            control_tar_name = name
            break
    if control_tar_bytes is None:
        raise ValueError(f"missing control.tar.* inside {deb_path}")

    mode = "r:gz" if control_tar_name.endswith(".gz") else "r:*"
    with tarfile.open(fileobj=io.BytesIO(control_tar_bytes), mode=mode) as tf:
        for member in tf.getmembers():
            clean = member.name.lstrip("./")
            if clean == "control":
                extracted = tf.extractfile(member)
                if extracted is None:
                    break
                text = extracted.read().decode("utf-8")
                fields: dict[str, str] = {}
                last_key: str | None = None
                for line in text.splitlines():
                    if line.startswith(" ") and last_key is not None:
                        fields[last_key] += "\n" + line
                    elif ":" in line:
                        key, val = line.split(":", 1)
                        fields[key.strip()] = val.strip()
                        last_key = key.strip()
                return text.strip(), fields
    raise ValueError(f"missing control file inside {deb_path}")


def _hashes(data: bytes) -> tuple[str, str, str]:
    return (
        hashlib.md5(data).hexdigest(),
        hashlib.sha1(data).hexdigest(),
        hashlib.sha256(data).hexdigest(),
    )


def _gzip_deterministic(data: bytes) -> bytes:
    buf = io.BytesIO()
    with gzip.GzipFile(filename="", mode="wb", fileobj=buf, compresslevel=9, mtime=0) as gz:
        gz.write(data)
    return buf.getvalue()


def _publish_atomically(staged_dir: Path, target_dir: Path) -> None:
    """Atomically swaps staged_dir into target_dir, preserving target_dir on any error."""
    target_dir.parent.mkdir(parents=True, exist_ok=True)
    backup_dir: Path | None = None
    if target_dir.exists():
        backup_dir = target_dir.parent / f".backup-{target_dir.name}-{os.getpid()}-{time.time_ns()}"
        os.rename(target_dir, backup_dir)
    try:
        os.rename(staged_dir, target_dir)
    except Exception:
        if backup_dir is not None and backup_dir.exists() and not target_dir.exists():
            os.rename(backup_dir, target_dir)
        raise
    if backup_dir is not None and backup_dir.exists():
        shutil.rmtree(backup_dir)


def build_apt_repo(
    deb_paths: list[Path],
    output_dir: Path,
    gpg_key: str,
    gpg_homedir: Path | None = None,
    *,
    suite: str = "stable",
    component: str = "main",
) -> Path:
    """Stages, signs, verifies, and atomically publishes an APT repository."""
    if not deb_paths:
        raise ValueError("at least one .deb package is required")

    bin_key, asc_key = export_public_keys(gpg_key, gpg_homedir)
    output_dir.parent.mkdir(parents=True, exist_ok=True)
    staged = Path(tempfile.mkdtemp(prefix=f".staging-{output_dir.name}-", dir=output_dir.parent))
    os.chmod(staged, 0o755)
    try:
        (staged / "f-office.gpg").write_bytes(bin_key)
        (staged / "f-office.gpg.asc").write_bytes(asc_key)

        by_arch: dict[str, list[str]] = {}
        for deb_path in sorted(deb_paths, key=lambda p: p.name):
            control_text, fields = _extract_deb_control(deb_path)
            arch = fields.get("Architecture")
            if not arch:
                raise ValueError(f"missing Architecture field in {deb_path}")
            pkg_name = fields.get("Package", "f-office").strip() or "f-office"
            pool_dir = staged / "pool" / component / pkg_name[0] / pkg_name
            pool_dir.mkdir(parents=True, exist_ok=True)
            dest = pool_dir / deb_path.name
            shutil.copy2(deb_path, dest)
            deb_bytes = dest.read_bytes()
            md5_hex, sha1_hex, sha256_hex = _hashes(deb_bytes)
            rel_filename = f"pool/{component}/{pkg_name[0]}/{pkg_name}/{deb_path.name}"
            stanza = (
                f"{control_text}\n"
                f"Filename: {rel_filename}\n"
                f"Size: {len(deb_bytes)}\n"
                f"MD5sum: {md5_hex}\n"
                f"SHA1: {sha1_hex}\n"
                f"SHA256: {sha256_hex}\n"
            )
            by_arch.setdefault(arch, []).append(stanza)

        arches = sorted(by_arch)
        dist_dir = staged / "dists" / suite
        index_entries: list[tuple[str, bytes]] = []

        for arch in arches:
            bin_dir = dist_dir / component / f"binary-{arch}"
            bin_dir.mkdir(parents=True, exist_ok=True)
            packages_bytes = ("\n".join(by_arch[arch]) + "\n").encode("utf-8")
            packages_gz = _gzip_deterministic(packages_bytes)
            (bin_dir / "Packages").write_bytes(packages_bytes)
            (bin_dir / "Packages.gz").write_bytes(packages_gz)
            index_entries.append((f"{component}/binary-{arch}/Packages", packages_bytes))
            index_entries.append((f"{component}/binary-{arch}/Packages.gz", packages_gz))

        now_rfc2822 = email.utils.formatdate(usegmt=True)
        md5_lines = []
        sha1_lines = []
        sha256_lines = []
        for rel_path, data in index_entries:
            md5_hex, sha1_hex, sha256_hex = _hashes(data)
            md5_lines.append(f" {md5_hex} {len(data):16d} {rel_path}")
            sha1_lines.append(f" {sha1_hex} {len(data):16d} {rel_path}")
            sha256_lines.append(f" {sha256_hex} {len(data):16d} {rel_path}")

        release_bytes = (
            f"Origin: F-Office\n"
            f"Label: F-Office\n"
            f"Suite: {suite}\n"
            f"Codename: {suite}\n"
            f"Date: {now_rfc2822}\n"
            f"Architectures: {' '.join(arches)}\n"
            f"Components: {component}\n"
            f"Description: F-Office official Linux packages\n"
            f"MD5Sum:\n" + "\n".join(md5_lines) + "\n"
            f"SHA1:\n" + "\n".join(sha1_lines) + "\n"
            f"SHA256:\n" + "\n".join(sha256_lines) + "\n"
        ).encode("utf-8")

        (dist_dir / "Release").write_bytes(release_bytes)
        (dist_dir / "Release.gpg").write_bytes(
            _gpg_sign(release_bytes, gpg_key, gpg_homedir, clearsign=False)
        )
        (dist_dir / "InRelease").write_bytes(
            _gpg_sign(release_bytes, gpg_key, gpg_homedir, clearsign=True)
        )

        # Mandatory pre-publish verification gate.
        verify_apt_repo(staged, staged / "f-office.gpg", suite=suite)
        _publish_atomically(staged, output_dir)
        return output_dir
    except Exception:
        shutil.rmtree(staged, ignore_errors=True)
        raise


def verify_apt_repo(repo_dir: Path, keyring_path: Path, *, suite: str = "stable") -> None:
    """Verifies Release.gpg, InRelease, index checksums, and all .deb package checksums."""
    dist_dir = repo_dir / "dists" / suite
    release_path = dist_dir / "Release"
    release_gpg = dist_dir / "Release.gpg"
    inrelease = dist_dir / "InRelease"
    if not (release_path.is_file() and release_gpg.is_file() and inrelease.is_file()):
        raise ValueError(f"APT repo missing Release / Release.gpg / InRelease under {dist_dir}")

    binary_keyring = _PKG.dearmor_gpg_key(keyring_path.read_bytes())
    with tempfile.TemporaryDirectory(prefix="f-office-apt-verify-") as tmp:
        kr = Path(tmp) / "keyring.gpg"
        kr.write_bytes(binary_keyring)
        _gpgv_verify(kr, release_gpg, release_path)
        _gpgv_verify(kr, inrelease)

    release_text = release_path.read_text("utf-8")
    in_sha256 = False
    packages_files: list[Path] = []
    for line in release_text.splitlines():
        if line == "SHA256:":
            in_sha256 = True
            continue
        if in_sha256:
            if not line.startswith(" "):
                in_sha256 = False
                continue
            parts = line.split()
            if len(parts) != 3:
                raise ValueError(f"malformed Release SHA256 line: {line!r}")
            expected_sha, expected_size_str, rel = parts
            target = dist_dir / rel
            if not target.is_file():
                raise ValueError(f"Release references missing index {rel}")
            raw = target.read_bytes()
            if len(raw) != int(expected_size_str):
                raise ValueError(f"size mismatch for {rel}")
            if hashlib.sha256(raw).hexdigest() != expected_sha:
                raise ValueError(f"SHA256 mismatch for {rel}")
            if rel.endswith("/Packages"):
                packages_files.append(target)

    if not packages_files:
        raise ValueError("Release lists no Packages indexes")

    for pkg_index in packages_files:
        for stanza in pkg_index.read_text("utf-8").strip().split("\n\n"):
            if not stanza.strip():
                continue
            fields: dict[str, str] = {}
            for line in stanza.splitlines():
                if not line.startswith(" ") and ":" in line:
                    k, v = line.split(":", 1)
                    fields[k.strip()] = v.strip()
            deb_file = repo_dir / fields["Filename"]
            if not deb_file.is_file():
                raise ValueError(f"Packages references missing file {fields['Filename']}")
            raw = deb_file.read_bytes()
            if len(raw) != int(fields["Size"]):
                raise ValueError(f"Size mismatch for {fields['Filename']}")
            if hashlib.sha256(raw).hexdigest() != fields["SHA256"]:
                raise ValueError(f"SHA256 mismatch for {fields['Filename']}")


def _split_evr(evr: str) -> tuple[str, str]:
    if "-" in evr:
        ver, rel = evr.split("-", 1)
        return ver, rel
    return evr, ""


def _build_rpm_xml_metadata(
    entries: list[tuple[str, Path, dict[str, object]]],
) -> tuple[bytes, bytes, bytes]:
    """Builds primary.xml, filelists.xml, and other.xml for a set of verified RPMs."""
    ns_common = "http://linux.duke.edu/metadata/common"
    ns_rpm = "http://linux.duke.edu/metadata/rpm"
    ns_filelists = "http://linux.duke.edu/metadata/filelists"
    ns_other = "http://linux.duke.edu/metadata/other"
    ET.register_namespace("", ns_common)
    ET.register_namespace("rpm", ns_rpm)

    primary = ET.Element(
        f"{{{ns_common}}}metadata",
        {"packages": str(len(entries))},
    )
    filelists = ET.Element(
        f"{{{ns_filelists}}}filelists",
        {"packages": str(len(entries))},
    )
    other = ET.Element(
        f"{{{ns_other}}}otherdata",
        {"packages": str(len(entries))},
    )

    for rel_href, rpm_path, info in entries:
        raw = rpm_path.read_bytes()
        pkg_sha256 = hashlib.sha256(raw).hexdigest()
        name = str(info["name"])
        arch = str(info["arch"])
        version = str(info["version"])
        release = str(info["release"])
        buildtime = int(info["buildtime"])  # type: ignore[arg-type]
        installed_size = int(info["size"])  # type: ignore[arg-type]
        payload_size = int(info["payload_size"])  # type: ignore[arg-type]

        pkg_el = ET.SubElement(primary, f"{{{ns_common}}}package", {"type": "rpm"})
        ET.SubElement(pkg_el, f"{{{ns_common}}}name").text = name
        ET.SubElement(pkg_el, f"{{{ns_common}}}arch").text = arch
        ET.SubElement(
            pkg_el,
            f"{{{ns_common}}}version",
            {"epoch": "0", "ver": version, "rel": release},
        )
        ET.SubElement(
            pkg_el,
            f"{{{ns_common}}}checksum",
            {"type": "sha256", "pkgid": "YES"},
        ).text = pkg_sha256
        ET.SubElement(pkg_el, f"{{{ns_common}}}summary").text = str(info["summary"])
        ET.SubElement(pkg_el, f"{{{ns_common}}}description").text = str(info["description"])
        ET.SubElement(pkg_el, f"{{{ns_common}}}packager").text = _PKG.MAINTAINER
        ET.SubElement(pkg_el, f"{{{ns_common}}}url").text = str(info["url"])
        ET.SubElement(
            pkg_el,
            f"{{{ns_common}}}time",
            {"file": str(int(rpm_path.stat().st_mtime)), "build": str(buildtime)},
        )
        ET.SubElement(
            pkg_el,
            f"{{{ns_common}}}size",
            {
                "package": str(len(raw)),
                "installed": str(installed_size),
                "archive": str(payload_size),
            },
        )
        ET.SubElement(pkg_el, f"{{{ns_common}}}location", {"href": rel_href})

        fmt = ET.SubElement(pkg_el, f"{{{ns_common}}}format")
        ET.SubElement(fmt, f"{{{ns_rpm}}}license").text = str(info["license"])
        ET.SubElement(fmt, f"{{{ns_rpm}}}vendor").text = "F-Office"
        ET.SubElement(fmt, f"{{{ns_rpm}}}group").text = str(info["group"])
        ET.SubElement(fmt, f"{{{ns_rpm}}}buildhost").text = str(info["buildhost"])
        ET.SubElement(
            fmt,
            f"{{{ns_rpm}}}header-range",
            {"start": str(info["header_start"]), "end": str(info["header_end"])},
        )

        provides_el = ET.SubElement(fmt, f"{{{ns_rpm}}}provides")
        for pname, pflag, pver in info["provides"]:  # type: ignore[union-attr]
            attrs = {"name": pname}
            label = RPM_FLAG_LABELS.get(pflag & 0x0E)
            if label and pver:
                ver_part, rel_part = _split_evr(pver)
                attrs["flags"] = label
                attrs["epoch"] = "0"
                attrs["ver"] = ver_part
                if rel_part:
                    attrs["rel"] = rel_part
            ET.SubElement(provides_el, f"{{{ns_rpm}}}entry", attrs)

        requires_el = ET.SubElement(fmt, f"{{{ns_rpm}}}requires")
        for rname, rflag, rver in info["requires"]:  # type: ignore[union-attr]
            attrs = {"name": rname}
            label = RPM_FLAG_LABELS.get(rflag & 0x0E)
            if label and rver:
                ver_part, rel_part = _split_evr(rver)
                attrs["flags"] = label
                attrs["epoch"] = "0"
                attrs["ver"] = ver_part
                if rel_part:
                    attrs["rel"] = rel_part
            ET.SubElement(requires_el, f"{{{ns_rpm}}}entry", attrs)

        files = info["files"]
        assert isinstance(files, list)
        for fpath in files:
            if fpath.startswith("/usr/bin/") or fpath.startswith("/etc/"):
                ET.SubElement(fmt, f"{{{ns_common}}}file").text = fpath

        fl_pkg = ET.SubElement(
            filelists,
            f"{{{ns_filelists}}}package",
            {"pkgid": pkg_sha256, "name": name, "arch": arch},
        )
        ET.SubElement(
            fl_pkg,
            f"{{{ns_filelists}}}version",
            {"epoch": "0", "ver": version, "rel": release},
        )
        for fpath in files:
            ET.SubElement(fl_pkg, f"{{{ns_filelists}}}file").text = fpath

        ot_pkg = ET.SubElement(
            other,
            f"{{{ns_other}}}package",
            {"pkgid": pkg_sha256, "name": name, "arch": arch},
        )
        ET.SubElement(
            ot_pkg,
            f"{{{ns_other}}}version",
            {"epoch": "0", "ver": version, "rel": release},
        )

    def _serialize(root: ET.Element) -> bytes:
        return b'<?xml version="1.0" encoding="UTF-8"?>\n' + ET.tostring(root, encoding="utf-8")

    return _serialize(primary), _serialize(filelists), _serialize(other)


def build_rpm_repo(
    rpm_paths: list[Path],
    output_dir: Path,
    gpg_key: str,
    gpg_homedir: Path | None = None,
) -> Path:
    """Stages, verifies every RPM signature, builds repodata + repomd.xml.asc, verifies, and
    atomically publishes a DNF/YUM repository."""
    if not rpm_paths:
        raise ValueError("at least one .rpm package is required")

    bin_key, asc_key = export_public_keys(gpg_key, gpg_homedir)
    output_dir.parent.mkdir(parents=True, exist_ok=True)
    staged = Path(tempfile.mkdtemp(prefix=f".staging-{output_dir.name}-", dir=output_dir.parent))
    os.chmod(staged, 0o755)
    try:
        key_file = staged / "f-office.gpg.asc"
        key_file.write_bytes(asc_key)
        bin_key_file = staged / ".verify-keyring.gpg"
        bin_key_file.write_bytes(bin_key)

        pkg_dir = staged / "packages"
        pkg_dir.mkdir(parents=True, exist_ok=True)
        entries: list[tuple[str, Path, dict[str, object]]] = []

        # Refuse any unsigned or tampered RPM BEFORE writing repodata!
        for rpm_path in sorted(rpm_paths, key=lambda p: p.name):
            _PKG.verify_rpm_signature(rpm_path, bin_key_file)
            dest = pkg_dir / rpm_path.name
            shutil.copy2(rpm_path, dest)
            info = _PKG.inspect_rpm(dest)
            entries.append((f"packages/{rpm_path.name}", dest, info))

        primary_xml, filelists_xml, other_xml = _build_rpm_xml_metadata(entries)
        repodata_dir = staged / "repodata"
        repodata_dir.mkdir(parents=True, exist_ok=True)

        now_ts = str(int(time.time()))
        ns_repo = "http://linux.duke.edu/metadata/repo"
        ET.register_namespace("", ns_repo)
        repomd = ET.Element(f"{{{ns_repo}}}repomd")
        ET.SubElement(repomd, f"{{{ns_repo}}}revision").text = now_ts

        for dtype, raw_xml in [
            ("primary", primary_xml),
            ("filelists", filelists_xml),
            ("other", other_xml),
        ]:
            gz_bytes = _gzip_deterministic(raw_xml)
            gz_sha = hashlib.sha256(gz_bytes).hexdigest()
            open_sha = hashlib.sha256(raw_xml).hexdigest()
            filename = f"{gz_sha}-{dtype}.xml.gz"
            (repodata_dir / filename).write_bytes(gz_bytes)

            data_el = ET.SubElement(repomd, f"{{{ns_repo}}}data", {"type": dtype})
            ET.SubElement(data_el, f"{{{ns_repo}}}checksum", {"type": "sha256"}).text = gz_sha
            ET.SubElement(
                data_el, f"{{{ns_repo}}}open-checksum", {"type": "sha256"}
            ).text = open_sha
            ET.SubElement(data_el, f"{{{ns_repo}}}location", {"href": f"repodata/{filename}"})
            ET.SubElement(data_el, f"{{{ns_repo}}}timestamp").text = now_ts
            ET.SubElement(data_el, f"{{{ns_repo}}}size").text = str(len(gz_bytes))
            ET.SubElement(data_el, f"{{{ns_repo}}}open-size").text = str(len(raw_xml))

        repomd_bytes = b'<?xml version="1.0" encoding="UTF-8"?>\n' + ET.tostring(
            repomd, encoding="utf-8"
        )
        (repodata_dir / "repomd.xml").write_bytes(repomd_bytes)
        (repodata_dir / "repomd.xml.asc").write_bytes(
            _gpg_sign(repomd_bytes, gpg_key, gpg_homedir, clearsign=False)
        )

        # Mandatory pre-publish verification gate.
        verify_rpm_repo(staged, bin_key_file)
        bin_key_file.unlink(missing_ok=True)
        _publish_atomically(staged, output_dir)
        return output_dir
    except Exception:
        shutil.rmtree(staged, ignore_errors=True)
        raise


def verify_rpm_repo(repo_dir: Path, keyring_path: Path) -> None:
    """Verifies repomd.xml.asc, all repodata checksums, and all RPM checksums + GPG signatures."""
    repomd_path = repo_dir / "repodata" / "repomd.xml"
    repomd_asc = repo_dir / "repodata" / "repomd.xml.asc"
    if not (repomd_path.is_file() and repomd_asc.is_file()):
        raise ValueError(f"RPM repo missing repomd.xml or repomd.xml.asc under {repo_dir}")

    binary_keyring = _PKG.dearmor_gpg_key(keyring_path.read_bytes())
    with tempfile.TemporaryDirectory(prefix="f-office-rpm-repo-verify-") as tmp:
        kr = Path(tmp) / "keyring.gpg"
        kr.write_bytes(binary_keyring)
        _gpgv_verify(kr, repomd_asc, repomd_path)

        ns_repo = "{http://linux.duke.edu/metadata/repo}"
        root = ET.fromstring(repomd_path.read_bytes())
        primary_xml_bytes: bytes | None = None

        for data_el in root.findall(f"{ns_repo}data"):
            dtype = data_el.attrib.get("type", "")
            loc = data_el.find(f"{ns_repo}location")
            cs = data_el.find(f"{ns_repo}checksum")
            open_cs = data_el.find(f"{ns_repo}open-checksum")
            if loc is None or cs is None or open_cs is None:
                raise ValueError(f"incomplete repomd <data> element for {dtype}")
            href = loc.attrib["href"]
            target = repo_dir / href
            if not target.is_file():
                raise ValueError(f"repomd.xml references missing file {href}")
            gz_raw = target.read_bytes()
            if hashlib.sha256(gz_raw).hexdigest() != (cs.text or "").strip():
                raise ValueError(f"compressed SHA256 mismatch for {href}")
            xml_raw = gzip.decompress(gz_raw)
            if hashlib.sha256(xml_raw).hexdigest() != (open_cs.text or "").strip():
                raise ValueError(f"uncompressed SHA256 mismatch for {href}")
            if dtype == "primary":
                primary_xml_bytes = xml_raw

        if primary_xml_bytes is None:
            raise ValueError("repomd.xml missing primary metadata")

        ns_common = "{http://linux.duke.edu/metadata/common}"
        primary_root = ET.fromstring(primary_xml_bytes)
        pkgs = primary_root.findall(f"{ns_common}package")
        if not pkgs:
            raise ValueError("primary.xml lists zero packages")

        for pkg in pkgs:
            loc = pkg.find(f"{ns_common}location")
            cs = pkg.find(f"{ns_common}checksum")
            if loc is None or cs is None:
                raise ValueError("primary.xml package missing location or checksum")
            href = loc.attrib["href"]
            rpm_file = repo_dir / href
            if not rpm_file.is_file():
                raise ValueError(f"primary.xml references missing RPM {href}")
            if hashlib.sha256(rpm_file.read_bytes()).hexdigest() != (cs.text or "").strip():
                raise ValueError(f"RPM SHA256 mismatch for {href}")
            _PKG.verify_rpm_signature(rpm_file, kr)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    apt_cmd = sub.add_parser("apt", help="Build and verify a signed APT repository")
    apt_cmd.add_argument("--deb", action="append", required=True, type=Path)
    apt_cmd.add_argument("--out-dir", required=True, type=Path)
    apt_cmd.add_argument("--gpg-key", required=True)
    apt_cmd.add_argument("--gpg-homedir", type=Path, default=None)

    rpm_cmd = sub.add_parser("rpm", help="Build and verify a signed DNF/YUM repository")
    rpm_cmd.add_argument("--rpm", action="append", required=True, type=Path)
    rpm_cmd.add_argument("--out-dir", required=True, type=Path)
    rpm_cmd.add_argument("--gpg-key", required=True)
    rpm_cmd.add_argument("--gpg-homedir", type=Path, default=None)

    verify_cmd = sub.add_parser("verify", help="Verify an existing APT or RPM repository")
    verify_cmd.add_argument("--kind", choices=("apt", "rpm"), required=True)
    verify_cmd.add_argument("--repo-dir", required=True, type=Path)
    verify_cmd.add_argument("--keyring", required=True, type=Path)

    args = parser.parse_args()
    if args.command == "apt":
        out = build_apt_repo(args.deb, args.out_dir, args.gpg_key, args.gpg_homedir)
        print(f"published verified APT repo: {out}")
    elif args.command == "rpm":
        out = build_rpm_repo(args.rpm, args.out_dir, args.gpg_key, args.gpg_homedir)
        print(f"published verified RPM repo: {out}")
    elif args.command == "verify":
        if args.kind == "apt":
            verify_apt_repo(args.repo_dir, args.keyring)
        else:
            verify_rpm_repo(args.repo_dir, args.keyring)
        print(f"verified {args.kind} repo: {args.repo_dir}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
