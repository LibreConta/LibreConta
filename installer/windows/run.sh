#!/bin/bash
# run.sh COMMAND...: runs a command in the build container, with the code and the Rust tools of this
# computer at their own places. The first use needs: docker build -t libreconta-windows installer/windows
# CARGO_TARGET_DIR, when it is set, is the build folder; it can stand outside the code.
set -eu
here=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$here/target" && git -C "$here" ls-files -- . ':!release' > "$here/target/sursa.txt"
build=()
if [ -n "${CARGO_TARGET_DIR:-}" ]; then
  mkdir -p "$CARGO_TARGET_DIR"
  build=(-v "$CARGO_TARGET_DIR:$CARGO_TARGET_DIR" -e CARGO_TARGET_DIR="$CARGO_TARGET_DIR")
fi
exec docker run --rm --network "${NETWORK:-host}" --user "$(id -u):$(id -g)" -e PROFILE ${build[@]+"${build[@]}"} \
  -v "$here:$here" -v "$HOME/.cargo:$HOME/.cargo" -v "$HOME/.rustup:$HOME/.rustup:ro" -w "$here" \
  -e CARGO_HOME="$HOME/.cargo" -e RUSTUP_HOME="$HOME/.rustup" -e RUSTUP_TOOLCHAIN=1.99.1-x86_64-unknown-linux-gnu \
  -e PATH="$HOME/.cargo/bin:/usr/bin:/bin:/usr/sbin:/sbin" -e CARGO_INCREMENTAL=0 -e CARGO_PROFILE_DEV_DEBUG=0 \
  -e CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc -e CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine \
  libreconta-windows sh -c 'mkdir -p "$HOME" && exec "$@"' sh "$@"
