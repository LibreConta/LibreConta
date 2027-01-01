#!/bin/bash
# build.sh SYSTEM: makes the archive of the program for `linux-x86_64`, `linux-aarch64` or `macos`
# in target/unix. It runs on Linux and brings its own tools, so give it a container:
#   docker run --rm -v "$PWD:$PWD" -w "$PWD" rust:1.99.1-slim-trixie installer/unix/build.sh macos
set -euo pipefail
cd "$(dirname "$0")/../.."
here=installer/unix
system=${1:?linux-x86_64, linux-aarch64 or macos}
case $system in
linux-x86_64 | linux-aarch64) target=${system#linux-}-unknown-linux-musl parts=$target ;;
# One file for both kinds of processor.
macos) target=universal2-apple-darwin parts="x86_64-apple-darwin aarch64-apple-darwin" ;;
*) echo "unknown system: $system" >&2 && exit 1 ;;
esac
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
name=LibreConta-$version-$system
work=target/unix/$name

apt-get update -q
apt-get install -y -q --no-install-recommends binutils ca-certificates python3 python3-pip
# Before pip, which asks `rustc` for its version and kills it after half a second: in a new container that
# would be in the middle of what rustup fetches for it, and rustup refuses to go on from there.
rustup target add $parts
pip install --quiet --break-system-packages --root-user-action=ignore --require-hashes -r $here/requirements.txt

# The folders of the building computer stay out of the program.
export RUSTFLAGS="--remap-path-prefix=$PWD=/libreconta --remap-path-prefix=$CARGO_HOME=/cargo"
export CFLAGS="-ffile-prefix-map=$PWD=/libreconta -ffile-prefix-map=$CARGO_HOME=/cargo"
if [ "$system" = macos ]; then
  RUSTFLAGS+=" -L framework=$PWD/installer/macos"
  # The first macOS for Apple processors. Without this zig asks for a much later one.
  export MACOSX_DEPLOYMENT_TARGET=11.0
fi
export CARGO_PROFILE_RELEASE_STRIP=symbols
cargo zigbuild --release --locked --target $target -p libreconta-server --bin libreconta-server

rm -rf "$work" "$work.tar.gz" && mkdir -p "$work"
cp "${CARGO_TARGET_DIR:-target}/$target/release/libreconta-server" LICENSE "$work/"
if [ "$system" = macos ]; then
  python3 installer/macos/check.py "$work/libreconta-server"
elif readelf --program-headers "$work/libreconta-server" | grep INTERP; then
  echo "the program is not static: it would ask for the libraries of one distribution" >&2 && exit 1
fi
sed "s/@VERSIUNE@/$version/" "$here/CITESTE-MA-${system%-*}.txt" > "$work/CITESTE-MA.txt"
python3 installer/windows/licences.py $parts > "$work/LICENTE-BIBLIOTECI.txt"
if [ "$system" != macos ]; then
  # The C library inside a static program.
  { printf '\n%s\nmusl (https://musl.libc.org): MIT\n\n' "$(printf '=%.0s' {1..100})"
    cat "$(python3 -c 'import ziglang; print(ziglang.__path__[0])')/lib/libc/musl/COPYRIGHT"; } >> "$work/LICENTE-BIBLIOTECI.txt"
fi
chmod 755 "$work/libreconta-server"
tar -C target/unix --owner=0 --group=0 -czf "$work.tar.gz" "$name"
ls -l "$work" "$work.tar.gz"
