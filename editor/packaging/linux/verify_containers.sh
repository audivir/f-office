#!/usr/bin/env bash
# Clean-container verification harness for F-Office Linux .deb (Ubuntu/Debian) and .rpm (Fedora)
# packages and signed apt/dnf repositories.
#
# Tests:
# 1. Clean install of v1 from GPG-signed apt / dnf repo with zero unsigned-repo warnings.
# 2. Launcher (.desktop), icons, .docx MIME registration, and repo keyring presence.
# 3. Clean v1 -> v2 upgrade preserving user config (~/.config/f-office/config.json) and documents.
# 4. Rejection of tampered packages and untrusted GPG signatures.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ARCH="$(uname -m)"
case "$ARCH" in
  x86_64|amd64) DEB_ARCH="amd64"; RPM_ARCH="x86_64" ;;
  aarch64|arm64) DEB_ARCH="arm64"; RPM_ARCH="aarch64" ;;
  *) echo "unsupported arch: $ARCH" >&2; exit 1 ;;
esac

if ! command -v docker >/dev/null 2>&1; then
  echo "docker is required for clean-container verification" >&2
  exit 1
fi

WORK_DIR="$(mktemp -d -t f-office-container-verify-XXXXXX)"
cleanup() { rm -rf "$WORK_DIR"; }
trap cleanup EXIT

export GNUPGHOME="$WORK_DIR/gpg-trusted"
mkdir -p "$GNUPGHOME"
chmod 700 "$GNUPGHOME"

gpg --batch --generate-key <<'EOF'
%no-protection
Key-Type: RSA
Key-Length: 3072
Name-Real: F-Office Container Test
Name-Email: test@f-office.org
Expire-Date: 0
%commit
EOF

TRUSTED_FPR="$(gpg --batch --with-colons --list-secret-keys | awk -F: '/^fpr:/ { print $10; exit }')"
gpg --batch --armor --export "$TRUSTED_FPR" > "$WORK_DIR/trusted.asc"

EVIL_HOME="$WORK_DIR/gpg-evil"
mkdir -p "$EVIL_HOME"
chmod 700 "$EVIL_HOME"
GNUPGHOME="$EVIL_HOME" gpg --batch --generate-key <<'EOF'
%no-protection
Key-Type: RSA
Key-Length: 3072
Name-Real: Untrusted Signer
Name-Email: evil@example.invalid
Expire-Date: 0
%commit
EOF
EVIL_FPR="$(GNUPGHOME="$EVIL_HOME" gpg --batch --with-colons --list-secret-keys | awk -F: '/^fpr:/ { print $10; exit }')"
GNUPGHOME="$EVIL_HOME" gpg --batch --armor --export "$EVIL_FPR" > "$WORK_DIR/evil.asc"

# Create lightweight test binaries reporting their version (real release binaries can be passed via $1/$2).
if [[ "${1:-}" != "" && -f "${1:-}" ]]; then
  BIN_V1="$1"
  BIN_V2="$1"
else
  BIN_V1="$WORK_DIR/f-office-v1"
  BIN_V2="$WORK_DIR/f-office-v2"
  cat > "$BIN_V1" <<'SH'
#!/bin/sh
if [ "${1:-}" = "--self-check" ]; then
  echo "ok 0.12.3"
else
  echo "f-office 0.12.3"
fi
SH
  cat > "$BIN_V2" <<'SH'
#!/bin/sh
if [ "${1:-}" = "--self-check" ]; then
  echo "ok 0.12.4"
else
  echo "f-office 0.12.4"
fi
SH
  chmod 755 "$BIN_V1" "$BIN_V2"
fi

if [[ "${2:-}" != "" && -f "${2:-}" ]]; then
  CLI_V1="$2"
  CLI_V2="$2"
else
  CLI_V1="$WORK_DIR/foffice-v1"
  CLI_V2="$WORK_DIR/foffice-v2"
  printf '#!/bin/sh\necho "foffice 0.12.3"\n' > "$CLI_V1"
  printf '#!/bin/sh\necho "foffice 0.12.4"\n' > "$CLI_V2"
  chmod 755 "$CLI_V1" "$CLI_V2"
fi

