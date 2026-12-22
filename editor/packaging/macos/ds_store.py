#!/usr/bin/env python3
"""Pure-Python deterministic macOS `.DS_Store` (`Bud1` B-tree) and v2 `alis` writer.

Generates a valid Finder `.DS_Store` directly on a mounted UDRW disk image with zero Finder
AppleScript, zero GUI popups, and zero third-party dependencies — works identically over
headless SSH and in interactive macOS GUI sessions.
"""

from __future__ import annotations

import argparse
import os
import plistlib
import struct
from pathlib import Path

# Seconds between the Mac HFS+ epoch (1904-01-01 00:00:00 UTC) and the Unix epoch (1970-01-01).
MAC_EPOCH_OFFSET = 2082844800

# Buddy Allocator layout (all allocator offsets are relative to file offset 4):
#   0x0000..0x0020 (32 B,   2^5):  Bud1 header
#   0x0020..0x0040 (32 B,   2^5):  Block 1 = DSDB B-tree superblock
#   0x0040..0x0800 (free):         Buddy free blocks 2^6, 2^7, 2^8, 2^9, 2^10
#   0x0800..0x1000 (2048 B, 2^11): Block 0 = Allocator root block (block table + TOC + free lists)
#   0x1000..0x2000 (4096 B, 2^12): Block 2 = B-tree leaf node
ROOT_BLOCK_OFFSET = 0x0800
ROOT_BLOCK_EXP = 11
ROOT_BLOCK_SIZE = 1 << ROOT_BLOCK_EXP

DSDB_BLOCK_OFFSET = 0x0020
DSDB_BLOCK_EXP = 5
DSDB_BLOCK_SIZE = 1 << DSDB_BLOCK_EXP

LEAF_BLOCK_OFFSET = 0x1000
LEAF_BLOCK_EXP = 12
LEAF_BLOCK_SIZE = 1 << LEAF_BLOCK_EXP

TOTAL_ALLOC_EXP = 13
TOTAL_ALLOC_SIZE = 1 << TOTAL_ALLOC_EXP

# Default compact DMG Finder layout (matches 520x320 @1x + 1040x640 @2x Retina background).
DEFAULT_WINDOW_X = 200
DEFAULT_WINDOW_Y = 140
DEFAULT_WINDOW_WIDTH = 520
DEFAULT_WINDOW_HEIGHT = 320
DEFAULT_ICON_SIZE = 96.0
DEFAULT_APP_POS = (140, 155)
DEFAULT_APPS_POS = (380, 155)

# Standard Finder Iloc trailing 8 bytes after big-endian (x, y).
ILOC_TRAILER = b"\xff\xff\xff\xff\xff\xff\x00\x00"


def _mac_timestamp(unix_seconds: float) -> int:
    ts = int(unix_seconds) + MAC_EPOCH_OFFSET
    return max(0, min(0xFFFFFFFF, ts))


def _pascal_string(text: str, max_len: int) -> bytes:
    raw = text.encode("utf-8")[:max_len]
    return bytes([len(raw)]) + raw.ljust(max_len, b"\x00")


def _alias_tag(tag: int, payload: bytes) -> bytes:
    pad = b"\x00" if (len(payload) % 2) == 1 else b""
    return struct.pack(">hH", tag, len(payload)) + payload + pad


