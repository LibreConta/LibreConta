# Cum contribuiți / Contributing

[Română](#română) | [English](#english)

## Română

Acum ajută cel mai mult un contabil care lucrează în program alături de altul și spune ce este greșit. Vezi
„Cum puteți ajuta” din [README.md](README.md). Problemele de securitate se anunță după [SECURITY.md](SECURITY.md).

### Construire și verificare

Aveți nevoie de [Rust](https://rustup.rs) (versiunea este în `rust-toolchain.toml`) și de un compilator C. Pe Linux:

    cargo run -- --data ./data
    cargo test --workspace
    cargo clippy --workspace --all-targets -- -D warnings
    cargo fmt --all
    verify/names.sh

`verify/check.sh core` (sau `stock`, `recorded`, `rights`) rulează un grup de teste. `browser` și `theme` rulează
testul din browser și au nevoie și de Node.js. O singură dată:

    cd e2e && npm ci && npx playwright-core install chromium && cd ..

### Reguli pentru cod

- Codul, comentariile și mesajele din git sunt în engleză. Textele de pe ecran sunt în română, cu ș și ț, formale și scurte.
- `unsafe` este interzis, `unwrap()` se folosește numai în teste, avertizările clippy sunt erori.
- Banii se numără în bani întregi, niciodată cu virgulă mobilă.
- Orice schimbare de comportament are un test care pică fără ea.
- Datele unei versiuni mai vechi trebuie să se deschidă. Fișierele existente din `crates/core/src/schema` nu se schimbă;
  o schimbare a tabelelor este un pas nou, trecut în `crates/core/src/versions.rs`.
- Cifrele din `crates/core/tests/data/reference-*` nu se modifică ca să treacă un test.
- O adresă nouă a serverului are drepturile ei în `crates/server/src/api/access.rs` și o linie în `security_tests.rs`.
  Un fișier nou de ecran se trece în lista din `crates/server/src/api.rs`.
- O bibliotecă nouă are nevoie de un motiv și de o licență compatibilă cu AGPL-3.0.

### Ce nu se primește

- Nimic din alte programe: cod, fișiere, baze de date, iconițe, capturi ale ecranelor lor, texte din manual sau din
  ajutor. Pentru acest proiect niciun program străin nu se decompilează și nu se dezasamblează; se urmărește la lucru.
- Numele programului de referință apare numai unde este vorba de preluarea societăților din el (`verify/names.sh`).
- Date reale: firme, persoane, CNP, IBAN, coduri fiscale, extrase. Folosiți valori inventate, ca „Exemplu SRL”.
- Parole, chei, certificate și baze de date cu date.

Materialul făcut de alții (nomenclatoare, litere, desene) se trece în [THIRD-PARTY.md](THIRD-PARTY.md), cu sursa și
termenii.

### Cum trimiteți

Un merge request pe GitLab, cu un singur subiect; proiectul de pe GitHub este numai o copie. Contribuția se publică sub
licența proiectului, AGPL-3.0-or-later. Cum se face o versiune, cu fișierele pentru Windows, Linux și macOS: [installer/README.md](installer/README.md).

## English

What helps most now is an accountant who works in the program beside another one and says what is wrong. Report
security problems as [SECURITY.md](SECURITY.md) says.

### Build and check

You need [Rust](https://rustup.rs) (`rust-toolchain.toml` names the version) and a C compiler. On Linux:

    cargo run -- --data ./data
    cargo test --workspace
    cargo clippy --workspace --all-targets -- -D warnings
    cargo fmt --all
    verify/names.sh

`verify/check.sh core` (or `stock`, `recorded`, `rights`) runs one group of tests. `browser` and `theme` run the
browser test and also need Node.js. Once:

    cd e2e && npm ci && npx playwright-core install chromium && cd ..

### Rules for the code

- Code, comments and commit messages are in English. Texts on the screen are in Romanian, with ș and ț, formal and short.
- `unsafe` is forbidden, `unwrap()` is for tests only, clippy warnings are errors.
- Money is counted in whole bani, never in floating point.
- Every change in behaviour has a test that fails without it.
- Data of an earlier version must open. Existing files in `crates/core/src/schema` do not change; a change of the
  tables is a new step, listed in `crates/core/src/versions.rs`.
- Do not change the figures in `crates/core/tests/data/reference-*` to make a test pass.
- A new server address has its right in `crates/server/src/api/access.rs` and a line in `security_tests.rs`. A new
  screen file goes into the list in `crates/server/src/api.rs`.
- A new library needs a reason and a licence that works with AGPL-3.0.

### What is not accepted

- Nothing from other programs: code, files, databases, icons, pictures of their screens, text of their manual or
  help. No foreign program is decompiled or disassembled for this project; it is watched while it runs.
- The name of the reference program appears only where companies are taken over from it (`verify/names.sh`).
- Real data: companies, persons, personal codes, IBANs, tax codes, bank statements. Use invented values, as
  "Exemplu SRL".
- Passwords, keys, certificates and databases with data.

Material that others made (code lists, fonts, drawings) goes into [THIRD-PARTY.md](THIRD-PARTY.md), with its source
and terms.

### How to send it

A merge request on GitLab with one subject; the project on GitHub is only a copy. A contribution is published under the
licence of the project, AGPL-3.0-or-later. How a release is made, with the files for Windows, Linux and macOS:
[installer/README.md](installer/README.md).
