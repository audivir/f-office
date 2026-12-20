#!/usr/bin/env bash
# Signs F-Office.app with hardened runtime, creates a compressed .dmg with an Applications
# symlink, notarizes and staples via Apple notarytool/stapler, and runs strict post-sign checks.
#
# Required environment variables:
#   MACOS_SIGN_IDENTITY   Developer ID Application identity (e.g. "Developer ID Application: ...")
#   MACOS_NOTARY_PROFILE  Keychain profile configured with `xcrun notarytool store-credentials`
#
# Usage:
#   bash editor/packaging/macos/sign_and_notarize.sh path/to/F-Office.app path/to/F-Office.dmg

set -euo pipefail

if [[ $# -ne 2 ]]; then
  echo "usage: $0 <path/to/F-Office.app> <path/to/F-Office.dmg>" >&2
  exit 1
fi

APP_PATH="$1"
DMG_PATH="$2"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ENTITLEMENTS="$SCRIPT_DIR/entitlements.plist"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "error: sign_and_notarize.sh must run on macOS" >&2
  exit 1
fi
if [[ ! -d "$APP_PATH" ]]; then
  echo "error: app bundle not found: $APP_PATH" >&2
  exit 1
fi
if [[ -z "${MACOS_SIGN_IDENTITY:-}" ]]; then
  echo "error: MACOS_SIGN_IDENTITY is not set" >&2
  exit 1
fi
if [[ -z "${MACOS_NOTARY_PROFILE:-}" ]]; then
  echo "error: MACOS_NOTARY_PROFILE is not set" >&2
  exit 1
fi

echo "=== Signing app bundle with hardened runtime ==="
codesign --force --deep --options runtime --timestamp \
  --entitlements "$ENTITLEMENTS" \
  --sign "$MACOS_SIGN_IDENTITY" \
  "$APP_PATH"

codesign --verify --deep --strict --verbose=2 "$APP_PATH"

STAGING="$(mktemp -d -t f-office-dmg-XXXXXX)"
MOUNT_DIR="$(mktemp -d -t f-office-mnt-XXXXXX)"
cleanup() {
  if mount | grep -q "on $MOUNT_DIR "; then
    hdiutil detach "$MOUNT_DIR" -quiet || true
  fi
  rm -rf "$STAGING" "$MOUNT_DIR"
}
trap cleanup EXIT

cp -R "$APP_PATH" "$STAGING/F-Office.app"
ln -s /Applications "$STAGING/Applications"

mkdir -p "$(dirname "$DMG_PATH")"
rm -f "$DMG_PATH"

echo "=== Creating compressed DMG ==="
hdiutil create \
  -volname "F-Office" \
  -srcfolder "$STAGING" \
  -ov \
  -format UDZO \
  "$DMG_PATH"

codesign --force --timestamp --sign "$MACOS_SIGN_IDENTITY" "$DMG_PATH"

echo "=== Submitting to Apple notary service ==="
xcrun notarytool submit "$DMG_PATH" \
  --keychain-profile "$MACOS_NOTARY_PROFILE" \
  --wait

echo "=== Stapling notarization ticket ==="
xcrun stapler staple "$DMG_PATH"
xcrun stapler validate "$DMG_PATH"

echo "=== Verifying Gatekeeper assessment on mounted DMG ==="
hdiutil attach "$DMG_PATH" -readonly -nobrowse -mountpoint "$MOUNT_DIR" -quiet
codesign --verify --deep --strict --verbose=2 "$MOUNT_DIR/F-Office.app"
spctl --assess --type execute --verbose=2 "$MOUNT_DIR/F-Office.app"
hdiutil detach "$MOUNT_DIR" -quiet

echo "macOS signing, notarization, stapling, and Gatekeeper verification: PASS ($DMG_PATH)"
