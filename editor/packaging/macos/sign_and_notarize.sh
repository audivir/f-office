#!/usr/bin/env bash
# Signs F-Office.app with hardened runtime, creates a compressed .dmg with an Applications
# symlink, notarizes via Apple notarytool, staples BOTH the .dmg and F-Office.app, verifies
# the mounted .dmg, and (when an archive path is supplied) packs the signed+notarized+stapled
# F-Office.app into a .tar.gz updater archive and round-trip verifies the extracted bundle.
#
# Required environment variables:
#   MACOS_SIGN_IDENTITY     Developer ID Application identity
#
# Notarization authentication (choose ONE mode):
#   Mode A (headless CI / App Store Connect API key — recommended for CI):
#     APPLE_NOTARY_KEY_PATH   Path to the .p8 private key file
#     APPLE_NOTARY_KEY_ID     App Store Connect API Key ID
#     APPLE_NOTARY_ISSUER_ID  App Store Connect API Issuer UUID
#   Mode B (local macOS Keychain profile):
#     MACOS_NOTARY_PROFILE    Profile created with `xcrun notarytool store-credentials`
#
# Optional environment variables:
#   MACOS_KEYCHAIN          Explicit keychain path for `codesign --keychain`
#   EXPECTED_VERSION        If set, verifies `<app> --version` equals "f-office <version>"
#
# Usage:
#   bash editor/packaging/macos/sign_and_notarize.sh \
#     path/to/F-Office.app path/to/F-Office.dmg [path/to/F-Office-update.tar.gz]

set -euo pipefail

