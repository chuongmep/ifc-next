#!/bin/sh
# Install the ifcnext command line on Linux or macOS from the GitHub release.
#
#   curl -fsSL https://raw.githubusercontent.com/chuongmep/ifc-next/main/install.sh | sh
#
# Options (environment variables):
#   IFCNEXT_VERSION   a version such as 0.2.1 (default: the latest release)
#   IFCNEXT_INSTALL   the folder for the executable (default: ~/.local/bin)
#   IFCNEXT_DOWNLOAD  a mirror of the release files (default: the GitHub release of that version)
#
# The archive is checked against the release's SHA256SUMS.txt before anything is installed.
set -eu

# Everything runs from main, called on the last line: a download cut short runs nothing.
main() {
  REPO="chuongmep/ifc-next"
  DIR="${IFCNEXT_INSTALL:-$HOME/.local/bin}"

  say() { printf '%s\n' "$*" >&2; }
  fail() { say "ifcnext install: $*"; exit 1; }

  case "$(uname -s)" in
    Linux) os=linux ;;
    Darwin) os=osx ;;
    *) fail "unsupported system $(uname -s): on Windows run install.ps1 (see the README)" ;;
  esac
  case "$(uname -m)" in
    x86_64 | amd64) arch=x64 ;;
    aarch64 | arm64) arch=arm64 ;;
    *) fail "unsupported processor $(uname -m)" ;;
  esac
  rid="$os-$arch"

  if command -v curl > /dev/null 2>&1; then
    get() { curl -fsSL "$1" -o "$2"; }
    latest() { curl -fsSI "https://github.com/$REPO/releases/latest" | tr -d '\r' | sed -n 's|^[Ll]ocation: .*/tag/v\{0,1\}||p'; }
  elif command -v wget > /dev/null 2>&1; then
    get() { wget -q "$1" -O "$2"; }
    latest() { wget -q -S --max-redirect=0 "https://github.com/$REPO/releases/latest" 2>&1 | tr -d '\r' | sed -n 's|^ *[Ll]ocation: .*/tag/v\{0,1\}||p'; }
  else
    fail "curl or wget is needed"
  fi

  ver="${IFCNEXT_VERSION:-$(latest)}"
  ver="${ver#v}"
  [ -n "$ver" ] || fail "could not find the latest release of $REPO"

  file="ifcnext-cli-$ver-$rid.tar.gz"
  base="${IFCNEXT_DOWNLOAD:-https://github.com/$REPO/releases/download/v$ver}"
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT INT TERM

  say "Downloading ifcnext $ver for $rid"
  get "$base/$file" "$tmp/$file" || fail "no $file in release v$ver"
  get "$base/SHA256SUMS.txt" "$tmp/SHA256SUMS.txt" || fail "no SHA256SUMS.txt in release v$ver"

  want="$(grep -F "$file" "$tmp/SHA256SUMS.txt" | awk -v f="$file" '$2 == f || $2 == "*" f { print $1 }')"
  [ -n "$want" ] || fail "$file is not listed in SHA256SUMS.txt"
  if command -v sha256sum > /dev/null 2>&1; then
    got="$(sha256sum "$tmp/$file" | cut -d' ' -f1)"
  else
    got="$(shasum -a 256 "$tmp/$file" | cut -d' ' -f1)"
  fi
  [ "$want" = "$got" ] || fail "checksum mismatch for $file"

  tar -xzf "$tmp/$file" -C "$tmp" ifcnext
  mkdir -p "$DIR"
  mv "$tmp/ifcnext" "$DIR/ifcnext"
  chmod 755 "$DIR/ifcnext"
  say "Installed $("$DIR/ifcnext" --version) to $DIR/ifcnext"

  case ":$PATH:" in
    *":$DIR:"*) ;;
    *) say "Add $DIR to your PATH, for example: echo 'export PATH=\"$DIR:\$PATH\"' >> ~/.profile" ;;
  esac
}

main "$@"
