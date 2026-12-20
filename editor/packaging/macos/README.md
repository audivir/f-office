# F-Office macOS packaging

This folder assembles `F-Office.app` (with `Info.plist` `.docx` file association and `.icns` icon container), signs and notarizes `F-Office.dmg` and `F-Office.app` on macOS, packs the signed+notarized+stapled updater archive, and generates Ed25519-signed release manifests (`../release_manifest.py`) for the desktop updater.

## Contents

- `build_macos.py` — pure-Python builder for `F-Office.icns`, `Info.plist` (`org.foffice.FOffice`, `.docx` `CFBundleDocumentTypes` + `UTImportedTypeDeclarations`), `F-Office.app`, and `--pack-only` `.tar.gz` update archives (refuses to pack unsigned or un-stapled bundles unless `--allow-unsigned` is explicitly passed for offline tests).
- `entitlements.plist` — minimal hardened-runtime entitlements (`codesign --options runtime`).
- `sign_and_notarize.sh` — signs `F-Office.app`, builds and signs `F-Office.dmg` with an `Applications` symlink, submits to Apple `notarytool` (via App Store Connect API key env vars or Keychain profile), staples **both** `F-Office.dmg` and `F-Office.app`, verifies the mounted DMG, and (when an archive path is supplied) packs the signed+notarized+stapled `F-Office.app` into the `.tar.gz` updater archive and round-trip verifies the extracted bundle (`codesign`, `stapler validate`, `spctl`, `--self-check`, optional `--version`).
- `../release_manifest.py` — creates and verifies Ed25519-signed `releases.json` + `releases.json.sig` atomically.

## Safe build, sign, notarize, and archive order (macOS)

1. Assemble the unsigned `F-Office.app` bundle (do **not** pass `--archive` yet):

```sh
python3 editor/packaging/macos/build_macos.py \
  --binary editor/target/release/f-office-editor \
  --version 0.12.3 \
  --out-dir dist/macos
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
