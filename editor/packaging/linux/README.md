# F-Office Linux packaging

This folder builds reproducible `.deb` (Ubuntu/Debian) and `.rpm` (Fedora) packages and GPG-signed `apt` and `dnf` repositories for the F-Office desktop app.

## Contents

- `f-office.desktop` — freedesktop launcher registering `/usr/libexec/f-office-desktop %F`, `Icon=f-office`, `StartupWMClass=f-office`, and `.docx`/`.doc` (`application/vnd.openxmlformats-officedocument.wordprocessingml.document;application/msword;`).
- `icons/hicolor/` — scalable SVG and rendered PNG app icons (`16x16` through `512x512`).
- `repo/f-office.sources` — DEB822 `apt` source pointing to `https://f-office.org/repo/apt` with `Signed-By: /usr/share/keyrings/f-office.gpg`.
- `repo/f-office.repo` — `dnf` repository definition pointing to `https://f-office.org/repo/rpm/$basearch` with `gpgcheck=1` and `repo_gpgcheck=1`.
- `build_packages.py` — reproducible pure-Python `.deb` and `.rpm` builder installing the GUI binary at `/usr/libexec/f-office-desktop` and the headless CLI/MCP binary as `/usr/bin/foffice` (the only command on `PATH`), with optional GPG OpenPGP RPM signing.
- `build_repos.py` — GPG-signed `apt` and `dnf` repository builder that verifies every package checksum and OpenPGP signature in staging before publishing atomically.
- `verify_containers.sh` — clean-container Docker verification on `ubuntu:24.04` (`apt`/`dpkg`) and `fedora:41` (`dnf`/`rpm`).

## Build packages

```sh
python3 editor/packaging/linux/build_packages.py \
  --binary editor/target/release/f-office-editor \
  --cli-binary target/release/foffice \
  --version 0.12.3 \
  --arch amd64 \
  --public-key editor/packaging/linux/repo/f-office.gpg.asc \
  --gpg-key <KEY_FINGERPRINT> \
  --out-dir dist/linux
```

## Build and verify signed repositories

```sh
python3 editor/packaging/linux/build_repos.py apt \
  --deb dist/linux/f-office_0.12.3_amd64.deb \
  --out-dir dist/repo/apt \
  --gpg-key <KEY_FINGERPRINT>

python3 editor/packaging/linux/build_repos.py rpm \
  --rpm dist/linux/f-office-0.12.3-1.x86_64.rpm \
  --out-dir dist/repo/rpm/x86_64 \
  --gpg-key <KEY_FINGERPRINT>
```

## Verify in clean containers

```sh
bash editor/packaging/linux/verify_containers.sh
```
