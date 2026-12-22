#!/usr/bin/env python3
"""Generates and verifies Ed25519-signed desktop release manifests (releases.json + .sig).

Enforces the atomic-publish invariant:
1. Computes SHA-256 and Ed25519 signature for every release artifact file.
2. Stages releases.json, releases.json.sig, and release-signing.pub in a hidden staging dir.
3. Verifies every artifact's existence, size, SHA-256, and Ed25519 signature AND verifies
   releases.json.sig over the exact bytes of releases.json.
4. Only after 100% of verification checks pass does it atomically publish the manifest into
   the destination directory (preserving any prior live manifest untouched on failure).

Uses OpenSSL's Ed25519 CLI (`openssl pkeyutl`) with zero third-party Python packages; the
64-byte raw Ed25519 signatures and 32-byte raw public key interoperate directly with
`ed25519-dalek` in the Rust desktop updater (`editor/src/host/desktop/updater.rs`).
"""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path

_CHANNELS_PATH = Path(__file__).resolve().with_name("channels.py")
_CH_SPEC = importlib.util.spec_from_file_location("f_office_channels", _CHANNELS_PATH)
assert _CH_SPEC is not None and _CH_SPEC.loader is not None
_CHANNELS = importlib.util.module_from_spec(_CH_SPEC)
sys.modules[_CH_SPEC.name] = _CHANNELS
_CH_SPEC.loader.exec_module(_CHANNELS)

ED25519_SPKI_PREFIX = bytes.fromhex("302a300506032b6570032100")
SCHEMA_VERSION = 1
VALID_CHANNELS = _CHANNELS.VALID_CHANNELS

_OPENSSL_CANDIDATES = (
    "/opt/homebrew/opt/openssl@3/bin/openssl",
    "/usr/local/opt/openssl@3/bin/openssl",
    "/opt/homebrew/opt/openssl/bin/openssl",
    "/usr/local/opt/openssl/bin/openssl",
)


def _is_openssl_with_rawin(binary: str) -> bool:
    """Returns True when `binary pkeyutl -help` advertises `-rawin` (OpenSSL 3+, not LibreSSL/1.1)."""
    proc = subprocess.run(
        [binary, "pkeyutl", "-help"],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    out = (proc.stdout + proc.stderr).decode("utf-8", errors="replace")
    return "-rawin" in out


def find_openssl(*, candidates: tuple[str, ...] = _OPENSSL_CANDIDATES) -> str:
    """Resolves an OpenSSL binary supporting Ed25519 `pkeyutl -rawin` (skipping LibreSSL/1.1)."""
    override = os.environ.get("F_OFFICE_OPENSSL", "").strip()
    if override:
        return override
    seen: list[str] = []
    for cand in candidates:
        if os.path.isfile(cand) and os.access(cand, os.X_OK) and cand not in seen:
            seen.append(cand)
    which_ssl = shutil.which("openssl")
    if which_ssl and which_ssl not in seen:
        seen.append(which_ssl)
    for cand in seen:
        if _is_openssl_with_rawin(cand):
            return cand
    return which_ssl or "openssl"


def extract_raw_ed25519_pubkey(key_pem_path: Path, *, is_private: bool = False) -> bytes:
    """Extracts the raw 32-byte Ed25519 public key from a private or public PEM file."""
    cmd = [find_openssl(), "pkey", "-in", str(key_pem_path), "-pubout", "-outform", "DER"]
    if not is_private:
        cmd.insert(2, "-pubin")
    proc = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=False)
    if proc.returncode != 0:
        stderr = proc.stderr.decode("utf-8", errors="replace").strip()
        raise RuntimeError(f"openssl pubkey extraction failed: {stderr}")
    der = proc.stdout
    if len(der) != 44 or not der.startswith(ED25519_SPKI_PREFIX):
        raise ValueError("PEM file is not an Ed25519 key")
    return der[12:]


