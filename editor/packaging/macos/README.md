# F-Office macOS packaging

This folder assembles `F-Office.app` (with `Info.plist` `.docx` file association and `.icns` icon container), signs and notarizes `F-Office.dmg` on macOS, and generates Ed25519-signed release manifests (`../release_manifest.py`) for the desktop updater.

## Contents

- `build_macos.py` — pure-Python builder for `F-Office.icns`, `Info.plist` (`org.foffice.FOffice`, `.docx` `CFBundleDocumentTypes` + `UTImportedTypeDeclarations`), `F-Office.app`, and `.tar.gz` update archives.
- `entitlements.plist` — minimal hardened-runtime entitlements (`codesign --options runtime`).
- `sign_and_notarize.sh` — signs `F-Office.app`, builds `F-Office.dmg` with an `Applications` symlink, submits to Apple `notarytool`, staples the ticket, and validates with `codesign --verify --deep --strict`, `stapler validate`, and `spctl --assess --type execute`.
- `../release_manifest.py` — creates and verifies Ed25519-signed `releases.json` + `releases.json.sig` atomically.

## Build bundle

```sh
python3 editor/packaging/macos/build_macos.py \
  --binary editor/target/release/f-office-editor \
  --version 0.12.3 \
  --out-dir dist/macos \
  --archive dist/macos/F-Office-0.12.3-macos-aarch64.tar.gz
```

## Sign, package DMG, and notarize (macOS)

```sh
MACOS_SIGN_IDENTITY="Developer ID Application: ..." \
MACOS_NOTARY_PROFILE="f-office-notary" \
bash editor/packaging/macos/sign_and_notarize.sh \
  dist/macos/F-Office.app \
  dist/macos/F-Office-0.12.3-arm64.dmg
```
