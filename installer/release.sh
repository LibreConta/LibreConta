#!/bin/sh
# release.sh: the script of the job `release` in .gitlab-ci.yml. It sends the files that the build
# jobs made to the package registry of the project, and writes the text of the release into
# target/files/release.md. FILES is the address of the package, VERSION the version.
set -eu
cd "$(dirname "$0")/.."
out=target/files
news=docs/noutati/$VERSION.md
rm -rf "$out" && mkdir -p "$out"

# One line for each file: a missing one stops the release before anything is sent.
line() { # FILE FOR-WHAT
  cp "$1" "$out/"
  file=${1##*/}
  size=$(du -m "$out/$file" | cut -f1)
  echo "| [$file]($FILES/$VERSION/$file) | $size MB | $2 |"
}
{
  [ ! -f "$news" ] || { cat "$news" && echo; }
  echo "## Fișiere / Files"
  echo
  echo "| Fișier / File | | Pentru / For |"
  echo "|---|---|---|"
  line "target/windows/LibreConta-$VERSION-windows/LibreConta-$VERSION-instalare.exe" "Windows 10, 11 (64-bit): instalatorul / the installer"
  line "target/windows/LibreConta-$VERSION-windows.zip" "Windows: instalatorul cu codul sursă / the installer with the source code"
  line "target/unix/LibreConta-$VERSION-linux-x86_64.tar.gz" "Linux, orice distribuție / any distribution (Intel, AMD)"
  line "target/unix/LibreConta-$VERSION-linux-aarch64.tar.gz" "Linux, orice distribuție / any distribution (ARM64)"
  line "target/unix/LibreConta-$VERSION-macos.tar.gz" "macOS (Apple, Intel), neîncercat pe un Mac / not tried on a Mac"
} > "$out/release.md"

(cd "$out" && sha256sum LibreConta-* > SHA256SUMS.txt)
{
  echo
  echo "Sumele de control sunt în / The checksums are in [SHA256SUMS.txt]($FILES/$VERSION/SHA256SUMS.txt). Pe Linux și macOS, \`CITESTE-MA.txt\` din arhivă spune cum se pornește programul. / On Linux and macOS, \`CITESTE-MA.txt\` in the archive says how to start the program."
} >> "$out/release.md"

for file in "$out"/LibreConta-* "$out/SHA256SUMS.txt"; do
  echo "$file"
  curl --fail-with-body --silent --show-error --retry 3 --header "JOB-TOKEN: $CI_JOB_TOKEN" \
    --upload-file "$file" "$FILES/$VERSION/${file##*/}"
  echo
done
