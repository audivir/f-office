# F-Office Linux packaging

This folder builds reproducible `.deb` (Ubuntu/Debian) and `.rpm` (Fedora) packages and GPG-signed `apt` and `dnf` repositories for the F-Office desktop app.

## Contents

- `f-office.desktop` — freedesktop launcher registering `/usr/libexec/f-office-desktop %U`, `Icon=f-office`, `StartupWMClass=f-office`, `.docx`/`.doc` (`application/vnd.openxmlformats-officedocument.wordprocessingml.document;application/msword;`), and the `f-office://` links of sign-in and of files opened from f-office.org (`x-scheme-handler/f-office;`).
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

## Preview release channel (co-installable)

`f-office-preview` co-installs cleanly alongside `f-office` with zero colliding file paths, config directories, or sockets (`$XDG_CONFIG_HOME/f-office-preview`, `$XDG_RUNTIME_DIR/f-office-preview`, `/usr/libexec/f-office-preview-desktop`, `/usr/bin/foffice-preview`, `f-office-preview.desktop`, and Canary Gold/Slate `f-office-preview` icons).

### Build preview packages (`amd64` / `arm64`)

```sh
F_OFFICE_CHANNEL=preview cargo build --manifest-path editor/Cargo.toml --release --bin f-office-editor
F_OFFICE_CHANNEL=preview cargo build --release -p f-office-cli
python3 editor/packaging/linux/build_packages.py \
  --channel preview \
  --binary editor/target/release/f-office-editor \
  --cli-binary target/release/foffice \
  --version 0.13.0-preview.1 \
  --arch amd64 \
  --public-key editor/packaging/linux/repo/f-office.gpg.asc \
  --gpg-key <KEY_FINGERPRINT> \
  --out-dir dist/linux
```

### Install preview from APT (Debian/Ubuntu, `amd64` & `arm64`)

```sh
curl -fsSL https://f-office.org/repo/f-office.gpg.asc | gpg --dearmor | sudo tee /usr/share/keyrings/f-office-preview.gpg >/dev/null
cat <<'EOF' | sudo tee /etc/apt/sources.list.d/f-office-preview.sources >/dev/null
Types: deb
URIs: https://f-office.org/repo/preview/apt
Suites: stable
Components: main
Architectures: amd64 arm64
Signed-By: /usr/share/keyrings/f-office-preview.gpg
EOF
sudo apt-get update && sudo apt-get install -y f-office-preview
```

### Install preview from DNF (Fedora, `x86_64` & `aarch64`)

```sh
cat <<'EOF' | sudo tee /etc/yum.repos.d/f-office-preview.repo >/dev/null
[f-office-preview]
name=F-Office Preview
baseurl=https://f-office.org/repo/preview/rpm/$basearch
enabled=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=https://f-office.org/repo/f-office.gpg.asc
EOF
sudo dnf install -y f-office-preview
```