# Build v1 and v2 packages pointing repo configs at file:///repo inside the clean containers.
python3 "$SCRIPT_DIR/build_packages.py" \
  --binary "$BIN_V1" --cli-binary "$CLI_V1" --version 0.12.3 --arch "$DEB_ARCH" \
  --public-key "$WORK_DIR/trusted.asc" --out-dir "$WORK_DIR/pkgs-v1" \
  --apt-repo-url "file:///repo/apt" \
  --rpm-repo-url "file:///repo/rpm/\$basearch" \
  --rpm-gpgkey-url "file:///repo/rpm/\$basearch/f-office.gpg.asc" \
  --gpg-key "$TRUSTED_FPR" --gpg-homedir "$GNUPGHOME"

python3 "$SCRIPT_DIR/build_packages.py" \
  --binary "$BIN_V2" --cli-binary "$CLI_V2" --version 0.12.4 --arch "$DEB_ARCH" \
  --public-key "$WORK_DIR/trusted.asc" --out-dir "$WORK_DIR/pkgs-v2" \
  --apt-repo-url "file:///repo/apt" \
  --rpm-repo-url "file:///repo/rpm/\$basearch" \
  --rpm-gpgkey-url "file:///repo/rpm/\$basearch/f-office.gpg.asc" \
  --gpg-key "$TRUSTED_FPR" --gpg-homedir "$GNUPGHOME"

# Build an untrusted-key RPM for negative verification.
python3 "$SCRIPT_DIR/build_packages.py" \
  --binary "$BIN_V2" --version 0.12.5 --arch "$DEB_ARCH" \
  --public-key "$WORK_DIR/evil.asc" --out-dir "$WORK_DIR/pkgs-evil" \
  --format rpm --gpg-key "$EVIL_FPR" --gpg-homedir "$EVIL_HOME"

# Build v1 and v2 signed repos (both APT and RPM).
python3 "$SCRIPT_DIR/build_repos.py" apt \
  --deb "$WORK_DIR/pkgs-v1/f-office_0.12.3_${DEB_ARCH}.deb" \
  --out-dir "$WORK_DIR/repo-v1/apt" --gpg-key "$TRUSTED_FPR" --gpg-homedir "$GNUPGHOME"
python3 "$SCRIPT_DIR/build_repos.py" apt \
  --deb "$WORK_DIR/pkgs-v1/f-office_0.12.3_${DEB_ARCH}.deb" \
  --deb "$WORK_DIR/pkgs-v2/f-office_0.12.4_${DEB_ARCH}.deb" \
  --out-dir "$WORK_DIR/repo-v2/apt" --gpg-key "$TRUSTED_FPR" --gpg-homedir "$GNUPGHOME"

python3 "$SCRIPT_DIR/build_repos.py" rpm \
  --rpm "$WORK_DIR/pkgs-v1/f-office-0.12.3-1.${RPM_ARCH}.rpm" \
  --out-dir "$WORK_DIR/repo-v1/rpm/${RPM_ARCH}" --gpg-key "$TRUSTED_FPR" --gpg-homedir "$GNUPGHOME"
python3 "$SCRIPT_DIR/build_repos.py" rpm \
  --rpm "$WORK_DIR/pkgs-v1/f-office-0.12.3-1.${RPM_ARCH}.rpm" \
  --rpm "$WORK_DIR/pkgs-v2/f-office-0.12.4-1.${RPM_ARCH}.rpm" \
  --out-dir "$WORK_DIR/repo-v2/rpm/${RPM_ARCH}" --gpg-key "$TRUSTED_FPR" --gpg-homedir "$GNUPGHOME"

# Build a tampered APT repo and tampered RPM for negative container checks.
cp -a "$WORK_DIR/repo-v2/apt" "$WORK_DIR/repo-bad-apt"
python3 - "$WORK_DIR/repo-bad-apt/pool/main/f/f-office/f-office_0.12.4_${DEB_ARCH}.deb" <<'PY'
import sys
from pathlib import Path
p = Path(sys.argv[1])
b = bytearray(p.read_bytes())
b[-1] ^= 0xFF
p.write_bytes(bytes(b))
PY