if [[ $# -lt 2 || $# -gt 3 ]]; then
  echo "usage: $0 <path/to/F-Office.app> <path/to/F-Office.dmg> [path/to/F-Office-update.tar.gz]" >&2
  exit 1
fi

APP_PATH="$1"
DMG_PATH="$2"
ARCHIVE_PATH="${3:-}"
APP_BASENAME="$(basename "$APP_PATH")"
VOL_NAME="${APP_BASENAME%.app}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ENTITLEMENTS="$SCRIPT_DIR/entitlements.plist"
BUILD_MACOS="$SCRIPT_DIR/build_macos.py"
CREATE_DMG="$SCRIPT_DIR/create_dmg.sh"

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

NOTARY_AUTH_ARGS=()
if [[ -n "${APPLE_NOTARY_KEY_PATH:-}" || -n "${APPLE_NOTARY_KEY_ID:-}" || -n "${APPLE_NOTARY_ISSUER_ID:-}" ]]; then
  if [[ -z "${APPLE_NOTARY_KEY_PATH:-}" || -z "${APPLE_NOTARY_KEY_ID:-}" || -z "${APPLE_NOTARY_ISSUER_ID:-}" ]]; then
    echo "error: APPLE_NOTARY_KEY_PATH, APPLE_NOTARY_KEY_ID, and APPLE_NOTARY_ISSUER_ID must all be set together" >&2
    exit 1
  fi
  if [[ ! -f "$APPLE_NOTARY_KEY_PATH" ]]; then
    echo "error: notary API key file not found: $APPLE_NOTARY_KEY_PATH" >&2
    exit 1
  fi
  NOTARY_AUTH_ARGS=(
    --key "$APPLE_NOTARY_KEY_PATH"
    --key-id "$APPLE_NOTARY_KEY_ID"
    --issuer "$APPLE_NOTARY_ISSUER_ID"
  )
elif [[ -n "${MACOS_NOTARY_PROFILE:-}" ]]; then
  NOTARY_AUTH_ARGS=(--keychain-profile "$MACOS_NOTARY_PROFILE")
else
  echo "error: set either APPLE_NOTARY_KEY_PATH/ID/ISSUER_ID or MACOS_NOTARY_PROFILE" >&2
  exit 1
fi

CODESIGN_KEYCHAIN_ARGS=()
if [[ -n "${MACOS_KEYCHAIN:-}" ]]; then
  CODESIGN_KEYCHAIN_ARGS=(--keychain "$MACOS_KEYCHAIN")
fi

MOUNT_DIR="$(mktemp -d -t f-office-mnt-XXXXXX)"
EXTRACT_DIR="$(mktemp -d -t f-office-ext-XXXXXX)"
MOUNTED=0
cleanup() {
  if [[ "$MOUNTED" -eq 1 ]]; then
    hdiutil detach "$MOUNT_DIR" -quiet || true
  fi
  rm -rf "$MOUNT_DIR" "$EXTRACT_DIR"
}
trap cleanup EXIT

verify_app_bundle() {
  local target_app="$1"
  local label="$2"
  local require_stapled="$3"

  echo "=== Verifying $label ($target_app) ==="
  if [[ ! -f "$target_app/Contents/_CodeSignature/CodeResources" ]]; then
    echo "error: $label missing Contents/_CodeSignature/CodeResources" >&2
    exit 1
  fi
  codesign --verify --deep --strict --verbose=2 "$target_app"
  if [[ "$require_stapled" == "yes" ]]; then
    if [[ ! -f "$target_app/Contents/CodeResources" ]]; then
      echo "error: $label missing stapled Contents/CodeResources" >&2
      exit 1
    fi
    xcrun stapler validate "$target_app"
  fi
  spctl --assess --type execute --verbose=2 "$target_app"

  local bin="$target_app/Contents/MacOS/f-office-desktop"
  local self_check
  self_check="$("$bin" --self-check)"
  if [[ "$self_check" != ok\ * ]]; then
    echo "error: $label --self-check returned unexpected output: $self_check" >&2
    exit 1
  fi
  if [[ -n "${EXPECTED_VERSION:-}" ]]; then
    local got_ver
    got_ver="$("$bin" --version)"
    if [[ "$got_ver" != "f-office ${EXPECTED_VERSION}" ]]; then
      echo "error: $label --version mismatch: expected 'f-office ${EXPECTED_VERSION}', got '$got_ver'" >&2
      exit 1
    fi
  fi

  local cli_bin="$target_app/Contents/MacOS/foffice"
  if [[ -f "$cli_bin" ]]; then
    local cli_ver
    cli_ver="$("$cli_bin" --version)"
    if [[ -n "${EXPECTED_VERSION:-}" && "$cli_ver" != "foffice ${EXPECTED_VERSION}" ]]; then
      echo "error: $label bundled foffice --version mismatch: expected 'foffice ${EXPECTED_VERSION}', got '$cli_ver'" >&2
      exit 1
    fi
  fi
}

echo "=== 1. Signing app bundle with hardened runtime ==="
if [[ -f "$APP_PATH/Contents/MacOS/foffice" ]]; then
  codesign --force --options runtime --timestamp \
    --entitlements "$ENTITLEMENTS" \
    "${CODESIGN_KEYCHAIN_ARGS[@]}" \
    --sign "$MACOS_SIGN_IDENTITY" \
    "$APP_PATH/Contents/MacOS/foffice"
fi

codesign --force --deep --options runtime --timestamp \
  --entitlements "$ENTITLEMENTS" \
  "${CODESIGN_KEYCHAIN_ARGS[@]}" \
  --sign "$MACOS_SIGN_IDENTITY" \
  "$APP_PATH"

codesign --verify --deep --strict --verbose=2 "$APP_PATH"

echo "=== 2. Creating and signing drag-and-drop installer DMG ==="
bash "$CREATE_DMG" "$APP_PATH" "$DMG_PATH" "$VOL_NAME"

codesign --force --timestamp \
  "${CODESIGN_KEYCHAIN_ARGS[@]}" \
  --sign "$MACOS_SIGN_IDENTITY" \
  "$DMG_PATH"
codesign --verify --verbose=2 "$DMG_PATH"

echo "=== 3. Submitting DMG to Apple notary service ==="
xcrun notarytool submit "$DMG_PATH" \
  "${NOTARY_AUTH_ARGS[@]}" \
  --wait

echo "=== 4. Stapling notarization ticket to DMG and $APP_BASENAME ==="
xcrun stapler staple "$DMG_PATH"
xcrun stapler validate "$DMG_PATH"
spctl --assess --type open --context context:primary-signature --verbose=2 "$DMG_PATH"
xcrun stapler staple "$APP_PATH"
xcrun stapler validate "$APP_PATH"
verify_app_bundle "$APP_PATH" "stapled $APP_BASENAME" "yes"

echo "=== 5. Verifying mounted DMG ==="
hdiutil attach "$DMG_PATH" -readonly -nobrowse -mountpoint "$MOUNT_DIR" -quiet
MOUNTED=1
if [[ ! -L "$MOUNT_DIR/Applications" || "$(readlink "$MOUNT_DIR/Applications")" != "/Applications" ]]; then
  echo "error: mounted DMG missing /Applications symlink" >&2
  exit 1
fi
if [[ ! -f "$MOUNT_DIR/.DS_Store" ]]; then
  echo "error: mounted DMG missing .DS_Store" >&2
  exit 1
fi
if [[ ! -f "$MOUNT_DIR/.background/background.tiff" && ! -f "$MOUNT_DIR/.background/background.png" ]]; then
  echo "error: mounted DMG missing .background/background.{tiff,png}" >&2
  exit 1
fi
if [[ ! -f "$MOUNT_DIR/.VolumeIcon.icns" ]]; then
  echo "error: mounted DMG missing .VolumeIcon.icns" >&2
  exit 1
fi
verify_app_bundle "$MOUNT_DIR/$APP_BASENAME" "mounted DMG $APP_BASENAME" "no"
hdiutil detach "$MOUNT_DIR" -quiet
MOUNTED=0

if [[ -n "$ARCHIVE_PATH" ]]; then
  echo "=== 6. Packing signed, notarized, and stapled updater archive ==="
  python3 "$BUILD_MACOS" --pack-only "$APP_PATH" --archive "$ARCHIVE_PATH"

  echo "=== 7. Round-trip verifying extracted updater archive ==="
  tar -xzf "$ARCHIVE_PATH" -C "$EXTRACT_DIR"
  verify_app_bundle "$EXTRACT_DIR/$APP_BASENAME" "extracted updater $APP_BASENAME" "yes"
fi

echo "macOS signing, notarization, stapling, and verification: PASS ($DMG_PATH${ARCHIVE_PATH:+, $ARCHIVE_PATH})"
