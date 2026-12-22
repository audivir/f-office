#!/usr/bin/env bash
# Builds the default macOS drag-and-drop installer DMG for F-Office:
#   - Combines 520x320 (@1x) + 1040x640 (@2x) backgrounds into a Retina multi-representation
#     .background/background.tiff via macOS `tiffutil -cathidpicheck` (falling back to the 1x PNG
#     if `tiffutil` is unavailable).
#   - Stages F-Office.app, /Applications symlink, hidden .background/, and custom .VolumeIcon.icns
#     into a temporary UDRW DMG, then writes a deterministic `.DS_Store` (520x320 window, 96 px
#     icons at (140, 155) and (380, 155), v2 Alias to the background image) via pure-Python
#     `ds_store.py` — zero Finder AppleScript, works identically over headless SSH and GUI macOS.
#   - Converts the UDRW DMG to a compressed read-only UDZO (zlib-level=9) image.
#
# Usage:
#   bash editor/packaging/macos/create_dmg.sh \
#     <path/to/F-Office.app> <path/to/F-Office.dmg> [volume-name]

set -euo pipefail

if [[ $# -lt 2 || $# -gt 3 ]]; then
  echo "usage: $0 <path/to/F-Office.app> <path/to/F-Office.dmg> [volume-name]" >&2
  exit 1
fi

APP_PATH="$1"
DMG_PATH="$2"
APP_BASENAME="$(basename "$APP_PATH")"
DEFAULT_VOL_NAME="${APP_BASENAME%.app}"
VOL_NAME="${3:-$DEFAULT_VOL_NAME}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BG_1X="$SCRIPT_DIR/dmg_background.png"
BG_2X="$SCRIPT_DIR/dmg_background@2x.png"
DS_STORE_PY="$SCRIPT_DIR/ds_store.py"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "error: create_dmg.sh must run on macOS" >&2
  exit 1
fi
if [[ ! -d "$APP_PATH" ]]; then
  echo "error: app bundle not found: $APP_PATH" >&2
  exit 1
fi
if [[ ! -f "$BG_1X" || ! -f "$BG_2X" ]]; then
  echo "error: DMG background images not found: $BG_1X and $BG_2X" >&2
  exit 1
fi

WORK_DIR="$(mktemp -d -t f-office-create-dmg-XXXXXX)"
STAGING="$WORK_DIR/staging"
MOUNT_DIR="$WORK_DIR/mount"
RW_DMG="$WORK_DIR/rw.dmg"
MOUNTED=0

cleanup() {
  if [[ "$MOUNTED" -eq 1 ]]; then
    hdiutil detach "$MOUNT_DIR" -quiet 2>/dev/null || hdiutil detach "$MOUNT_DIR" -force -quiet 2>/dev/null || true
  fi
  rm -rf "$WORK_DIR"
}
trap cleanup EXIT

mkdir -p "$STAGING/.background" "$MOUNT_DIR"
cp -R "$APP_PATH" "$STAGING/$APP_BASENAME"
ln -s /Applications "$STAGING/Applications"

if command -v tiffutil >/dev/null 2>&1; then
  tiffutil -cathidpicheck "$BG_1X" "$BG_2X" -out "$STAGING/.background/background.tiff"
  BG_REL=".background/background.tiff"
else
  cp "$BG_1X" "$STAGING/.background/background.png"
  BG_REL=".background/background.png"
fi

APP_ICNS="$(find "$APP_PATH/Contents/Resources" -maxdepth 1 -name '*.icns' -print -quit 2>/dev/null || true)"
if [[ -n "$APP_ICNS" && -f "$APP_ICNS" ]]; then
  cp "$APP_ICNS" "$STAGING/.VolumeIcon.icns"
fi

hdiutil create \
  -volname "$VOL_NAME" \
  -srcfolder "$STAGING" \
  -ov \
  -format UDRW \
  "$RW_DMG"

hdiutil attach "$RW_DMG" -readwrite -noverify -noautoopen -mountpoint "$MOUNT_DIR" -quiet
MOUNTED=1

# Mark custom volume icon and hide .background (best-effort when Developer Tools are installed).
if [[ -f "$MOUNT_DIR/.VolumeIcon.icns" ]] && command -v SetFile >/dev/null 2>&1; then
  SetFile -a C "$MOUNT_DIR" 2>/dev/null || true
fi
if command -v chflags >/dev/null 2>&1; then
  chflags hidden "$MOUNT_DIR/.background" 2>/dev/null || true
fi

# Write and fsync deterministic Finder .DS_Store directly from mounted HFS+ inodes (no AppleScript
# and no whole-machine `sync`, which stalls on busy hosts; `hdiutil detach` flushes the volume).
python3 "$DS_STORE_PY" \
  --mount "$MOUNT_DIR" \
  --volname "$VOL_NAME" \
  --bg "$BG_REL" \
  --app-name "$APP_BASENAME"

if ! hdiutil detach "$MOUNT_DIR" -quiet; then
  sleep 1
  hdiutil detach "$MOUNT_DIR" -force -quiet
fi
MOUNTED=0

mkdir -p "$(dirname "$DMG_PATH")"
rm -f "$DMG_PATH"

hdiutil convert "$RW_DMG" \
  -format UDZO \
  -imagekey zlib-level=9 \
  -ov \
  -o "$DMG_PATH"
