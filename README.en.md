<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="crates/server/ui/logo-dark.svg">
    <img src="crates/server/ui/logo.svg" alt="LibreConta, accounting software" width="460">
  </picture>
</p>

<p align="center">
  <strong>Open-source accounting for Romania, on your own computer.</strong><br>
  Purchases, sales, stock, payroll, tax returns and yearly statements. Written in Rust, under the AGPL-3.0-or-later licence.
</p>

<p align="center">
  <a href="README.md">Română</a>
</p>

<p align="center">
  <img src="docs/screens/main/light-and-dark.png" alt="The sales window of LibreConta, half in the light theme and half in the dark one" width="100%">
</p>

LibreConta is a free accounting program for Romanian companies. It has its own window, a light theme and a dark one, its own
code and its own database. The books are in files on your computer: no cloud and no account with a service. Companies come over
from SAGA C with one click, and the balances are compared before you start.

The screens, the installer and most documents are in Romanian, because its users work in Romanian. The code and its comments are
in English.

> [!WARNING]
> **This is a preview.** No accountant has checked the program, it has not run with the data of a real company, and on a real
> Windows it was only started, not tried. Work for a while in your present program too and compare, before you trust it with the
> books. See [Limits](#limits).

## Contents

- [Screens](#screens)
- [What it does](#what-it-does)
- [How far it is](#how-far-it-is)
- [Installation on Windows](#installation-on-windows)
- [First steps](#first-steps)
- [Takeover from SAGA C](#takeover-from-saga-c)
- [The link to the database of SAGA C](#the-link-to-the-database-of-saga-c)
- [More computers and a server](#more-computers-and-a-server)
- [API and AI assistants](#api-and-ai-assistants)
- [Tax returns](#tax-returns)
- [The connection to ANAF](#the-connection-to-anaf)
- [Your data](#your-data)
- [What leaves the computer](#what-leaves-the-computer)
- [Limits](#limits)
- [Running from source](#running-from-source)
- [Building the Windows installer](#building-the-windows-installer)
- [How the code is laid out](#how-the-code-is-laid-out)
- [Tests](#tests)
- [How you can help](#how-you-can-help)
- [How it is known how it must work](#how-it-is-known-how-it-must-work)
- [Licence](#licence)

## Screens

The company in the pictures is invented. The pictures show the screens as the program draws them; on Windows they stand in its
window. There are more in [docs/screens](docs/screens).

| Purchases, light theme | Purchases, dark theme |
|:---:|:---:|
| ![Purchases on the light theme](docs/screens/main/purchases-light.png) | ![Purchases on the dark theme](docs/screens/main/purchases-dark.png) |
| **The menu, with its keys** | **Trial balance** |
| ![The menu Operații](docs/screens/main/menu.png) | ![Trial balance of March 2026](docs/screens/main/trial-balance.png) |
| **An invoice before printing: the paper stays white** | **Profit by month** |
| ![The print window with an invoice](docs/screens/main/invoice.png) | ![Chart and table of the monthly profit](docs/screens/main/dashboard.png) |
| **Signing in, on both themes** | **About** |
| ![The sign-in window on the light and on the dark theme](docs/screens/main/login.png) | ![The window about LibreConta](docs/screens/main/about.png) |

## What it does

**Accounting.** A chart of 584 accounts, opening balances, simple and compound entries, account sheet, trial balance, general
ledger, journal register and inventory register, closing of a month that can be undone.

**Trade.** Purchases and sales in lei and in foreign currency, transport costs in the price of the goods, delivery notes,
discounts, orders, contracts, cheques, prepaid expenses and deferred income, quick sale, Z reports, labels, partner statements,
documents on paper and by e-mail. The receiving note shows the cost that goes into stock, with customs duty, commission and excise.

**Cash and bank.** Registers in lei and in foreign currency, and import of bank statements: MT940, camt.053, BT, BCR, ING,
Raiffeisen, Revolut, Wise, PayPal, couriers and plain tables. Payment files for banks: pain.001, BT, BCR, BRD, ING, UniCredit.

**Stock.** FIFO, LIFO, average cost and periodic inventory. Warehouses by quantity and value, by total value or at sale price.
Recipes, production, production orders with partial handovers, stock counts, transfers, lots and serial numbers.

**Payroll.** Employees, timesheet, monthly payrolls, every kind of leave, meal tickets and benefits, bonuses, overtime, special
work conditions, retentions, salary calculator (gross, net and cost), directors and collaborators, day labourers, royalties, land
lease, contracts of athletes and of association, the REGES register, certificates.

**Fixed assets.** The classes of HG 2139/2004, depreciation, modernisation, revaluation, scrapping and sale.

**Online sales.** Orders and stock of online shops, payment links, reports of Booking.com, Amazon, Stripe, eMAG, Uber and Bolt,
and receipts for the cash register through FiscalNet, FiscalWire, DxPrint, SuccesM7DRV and Fisco.

**Tax files.** e-Factura, e-Transport, Intrastat, SAF-T (D406), the usual returns and the yearly financial statements. The whole
list is under [Tax returns](#tax-returns).

**And more.** Shareholders and dividends, cars, per diems, work norms, management reports, reminders, numbers and series,
attached files, import and export (CSV, XLSX, XLS, DBF, XML).

**Companies and users.** Separate books for each company. Users have passwords, rights and types (guest, sales, agent), and each
change stays in the log. Who saves a record that somebody else changed meanwhile is asked first. A new user is added in one form:
the password twice, with its rule beside it, and the rights. Each user can turn on a second step at sign-in, with a code from the
phone.

## How far it is

The program is measured against a list of 3,243 functions, in [docs/parity/parity.csv](docs/parity/parity.csv). They were
collected from the manual of an established program and from watching it at work; the documents call it the reference program.

| State | Functions | What it means |
|---|---|---|
| done (`făcut`) | 2,984 | compared with the reference program, or simple enough not to need it |
| done, to be confirmed (`făcut, de confirmat`) | 210 | built after the manual, not compared yet; the column `de_verificat` says what to look at |
| partly done (`făcut în parte`) | 14 | the note says which part is missing |
| not done (`nefăcut`) | 10 | mostly files whose format has no public description |
| not applicable (`fără obiect`) | 25 | services of the maker, rules no longer in force, steps that the program does not need |

A test keeps the table of [README.md](README.md) equal to the list. Where LibreConta differs on purpose,
[docs/observations.md](docs/observations.md) says how and why.

## Installation on Windows

The installer of each version is at https://gitlab.com/LibreConta/libreconta/-/releases. The programs for Linux (x86_64 and aarch64)
and for macOS, not yet tried on a Mac, are not there yet: [installer/unix/build.sh](installer/README.md) builds them. Their steps are
in `CITESTE-MA.txt` in the archive, also in English; the screens open in the browser.

You need Windows 10 or later, 64-bit. No administrator rights are asked for.

1. Take `LibreConta-<version>-instalare.exe` from the [releases](https://gitlab.com/LibreConta/libreconta/-/releases), or
   [build it](#building-the-windows-installer).
2. Compare its checksum with the one in the text of the release or in [release/SHA256SUMS.txt](release/SHA256SUMS.txt): `certutil -hashfile <file> SHA256`.
3. Start it. The installer has no digital signature, so Windows warns about an unknown publisher: "Mai multe informații" (more
   information), then "Rulați oricum" (run anyway).
4. Start LibreConta from the Start menu.

The program is in `%LOCALAPPDATA%\Programs\LibreConta` and the data in `%LOCALAPPDATA%\LibreConta`. Uninstalling keeps the data.

`LibreConta.exe` is one process, which holds both the window and the program. The screens in the window are drawn by WebView2, a
part of Windows 11 and of almost every Windows 10; the Task Manager shows its processes under LibreConta. Where it is missing, the
program says so, offers to install it, and lets you work in the browser until then.

**From the old name.** Up to version 0.1.0 the program had another name. The installer removes the old program and gives the
data folder the new name, with everything in it.

The same things, in short, are in [CITESTE-MA.txt](installer/windows/CITESTE-MA.txt), which comes with the program.

## First steps

1. **Choose the password** of the user ADMIN: at least 8 characters, not only digits.
2. **Bring the companies.** The program asks whether you worked in the program that it takes over from, and takes them over.
   "Nu" (no) starts with a new company.
3. **For a new company**, write the name and the tax code, then the opening balances in "Preluare date contabile", and press
   "Validare". The rest of the menu opens then.
4. **Work.** Records are typed straight into the row of the table. Enter and Tab go to the next field, and a date can be typed as
   `05022026`.
5. **Close the month** from Operații, "Închidere lună".
6. **Back up often:** Administrare, "Întreținere BD".

The moon or sun at the top right changes the theme. The first start takes the theme of the system. Printed pages are the same in
both.

| Key | Opens | Key | Opens |
|---|---|---|---|
| F1 | Help | F7 | Payrolls |
| F3 | Purchases | F8 | Calculator |
| F4 | Sales | F9 | Items |
| F5 | Cash register | F11 | Suppliers |
| F6 | Bank journal | F12 | Customers |

Alt with the underlined letter presses that button or opens that menu. Escape closes the front window.

## Takeover from SAGA C

LibreConta reads the database files of SAGA C 3.0 (Firebird 3) itself, without Firebird and without any export.

- Close the program that you take over from, then choose Administrare, "Preluare din SAGA C". LibreConta finds the usual folder and
  shows the companies in it.
- Taken over: accounts, entries, partners, items, documents with their payments, stock, fixed assets, payrolls and settings.
- Not taken over: the users with their passwords, saved returns other than 300, and the tables that the report of the takeover names.
- At the end the turnover of each account in each month is compared with the old data. If one differs, nothing is taken over.
- The files of SAGA C are only read. You can go on working there and take over again later: the newer data replace the company,
  after a backup.
- The ZIP backups from SAGA C are taken too: one, or a folder of them, from which you choose by date. A backup does not hold
  the name of the company, so the program asks for it.

**From SAGA WEB** (web.sagasoft.ro) there are two ways. With a backup that you download there, the whole history comes over, as
above. With an access key come the partners, items, warehouses, balances and stock at the start of a month, without invoices,
payments and payrolls. LibreConta only reads from SAGA WEB. The guide is in Romanian: [docs/saga-web.md](docs/saga-web.md).

LibreConta is not made, endorsed or supported by SAGA Software SRL, the maker of SAGA C.

## The link to the database of SAGA C

A company that was taken over can stay in the old program too. For each company you choose "Oprit" (off), "Numai citire" (read
only) or "Citire și scriere" (read and write). With the last one, what you do in LibreConta goes into the database of SAGA C. The
program writes into a copy of that database, compares it, and only then puts it in place. The old program must be closed while
LibreConta writes. It writes only into version 3.0.607 of the database of SAGA C, and only with the Firebird engine that the old
program installs. It can also make a backup for the old program to restore. Read the limits before you turn the link on, in
Romanian: [the link to the database of SAGA C](docs/punte-saga.md).

## More computers and a server

The program runs on one computer, and the others use it from the browser. At first it answers only its own computer. An
administrator chooses in Administrare, "Întreținere BD", page "Client-Server": this computer only, the network of the firm, or
also from the internet with HTTPS (the encrypted connection). The program can get the HTTPS certificate itself, for free, from
Let's Encrypt. You can also use a certificate of the firm, or a proxy (a program in front, which does HTTPS). The change counts at
once. The program can also start with the computer. While the network is allowed, it goes on
after you close its window; no new start is needed. The steps for a server are in [docs/server.md](docs/server.md), in Romanian.

> [!CAUTION]
> In the network of the firm, without HTTPS, nothing is encrypted. Who listens there can read passwords and salaries. From the
> internet the program answers only with HTTPS. Do not forward port 7340 from the router.

## API and AI assistants

Other programs work with LibreConta through an API (the interface for programs): an online shop, an ERP or a script. An Admin makes
the keys, and a key can never do more than its user. An AI assistant, such as Claude or Codex, works through MCP (a standard by
which an assistant calls the functions of a program). At first it only reads. Validating, deleting, payments and sending to ANAF
wait for a person. No key opens the settings of the program. See [docs/api.md](docs/api.md), in Romanian and English.

## Tax returns

| Kind | Files |
|---|---|
| Invoices and transport | e-Factura, e-Transport, Intrastat |
| Returns | D100, D101, D107, D112, D177, D205, D300, D301, D390, D392, D394, D398, D700, D710 |
| Audit file | SAF-T D406 |
| Yearly financial statements for 2025 | S1002, S1003 and S1005, with their notes |

The program writes the files and checks them. Only a person decides what is signed and filed, with a certificate of their own: in the
screen "Declarații ANAF" or, as before, in DUKIntegrator, the free program of ANAF, and on ANAF's site.

**"Declarații ANAF"** (menu Diverse, from version 0.6.1) keeps the returns of each company in one place:

- it finds all of them in the folder of the company and, if an Admin chooses one, in a folder where other programs write;
- "Validez și semnez" (check and sign) and "Depun la ANAF" (file) work on several returns at once. Before filing you see the list and say yes;
- after filing it fetches the state and the receipt. The receipt stays in the books of the company, so also in its archives;
- the page "SPV" shows the messages of the taxpayer's mailbox;
- no return goes twice without your knowing. If the connection breaks in the middle, the program says that the filing is unsure;
- the name of the signer is read from the PDF. ANAF checks the signature when it is filed, the program does not.

Signing and filing from the program work on Windows, on the computer that has LibreConta and the token. Windows or the token's own
program asks for the PIN; LibreConta does not see it. In all other cases download the PDF, sign it and file it on ANAF's site, then type
the ID that you got, and the program follows its state. Filing was not tried yet with a real certificate.

**"Generare PDF" opens the editable form of ANAF** (from version 0.6.2), filled with the amounts of the return. The amounts can be
changed there; then press its own button for validation and save it. It needs Adobe Acrobat Reader, for Windows or macOS: other
programs and the browsers do not open these forms. We have not tried them in Adobe Reader yet, only in another program that does not
run the validation.

- The form comes from ANAF at the first use, the one for the period of the return, and is held against a checksum.
- A return with gaps or mistakes opens too. The program lists them first: settle them in the form or in the program.
- What you change in the form does not reach the books. Correct it in the program too, or the two no longer agree.
- A form that you changed and saved is not written over. It stays beside the new one, with "modificat" in its name.
- From another computer you get an archive with two files. Put them in one folder and open the `.xdp` file.
- A form that was validated and saved in its folder appears in "Declarații ANAF". One saved on another computer does not.
- When the form cannot be had (no internet, or an older month), or without Adobe Reader, "Generare XML" is in the message of the program.
- On Linux, phones and tablets there is no Adobe Reader that opens them. There "Generare XML" and the PDF made by DUKIntegrator stay.

The returns 112, 205, 390, 394 and 406 also have "Generare XML", for files with very many lines.

**One button gets DUKIntegrator ready** (from version 0.6.1), at the first "Generare XML" or in Administrare, "Întreținere BD", page "General".
LibreConta then fetches it from ANAF, with a Java for it alone, about 80 MB. There is nothing to install. From then on:

- "Generare XML" checks the return and, when it has no errors or remarks, opens the signing window with it, and the folder in which
  the signed PDF appears;
- the PDF that it makes is final: it cannot be changed any more;
- at most once a day, at a check, new versions are looked for at ANAF. Without internet those that are there are used.

The signing window opens only on the computer of the program, and not when it runs as a service. Otherwise download the file and sign
it on your own computer. If you have DUKIntegrator and Java already, you can choose its folder.

The rates, minimum wages and forms are those of the day on which the program was built, written in Ajutor, "Despre".

## The connection to ANAF

e-Factura and e-Transport go through SPV, the private virtual space of ANAF, the Romanian tax authority. Each office registers its
own application at ANAF, once for all its companies. An assistant of four steps leads you through: the account, the application,
the two codes and the digital certificate. An Admin finds it in Diverse, Altele, "e-Facturi", page "Configurare". Without the
connection, the program writes the files and you upload them in SPV. On a server with HTTPS, the return address is that of the
server: [docs/server.md](docs/server.md#adresa-de-răspuns-pentru-anaf).

## Your data

Everything is in one folder: `%LOCALAPPDATA%\LibreConta` on Windows, or the one that you give with `--data`.

| In the folder | What it is |
|---|---|
| `0001/registre.db` | the books of company 0001, one SQLite file for each company |
| `societati.db` | the list of companies |
| `utilizatori.db` | the users, their rights, and the log of what belongs to no company |
| `salv_bd/` | the backups made by the program |
| `sterse/` | deleted companies; nothing disappears at once |
| `automatizari.db` | the keys for programs and assistants (only their fingerprint), messages to other programs and the list "De aprobat" |
| `retea.json`, `certificat/` | the network settings and the HTTPS certificate |
| `0001/punte.db`, `0001/punte/` | the link, copies of the database of SAGA C and the backups made for the old program |

- **Backups.** Make them from the program. A backup holds the books of one company, not the users or the keys. Do not keep the
  folder in OneDrive, Dropbox or another synchronisation: two computers that write in it can damage the data.
- **A copy made by hand** keeps the automatic sending of e-Factura, the connection to ANAF and the messages to other programs on,
  and can send at its first start. Turn them off before copying. A restored backup, an imported one and a repaired company start
  with the sending off.
- **A new version** brings older data up to date when they are opened, after a backup of them. An older program does not open the
  data of a newer one.
- **Forgotten ADMIN password.** Close the program and run `libreconta-server --data <folder> --parola-noua`. It asks for a new one,
  and the second step of ADMIN is turned off. Who can do this can read the folder too, so protect the Windows account of the
  computer.
- **One program at a time** uses a folder. A second start brings the open window to the front.

## What leaves the computer

Nothing, until somebody asks for it. An administrator turns on the services in the list, except for the exchange rates.

| Service | What is sent |
|---|---|
| SPV of ANAF (e-Factura, e-Transport) | invoices and transport notices; if chosen, new invoices go by themselves |
| VAT payer register of ANAF | the tax codes of partners and a date |
| VIES of the European Commission | the VAT codes of partners in the Union and yours |
| REGES-ONLINE | the contracts of employees and their changes |
| Your SMTP server | the messages that a user sends and the daily e-Factura report |
| Your shop (WooCommerce, PrestaShop, eMAG, MerchantPro) or an address for the stock file | codes, quantities and prices of items; orders come back |
| euPlătesc, Netopia | number, amount and customer of an invoice, for its payment link |
| DPD | the request for the list of delivery slips |
| BNR or the European Central Bank | only the request for the rates |
| ANAF, from "Declarații ANAF" | the returns that you file, after a yes; for state and receipt, the ID and the tax code; for the SPV messages, the tax code |
| ANAF, for its forms and DUKIntegrator, and GitHub, for Java (Eclipse Temurin) | only the request for the files; the returns do not leave |
| SAGA WEB, for a takeover with the access key | the key, the tax code of the company and the period; nothing of the books |
| Let's Encrypt | the name of the server and, if you write it, an e-mail |
| Addresses that an Admin set for messages | what happened: documents, payments, answers of ANAF, closed months |
| An AI assistant that an Admin connected | what it reads; it goes to the company that makes it |

The passwords and keys of these services are in files in the data folder that only the account of the program can read. They are
not in the books, their copies or backups, and the program does not show them again.

A user sends messages only with the right "Poate trimite e-mail". At most 500 bulk messages leave per user and hour, only to
partners with unpaid invoices. Sales imported from the file of another program stay out of the automatic sending of e-Factura,
unless an administrator includes them.

The program does not look for new versions. Watch the place where you got it.

## Limits

**Not proven yet**

- No accountant has checked the program.
- The program was tried on Windows only under Wine 12: there the window opens, receives its messages, saves files and closes, but
  Wine does not show what WebView2 draws. On a real Windows only a few screens have been seen.
- The program for macOS is built on Linux. Nobody has started it on a Mac yet.
- The parts that talk to other services have run only with stand-ins, never with the real ones.
- Nothing was tried at ANAF with a real certificate.
- Let's Encrypt was tried with a test authority on our computer, not with a real domain.
- The MCP server was tried with the official client libraries, not with Claude or Codex.
- The link was tried only on test databases. Nobody has yet used the restore button of SAGA C on a backup made by LibreConta:
  [limits of the link to the database of SAGA C](docs/punte-saga.md#limite).
- The takeover from SAGA WEB was not tried with the real service or with a backup from there, but with a stand-in made after its
  public documentation: [docs/saga-web.md](docs/saga-web.md).
- The tax files of the tests, SAF-T and the financial statements included, pass the validators of ANAF, run without internet. A
  valid file does not prove that the sums are right.
- The bank files, the reports of platforms and the receipts for cash registers follow the public descriptions of the formats. None
  was tried at a bank, with a platform account or with a device.
- The takeover from SAGA C was tried on 15 test databases of version 3.0.607, on a large one made from them (174,116 entries,
  25,518 documents) and on 4,683 copies with one odd value each. No database of a real company and no other version was tried. None
  had orders with variable production, so their takeover was tried only on invented data.

**What does not work**

- Formats without a public description: the cash register programs KFprint (Datecs, Activa), FprWin and ServerTremol (Activa,
  Tremol) and QFiscal (Samsung), the PDF files of Uber, Bolt and Lime, the files of Bolt Food, BlackCab, Bringo, Yango, Tazz and
  Doraly, the service of Libra Bank, the RVS file of Revisal and the barcode of a payment order. One example of such a file is
  enough to add it.
- Return 700 covers the changes kept in the program (VAT period, registration, cancellation, VAT at payment, tax on profit or on
  income), not the other sections of the form.
- LibreConta has no shared application at ANAF and no server of its own in the middle. Each office makes its application.
- The link cannot write while the program of SAGA C is open, and writes no other version than 3.0.607.
- A phone is too small for the screens. A window of at least 1024 x 700 is needed.

## Running from source

You need [Rust](https://rustup.rs) and a C compiler, for SQLite. `rust-toolchain.toml` names the version of Rust, and `rustup`
fetches it. The program is built and tested on Linux; the versions for Windows and macOS are built there too
([installer/README.md](installer/README.md)). A build on macOS or on Windows itself was not tried.

    cargo run --release -- --data ./data

At the first start the program writes an address with a code, `http://127.0.0.1:7340/#cod=…`. Open it and choose the password of
the user ADMIN. After that http://127.0.0.1:7340 is enough.

This is `libreconta-server`, the program for a console. The Windows window is `LibreConta.exe`
(`cargo run --release --bin LibreConta`). On Linux the same command opens the screens in a window without bars, made by Chrome or
Edge.

| Option | What it does |
|---|---|
| `--data <folder>` | the folder with the companies; `data` if missing |
| `--port <port>` | the port on this computer; 7340 if missing |
| `--open` | also opens the screens in the browser |
| `--window` | opens them in a window without bars, made by Edge or Chrome; the program stops with it |
| `--parola-noua` | asks for a new password for ADMIN and stops |
| `--serviciu` | starts with the computer from now on; needs an administrator of the computer |
| `--fara-serviciu` | does not start with the computer any more |
| `--mcp` | connects an AI assistant to the running program |
| `--help` | writes the options |

| Variable | What it does |
|---|---|
| `LIBRECONTA_SETUP_CODE` | the code of the first start, at least 12 characters, for an installation without a console |
| `LIBRECONTA_BROWSER` | the browser that `--window` uses |
| `LIBRECONTA_KEY` | the key of the assistant, for `--mcp` |
| `LIBRECONTA_URL` | the address of the running program, for `--mcp` |

## Building the Windows installer

It is built on Linux, with Docker. Once, for the target and the image:

    rustup target add x86_64-pc-windows-gnu
    docker build -t libreconta-windows installer/windows

Then, at each build:

    installer/windows/run.sh installer/windows/build.sh

The installer, the archive with the source code and their checksums are then in `target/windows`. The same container runs the tests
of the Windows program under Wine:

    installer/windows/run.sh cargo test --workspace --target x86_64-pc-windows-gnu

## How the code is laid out

Code, comments and git messages are in English; screens and documents are in Romanian.

| Folder | What is in it |
|---|---|
| `crates/core` | the rules of the books: entries, stock, payroll, returns, takeover; no network and no screens |
| `crates/core/data` | the tables of the law: rates, minimum wages, charts of accounts, codes |
| `crates/core/src/schema` | the tables of a company and the steps that bring older data up to date |
| `crates/server` | the program: addresses, rights, services on the internet, the window of Windows |
| `crates/server/ui` | the screens: plain JavaScript modules and one style sheet, without a build step |
| `e2e` | the browser test |
| `verify` | what must always be true, with the check of each property and the proof that the check can fail |
| `installer` | how the [releases](installer/README.md) are made: the Windows installer, the archives for Linux and macOS |
| `docs/noutati` | what is new in each version |
| `docs` | list of functions, what was observed, chart of accounts, pictures, guides for [server](docs/server.md) and [API](docs/api.md) |

The core knows nothing about the server. The server is built with [axum](https://github.com/tokio-rs/axum) and answers the screens
with JSON. The data are SQLite, compiled into the program. The window uses [wry and tao](https://github.com/tauri-apps/wry). Money is
counted in whole bani, never in floating point.

## Tests

    cargo test --workspace
    cargo clippy --workspace --all-targets

There are almost 1,500 tests. `verify/check.sh core` (or `stock`, `recorded`, `rights`, `browser`, `theme`) runs one group, with its
test programs in parallel, which is faster.

**Recorded sessions.** `crates/core/tests/*_replica.rs` repeat real sessions of the reference program and compare balances, entries,
VAT journals, return 300, unpaid amounts, markup, stock and salaries with what it gave.

**The browser test.** It needs Node.js, a Chromium and the program started on an empty data folder. In one terminal:

    LIBRECONTA_SETUP_CODE=cod-pentru-test cargo run -- --data /tmp/date-de-test

In another:

    cd e2e && npm ci && npx playwright-core install chromium && cd ..
    LIBRECONTA_URL=http://127.0.0.1:7340 node e2e/ui.mjs

`PARTS=sales,theme` runs only these parts of the 56, and `SHOTS=<folder>` saves pictures.

The part `saga-web` needs a stand-in of SAGA WEB, which the test opens. Start both the program and the test with
`LIBRECONTA_SAGA_WEB_PROBA=http://127.0.0.1:7341`, or the part is left out. The program must be a trial
build (`cargo run`): only that one listens to this address.

**Properties.** `verify/ledger.tsv` has 28 statements that must always be true, for example "after a takeover, each account has the
same balance as in the old data", each with the code that it covers.

**The takeover.** `saga_sample.rs` tries it on a small company of our own. The tests of `saga_takeover.rs` need databases
of SAGA C, which are not in this repository, so they are skipped. With a folder that has one folder for each moment,
each with `config.fdb` and `0001.fdb`:

    SAGA_DB_DIR=<folder> cargo test -p libreconta-core --test saga_takeover -- --include-ignored

**Tax files.** With `FISCAL_XML_DIR=<folder>` the tests also write their tax files there, so that the validators of ANAF can check
them. The validators are not part of this repository. The check of the SAF-T schema needs `xmllint`; without it the test says so and
goes on. `SEEDS=<number>` makes the random tests of stock and VAT longer.

## How you can help

What helps most now is not code:

- an accountant who works in it for a month, beside another program, and says what is wrong;
- a try on a real Windows 10 or 11;
- a connection to ANAF with a real certificate, and what was seen at each step;
- somebody with a licence of SAGA C: restoring a backup made by LibreConta;
- somebody who works in SAGA WEB: a takeover with a backup from there and one with the access key;
- examples of files from "What does not work", without real names and sums.

For code there are a few rules, and most have tests:

- `unsafe` is forbidden, and clippy warnings are errors.
- Data made with one version must always open. The files in `crates/core/src/schema` of a released version do not change; a change
  of the tables is a new step in `crates/core/src/versions.rs`.
- The recorded figures in `crates/core/tests/data/reference-*` are never changed to make a test pass.
- A new address of the server needs its rights in `crates/server/src/api/access.rs` and a line in `security_tests.rs`.
- A new file in `crates/server/ui` is added to the list in `crates/server/src/api.rs`.
- A function that is done, or that differs on purpose, is written in `docs/parity/parity.csv` or in `docs/observations.md`.

## How it is known how it must work

Sources: the public user manual, the law, the files published by ANAF, and running the reference program while watching what it
does. The limit is Romanian Law 8/1996 on copyright:

- Article 78 (2) allows the lawful user to analyse, study and test a program while installing, displaying and running it.
- Articles 79 and 80 allow translating its code (decompiling, disassembling) only for interoperability, and the results cannot be
  used for anything else. So nobody decompiles or disassembles it for this project.

The takeover reads the tables with the data of the user from the Firebird 3 file, whose structure is public, with the source of
Firebird. It does not read the procedures and triggers in the same file and needs no password.

Menus, fields, their order and the keys are named and placed as in the reference program, so that its users recognize them. The
drawings, pictures and report layouts are made for this program, and the manual of the reference program is not in this repository.

## Licence

LibreConta is free software, under the GNU Affero General Public License, version 3 or later. The whole text is in
[LICENSE](LICENSE). It comes without any warranty. If you pass the program on, or let others use a changed version over a network,
give them its source code too.

It contains the [Selawik](https://github.com/microsoft/Selawik) fonts (SIL Open Font License 1.1,
[the text](crates/server/ui/fonts/LICENSE.txt)). The Windows version also has `WebView2Loader.dll` from Microsoft
([its licence](installer/windows/WebView2-LICENSE.txt)), and the installer puts the licences of all libraries beside the program, in
`LICENTE-BIBLIOTECI.txt`.
