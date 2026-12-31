#!/bin/bash
# build.sh: makes the Windows installer and the archive of its source code in target/windows. Run it
# in the build container: installer/windows/run.sh installer/windows/build.sh
# PROFILE=dev makes an installer only for trials, in much less time.
set -euo pipefail
cd "$(dirname "$0")/../.."
here=installer/windows
target=x86_64-pc-windows-gnu
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
work=target/windows/files
out=target/windows/LibreConta-$version-windows
profile=${PROFILE:-release}
built=${CARGO_TARGET_DIR:-target}/$target/$([ "$profile" = dev ] && echo debug || echo "$profile")
rm -rf target/windows && mkdir -p "$work" "$out"

# The smallest sizes have a drawing of their own, with fewer lines.
for size in 16 20 24; do rsvg-convert -w $size -h $size $here/libreconta-small.svg -o "$work/icon-$size.png"; done
for size in 32 40 48 64 128 256; do rsvg-convert -w $size -h $size $here/libreconta.svg -o "$work/icon-$size.png"; done
convert "$work"/icon-{16,20,24,32,40,48,64,128,256}.png "$work/libreconta.ico"
rsvg-convert -w 140 crates/server/ui/logo-dark.svg -o "$work/logo.png"
rsvg-convert -w 96 crates/server/ui/mark-dark.svg -o "$work/mark.png"
convert -size 164x314 xc:'#0d2932' "$work/mark.png" -gravity center -geometry +0-20 -composite \
  "$work/logo.png" -gravity south -geometry +0+18 -composite "BMP3:$work/side.bmp"

# The folders of the building computer stay out of the program.
export RUSTFLAGS="--remap-path-prefix=$CARGO_HOME=/cargo --remap-path-prefix=$PWD=/libreconta"
export CFLAGS_x86_64_pc_windows_gnu="-ffile-prefix-map=$CARGO_HOME=/cargo -ffile-prefix-map=$PWD=/libreconta"
LIBRECONTA_ICON=$PWD/$work/libreconta.ico CARGO_PROFILE_RELEASE_STRIP=symbols CARGO_PROFILE_DEV_STRIP=symbols \
  cargo build --profile "$profile" --locked --target $target -p libreconta-server
cp "$built/LibreConta.exe" "$built/libreconta-server.exe" "$work/"
# The small library of Microsoft that finds WebView2 on the computer.
cp "$(find "$built/build" -path '*/x64/WebView2Loader.dll' | head -1)" "$work/"

# Notepad of older systems needs the mark of UTF-8 and the line ends of Windows.
windows_text() { printf '\xef\xbb\xbf'; sed 's/$/\r/'; }
windows_text < LICENSE > "$work/LICENSE.txt"
windows_text < $here/CITESTE-MA.txt > "$work/CITESTE-MA.txt"
python3 $here/licences.py $target | windows_text > "$work/LICENTE-BIBLIOTECI.txt"

makensis -V2 -INPUTCHARSET UTF8 -DVERSION="$version" -DBUILD="$PWD/$work" \
  -DOUT="$PWD/$out/LibreConta-$version-instalare.exe" $here/libreconta.nsi

# Only the files of the repository: books, passwords and notes can lie beside them. The build
# container has no git, so run.sh writes the list.
ln -s "$PWD" "target/windows/libreconta-$version"
(cd target/windows && sed "s|^|libreconta-$version/|" ../sursa.txt | zip -q "../../$out/libreconta-$version-sursa.zip" -@)
rm "target/windows/libreconta-$version"
cp "$work/CITESTE-MA.txt" "$out/"
(cd "$out" && sha256sum *.exe *.zip > SHA256SUMS.txt)
(cd target/windows && zip -qr "$(basename "$out").zip" "$(basename "$out")")
ls -l "$out" target/windows/*.zip
