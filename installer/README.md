# Versiuni / Releases

[Română](#română) | [English](#english)

## Română

O etichetă `vX.Y.Z` pornește [.gitlab-ci.yml](../.gitlab-ci.yml) pe GitLab. El verifică programul, îl construiește pentru Windows,
Linux și macOS și face versiunea, cu fișierele, la https://gitlab.com/LibreConta/libreconta/-/releases.

### Cum se face o versiune

1. Într-un merge request: numărul nou în `Cargo.toml` (`[workspace.package]`, `version`), apoi `cargo check`, care îl trece și în
   `Cargo.lock`. Tot acolo, `docs/noutati/X.Y.Z.md`: ce este nou, întâi în română, apoi în engleză. Fără acest fișier versiunea
   are numai tabelul cu fișiere.
2. După ce este primit în `main`, încercați construirea (mai jos).
3. Faceți eticheta pe `main`, `git tag v0.6.0 && git push origin v0.6.0`, sau pe GitLab: Code, Tags, New tag. Acolo lăsați gol
   câmpul „Release notes”: altfel GitLab face el versiunea, iar jobul `release` se oprește.

Eticheta trebuie să fie `v` și numărul din `Cargo.toml`; altfel primul job se oprește și spune de ce.

### Ce face

| Job | Ce face | Cam cât durează |
|---|---|---|
| `format` | eticheta, așezarea codului | @format@ |
| `test` | clippy și toate testele, pe Linux | @test@ |
| `windows` | instalatorul și arhiva lui, cu sursa: [windows/build.sh](windows/build.sh) | @windows@ |
| `linux-x86_64`, `linux-aarch64` | câte un program static, pentru orice distribuție: [unix/build.sh](unix/build.sh) | câte @linux@ |
| `macos` | un program pentru Apple și Intel, tot cu `unix/build.sh` | @macos@ |
| `release` | trimite fișierele în registrul de pachete și face versiunea: [release.sh](release.sh); numai la o etichetă | 1 minut |

Dacă un job se oprește din vina rețelei sau a GitLab, porniți-l din nou din pagina pipeline-ului. O versiune care există nu se
schimbă: ca să repetați `release`, ștergeți-o întâi din pagina ei (eticheta rămâne).

### Încercare fără versiune

Pe GitLab: Build, Pipelines, New pipeline, ramura, New pipeline. Rulează tot în afară de `release`. Fișierele stau o săptămână la
fiecare job, sub „Job artifacts”. La o simplă trimitere de cod nu rulează nimic.

Pe calculatorul dumneavoastră, cu Docker (fișierele din `target` vor fi ale lui root):

    docker run --rm -v "$PWD:$PWD" -w "$PWD" rust:1.99.1-slim-trixie installer/unix/build.sh macos

### Cât costă

O rulare întreagă ia cam @total@ de minute din cele 400 pe care GitLab le dă gratuit pe lună; a doua, cu același `Cargo.lock`, mai
puțin. Runnerele macOS ale GitLab cer un abonament, de aceea programul de macOS se construiește pe Linux, cu
[zig](https://ziglang.org) și [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild). Din SDK-ul Apple nu se folosește
nimic: [CoreFoundation.tbd](macos/CoreFoundation.framework/CoreFoundation.tbd) numește cele câteva funcții de care are nevoie
programul, iar [check.py](macos/check.py) verifică rezultatul.

Versiunea de Rust stă în `rust-toolchain.toml` și, ca imagine, în `.gitlab-ci.yml`: schimbați-le împreună.

## English

A tag `vX.Y.Z` starts [.gitlab-ci.yml](../.gitlab-ci.yml) on GitLab. It checks the program, builds it for Windows, Linux and macOS,
and makes the release, with the files, at https://gitlab.com/LibreConta/libreconta/-/releases.

### How a release is made

1. In a merge request: the new number in `Cargo.toml` (`[workspace.package]`, `version`), then `cargo check`, which puts it into
   `Cargo.lock` too. In the same request `docs/noutati/X.Y.Z.md`: what is new, Romanian first, then English. Without this file the
   release has only the table of files.
2. When it is merged into `main`, try the build (below).
3. Make the tag on `main`, `git tag v0.6.0 && git push origin v0.6.0`, or on GitLab: Code, Tags, New tag. Leave the field "Release
   notes" empty there: otherwise GitLab makes the release itself, and the job `release` fails.

The tag must be `v` and the number in `Cargo.toml`; otherwise the first job stops and says why.

### What it does

| Job | What it does | About how long |
|---|---|---|
| `format` | the tag, the layout of the code | @format@ |
| `test` | clippy and all tests, on Linux | @test@ |
| `windows` | the installer and its archive, with the source: [windows/build.sh](windows/build.sh) | @windows@ |
| `linux-x86_64`, `linux-aarch64` | a static program each, for any distribution: [unix/build.sh](unix/build.sh) | @linux@ each |
| `macos` | one program for Apple and Intel, also with `unix/build.sh` | @macos@ |
| `release` | sends the files to the package registry and makes the release: [release.sh](release.sh); only for a tag | 1 minute |

When a job stops because of the network or of GitLab, start it again from the page of the pipeline. A release that exists is not
changed: to repeat `release`, delete it first on its page (the tag stays).

### A try without a release

On GitLab: Build, Pipelines, New pipeline, the branch, New pipeline. Everything runs but `release`. The files stay for a week with
each job, under "Job artifacts". A plain push runs nothing.

On your computer, with Docker (the files in `target` will belong to root):

    docker run --rm -v "$PWD:$PWD" -w "$PWD" rust:1.99.1-slim-trixie installer/unix/build.sh macos

### What it costs

A whole run takes about @total@ of the 400 minutes that GitLab gives each month at no cost; the next one with the same `Cargo.lock`
takes less. The macOS runners of GitLab need a subscription, so the program for macOS is built on Linux, with
[zig](https://ziglang.org) and [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild). Nothing of Apple's SDK is used:
[CoreFoundation.tbd](macos/CoreFoundation.framework/CoreFoundation.tbd) names the few functions that the program needs, and
[check.py](macos/check.py) checks the result.

The version of Rust stands in `rust-toolchain.toml` and, as an image, in `.gitlab-ci.yml`: change them together.