def _utf16_be_counted(text: str) -> bytes:
    encoded = text.encode("utf-16-be")
    return struct.pack(">H", len(encoded) // 2) + encoded


def build_alias_v2(volname: str, rel_path: str, mount_dir: Path) -> bytes:
    """Builds a macOS v2 Alias (`alis`) binary record for `rel_path` inside `mount_dir`.

    Reads real `os.stat` inode/CNID numbers and timestamps from the mounted UDRW filesystem so
    Finder resolves the DMG background image by both HFS+ CNID and `/Volumes/<volname>/<rel>`.
    """
    parts = [part for part in rel_path.strip("/").split("/") if part]
    if not parts:
        raise ValueError(f"invalid relative path for alias: {rel_path!r}")

    target_path = mount_dir.joinpath(*parts)
    if not target_path.exists():
        raise FileNotFoundError(f"alias target not found inside mount: {target_path}")

    vol_stat = os.stat(mount_dir)
    target_stat = os.stat(target_path)
    parent_stat = os.stat(target_path.parent)

    # Collect ancestor directory CNIDs from immediate parent up to child of mount_dir.
    ancestor_cnids: list[int] = []
    cur = target_path.parent
    mount_resolved = mount_dir.resolve()
    while cur.resolve() != mount_resolved:
        ancestor_cnids.append(os.stat(cur).st_ino & 0xFFFFFFFF)
        if cur.parent == cur:
            break
        cur = cur.parent

    parent_cnid = parent_stat.st_ino & 0xFFFFFFFF
    target_cnid = target_stat.st_ino & 0xFFFFFFFF
    vol_created = _mac_timestamp(getattr(vol_stat, "st_birthtime", vol_stat.st_mtime))
    target_created = _mac_timestamp(getattr(target_stat, "st_birthtime", target_stat.st_mtime))

    filename = parts[-1]
    parent_name = parts[-2] if len(parts) >= 2 else volname
    carbon_path = f"{volname}:{':'.join(parts)}"
    posix_rel = "/".join(parts)
    vol_mount_point = f"/Volumes/{volname}"

    header = struct.pack(
        ">4sHHH28sI2sHI64sII4s4shhIH10s",
        b"\x00\x00\x00\x00",        # appinfo
        0,                           # recsize (patched once tags are appended)
        2,                           # alias version 2
        0,                           # kind: 0 = file
        _pascal_string(volname, 27),
        vol_created,
        b"H+",                       # HFS+ volume signature
        5,                           # disk_type: 5 = ejectable disk image
        parent_cnid,
        _pascal_string(filename, 63),
        target_cnid,
        target_created,
        b"\x00\x00\x00\x00",         # creator code
        b"\x00\x00\x00\x00",         # type code
        -1,                          # nlvl_from
        -1,                          # nlvl_to
        0x00000D02,                  # vol_attrs
        0,                           # vol_fs_id
        b"\x00" * 10,                # reserved
    )
    assert len(header) == 150

    extras = bytearray()
    extras.extend(_alias_tag(0, parent_name.encode("utf-8")))
    if ancestor_cnids:
        extras.extend(_alias_tag(1, b"".join(struct.pack(">I", c) for c in ancestor_cnids)))
    extras.extend(_alias_tag(2, carbon_path.encode("utf-8")))
    extras.extend(_alias_tag(14, _utf16_be_counted(filename)))
    extras.extend(_alias_tag(15, _utf16_be_counted(volname)))
    extras.extend(_alias_tag(18, posix_rel.encode("utf-8")))
    extras.extend(_alias_tag(19, vol_mount_point.encode("utf-8")))
    extras.extend(struct.pack(">hH", -1, 0))  # 0xFFFF end marker

    buf = bytearray(header)
    buf.extend(extras)
    if len(buf) > 0xFFFF:
        raise ValueError(f"alias record exceeds uint16 length: {len(buf)}")
    struct.pack_into(">H", buf, 4, len(buf))
    return bytes(buf)


def encode_record_blob(value: bytes) -> bytes:
    return struct.pack(">I", len(value)) + value


def encode_record_long(value: int) -> bytes:
    return struct.pack(">I", value & 0xFFFFFFFF)


def encode_iloc(x: int, y: int) -> bytes:
    return encode_record_blob(struct.pack(">II", x, y) + ILOC_TRAILER)


def _block_address(offset: int, exp: int) -> int:
    if offset % (1 << exp) != 0:
        raise ValueError(f"block offset {offset:#x} not aligned to 2^{exp}")
    return (offset & ~0x1F) | (exp & 0x1F)


def build_ds_store(records: list[tuple[str, bytes, bytes, bytes]]) -> bytes:
    """Packs `(filename, code, dtype, encoded_value)` entries into a valid `Bud1` `.DS_Store`.

    Entries are sorted strictly by case-insensitive UTF-16BE filename, then 4-byte record code.
    """
    ordered = sorted(
        records,
        key=lambda rec: (rec[0].casefold().encode("utf-16-be"), rec[1]),
    )

    leaf = bytearray(struct.pack(">II", 0, len(ordered)))  # P=0 (leaf), count
    for filename, code, dtype, payload in ordered:
        if len(code) != 4 or len(dtype) != 4:
            raise ValueError(f"record code/type must be 4 bytes: {code!r}, {dtype!r}")
        name_u16 = filename.encode("utf-16-be")
        leaf.extend(struct.pack(">I", len(name_u16) // 2))
        leaf.extend(name_u16)
        leaf.extend(code)
        leaf.extend(dtype)
        leaf.extend(payload)

    if len(leaf) > LEAF_BLOCK_SIZE:
        raise ValueError(f"DS_Store B-tree leaf exceeds {LEAF_BLOCK_SIZE} bytes: {len(leaf)}")
    leaf.extend(b"\x00" * (LEAF_BLOCK_SIZE - len(leaf)))

    # Block 1: DSDB superblock (root_node=2, levels=0, records=N, nodes=1, page_size=4096).
    dsdb = struct.pack(">IIIII", 2, 0, len(ordered), 1, LEAF_BLOCK_SIZE)
    dsdb = dsdb.ljust(DSDB_BLOCK_SIZE, b"\x00")

    # Block 0: Buddy Allocator root block (256-entry block address table + TOC + 32 free lists).
    root_block = bytearray()
    root_block.extend(struct.pack(">II", 3, 0))  # block_count=3, unknown=0
    block_addrs = [0] * 256
    block_addrs[0] = _block_address(ROOT_BLOCK_OFFSET, ROOT_BLOCK_EXP)
    block_addrs[1] = _block_address(DSDB_BLOCK_OFFSET, DSDB_BLOCK_EXP)
    block_addrs[2] = _block_address(LEAF_BLOCK_OFFSET, LEAF_BLOCK_EXP)
    root_block.extend(struct.pack(">256I", *block_addrs))

    # Table of contents: 1 entry mapping "DSDB" -> block 1.
    root_block.extend(struct.pack(">I", 1))
    root_block.extend(bytes([4]) + b"DSDB" + struct.pack(">I", 1))

    # 32 Buddy free lists (exponents 0..31) partitioning the 2^31 virtual address space cleanly.
    for exp in range(32):
        if exp in (6, 7, 8, 9, 10) or TOTAL_ALLOC_EXP <= exp <= 30:
            root_block.extend(struct.pack(">II", 1, 1 << exp))
        else:
            root_block.extend(struct.pack(">I", 0))

    if len(root_block) > ROOT_BLOCK_SIZE:
        raise ValueError(f"allocator root block exceeds {ROOT_BLOCK_SIZE} bytes: {len(root_block)}")
    root_block.extend(b"\x00" * (ROOT_BLOCK_SIZE - len(root_block)))

    # Assemble allocator address space (8192 bytes) prefixed by the 4-byte alignment word (0x1).
    alloc = bytearray(TOTAL_ALLOC_SIZE)
    bud_header = (
        b"Bud1"
        + struct.pack(">III", ROOT_BLOCK_OFFSET, ROOT_BLOCK_SIZE, ROOT_BLOCK_OFFSET)
        + (b"\x00" * 16)
    )
    alloc[0:32] = bud_header
    alloc[DSDB_BLOCK_OFFSET : DSDB_BLOCK_OFFSET + DSDB_BLOCK_SIZE] = dsdb
    alloc[ROOT_BLOCK_OFFSET : ROOT_BLOCK_OFFSET + ROOT_BLOCK_SIZE] = root_block
    alloc[LEAF_BLOCK_OFFSET : LEAF_BLOCK_OFFSET + LEAF_BLOCK_SIZE] = leaf

    return struct.pack(">I", 1) + bytes(alloc)


def build_dmg_ds_store_bytes(
    mount_dir: Path,
    volname: str,
    bg_rel_path: str,
    *,
    app_name: str = "F-Office.app",
    window_bounds: tuple[int, int, int, int] = (
        DEFAULT_WINDOW_X,
        DEFAULT_WINDOW_Y,
        DEFAULT_WINDOW_WIDTH,
        DEFAULT_WINDOW_HEIGHT,
    ),
    icon_size: float = DEFAULT_ICON_SIZE,
    app_pos: tuple[int, int] = DEFAULT_APP_POS,
    apps_pos: tuple[int, int] = DEFAULT_APPS_POS,
) -> bytes:
    """Builds `.DS_Store` bytes configuring Finder window bounds, background alias, and icon layout."""
    wx, wy, ww, wh = window_bounds
    bwsp_plist = plistlib.dumps(
        {
            "ContainerShowSidebar": False,
            "ShowPathbar": False,
            "ShowSidebar": False,
            "ShowStatusBar": False,
            "ShowTabView": False,
            "ShowToolbar": False,
            "SidebarWidth": 0,
            "WindowBounds": f"{{{{{wx}, {wy}}}, {{{ww}, {wh}}}}}",
        },
        fmt=plistlib.FMT_BINARY,
    )

    alias_bytes = build_alias_v2(volname, bg_rel_path, mount_dir)
    icvp_plist = plistlib.dumps(
        {
            "arrangeBy": "none",
            "backgroundColorBlue": 1.0,
            "backgroundColorGreen": 1.0,
            "backgroundColorRed": 1.0,
            "backgroundImageAlias": alias_bytes,
            "backgroundType": 2,
            "gridOffsetX": 0.0,
            "gridOffsetY": 0.0,
            "gridSpacing": 100.0,
            "iconSize": float(icon_size),
            "labelOnBottom": True,
            "showIconPreview": True,
            "showItemInfo": False,
            "textSize": 13.0,
            "viewOptionsVersion": 1,
        },
        fmt=plistlib.FMT_BINARY,
    )

    records = [
        (".", b"bwsp", b"blob", encode_record_blob(bwsp_plist)),
        (".", b"icvp", b"blob", encode_record_blob(icvp_plist)),
        (".", b"vSrn", b"long", encode_record_long(1)),
        (".", b"vstl", b"type", b"icnv"),
        (app_name, b"Iloc", b"blob", encode_iloc(*app_pos)),
        ("Applications", b"Iloc", b"blob", encode_iloc(*apps_pos)),
    ]
    return build_ds_store(records)


def write_dmg_ds_store(
    mount_dir: Path,
    volname: str,
    bg_rel_path: str,
    *,
    app_name: str = "F-Office.app",
) -> Path:
    """Writes and fsyncs `.DS_Store` inside `mount_dir` and returns its path."""
    out_path = mount_dir / ".DS_Store"
    data = build_dmg_ds_store_bytes(
        mount_dir,
        volname,
        bg_rel_path,
        app_name=app_name,
    )
    with out_path.open("wb") as handle:
        handle.write(data)
        handle.flush()
        os.fsync(handle.fileno())
    try:
        dir_fd = os.open(mount_dir, os.O_RDONLY)
    except OSError:
        dir_fd = None
    if dir_fd is not None:
        try:
            os.fsync(dir_fd)
        except OSError:
            pass
        finally:
            os.close(dir_fd)
    return out_path


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mount", type=Path, required=True, help="Mounted UDRW DMG directory")
    parser.add_argument("--volname", default="F-Office", help="DMG volume name")
    parser.add_argument(
        "--bg",
        default=".background/background.tiff",
        help="Background image path relative to the DMG root",
    )
    parser.add_argument("--app-name", default="F-Office.app", help="App bundle name inside the DMG")
    args = parser.parse_args(argv)

    out_path = write_dmg_ds_store(args.mount, args.volname, args.bg, app_name=args.app_name)
    print(f"wrote {out_path} ({out_path.stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
