#!/usr/bin/env bash
# Builds and installs F-Office Preview locally on macOS for fast iteration alongside F-Office Stable.
#
# - Prepends $HOME/.cargo/bin to PATH so rustup's pinned rust-toolchain.toml beats Homebrew cargo.
# - Builds f-office-editor and f-office-cli with F_OFFICE_CHANNEL=preview (--release by default;
#   pass --debug for fast incremental rebuilds).
# - Assembles F-Office Preview.app via build_macos.py --channel preview and ad-hoc signs it.
# - Atomically swaps /Applications/F-Office Preview.app using a same-filesystem stage/backup swap.
# - Links ~/.local/bin/foffice-preview when ~/.local/bin exists.
# - Launches `/Applications/F-Office Preview.app` (skip with --no-open).
#
# Usage:
#   ./editor/packaging/macos/install_preview.sh [--release | --debug] [--no-open] [--install-dir DIR]

set -euo pipefail

PROFILE="release"
OPEN_APP=1
INSTALL_DIR="/Applications"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --release)
      PROFILE="release"
      shift
      ;;
    --debug)
      PROFILE="debug"
      shift
      ;;
    --no-open)
      OPEN_APP=0
      shift
      ;;
    --install-dir)
      if [[ $# -lt 2 || -z "$2" ]]; then
        echo "error: --install-dir requires a directory argument" >&2
        exit 1
      fi
      INSTALL_DIR="$2"
      shift 2
      ;;
    -h|--help)
      sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "error: unknown option: $1" >&2
      echo "usage: $0 [--release | --debug] [--no-open] [--install-dir DIR]" >&2
      exit 1
      ;;
  esac
done

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "error: install_preview.sh must run on macOS" >&2
  exit 1
fi

# Ensure rustup's pinned toolchain (rust-toolchain.toml) always takes precedence over Homebrew cargo.
export PATH="$HOME/.cargo/bin:$PATH"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../../.." && pwd)"
BUILD_MACOS="$SCRIPT_DIR/build_macos.py"

BASE_VER="$(python3 -c 'import sys, tomllib; print(tomllib.load(open(sys.argv[1],"rb"))["workspace"]["package"]["version"])' "$REPO_ROOT/Cargo.toml")"
SHORT_SHA="$(git -C "$REPO_ROOT" rev-parse --short=7 HEAD 2>/dev/null || echo local)"
PREVIEW_VER="${BASE_VER}-preview.0.${SHORT_SHA}"
BUILD_VER="${BASE_VER}.0"

CARGO_PROFILE_ARGS=()
TARGET_SUBDIR="debug"
if [[ "$PROFILE" == "release" ]]; then
  CARGO_PROFILE_ARGS=(--release)
  TARGET_SUBDIR="release"
fi

echo "=== Building F-Office Preview ($PROFILE, $PREVIEW_VER) ==="
(
  cd "$REPO_ROOT"
  F_OFFICE_CHANNEL=preview \
  F_OFFICE_BUILD_VERSION="$PREVIEW_VER" \
    cargo build --manifest-path editor/Cargo.toml "${CARGO_PROFILE_ARGS[@]}" --bin f-office-editor
  F_OFFICE_CHANNEL=preview \
  F_OFFICE_BUILD_VERSION="$PREVIEW_VER" \
    cargo build "${CARGO_PROFILE_ARGS[@]}" -p f-office-cli
)

EDITOR_BIN="$REPO_ROOT/editor/target/$TARGET_SUBDIR/f-office-editor"
CLI_BIN="$REPO_ROOT/target/$TARGET_SUBDIR/foffice"

mkdir -p "$INSTALL_DIR"
APP_NAME="F-Office Preview.app"
DEST_APP="$INSTALL_DIR/$APP_NAME"
STAGE_DIR="$(mktemp -d "$INSTALL_DIR/.F-Office-Preview.stage.XXXXXX")"
BACKUP_APP="$INSTALL_DIR/.F-Office-Preview.backup.$$"
SWAPPED=0

cleanup() {
  rm -rf "$STAGE_DIR"
  if [[ "$SWAPPED" -eq 0 && -d "$BACKUP_APP" && ! -d "$DEST_APP" ]]; then
    mv "$BACKUP_APP" "$DEST_APP" || true
  fi
}
trap cleanup EXIT

echo "=== Assembling $APP_NAME ==="
python3 "$BUILD_MACOS" \
  --channel preview \
  --binary "$EDITOR_BIN" \
  --cli-binary "$CLI_BIN" \
  --version "$PREVIEW_VER" \
  --build-version "$BUILD_VER" \
  --out-dir "$STAGE_DIR"

STAGED_APP="$STAGE_DIR/$APP_NAME"
if [[ ! -d "$STAGED_APP" ]]; then
  echo "error: expected staged bundle at $STAGED_APP" >&2
  exit 1
fi

echo "=== Ad-hoc signing $APP_NAME ==="
if [[ -f "$STAGED_APP/Contents/MacOS/foffice" ]]; then
  codesign --force --sign - "$STAGED_APP/Contents/MacOS/foffice"
fi
codesign --force --deep --sign - "$STAGED_APP"

echo "=== Installing $DEST_APP (atomic swap) ==="
rm -rf "$BACKUP_APP"
if [[ -d "$DEST_APP" ]]; then
  mv "$DEST_APP" "$BACKUP_APP"
fi
mv "$STAGED_APP" "$DEST_APP"
SWAPPED=1
rm -rf "$BACKUP_APP"

LOCAL_BIN="$HOME/.local/bin"
if [[ -d "$LOCAL_BIN" && -x "$DEST_APP/Contents/MacOS/foffice" ]]; then
  ln -sfn "$DEST_APP/Contents/MacOS/foffice" "$LOCAL_BIN/foffice-preview"
  echo "Linked $LOCAL_BIN/foffice-preview -> $DEST_APP/Contents/MacOS/foffice"
fi

echo "Installed $DEST_APP ($PREVIEW_VER)"

if [[ "$OPEN_APP" -eq 1 ]]; then
  open "$DEST_APP"
fi
