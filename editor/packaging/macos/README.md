# F-Office macOS packaging

This folder assembles `F-Office.app` (with `Info.plist` `.docx` and `.doc` file associations and an Apple HIG squircle `.icns` icon container including `1024x1024` `ic10` Retina), builds the default drag-and-drop installer `F-Office.dmg`, signs and notarizes `F-Office.dmg` and `F-Office.app` on macOS, packs the signed+notarized+stapled updater archive, and generates Ed25519-signed release manifests (`../release_manifest.py`) for the desktop updater.

## Contents

- `icon-macos.svg` & `icons/` — full-bleed Apple continuous squircle macOS app icon SVG (4-piece puzzle filling the `824x824` continuous squircle with `100 px` transparent Dock safe margin, opaque interior puzzle seams, zero white tile border, and zero baked drop shadow so macOS 26+ renders the `.icns` edge-to-edge and supplies its own native Dock/Finder shadow) and pre-rendered PNGs (`icon_16x16.png` through `icon_1024x1024.png`).
- `dmg_background.png` & `dmg_background@2x.png` — compact `520x320` (@1x) and `1040x640` (@2x) drag-and-drop installer backgrounds combined by `tiffutil -cathidpicheck` into a Retina multi-representation `.background/background.tiff` (centered right-pointing arrow sized for `96 px` icons at `(140, 155)` and `(380, 155)`).
- `ds_store.py` — pure-Python deterministic macOS `.DS_Store` (`Bud1` Buddy Allocator B-tree + v2 `alis` background alias) writer; sets exact `520x320` Finder window bounds, `96 px` icon view, icon positions, and background image directly on the mounted `UDRW` DMG with zero Finder AppleScript (works identically over headless SSH and GUI macOS).
- `build_macos.py` — pure-Python builder for `F-Office.icns` (`icp4`..`ic14` including `ic10` 1024px Retina from `icons/`), `Info.plist` (`org.foffice.FOffice`, `CFBundleExecutable=f-office-desktop`, `.docx` and `.doc` `CFBundleDocumentTypes` + `UTImportedTypeDeclarations`), `F-Office.app` (`Contents/MacOS/f-office-desktop` GUI + optional sibling `Contents/MacOS/foffice` CLI/MCP), and `--pack-only` `.tar.gz` update archives (refuses to pack unsigned or un-stapled bundles unless `--allow-unsigned` is explicitly passed for offline tests).
- `create_dmg.sh` — default macOS drag-and-drop DMG installer builder (combines `dmg_background.png` + `dmg_background@2x.png` with `tiffutil`, stages `F-Office.app`, `/Applications` symlink, hidden `.background/`, and `.VolumeIcon.icns` into a `UDRW` image, writes `.DS_Store` via `ds_store.py`, and converts to compressed `UDZO` with `zlib-level=9`). Invoked by default from `sign_and_notarize.sh` and usable standalone for unsigned local Mac testing.
- `entitlements.plist` — minimal hardened-runtime entitlements (`codesign --options runtime`).
- `sign_and_notarize.sh` — signs `F-Office.app`, builds the drag-and-drop `F-Office.dmg` via `create_dmg.sh`, signs the DMG, submits to Apple `notarytool` (via App Store Connect API key env vars or Keychain profile), staples **both** `F-Office.dmg` and `F-Office.app`, verifies the mounted DMG, and (when an archive path is supplied) packs the signed+notarized+stapled `F-Office.app` into the `.tar.gz` updater archive and round-trip verifies the extracted bundle (`codesign`, `stapler validate`, `spctl`, `--self-check`, optional `--version`).
- `../release_manifest.py` — creates and verifies Ed25519-signed `releases.json` + `releases.json.sig` atomically.

## Safe build, sign, notarize, and archive order (macOS)

1. Assemble the unsigned `F-Office.app` bundle (do **not** pass `--archive` yet):

```sh
python3 editor/packaging/macos/build_macos.py \
  --binary editor/target/release/f-office-editor \
  --cli-binary target/release/foffice \
  --version 0.12.3 \
  --out-dir dist/macos
```

For quick local unsigned drag-and-drop DMG testing on macOS without signing credentials:

```sh
bash editor/packaging/macos/create_dmg.sh \
  dist/macos/F-Office.app \
  dist/macos/F-Office-unsigned.dmg
```

2. Sign, build `.dmg`, notarize, staple both `.dmg` and `.app`, pack the updater `.tar.gz` from the stapled `.app`, and verify both deliverables before generating checksums:

```sh
# Local Keychain profile mode:
MACOS_SIGN_IDENTITY="Developer ID Application: ..." \
MACOS_NOTARY_PROFILE="f-office-notary" \
EXPECTED_VERSION="0.12.3" \
bash editor/packaging/macos/sign_and_notarize.sh \
  dist/macos/F-Office.app \
  dist/macos/F-Office-0.12.3-arm64.dmg \
  dist/macos/F-Office-0.12.3-macos-aarch64.tar.gz

# Or headless CI App Store Connect API key mode:
MACOS_SIGN_IDENTITY="Developer ID Application: ..." \
MACOS_KEYCHAIN="/tmp/ci-signing.keychain-db" \
APPLE_NOTARY_KEY_PATH="/tmp/AuthKey.p8" \
APPLE_NOTARY_KEY_ID="..." \
APPLE_NOTARY_ISSUER_ID="..." \
EXPECTED_VERSION="0.12.3" \
bash editor/packaging/macos/sign_and_notarize.sh \
  dist/macos/F-Office.app \
  dist/macos/F-Office-0.12.3-arm64.dmg \
  dist/macos/F-Office-0.12.3-macos-aarch64.tar.gz
```

## Preview release channel

Install and launch **F-Office Preview** locally on macOS alongside Stable in one command:

```sh
./editor/packaging/macos/install_preview.sh
```

Pass `--debug` for fast incremental rebuilds during local UI iteration, or `--no-open` to skip launching the app after installing:

```sh
./editor/packaging/macos/install_preview.sh --debug
./editor/packaging/macos/install_preview.sh --release --no-open
```

`install_preview.sh` prepends `$HOME/.cargo/bin` to `PATH` (so rustup's pinned `rust-toolchain.toml` beats Homebrew Cargo), builds with `F_OFFICE_CHANNEL=preview`, assembles `/Applications/F-Office Preview.app` via `build_macos.py --channel preview`, ad-hoc signs it, atomically swaps `/Applications/F-Office Preview.app`, and symlinks `~/.local/bin/foffice-preview` when `~/.local/bin` exists.

All preview channel metadata derives from `../channels.toml`:

- App bundle: `/Applications/F-Office Preview.app` (`org.foffice.FOffice.preview`, `LSHandlerRank=Alternate`, distinct Canary Gold/Slate `F-Office-Preview.icns` generated by `../generate_preview_icons.py`).
- Isolated state: `~/Library/Application Support/F-Office Preview/` (`config.json`, `instance.sock`, `agent.sock`).
- Isolated signed update feed: `https://f-office.org/downloads/preview/releases.json` (preview manifests carry `"channel": "preview"` and cannot cross-update into Stable).

Signed public preview builds can also be published on demand via the manual `Desktop Preview Release` (`workflow_dispatch`) workflow.
