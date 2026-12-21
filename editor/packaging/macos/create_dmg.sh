#!/usr/bin/env bash
# Builds the default macOS drag-and-drop installer DMG for F-Office:
#   - Stages F-Office.app, /Applications symlink, hidden .background/background.png (Retina
#     1200x800 @ 144 DPI -> 600x400 pt), and custom .VolumeIcon.icns into a temporary UDRW DMG.
#   - Styles the Finder window via AppleScript (600x400, icon view, 128 px icons, F-Office.app
#     left and Applications right flanking the background drag arrow), falling back gracefully
#     when Finder GUI is unavailable (e.g. headless SSH or non-GUI CI).
#   - Converts the styled UDRW DMG to a compressed read-only UDZO (zlib-level=9) image.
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
VOL_NAME="${3:-F-Office}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BG_IMAGE="$SCRIPT_DIR/dmg_background.png"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "error: create_dmg.sh must run on macOS" >&2
  exit 1
fi
if [[ ! -d "$APP_PATH" ]]; then
  echo "error: app bundle not found: $APP_PATH" >&2
  exit 1
fi
if [[ ! -f "$BG_IMAGE" ]]; then
  echo "error: DMG background image not found: $BG_IMAGE" >&2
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
cp -R "$APP_PATH" "$STAGING/F-Office.app"
ln -s /Applications "$STAGING/Applications"
cp "$BG_IMAGE" "$STAGING/.background/background.png"

APP_ICNS="$APP_PATH/Contents/Resources/F-Office.icns"
if [[ -f "$APP_ICNS" ]]; then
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

# Style the Finder window (non-fatal fallback when running without a GUI Finder session).
if command -v osascript >/dev/null 2>&1; then
  if ! osascript <<EOF
tell application "Finder"
  tell disk "$VOL_NAME"
    open
    set current view of container window to icon view
    set toolbar visible of container window to false
    set statusbar visible of container window to false
    set the bounds of container window to {200, 120, 800, 520}
    set viewOptions to the icon view options of container window
    set arrangement of viewOptions to not arranged
    set icon size of viewOptions to 128
    set background picture of viewOptions to file ".background:background.png"
    set position of item "F-Office.app" of container window to {165, 185}
    set position of item "Applications" of container window to {435, 185}
    close
    open
    update without registering applications
    delay 1
    close
  end tell
end tell
EOF
  then
    echo "note: Finder AppleScript styling unavailable (headless environment); keeping clean DMG layout" >&2
  fi
fi

sync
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
