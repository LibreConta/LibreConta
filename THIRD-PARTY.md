# Material de la alții / Third-party material

**RO.** LibreConta este sub AGPL-3.0-or-later (vezi [LICENSE](LICENSE)). Materialele de mai jos sunt făcute de alții și
rămân sub termenii lor. Capul fiecărui fișier din `crates/core/data` spune sursa exactă și data la care a fost citită.

**EN.** LibreConta is under AGPL-3.0-or-later (see [LICENSE](LICENSE)). Others made the material below, and it stays
under their terms. The head of each file in `crates/core/data` names the exact source and the day it was read.

## Termeni / Terms

| | RO | EN |
|---|---|---|
| OF | Text oficial al unei autorități române. Textele oficiale legislative și administrative nu sunt protejate de dreptul de autor (Legea 8/1996 art. 9 lit. b)). | Official text of a Romanian authority. Official legislative and administrative texts are not protected by copyright (Law 8/1996 art. 9(b)). |
| UE | Text al Uniunii Europene, © Uniunea Europeană. Reutilizare permisă cu menționarea sursei (Decizia 2011/833/UE). | Text of the European Union, © European Union. Reuse is allowed with the source named (Decision 2011/833/EU). |

## Fișiere din depozit / Files in the repository

| Ce / What | Unde / Where | Sursa / Source | Termeni / Terms |
|---|---|---|---|
| Literele Selawik 1.01 / Selawik fonts 1.01 | `crates/server/ui/fonts/*.woff2` | [microsoft/Selawik](https://github.com/microsoft/Selawik), © 2015 Microsoft Corporation | SIL OFL 1.1, [LICENSE.txt](crates/server/ui/fonts/LICENSE.txt). "Selawik" is a reserved font name. |
| Schema XSD SAF-T / SAF-T XSD schema | `crates/core/tests/data/Ro_SAFT_Schema_v249_2025.xsd` | ANAF; bazată pe / based on OECD SAF-T 2.00 | Fișierul spune / The file says "Copyright: Agentia Nationala pentru Administrare Fiscala". Nu numește o licență / It names no licence. |
| Nomenclatoare SAF-T / SAF-T code lists | `crates/core/data/saft/*.tsv` | ANAF, `RO_SAFT_SchemaDefCod_16.02.2026.xlsx` | OF |
| D100/D710, D112, cote OSS / OSS rates | `d100-obligations.tsv`, `d112-labels.tsv`, `oss-rates.tsv` | ANAF, static.anaf.ro | OF |
| e-Transport, județe, unități de măsură / counties, units | `etransport.tsv`, `counties.tsv`, `units.tsv` | mfinante.gov.ro, anaf.ro (XSD e-Transport, CIUS-RO); coduri UN/ECE Rec. 20/21 / UN/ECE codes | OF |
| Situații financiare anuale / annual financial statements | `crates/core/data/statements/*.tsv` | OMF 2036/2025, OMFP 1802/2014, structura XML ANAF | OF |
| Planuri de conturi / charts of accounts | `chart-omfp-1802.tsv`, `chart-omfp-3103.tsv` | OMFP 1802/2014 și/and 3103/2017; lista preluată de pe / list taken from rubinian.com | OF |
| Clasele mijloacelor fixe / fixed asset classes | `fixed-asset-classes.tsv` | HG 2139/2004, legislatie.just.ro | OF |
| Diurne / per diem | `per-diem.tsv` | HG 714/2018, HG 518/1995 | OF |
| Cote, salarii, concedii, impozite / rates, wages, leave, taxes | `minimum-wage.tsv`, `payroll-rules.tsv`, `sick-leave.tsv`, `tax-rates.tsv`, `income-rules.tsv`, `withheld-tax.tsv`, `dividend-tax.tsv` | actele numite în capul fiecărui fișier / the acts named in each head | OF |
| Sărbători legale / public holidays | `crates/core/src/salary.rs` | Codul muncii art. 139 / Labour Code art. 139 | OF |
| Localități, naționalități, liste REGES, sporuri / localities, nationalities, REGES lists, bonus kinds | `localities.tsv`, `nationalities.tsv`, `reges-lists.tsv`, `bonus-kinds.tsv` | [reges-ro/integrare](https://github.com/reges-ro/integrare) (Inspecția Muncii), coduri SIRUTA ale INS / INS SIRUTA codes | OF. Depozitul sursă poate avea și alți termeni / the source repository may set further terms. |
| Ocupații COR / COR occupations | `cor.tsv` | Ordinul 1832/856/2011; fișierul din / file from reges-ro/integrare | OF |
| Coduri Intrastat / Intrastat codes | `intrastat-codes.tsv` | INS, manualul Intrastat 2022 / Intrastat manual 2022, intrastat.ro | OF |
| CAEN Rev. 3 | `caen.tsv` | Regulamentul delegat (UE) 2023/137 / Delegated Regulation | UE |
| CPV 2008 | `cpv-2008.tsv` | Regulamentul (CE) 213/2008 | UE |
| Nomenclatura combinată 2026 / Combined Nomenclature 2026 | `nc-2026.tsv`, `nc-units-2026.tsv` | Regulamentul de punere în aplicare (UE) 2025/1926 / Implementing Regulation | UE |
| Coduri de bancă din IBAN / bank codes of an IBAN | `banks.tsv` | liste BIC publice / public BIC lists (curs-valutar-bnr.ro, validatefin.com) | Fapte: cod și nume / facts: code and name |
| Tipurile de articole predefinite / predefined article types | `item-types.tsv` | observate în programul de referință / observed in the reference program | Denumiri scurte și conturi / short names and accounts |
| Pașii depunerii la ANAF și ai mesajelor SPV / the steps of filing at ANAF and of the SPV messages | `crates/core/src/filing/anaf.rs` | paginile și documentele ANAF; notele proiectului / notes of the project [anafpy](https://github.com/robert-malai/anafpy) (Apache-2.0) | Fapte: adrese, nume de câmpuri; niciun cod preluat / facts: addresses, field names; no code taken |
| Textul licenței / licence text | `LICENSE` | Free Software Foundation, GNU AGPL 3 | Se copiază fără modificări / copy it unchanged |

Numele de bănci, curieri, magazine online și programe din formatele de fișiere sunt mărcile proprietarilor lor.
The names of banks, couriers, online shops and programs in the file formats are trademarks of their owners.

## În programul construit, nu în depozit / In the built program, not in the repository

| Ce / What | Termeni / Terms |
|---|---|
| Bibliotecile Rust din `Cargo.lock` / the Rust crates of `Cargo.lock` | MIT, Apache-2.0, BSD, ISC, Zlib, Unicode, MPL-2.0 sau similare / or similar |
| Certificatele rădăcină Mozilla (`webpki-roots`) / Mozilla root certificates | CDLA-Permissive-2.0 |
| SQLite, prin / through `libsqlite3-sys` | domeniu public / public domain |
| Biblioteca C musl (Linux) / the C library musl | MIT |
| `WebView2Loader.dll`, © Microsoft Corporation (Windows) | [WebView2-LICENSE.txt](installer/windows/WebView2-LICENSE.txt) |

Instalatorul și arhivele de Linux și macOS au textele licențelor în `LICENTE-BIBLIOTECI.txt`
(`installer/windows/licences.py`).
The installer and the archives for Linux and macOS have the licence texts in `LICENTE-BIBLIOTECI.txt`.

## Aduse la cerere, nu livrate / Fetched on request, not shipped

LibreConta nu conține aceste programe. Le descarcă la cererea unui Admin, de la cei care le fac, și le pornește separat.
LibreConta does not contain these programs. It downloads them when an Admin asks, from their makers, and runs them apart.

| Ce / What | De unde / From where | Termeni / Terms |
|---|---|---|
| Formularele PDF ale declarațiilor / the PDF forms of the returns | static.anaf.ro, fiecare după suma ei SHA-256 / each by its SHA-256 | Formulare publice ale ANAF. Nu numesc o licență, de aceea nu sunt livrate. / Public forms of ANAF. They name no licence, so they are not shipped. |
| DUKIntegrator și validatoarele lui / and its validators | static.anaf.ro, după lista de versiuni a ANAF / by ANAF's list of versions | Program gratuit al ANAF. Nu numește o licență, de aceea nu este livrat. / Free program of ANAF. It names no licence, so it is not shipped. |
| Java 8 (Eclipse Temurin); Java 17 pe Mac cu procesor Apple / on Macs with an Apple processor | github.com/adoptium, cu o sumă SHA-256 fixă / with a fixed SHA-256 sum | GPL-2.0 with Classpath Exception |