def raw_pubkey_to_pem(raw_pubkey: bytes) -> bytes:
    """Wraps a 32-byte raw Ed25519 public key into PEM SubjectPublicKeyInfo format."""
    if len(raw_pubkey) != 32:
        raise ValueError(f"Ed25519 public key must be 32 bytes, got {len(raw_pubkey)}")
    der = ED25519_SPKI_PREFIX + raw_pubkey
    proc = subprocess.run(
        [find_openssl(), "pkey", "-pubin", "-inform", "DER", "-outform", "PEM"],
        input=der,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if proc.returncode != 0 or not proc.stdout:
        stderr = proc.stderr.decode("utf-8", errors="replace").strip()
        raise RuntimeError(f"openssl DER->PEM conversion failed: {stderr}")
    return proc.stdout


def ed25519_sign_file(data_path: Path, private_key_pem: Path) -> bytes:
    """Produces a raw 64-byte RFC 8032 Ed25519 signature over data_path."""
    with tempfile.TemporaryDirectory(prefix="f-office-ed25519-sign-") as tmp:
        sig_path = Path(tmp) / "sig.bin"
        openssl_bin = find_openssl()
        proc = subprocess.run(
            [
                openssl_bin,
                "pkeyutl",
                "-sign",
                "-inkey",
                str(private_key_pem),
                "-rawin",
                "-in",
                str(data_path),
                "-out",
                str(sig_path),
            ],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            check=False,
        )
        if proc.returncode != 0 or not sig_path.is_file():
            stderr = proc.stderr.decode("utf-8", errors="replace").strip()
            raise RuntimeError(f"openssl ({openssl_bin}) Ed25519 sign failed: {stderr}")
        sig = sig_path.read_bytes()
        if len(sig) != 64:
            raise RuntimeError(f"expected 64-byte Ed25519 signature, got {len(sig)}")
        return sig


def ed25519_verify_file(data_path: Path, signature: bytes, raw_pubkey: bytes) -> None:
    """Verifies a raw 64-byte Ed25519 signature over data_path against a 32-byte public key."""
    if len(signature) != 64:
        raise ValueError(f"invalid Ed25519 signature length: {len(signature)}")
    pub_pem = raw_pubkey_to_pem(raw_pubkey)
    with tempfile.TemporaryDirectory(prefix="f-office-ed25519-verify-") as tmp:
        tmp_dir = Path(tmp)
        pub_path = tmp_dir / "pub.pem"
        sig_path = tmp_dir / "sig.bin"
        pub_path.write_bytes(pub_pem)
        sig_path.write_bytes(signature)
        proc = subprocess.run(
            [
                find_openssl(),
                "pkeyutl",
                "-verify",
                "-pubin",
                "-inkey",
                str(pub_path),
                "-rawin",
                "-in",
                str(data_path),
                "-sigfile",
                str(sig_path),
            ],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            check=False,
        )
        if proc.returncode != 0:
            stderr = proc.stderr.decode("utf-8", errors="replace").strip()
            raise ValueError(f"Ed25519 signature verification failed for {data_path.name}: {stderr}")


def build_and_publish_manifest(
    *,
    version: str,
    artifacts: dict[str, tuple[Path, str]],  # target -> (local_file, download_url)
    private_key_pem: Path,
    out_dir: Path,
    channel: str = "stable",
    notes_url: str = "",
    notes: str = "",
    published_at: str | None = None,
) -> Path:
    """Stages, signs, verifies every artifact + manifest, and atomically publishes releases.json."""
    if not artifacts:
        raise ValueError("at least one release artifact is required")
    clean_channel = _CHANNELS.normalize_channel(channel)
    clean_version = version.strip().lstrip("v")
    if not clean_version or not clean_version[0].isdigit():
        raise ValueError(f"invalid release version: {version!r}")

    raw_pubkey = extract_raw_ed25519_pubkey(private_key_pem, is_private=True)
    ts = published_at or datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")

    artifact_records: dict[str, dict[str, object]] = {}
    local_map: dict[str, Path] = {}
    for target in sorted(artifacts):
        local_file, url = artifacts[target]
        if not local_file.is_file():
            raise ValueError(f"release artifact not found: {local_file}")
        raw = local_file.read_bytes()
        if not raw:
            raise ValueError(f"release artifact is empty: {local_file}")
        sig = ed25519_sign_file(local_file, private_key_pem)
        artifact_records[target] = {
            "url": url,
            "sha256": hashlib.sha256(raw).hexdigest(),
            "size": len(raw),
            "signature": sig.hex(),
        }
        local_map[target] = local_file

    manifest_obj = {
        "schema_version": SCHEMA_VERSION,
        "channel": clean_channel,
        "version": clean_version,
        "published_at": ts,
        "notes_url": notes_url or f"https://f-office.org/releases/{clean_version}",
        "notes": notes,
        "artifacts": artifact_records,
    }
    manifest_bytes = (json.dumps(manifest_obj, indent=2, sort_keys=True) + "\n").encode("utf-8")

    out_dir.mkdir(parents=True, exist_ok=True)
    staged = Path(tempfile.mkdtemp(prefix=".staging-manifest-", dir=out_dir))
    os.chmod(staged, 0o755)
    try:
        manifest_path = staged / "releases.json"
        sig_path = staged / "releases.json.sig"
        pub_path = staged / "release-signing.pub"

        manifest_path.write_bytes(manifest_bytes)
        manifest_sig = ed25519_sign_file(manifest_path, private_key_pem)
        sig_path.write_text(manifest_sig.hex() + "\n", encoding="utf-8")
        pub_path.write_text(raw_pubkey.hex() + "\n", encoding="utf-8")

        # Mandatory pre-publish verification gate (manifest + all local artifacts).
        verify_release_manifest(
            manifest_path,
            sig_path,
            raw_pubkey,
            local_artifacts=local_map,
            expected_channel=clean_channel,
        )

        # Atomic swap of files into out_dir (sig + pub first, manifest last or swapped cleanly).
        for name in ("release-signing.pub", "releases.json.sig", "releases.json"):
            os.replace(staged / name, out_dir / name)
        shutil.rmtree(staged, ignore_errors=True)
        return out_dir / "releases.json"
    except Exception:
        shutil.rmtree(staged, ignore_errors=True)
        raise


def verify_release_manifest(
    manifest_path: Path,
    sig_path: Path,
    raw_pubkey: bytes,
    *,
    local_artifacts: dict[str, Path] | None = None,
    expected_channel: str | None = None,
) -> dict[str, object]:
    """Verifies releases.json.sig, channel metadata, and (when provided) every local artifact."""
    if not manifest_path.is_file() or not sig_path.is_file():
        raise ValueError("manifest or signature file is missing")

    sig_hex = sig_path.read_text("utf-8").strip()
    try:
        manifest_sig = bytes.fromhex(sig_hex)
    except ValueError as err:
        raise ValueError(f"invalid hex in {sig_path.name}: {err}") from err
    ed25519_verify_file(manifest_path, manifest_sig, raw_pubkey)

    manifest = json.loads(manifest_path.read_text("utf-8"))
    if manifest.get("schema_version") != SCHEMA_VERSION:
        raise ValueError(f"unsupported manifest schema_version: {manifest.get('schema_version')}")
    manifest_channel = manifest.get("channel")
    if manifest_channel not in VALID_CHANNELS:
        raise ValueError(
            f"missing or unsupported manifest channel: {manifest_channel!r} "
            f"(expected one of {', '.join(VALID_CHANNELS)})"
        )
    if expected_channel is not None:
        clean_expected = _CHANNELS.normalize_channel(expected_channel)
        if manifest_channel != clean_expected:
            raise ValueError(
                f"manifest channel {manifest_channel!r} does not match expected {clean_expected!r}"
            )
    if "notes" in manifest and not isinstance(manifest["notes"], str):
        raise ValueError("manifest notes must be a string")
    artifacts = manifest.get("artifacts")
    if not isinstance(artifacts, dict) or not artifacts:
        raise ValueError("manifest contains no artifacts")

    if local_artifacts is not None:
        for target, entry in artifacts.items():
            if target not in local_artifacts:
                raise ValueError(f"missing local artifact for target {target}")
            local_file = local_artifacts[target]
            if not local_file.is_file():
                raise ValueError(f"artifact file does not exist: {local_file}")
            raw = local_file.read_bytes()
            if len(raw) != int(entry["size"]):
                raise ValueError(f"size mismatch for {target}")
            if hashlib.sha256(raw).hexdigest() != entry["sha256"]:
                raise ValueError(f"SHA-256 mismatch for {target}")
            art_sig = bytes.fromhex(str(entry["signature"]))
            ed25519_verify_file(local_file, art_sig, raw_pubkey)

    return manifest


def _parse_artifact_arg(spec: str) -> tuple[str, Path, str]:
    # Format: target=path=url
    parts = spec.split("=", 2)
    if len(parts) != 3 or not all(parts):
        raise argparse.ArgumentTypeError(
            f"expected TARGET=LOCAL_PATH=URL, got {spec!r}"
        )
    return parts[0], Path(parts[1]), parts[2]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    build_cmd = sub.add_parser("build", help="Sign, verify, and atomically publish releases.json")
    build_cmd.add_argument("--version", required=True)
    build_cmd.add_argument(
        "--channel",
        choices=VALID_CHANNELS,
        default="stable",
        help="Release channel written into releases.json (default: stable)",
    )
    build_cmd.add_argument("--private-key", required=True, type=Path)
    build_cmd.add_argument("--out-dir", required=True, type=Path)
    build_cmd.add_argument("--notes-url", default="")
    build_cmd.add_argument("--notes", default="", help="Inline markdown release notes")
    build_cmd.add_argument(
        "--notes-file",
        type=Path,
        default=None,
        help="Path to a markdown file for inline release notes (overrides --notes)",
    )
    build_cmd.add_argument(
        "--artifact",
        action="append",
        required=True,
        type=_parse_artifact_arg,
        help="Artifact entry as TARGET=LOCAL_PATH=DOWNLOAD_URL",
    )

    verify_cmd = sub.add_parser("verify", help="Verify releases.json and its Ed25519 signature")
    verify_cmd.add_argument("--manifest", required=True, type=Path)
    verify_cmd.add_argument("--sig", required=True, type=Path)
    verify_cmd.add_argument("--pubkey-hex", required=True, type=Path)
    verify_cmd.add_argument(
        "--channel",
        choices=VALID_CHANNELS,
        default=None,
        help="Optional expected channel to enforce during verification",
    )

    args = parser.parse_args()
    if args.command == "build":
        artifacts = {t: (p, u) for t, p, u in args.artifact}
        notes = args.notes_file.read_text("utf-8").strip() if args.notes_file else args.notes
        out = build_and_publish_manifest(
            version=args.version,
            channel=args.channel,
            artifacts=artifacts,
            private_key_pem=args.private_key,
            out_dir=args.out_dir,
            notes_url=args.notes_url,
            notes=notes,
        )
        print(f"published verified release manifest: {out}")
    elif args.command == "verify":
        raw_pub = bytes.fromhex(args.pubkey_hex.read_text("utf-8").strip())
        verify_release_manifest(args.manifest, args.sig, raw_pub, expected_channel=args.channel)
        print(f"verified release manifest: {args.manifest}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