cp "$WORK_DIR/pkgs-v2/f-office-0.12.4-1.${RPM_ARCH}.rpm" "$WORK_DIR/tampered.rpm"
python3 - "$WORK_DIR/tampered.rpm" <<'PY'
import sys
from pathlib import Path
p = Path(sys.argv[1])
b = bytearray(p.read_bytes())
b[-1] ^= 0xFF
p.write_bytes(bytes(b))
PY

echo "=== Verifying clean Ubuntu 24.04 (apt + dpkg) ==="
docker run --rm -v "$WORK_DIR:/work:ro" ubuntu:24.04 bash -euo pipefail -c '
  mkdir -p /repo
  cp -r /work/repo-v1/apt /repo/apt
  chmod -R a+rX /repo
  install -D -m 644 /repo/apt/f-office.gpg /usr/share/keyrings/f-office.gpg
  cat >/etc/apt/sources.list.d/f-office.sources <<SRC
Types: deb
URIs: file:///repo/apt
Suites: stable
Components: main
Architectures: amd64 arm64
Signed-By: /usr/share/keyrings/f-office.gpg
SRC

  # Install v1 from signed APT repo with zero unsigned-repo warnings.
  apt-get update -o Dir::Etc::sourcelist="-" -o Dir::Etc::sourceparts="/etc/apt/sources.list.d" 2>&1 | tee /tmp/apt-update.log
  ! grep -iE "not signed|NO_PUBKEY|BADSIG|insecure" /tmp/apt-update.log
  DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends f-office

  test "$(/usr/libexec/f-office-desktop --version)" = "f-office 0.12.3"
  test "$(/usr/libexec/f-office-desktop --self-check)" = "ok 0.12.3"
  test -x /usr/bin/foffice
  test "$(/usr/bin/foffice --version)" = "foffice 0.12.3"
  test ! -e /usr/bin/f-office
  test -f /usr/share/applications/f-office.desktop
  grep -q "^Comment=A drop-in replacement for Microsoft Word\.$" /usr/share/applications/f-office.desktop
  grep -q "MimeType=application/vnd.openxmlformats-officedocument.wordprocessingml.document;" /usr/share/applications/f-office.desktop
  test -f /usr/share/icons/hicolor/scalable/apps/f-office.svg
  test -f /usr/share/icons/hicolor/512x512/apps/f-office.png
  test -f /usr/share/keyrings/f-office.gpg

  # Persist user settings and a user document before upgrade.
  mkdir -p "$HOME/.config/f-office"
  printf "{\"theme\":\"dark\",\"recent_files\":[\"/root/brief.docx\"]}\n" > "$HOME/.config/f-office/config.json"
  printf "user-document-bytes" > "$HOME/brief.docx"

  # Upgrade v1 -> v2 via signed APT repo and verify user state survives untouched.
  rm -rf /repo/apt
  cp -r /work/repo-v2/apt /repo/apt
  chmod -R a+rX /repo
  apt-get update -o Dir::Etc::sourcelist="-" -o Dir::Etc::sourceparts="/etc/apt/sources.list.d"
  DEBIAN_FRONTEND=noninteractive apt-get install -y --only-upgrade f-office

  test "$(/usr/libexec/f-office-desktop --version)" = "f-office 0.12.4"
  test "$(/usr/libexec/f-office-desktop --self-check)" = "ok 0.12.4"
  test -x /usr/bin/foffice
  test "$(/usr/bin/foffice --version)" = "foffice 0.12.4"
  test ! -e /usr/bin/f-office
  grep -q "\"theme\":\"dark\"" "$HOME/.config/f-office/config.json"
  test "$(cat "$HOME/brief.docx")" = "user-document-bytes"

  # Tampered .deb must be rejected by apt-get (reinstall keyring since package removal removes it).
  apt-get remove -y f-office
  rm -rf /repo/apt /var/cache/apt/archives/*.deb
  cp -r /work/repo-bad-apt /repo/apt
  chmod -R a+rX /repo
  install -D -m 644 /repo/apt/f-office.gpg /usr/share/keyrings/f-office.gpg
  apt-get update -o Dir::Etc::sourcelist="-" -o Dir::Etc::sourceparts="/etc/apt/sources.list.d"
  if DEBIAN_FRONTEND=noninteractive apt-get install -y f-office 2>/tmp/bad-apt.log; then
    echo "ERROR: apt-get accepted tampered .deb!" >&2
    exit 1
  fi
  echo "Ubuntu 24.04 clean-container verification: PASS"
'

echo "=== Verifying clean Fedora 41 (dnf + rpm) ==="
docker run --rm -v "$WORK_DIR:/work:ro" fedora:41 bash -euo pipefail -c '
  mkdir -p /repo/rpm
  cp -r /work/repo-v1/rpm/'"$RPM_ARCH"' /repo/rpm/'"$RPM_ARCH"'
  chmod -R a+rX /repo
  rpm --import /repo/rpm/'"$RPM_ARCH"'/f-office.gpg.asc

  cat >/etc/yum.repos.d/f-office.repo <<REPO
[f-office]
name=F-Office
baseurl=file:///repo/rpm/\$basearch
enabled=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=file:///repo/rpm/\$basearch/f-office.gpg.asc
REPO

  # Verify signed RPM directly with rpm -K.
  rpm -K -v /repo/rpm/'"$RPM_ARCH"'/packages/f-office-0.12.3-1.'"$RPM_ARCH"'.rpm | grep -q "Header V4 RSA/SHA256 Signature.*OK"

  # Install v1 from signed DNF repo (disable Fedora network repos so test is 100% self-contained).
  dnf --disablerepo="*" --enablerepo="f-office" install -y f-office

  test "$(/usr/libexec/f-office-desktop --version)" = "f-office 0.12.3"
  test "$(/usr/libexec/f-office-desktop --self-check)" = "ok 0.12.3"
  test -x /usr/bin/foffice
  test "$(/usr/bin/foffice --version)" = "foffice 0.12.3"
  test ! -e /usr/bin/f-office
  test -f /usr/share/applications/f-office.desktop
  grep -q "^Comment=A drop-in replacement for Microsoft Word\.$" /usr/share/applications/f-office.desktop
  grep -q "MimeType=application/vnd.openxmlformats-officedocument.wordprocessingml.document;" /usr/share/applications/f-office.desktop
  test -f /usr/share/icons/hicolor/scalable/apps/f-office.svg
  test -f /usr/share/icons/hicolor/512x512/apps/f-office.png
  rpm -q --provides f-office | grep -q "mimehandler(application/vnd.openxmlformats-officedocument.wordprocessingml.document)"

  # Persist user settings and a user document before upgrade.
  mkdir -p "$HOME/.config/f-office"
  printf "{\"theme\":\"dark\",\"recent_files\":[\"/root/brief.docx\"]}\n" > "$HOME/.config/f-office/config.json"
  printf "user-document-bytes" > "$HOME/brief.docx"

  # Upgrade v1 -> v2 via signed DNF repo and verify user state survives untouched.
  rm -rf /repo/rpm/'"$RPM_ARCH"'
  cp -r /work/repo-v2/rpm/'"$RPM_ARCH"' /repo/rpm/'"$RPM_ARCH"'
  chmod -R a+rX /repo
  dnf --disablerepo="*" --enablerepo="f-office" upgrade -y --refresh f-office

  test "$(/usr/libexec/f-office-desktop --version)" = "f-office 0.12.4"
  test "$(/usr/libexec/f-office-desktop --self-check)" = "ok 0.12.4"
  test -x /usr/bin/foffice
  test "$(/usr/bin/foffice --version)" = "foffice 0.12.4"
  test ! -e /usr/bin/f-office
  grep -q "\"theme\":\"dark\"" "$HOME/.config/f-office/config.json"
  test "$(cat "$HOME/brief.docx")" = "user-document-bytes"

  # Tampered RPM and untrusted-key RPM must both be rejected by rpm -K.
  if rpm -K /work/tampered.rpm >/dev/null 2>&1; then
    echo "ERROR: rpm -K accepted tampered RPM!" >&2
    exit 1
  fi
  if rpm -K /work/pkgs-evil/f-office-0.12.5-1.'"$RPM_ARCH"'.rpm >/dev/null 2>&1; then
    echo "ERROR: rpm -K accepted untrusted-key RPM!" >&2
    exit 1
  fi
  echo "Fedora 41 clean-container verification: PASS"
'

echo "ALL CLEAN-CONTAINER LINUX PACKAGING CHECKS PASSED"
