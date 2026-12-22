#!/usr/bin/env python3
"""Deterministically generates the F-Office Staging icon variant from `macos/icon-macos.svg`.

Preserves the exact Apple continuous squircle geometry (824x824 inside 1024x1024, zero outer drop
shadow, 100% opaque interior puzzle seams) while shifting the 4-piece puzzle palette into a
high-contrast Canary Amber / Warm Gold & Deep Slate staging color scheme so Dock, Finder, and
Linux launchers distinguish F-Office Staging from F-Office Stable at a glance.
"""

from __future__ import annotations

import argparse
import shutil
import subprocess
from pathlib import Path

PACKAGING_DIR = Path(__file__).resolve().parent
MACOS_DIR = PACKAGING_DIR / "macos"
LINUX_ICONS_DIR = PACKAGING_DIR / "linux" / "icons" / "hicolor"

STABLE_SVG = MACOS_DIR / "icon-macos.svg"
STAGING_MACOS_SVG = MACOS_DIR / "icon-macos-staging.svg"
STAGING_LINUX_SVG = LINUX_ICONS_DIR / "scalable" / "apps" / "f-office-staging.svg"
STAGING_MACOS_ICONS_DIR = MACOS_DIR / "icons-staging"

MACOS_SIZES = (16, 32, 64, 128, 256, 512, 1024)
LINUX_SIZES = (16, 24, 32, 48, 64, 128, 256, 512)

# Deterministic color mapping from Stable (purple/pink/cyan/orange) to Staging (Canary gold,
# deep amber, warm bronze, and dark graphite-slate) keeping identical squircle geometry & filters.
STAGING_SVG_REPLACEMENTS: tuple[tuple[str, str], ...] = (
    ("<title>F-Office macOS App Icon</title>", "<title>F-Office Staging macOS App Icon</title>"),
    # Piece 1 (purple -> bright canary gold)
    ('stop-color="#D697FF"', 'stop-color="#FFF3A1"'),
    ('stop-color="#7E5AF4"', 'stop-color="#FACC15"'),
    ('stop-color="#4137C8"', 'stop-color="#CA8A04"'),
    # Piece 2 (pink -> deep graphite slate)
    ('stop-color="#FFB0D8"', 'stop-color="#64748B"'),
    ('stop-color="#FB5D99"', 'stop-color="#334155"'),
    ('stop-color="#C71878"', 'stop-color="#0F172A"'),
    # Piece 3 (cyan -> rich burnt amber)
    ('stop-color="#8EF1FC"', 'stop-color="#FDE047"'),
    ('stop-color="#00CEE7"', 'stop-color="#F59E0B"'),
    ('stop-color="#009DB7"', 'stop-color="#B45309"'),
    # Piece 4 (orange -> charcoal steel)
    ('stop-color="#FCDD64"', 'stop-color="#475569"'),
    ('stop-color="#FF9525"', 'stop-color="#1E293B"'),
    ('stop-color="#F57B20"', 'stop-color="#0B1120"'),
    # Seam backing (dark violet -> deep charcoal-amber)
    ('fill="#3B2F6E"', 'fill="#27201A"'),
)


def derive_staging_svg(stable_svg_text: str) -> str:
    """Deterministically derives the staging squircle SVG from `icon-macos.svg`."""
    out = stable_svg_text
    for old, new in STAGING_SVG_REPLACEMENTS:
        if old not in out:
            raise ValueError(f"expected stable SVG token {old!r} not found in {STABLE_SVG}")
        out = out.replace(old, new)
    return out


def _render_png(svg_path: Path, out_png: Path, size: int) -> None:
    out_png.parent.mkdir(parents=True, exist_ok=True)
    inkscape = shutil.which("inkscape")
    if not inkscape:
        raise RuntimeError("inkscape is required to render staging PNG icons from SVG")
    proc = subprocess.run(
        [
            inkscape,
            str(svg_path),
            "--export-type=png",
            f"--export-filename={out_png}",
            f"--export-width={size}",
            f"--export-height={size}",
        ],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if proc.returncode != 0 or not out_png.is_file():
        stderr = proc.stderr.decode("utf-8", errors="replace").strip()
        raise RuntimeError(f"inkscape failed for {size}px: {stderr}")


def generate_all() -> None:
    """Generates staging SVGs and all macOS/Linux PNG icon sizes."""
    staging_svg = derive_staging_svg(STABLE_SVG.read_text("utf-8"))
    STAGING_MACOS_SVG.write_text(staging_svg, encoding="utf-8")
    STAGING_LINUX_SVG.parent.mkdir(parents=True, exist_ok=True)
    STAGING_LINUX_SVG.write_text(staging_svg, encoding="utf-8")

    STAGING_MACOS_ICONS_DIR.mkdir(parents=True, exist_ok=True)
    for size in MACOS_SIZES:
        _render_png(STAGING_MACOS_SVG, STAGING_MACOS_ICONS_DIR / f"icon_{size}x{size}.png", size)

    for size in LINUX_SIZES:
        out_png = LINUX_ICONS_DIR / f"{size}x{size}" / "apps" / "f-office-staging.png"
        macos_png = STAGING_MACOS_ICONS_DIR / f"icon_{size}x{size}.png"
        out_png.parent.mkdir(parents=True, exist_ok=True)
        if macos_png.is_file():
            shutil.copy2(macos_png, out_png)
        else:
            _render_png(STAGING_MACOS_SVG, out_png, size)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--check",
        action="store_true",
        help="Verify committed staging SVGs match deterministic derivation without modifying files",
    )
    args = parser.parse_args()
    expected = derive_staging_svg(STABLE_SVG.read_text("utf-8"))
    if args.check:
        for path in (STAGING_MACOS_SVG, STAGING_LINUX_SVG):
            if not path.is_file() or path.read_text("utf-8") != expected:
                raise SystemExit(f"staging SVG out of date: {path}")
        print("staging icons: SVG derivation matches")
        return 0
    generate_all()
    print("generated staging SVGs and PNG icons for macOS and Linux")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
