#!/bin/sh
# release.sh: the script of the job `release`. It writes the text of the release into
# target/files/release.md. On GitLab it sends the files that the build jobs made to the package registry
# of the project, and .gitlab-ci.yml makes the release; on GitHub it makes the release itself, with the
# files. VERSION is the version, FILES the address of the package on GitLab.
set -eu
cd "$(dirname "$0")/.."
out=target/files
news=docs/noutati/$VERSION.md
if [ -n "${GITHUB_ACTIONS:-}" ]; then
  # A release that exists is not changed: it can be the copy of the one on GitLab.
  if gh release view "v$VERSION" > /dev/null 2>&1; then echo "v$VERSION exists, nothing to do" && exit 0; fi
  place=$GITHUB_SERVER_URL/$GITHUB_REPOSITORY/releases/download/v$VERSION
else
  place=$FILES/$VERSION
fi
rm -rf "$out" && mkdir -p "$out"

# One line for each file: a missing one stops the release before anything is sent.
line() { # FILE FOR-WHAT
  cp "$1" "$out/"
  file=${1##*/}
  size=$(du -m "$out/$file" | cut -f1)
  echo "| [$file]($place/$file) | $size MB | $2 |"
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
  echo "Sumele de control sunt în / The checksums are in [SHA256SUMS.txt]($place/SHA256SUMS.txt). Pe Linux și macOS, \`CITESTE-MA.txt\` din arhivă spune cum se pornește programul. / On Linux and macOS, \`CITESTE-MA.txt\` in the archive says how to start the program."
} >> "$out/release.md"

if [ -n "${GITHUB_ACTIONS:-}" ]; then
  gh release create "v$VERSION" --verify-tag --title "LibreConta $VERSION" --notes-file "$out/release.md" \
    "$out"/LibreConta-* "$out/SHA256SUMS.txt"
  exit
fi
for file in "$out"/LibreConta-* "$out/SHA256SUMS.txt"; do
  echo "$file"
  curl --fail-with-body --silent --show-error --retry 3 --header "JOB-TOKEN: $CI_JOB_TOKEN" \
    --upload-file "$file" "$place/${file##*/}"
  echo
done
