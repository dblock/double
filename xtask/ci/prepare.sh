#!/usr/bin/env bash
# Prepares an Azure Linux 4 container to run `cargo xtask ci`. The CI workflow, the release
# workflow, and isolated runs all prepare with this script, so they share these pins.
#
#   system  Installs the system packages. Runs as root.
#   tools   Installs rustup, the toolchain in rust-toolchain.toml, and cargo-deny, then fetches
#           the advisory database and the locked dependencies. Runs from the repository root.
#   musl    Builds the musl C library into Cargo's home and installs Rust's musl target for
#           the machine, x86_64-unknown-linux-musl or aarch64-unknown-linux-musl, for the
#           static Linux executable. Runs after tools, as the same user.
#
# The script runs on x86_64 and aarch64 machines, and downloads the tools for the machine's
# architecture.
#
# Set PORTAL=false to skip Node.js and the portal's packages.
set -euo pipefail

# The checksums without a suffix are those of the x86_64 downloads.
RUSTUP_VERSION=1.29.3
RUSTUP_SHA256=b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55
RUSTUP_AARCH64_SHA256=9f608c142e0e38a78957d0661ba1dfaf0b6fb37184cfaa4b9a0aa57af6184282
CARGO_DENY_VERSION=0.22.3
CARGO_DENY_SHA256=f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c
CARGO_DENY_AARCH64_SHA256=7058ed596d0c395c793f8b9da2a5f9c1701bcf80988bead0e3774b30fc15b68d
# Rust's musl targets each link their own copy of musl's C library, version 1.2.5 in the
# toolchain that rust-toolchain.toml pins. The musl step builds the same version, so the C
# code in the dependencies compiles against the headers of the library it links. Update both
# together.
MUSL_VERSION=1.2.5
MUSL_SHA256=a9a118bbe84d8764da0ea0d28b3ab3fae8477fc7e4085d90102b8596fc7c75e4

portal=${PORTAL:-true}

system() {
  local packages=(ca-certificates curl gcc git glibc-devel gzip make shadow-utils tar util-linux-script)
  if [[ $portal == true ]]; then
    packages+=(nodejs24 nodejs24-npm)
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

# Prints the machine's architecture as Rust's target names spell it, x86_64 or aarch64, and
# fails on any other.
machine() {
  local arch
  arch=$(uname -m)
  case $arch in
    x86_64 | aarch64) echo "$arch" ;;
    *)
      echo "prepare.sh runs on x86_64 or aarch64, not $arch." >&2
      return 1
      ;;
  esac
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
  local arch downloads rustup_sha256=$RUSTUP_SHA256 deny_sha256=$CARGO_DENY_SHA256
  arch=$(machine)
  if [[ $arch == aarch64 ]]; then
    rustup_sha256=$RUSTUP_AARCH64_SHA256
    deny_sha256=$CARGO_DENY_AARCH64_SHA256
  fi
  downloads=$(mktemp -d)
  download "https://static.rust-lang.org/rustup/archive/$RUSTUP_VERSION/$arch-unknown-linux-gnu/rustup-init" \
    "$downloads/rustup-init" "$rustup_sha256"
  chmod +x "$downloads/rustup-init"
  "$downloads/rustup-init" -y --no-modify-path --profile minimal --default-toolchain none
  export PATH="$bin:$PATH"
  rustup toolchain install
  rustc --version
  cargo clippy --version
  cargo fmt --version
  local deny=cargo-deny-$CARGO_DENY_VERSION-$arch-unknown-linux-musl
  download "https://github.com/EmbarkStudios/cargo-deny/releases/download/$CARGO_DENY_VERSION/$deny.tar.gz" \
    "$downloads/deny.tar.gz" "$deny_sha256"
  tar xzf "$downloads/deny.tar.gz" -C "$bin" --strip-components=1 "$deny/cargo-deny"
  rm -r "$downloads"
  cargo deny --version
  retry cargo deny fetch db
  cargo fetch --locked
  if [[ $portal == true ]]; then
    npm ci --prefix portal --ignore-scripts --no-audit --no-fund --no-update-notifier
  fi
}

# ring and aws-lc-sys compile C code. Rust's musl target brings musl's libc.a but not its headers,
# and the build machine's GNU C headers don't match musl, so the cc crate needs musl-gcc, which
# compiles against musl's own headers. Azure Linux has no musl package, so this builds it from
# the signed release source, pinned by checksum. It builds for the machine's architecture, and
# the cc crate finds it on PATH under the name x86_64-linux-musl-gcc or aarch64-linux-musl-gcc.
musl() {
  local home=${CARGO_HOME:-$HOME/.cargo}
  local arch build
  arch=$(machine)
  build=$(mktemp -d)
  download "https://musl.libc.org/releases/musl-$MUSL_VERSION.tar.gz" "$build/musl.tar.gz" "$MUSL_SHA256"
  tar xzf "$build/musl.tar.gz" -C "$build"
  (
    cd "$build/musl-$MUSL_VERSION"
    ./configure --prefix="$home/musl" --disable-shared
    make -j"$(nproc)" > /dev/null
    make install > /dev/null
  )
  rm -r "$build"
  mkdir -p "$home/bin"
  ln -sf "$home/musl/bin/musl-gcc" "$home/bin/$arch-linux-musl-gcc"
  export PATH="$home/bin:$PATH"
  "$arch-linux-musl-gcc" --version
  rustup target add "$arch-unknown-linux-musl"
}

# xtask/tests/prepare_script.rs sources the script to test its functions, so the steps run
# only when the script runs as a program or from standard input, as CI runs it.
if [[ ${BASH_SOURCE[0]:-$0} != "$0" ]]; then
  return 0
fi
if [[ $# == 0 ]]; then
  echo "Usage: prepare.sh system|tools|musl..." >&2
  exit 2
fi
for step in "$@"; do
  case $step in
    system | tools | musl) "$step" ;;
    *)
      echo "Unknown step $step. Use system, tools, or musl." >&2
      exit 2
      ;;
  esac
done
