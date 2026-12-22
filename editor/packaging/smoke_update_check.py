#!/usr/bin/env python3
"""Pre-release desktop updater smoke test against a local Ed25519-signed manifest server.

Starts a temporary loopback HTTP server serving a validly signed `releases.json` + `.sig`
(generated with an ephemeral Ed25519 key via `release_manifest.py`), optionally creates a
minimal valid `.docx` file, and launches the packaged desktop binary with `--smoke-update-check`
(and `--smoke <doc.docx>` when `--with-window` is passed) to verify Check for updates runs
end-to-end with zero crash or abort before publishing a release.
"""

from __future__ import annotations

import argparse
import functools
import http.server
import importlib.util
import os
import socketserver
import subprocess
import sys
import tempfile
import threading
import zipfile
from pathlib import Path

PACKAGING_DIR = Path(__file__).resolve().parent
_RM_SPEC = importlib.util.spec_from_file_location(
    "f_office_release_manifest", PACKAGING_DIR / "release_manifest.py"
)
assert _RM_SPEC is not None and _RM_SPEC.loader is not None
_RM = importlib.util.module_from_spec(_RM_SPEC)
sys.modules[_RM_SPEC.name] = _RM
_RM_SPEC.loader.exec_module(_RM)


def write_minimal_docx(path: Path) -> None:
    """Writes a minimal valid OOXML `.docx` document for `--smoke` startup verification."""
    with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        zf.writestr(
            "[Content_Types].xml",
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            '<Default Extension="xml" ContentType="application/xml"/>'
            '<Override PartName="/word/document.xml" '
            'ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>'
            "</Types>",
        )
        zf.writestr(
            "_rels/.rels",
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" '
            'Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" '
            'Target="word/document.xml"/>'
            "</Relationships>",
        )
        zf.writestr(
            "word/document.xml",
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
            "<w:body><w:p><w:r><w:t>F-Office pre-release update smoke test.</w:t></w:r></w:p></w:body>"
            "</w:document>",
        )


def generate_ephemeral_ed25519_key(path: Path) -> str:
    """Generates a temporary Ed25519 private key PEM and returns its 64-char hex public key."""
    proc = subprocess.run(
        [_RM.find_openssl(), "genpkey", "-algorithm", "ED25519", "-out", str(path)],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if proc.returncode != 0:
        stderr = proc.stderr.decode("utf-8", errors="replace").strip()
        raise RuntimeError(f"openssl genpkey ED25519 failed: {stderr}")
    return _RM.extract_raw_ed25519_pubkey(path, is_private=True).hex()


def run_smoke(
    *,
    binary: Path,
    version: str,
    target: str,
    artifact: Path,
    channel: str = "stable",
    with_window: bool = False,
    timeout: int = 60,
) -> None:
    """Serves a signed manifest for `version` and runs the packaged binary's update smoke check."""
    if not binary.is_file():
        raise FileNotFoundError(f"desktop binary not found: {binary}")
    if not artifact.is_file():
        raise FileNotFoundError(f"release artifact not found: {artifact}")

    with tempfile.TemporaryDirectory(prefix="f-office-smoke-update-") as tmp:
        work = Path(tmp)
        serve_dir = work / "serve"
        serve_dir.mkdir()
        key_pem = work / "smoke-ed25519.pem"
        pubkey_hex = generate_ephemeral_ed25519_key(key_pem)

        handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(serve_dir))
        httpd = socketserver.TCPServer(("127.0.0.1", 0), handler)
        port = httpd.server_address[1]
        base_url = f"http://127.0.0.1:{port}"

        _RM.build_and_publish_manifest(
            version=version,
            artifacts={target: (artifact, f"{base_url}/{artifact.name}")},
            private_key_pem=key_pem,
            out_dir=serve_dir,
            channel=channel,
            notes="### Fixed\n- Pre-release updater smoke verification.",
        )

        thread = threading.Thread(target=httpd.serve_forever, daemon=True)
        thread.start()
        try:
            cmd = [str(binary)]
            if with_window:
                smoke_docx = work / "smoke.docx"
                write_minimal_docx(smoke_docx)
                cmd.extend(["--smoke", str(smoke_docx)])
            cmd.append("--smoke-update-check")

            env = os.environ.copy()
            env["F_OFFICE_UPDATE_MANIFEST_URL"] = f"{base_url}/releases.json"
            env["F_OFFICE_UPDATE_PUBKEY_HEX"] = pubkey_hex

            proc = subprocess.run(
                cmd,
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                timeout=timeout,
                check=False,
            )
            stdout = proc.stdout.decode("utf-8", errors="replace").strip()
            stderr = proc.stderr.decode("utf-8", errors="replace").strip()
            if stdout:
                print(stdout)
            if proc.returncode != 0:
                raise RuntimeError(
                    f"pre-release update smoke failed (exit {proc.returncode}): {stderr or stdout}"
                )
        finally:
            httpd.shutdown()
            httpd.server_close()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--version", required=True)
    parser.add_argument("--target", required=True)
    parser.add_argument("--artifact", required=True, type=Path)
    parser.add_argument("--channel", default="stable")
    parser.add_argument("--with-window", action="store_true")
    parser.add_argument("--timeout", type=int, default=60)
    args = parser.parse_args()
    run_smoke(
        binary=args.binary,
        version=args.version,
        target=args.target,
        artifact=args.artifact,
        channel=args.channel,
        with_window=args.with_window,
        timeout=args.timeout,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
