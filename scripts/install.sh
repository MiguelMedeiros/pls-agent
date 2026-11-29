#!/bin/sh
# Install the `pls` CLI from prebuilt GitHub Release binaries (with SHA-256 verification),
# falling back to `cargo install` when no prebuilt archive matches the platform.
set -eu

REPO="MiguelMedeiros/pls-agent"
INSTALL_DIR="${PLS_INSTALL_DIR:-$HOME/.local/bin}"

detect_target() {
  os="$(uname -s 2>/dev/null || echo unknown)"
  arch="$(uname -m 2>/dev/null || echo unknown)"
  case "$os" in
    Darwin) os_part="apple-darwin" ;;
    Linux)  os_part="unknown-linux-gnu" ;;
    *)      return 1 ;;
  esac
  case "$arch" in
    arm64|aarch64) arch_part="aarch64" ;;
    x86_64|amd64)  arch_part="x86_64" ;;
    *)             return 1 ;;
  esac
  echo "${arch_part}-${os_part}"
}

verify_sha256() {
  file="$1"
  sums="$2"
  want="$(awk -v f="$file" '$2 == f || $2 == ("*" f) { print $1; exit }' "$sums")"
  if [ -z "$want" ]; then
    echo "error: checksum for $file not found in SHA256SUMS.txt" >&2
    return 1
  fi
  if command -v sha256sum >/dev/null 2>&1; then
    got="$(sha256sum "$file" | awk '{ print $1 }')"
  elif command -v shasum >/dev/null 2>&1; then
    got="$(shasum -a 256 "$file" | awk '{ print $1 }')"
  else
    echo "error: neither sha256sum nor shasum found to verify download" >&2
    return 1
  fi
  if [ "$got" != "$want" ]; then
    echo "error: checksum mismatch for $file (got $got, expected $want)" >&2
    return 1
  fi
}

install_prebuilt() {
  target="$(detect_target)" || return 1
  archive="pls-${target}.tar.gz"
  base_url="https://github.com/${REPO}/releases/latest/download"
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT INT TERM

  echo "Downloading prebuilt pls binary for ${target}..."
  if ! curl -fsSL "${base_url}/${archive}" -o "${tmp}/${archive}" 2>/dev/null; then
    rm -rf "$tmp"
    trap - EXIT INT TERM
    return 1
  fi
  if ! curl -fsSL "${base_url}/SHA256SUMS.txt" -o "${tmp}/SHA256SUMS.txt" 2>/dev/null; then
    rm -rf "$tmp"
    trap - EXIT INT TERM
    return 1
  fi

  (
    cd "$tmp"
    verify_sha256 "$archive" "SHA256SUMS.txt"
    tar -xzf "$archive"
  )

  mkdir -p "$INSTALL_DIR"
  mv "${tmp}/pls" "${INSTALL_DIR}/pls"
  chmod 0755 "${INSTALL_DIR}/pls"
  rm -rf "$tmp"
  trap - EXIT INT TERM

  echo "Installed pls to ${INSTALL_DIR}/pls"
  "${INSTALL_DIR}/pls" --version
  case ":${PATH}:" in
    *":${INSTALL_DIR}:"*) ;;
    *) echo "Add ${INSTALL_DIR} to your PATH: export PATH=\"${INSTALL_DIR}:\$PATH\"" ;;
  esac
  return 0
}

if install_prebuilt; then
  exit 0
fi

if command -v cargo >/dev/null 2>&1; then
  echo "Prebuilt binary unavailable for this platform; building from source with Cargo..."
  cargo install --git "https://github.com/${REPO}" pls-cli
  exit 0
fi

echo "error: no prebuilt binary available for $(uname -s)/$(uname -m) and Rust (cargo) is not installed." >&2
echo "Install Rust first at https://rustup.rs and re-run this installer." >&2
exit 1
