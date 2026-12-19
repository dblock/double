#!/usr/bin/env bash
# Prepares an Azure Linux 4 container to run `cargo xtask ci`. The CI workflow, the release
# workflow, and isolated runs all prepare with this script, so they share these pins.
#
#   system  Installs the system packages. Runs as root.
#   tools   Installs rustup, the toolchain in rust-toolchain.toml, and cargo-deny, then fetches
#           the advisory database and the locked dependencies. Runs from the repository root.
#   portal-packages
#           Installs the portal's locked packages. The tools step runs it too. The CI
#           workflow's windows job runs it alone, with the Node.js major version NODE_MAJOR.
#
# Set PORTAL=false to skip Node.js and the portal's packages in the system and tools steps. The
# portal-packages step always installs the packages.
set -euo pipefail

RUSTUP_VERSION=1.29.3
RUSTUP_SHA256=b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55
CARGO_DENY_VERSION=0.22.3
CARGO_DENY_SHA256=f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c
NODE_MAJOR=24

portal=${PORTAL:-true}

system() {
  local packages=(ca-certificates curl gcc git glibc-devel gzip shadow-utils tar util-linux-script)
  if [[ $portal == true ]]; then
    packages+=("nodejs$NODE_MAJOR" "nodejs$NODE_MAJOR-npm")
  fi
  tdnf install -y "${packages[@]}"
  tdnf clean all
}

# Each attempt allows 20 seconds to open the connection, and stops if the transfer stays below
# 1 byte per second for 60 seconds. curl can retry up to 5 times.
download() {
  curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location \
    --connect-timeout 20 --speed-limit 1 --speed-time 60 --retry 5 --retry-all-errors \
    --output "$2" "$1"
  echo "$3  $2" | sha256sum --check --strict
}

# Runs a command up to 3 times, for fetches that have no retry of their own.
retry() {
  local attempt
  for attempt in 1 2 3; do
    if "$@"; then
      return 0
    fi
    if [[ $attempt -lt 3 ]]; then
      echo "Attempt $attempt of $* failed. Retrying in $((attempt * 10)) seconds." >&2
      sleep $((attempt * 10))
    fi
  done
  echo "$* failed 3 times." >&2
  return 1
}

tools() {
  local bin=${CARGO_HOME:-$HOME/.cargo}/bin
  local downloads
  downloads=$(mktemp -d)
  download "https://static.rust-lang.org/rustup/archive/$RUSTUP_VERSION/x86_64-unknown-linux-gnu/rustup-init" \
    "$downloads/rustup-init" "$RUSTUP_SHA256"
  chmod +x "$downloads/rustup-init"
  "$downloads/rustup-init" -y --no-modify-path --profile minimal --default-toolchain none
  export PATH="$bin:$PATH"
  rustup toolchain install
  rustc --version
  cargo clippy --version
  cargo fmt --version
  local deny=cargo-deny-$CARGO_DENY_VERSION-x86_64-unknown-linux-musl
  download "https://github.com/EmbarkStudios/cargo-deny/releases/download/$CARGO_DENY_VERSION/$deny.tar.gz" \
    "$downloads/deny.tar.gz" "$CARGO_DENY_SHA256"
  tar xzf "$downloads/deny.tar.gz" -C "$bin" --strip-components=1 "$deny/cargo-deny"
  rm -r "$downloads"
  cargo deny --version
  retry cargo deny fetch db
  cargo fetch --locked
  if [[ $portal == true ]]; then
    portal_packages
  fi
}

portal_packages() {
  npm ci --prefix portal --ignore-scripts --no-audit --no-fund --no-update-notifier
}

# xtask/tests/prepare_script.rs sources the script to test its functions, so the steps run
# only when the script runs as a program or from standard input, as CI runs it.
if [[ ${BASH_SOURCE[0]:-$0} != "$0" ]]; then
  return 0
fi
if [[ $# == 0 ]]; then
  echo "Usage: prepare.sh system|tools|portal-packages..." >&2
  exit 2
fi
for step in "$@"; do
  case $step in
    system | tools) "$step" ;;
    portal-packages) portal_packages ;;
    *)
      echo "Unknown step $step. Use system, tools, or portal-packages." >&2
      exit 2
      ;;
  esac
done
