//! Taking companies over from databases that SAGA C 3.0 wrote. The databases hold only typed
//! test data, but they are files of the other program, so they are not in this repository and
//! the tests that need them are ignored. `--include-ignored` runs them; without databases they
//! fail. `SAGA_DB_DIR` names their folder: one folder for each moment, with `config.fdb` and
//! `0001.fdb`, `0002.fdb` in it. `saga_sample.rs` tests the takeover without them.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use libreconta_core::company::Companies;
use libreconta_core::document::{Direction, DocumentFilter};
use libreconta_core::firebird::{Database, Value};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::period::Month;
use libreconta_core::report::{Level, TrialBalanceOptions};
use libreconta_core::saga::{Report, archive};

/// The kind of a page that holds records, in the first byte of the page.
const DATA_PAGE: u8 = 5;

fn admin() -> Actor {
    Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: true,
    }
}

fn databases() -> Vec<PathBuf> {
    let folder = std::env::var("SAGA_DB_DIR").map_or_else(
        |_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../saga-reference/db"),
        PathBuf::from,
    );
    let entries = fs::read_dir(&folder).into_iter().flatten().flatten();
    let mut found: Vec<PathBuf> = entries.map(|e| e.path()).collect();
    found.retain(|p| p.join("config.fdb").is_file());
    found.sort();
    assert!(
        !found.is_empty(),
        "no databases of SAGA C in {}: set SAGA_DB_DIR",
        folder.display()
    );
    found
}

/// The files of one moment, laid out as SAGA C keeps them.
fn laid_out(moment: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    fs::copy(moment.join("config.fdb"), to.join("config.fdb")).unwrap();
    for number in 1..=9 {
        let code = format!("{number:04}");
        let file = moment.join(format!("{code}.fdb"));
        if file.is_file() {
            fs::create_dir(to.join(&code)).unwrap();
            fs::copy(&file, to.join(&code).join("cont_baza.fdb")).unwrap();
        }
    }
}

struct Taken {
    moment: String,
    file: PathBuf,
    report: Report,
    ledger: Ledger,
    _folder: tempfile::TempDir,
}

/// Every company of every moment, taken over.
fn all() -> Vec<Taken> {
    let mut taken = Vec::new();
    for moment in databases() {
        let name = moment.file_name().unwrap().to_string_lossy().into_owned();
        let saga = tempfile::tempdir().unwrap();
        laid_out(&moment, &saga.path().join("SAGA C.3.0"));
        let here = tempfile::tempdir().unwrap();
        let mut companies = Companies::open(here.path()).unwrap();
        for found in companies
            .saga_companies(&saga.path().join("SAGA C.3.0"))
            .unwrap()
        {
            let before = fs::read(&found.file).unwrap();
            let report = companies.take_from_saga(&admin(), &found, None).unwrap();
            assert!(before == fs::read(&found.file).unwrap(), "{name} changed");
            let copy = tempfile::tempdir().unwrap();
            let file = copy.path().join("registre.db");
            fs::copy(here.path().join(&report.code).join("registre.db"), &file).unwrap();
            taken.push(Taken {
                moment: format!("{name}/{}", found.code),
                file: moment.join(format!("{}.fdb", found.code)),
                ledger: Ledger::open(&file).unwrap(),
                report,
                _folder: copy,
            });
        }
    }
    assert!(!taken.is_empty(), "no company in the databases of SAGA C");
    taken
}

/// The rows of a table with the values by column.
fn rows(file: &Path, table: &str) -> Vec<BTreeMap<String, Value>> {
    let db = Database::open(file).unwrap();
    let mut rows = Vec::new();
    if let Some(table) = db.table(table) {
        db.rows(table, &mut |row| {
            let named = table.columns.iter();
            rows.push(
                named
                    .map(|(name, at)| (name.clone(), row.values[*at].clone()))
                    .collect(),
            );
            Ok(())
        })
        .unwrap();
    }
    rows
}

fn number(value: &Value, places: i8) -> i64 {
    match value {
        Value::Number(n, scale) => {
            let shift = i32::from(*scale + places);
            if shift >= 0 {
                n * 10_i64.pow(shift.unsigned_abs())
            } else {
                n / 10_i64.pow(shift.unsigned_abs())
            }
        }
        _ => 0,
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::Text(t) => t.trim().to_owned(),
        _ => String::new(),
    }
}

#[test]
#[ignore = "needs SAGA_DB_DIR, databases of SAGA C"]
fn every_company_comes_over_whole() {
    for taken in all() {
        let (moment, report) = (&taken.moment, &taken.report);
        let left: Vec<&str> = report.left.iter().map(|r| r.what.as_str()).collect();
        // The cheque of this one has no entry in the old books either.
        let cheque =
            "cecuri sau bilete la ordin fără articol contabil (partener 00001, scadent 20.01.2027)";
        let expected: &[&str] = if moment == "year-1/0001" {
            &[cheque]
        } else {
            &[]
        };
        assert_eq!(left, expected, "{moment}");
        // The two sessions that typed an asset without its purchase, as SAGA C shows too.
        let expected = usize::from(["asset-2/0002", "tools-1/0001"].contains(&moment.as_str()));
        assert_eq!(report.found.len(), expected, "{moment}: {:?}", report.found);
        assert_eq!(report.debit, report.credit, "{moment}");
        assert!(report.entries > 0, "{moment}");
    }
}

#[test]
fn a_folder_that_is_not_there_is_said_plainly() {
    let here = tempfile::tempdir().unwrap();
    let companies = Companies::open(here.path()).unwrap();
    for (place, message) in [
        (here.path().join("lipsește"), "Dosarul nu există"),
        (here.path().to_owned(), "nu este nicio societate SAGA C"),
    ] {
        let said = companies.saga_companies(&place);
        let said = said.map(|found| found.len()).unwrap_err().to_string();
        assert!(said.contains(message), "{said}");
    }
}

/// Sums the old rows again here, so that a mistake of the program's own check shows.
#[test]
#[ignore = "needs SAGA_DB_DIR, databases of SAGA C"]
fn balances_are_those_of_the_old_books() {
    for taken in all() {
        let mut old: BTreeMap<String, i64> = BTreeMap::new();
        for row in rows(&taken.file, "REGISTRU") {
            if number(&row["ID_NOTA"], 0) < 0 {
                continue;
            }
            let amount = number(&row["SUMA"], 2);
            for (column, sign) in [("CONT_D", 1), ("CONT_C", -1)] {
                let account = text(&row[column]);
                if !matches!(account.as_str(), "" | "%") {
                    *old.entry(account).or_default() += sign * amount;
                }
            }
        }
        for row in rows(&taken.file, "CONTURI") {
            let opening = number(&row["DEB_PREC"], 2) - number(&row["CRED_PREC"], 2);
            if opening != 0 {
                *old.entry(text(&row["CONT"])).or_default() += opening;
            }
        }
        old.retain(|_, balance| *balance != 0);
        let mut new: BTreeMap<String, i64> = BTreeMap::new();
        let ledger = &taken.ledger;
        for line in ledger.opening().unwrap() {
            *new.entry(line.account.to_string()).or_default() +=
                (line.prior.debit - line.prior.credit).bani();
        }
        for entry in ledger
            .entries("2000-01-01".parse().unwrap(), "2100-01-01".parse().unwrap())
            .unwrap()
        {
            *new.entry(entry.debit.to_string()).or_default() += entry.amount.bani();
            *new.entry(entry.credit.to_string()).or_default() -= entry.amount.bani();
        }
        new.retain(|_, balance| *balance != 0);
        assert_eq!(old, new, "{}", taken.moment);
    }
}

/// The lei of an entry in currency are its amount at its rate, and so for a document.
#[test]
#[ignore = "needs SAGA_DB_DIR, databases of SAGA C"]
fn rates_fit_the_amounts() {
    let mut compared = 0;
    for taken in all() {
        let ledger = &taken.ledger;
        let from = NaiveDate::from_ymd_opt(2000, 1, 1).unwrap();
        let to = NaiveDate::from_ymd_opt(2100, 1, 1).unwrap();
        for direction in [Direction::In, Direction::Out] {
            for doc in ledger
                .fx_documents(direction, &DocumentFilter::default())
                .unwrap()
            {
                let rate: f64 = doc.reception_rate.to_string().parse().unwrap();
                let lei: f64 = doc.document.value.to_string().parse().unwrap();
                let foreign: f64 = doc.value_fx.to_string().parse().unwrap();
                assert!(
                    (lei - foreign * rate).abs() < 0.02,
                    "{}: {lei} {foreign} {rate}",
                    taken.moment
                );
                compared += 1;
            }
        }
        let entries = ledger.entries(from, to).unwrap();
        let currencies = ledger.entry_currencies(from, to).unwrap();
        for entry in entries {
            let Some(fx) = currencies.get(&entry.id) else {
                continue;
            };
            let rate: f64 = fx.rate.to_string().parse().unwrap();
            let lei: f64 = entry.amount.to_string().parse().unwrap();
            let foreign: f64 = fx.amount.to_string().parse().unwrap();
            assert!(
                (lei.abs() - foreign.abs() * rate).abs() < 0.02,
                "{}: {}",
                taken.moment,
                entry.document
            );
            compared += 1;
        }
    }
    assert!(compared > 30, "{compared}");
}

/// The return 300 that SAGA C saved for a month and the one that comes out of the new books.
#[test]
#[ignore = "needs SAGA_DB_DIR, databases of SAGA C"]
fn return_300_is_the_one_saga_c_saved() {
    let mut compared = 0;
    for taken in all() {
        let mut saved: BTreeMap<(i64, i64), BTreeMap<String, (i64, i64)>> = BTreeMap::new();
        for row in rows(&taken.file, "D300") {
            let amounts = (number(&row["VALOARE"], 0), number(&row["TVA"], 0));
            if amounts != (0, 0) {
                saved
                    .entry((number(&row["an"], 0), number(&row["LUNA"], 0)))
                    .or_default()
                    .insert(text(&row["RAND"]), amounts);
            }
        }
        for ((year, month), old) in saved {
            let period: Month = format!("{year}-{month:02}").parse().unwrap();
            // In an open month documents were typed after the return was saved.
            if period >= taken.ledger.current_month().unwrap() {
                continue;
            }
            let new = taken.ledger.return_300(period).unwrap();
            for (label, amounts) in &old {
                let Some(row) = new.rows.iter().find(|r| r.row == *label) else {
                    continue;
                };
                compared += 1;
                let here = (row.base.unwrap_or(0), row.vat.unwrap_or(0));
                assert_eq!(
                    *amounts, here,
                    "{} {year}-{month} rd. {label}",
                    taken.moment
                );
            }
        }
    }
    assert!(compared > 50, "{compared}");
}

#[test]
#[ignore = "needs SAGA_DB_DIR, databases of SAGA C"]
fn a_planted_difference_is_refused_and_leaves_nothing() {
    let moments = databases();
    let saga = tempfile::tempdir().unwrap();
    laid_out(&moments[0], &saga.path().join("saga"));
    let file = saga.path().join("saga/0001/cont_baza.fdb");
    let here = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(here.path()).unwrap();
    let place = saga.path().join("saga");

    // Half of the file.
    let whole = fs::read(&file).unwrap();
    fs::write(&file, &whole[..whole.len() / 2]).unwrap();
    let found = companies.saga_companies(&place).unwrap();
    assert!(companies.take_from_saga(&admin(), &found[0], None).is_err());
    // Another kind of file.
    fs::write(&file, vec![7_u8; 100_000]).unwrap();
    let found = companies.saga_companies(&place).unwrap();
    assert!(found[0].problem.is_some());
    assert!(companies.take_from_saga(&admin(), &found[0], None).is_err());

    // A file that opens well, with one damaged page of the journal: the takeover has begun
    // when it is found.
    let page = usize::from(u16::from_le_bytes([whole[16], whole[17]]));
    let journal = {
        fs::write(&file, &whole).unwrap();
        Database::open(&file).unwrap().table("REGISTRU").unwrap().id
    };
    let data: Vec<usize> = (0..whole.len() / page)
        .filter(|at| {
            let head = &whole[at * page..at * page + 24];
            head[0] == DATA_PAGE && u16::from_le_bytes([head[20], head[21]]) == journal
        })
        .collect();
    let mut halfway = 0;
    for at in data {
        let mut damaged = whole.clone();
        damaged[at * page + 24..(at + 1) * page].fill(0xff);
        fs::write(&file, &damaged).unwrap();
        let found = companies.saga_companies(&place).unwrap();
        if found[0].problem.is_none() {
            assert!(
                companies.take_from_saga(&admin(), &found[0], None).is_err(),
                "a damaged page was taken over"
            );
            halfway += 1;
        }
    }
    assert!(halfway > 0, "no takeover failed on its way");

    assert!(companies.list().unwrap().is_empty());
    let left: Vec<_> = fs::read_dir(here.path())
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_dir())
        .collect();
    assert!(left.is_empty(), "{left:?}");

    // And the whole file goes in after that, twice, as two companies.
    fs::write(&file, &whole).unwrap();
    let found = companies.saga_companies(&place).unwrap();
    let first = companies.take_from_saga(&admin(), &found[0], None).unwrap();
    let again = companies.saga_companies(&place).unwrap();
    assert_eq!(again[0].here.as_deref(), Some(first.code.as_str()));
    let careful = Actor {
        confirmed: false,
        ..admin()
    };
    assert!(companies.take_from_saga(&careful, &again[0], None).is_err());
    let second = companies.take_from_saga(&admin(), &again[0], None).unwrap();
    assert_ne!(first.code, second.code);
    assert_eq!(first.debit, second.debit);

    // The third one takes the place of the first: what was typed there stays in an archive.
    let made = companies.get(&first.code).unwrap();
    assert_eq!(made.origin, found[0].file.display().to_string());
    let entries = |companies: &Companies| {
        let ledger = companies.ledger(&first.code).unwrap();
        ledger
            .entries("2020-01-01".parse().unwrap(), "2030-12-31".parse().unwrap())
            .unwrap()
            .len()
    };
    let before = entries(&companies);
    companies
        .ledger(&first.code)
        .unwrap()
        .note(&admin(), "de mână", "aici")
        .unwrap();
    let archives = companies.archives(&first.code).unwrap().len();
    let code = Some(first.code.as_str());
    let refused = companies.take_from_saga(&careful, &again[0], code);
    assert!(
        refused
            .unwrap_err()
            .to_string()
            .contains("vor fi înlocuite")
    );
    let third = companies.take_from_saga(&admin(), &again[0], code).unwrap();
    assert_eq!((&third.code, third.debit), (&first.code, first.debit));
    assert_eq!(entries(&companies), before);
    let kept = companies.archives(&first.code).unwrap();
    assert_eq!(kept.len(), archives + 1);
    assert!(kept[0].name.starts_with("inainte-de-preluare-"));
    assert_eq!(companies.list().unwrap().len(), 2);
}

/// What SAGA C itself showed and exported, and not what its file holds.
const JANUARY: &str = include_str!("data/reference-balances.tsv");
const FEBRUARY: &str = include_str!("data/reference-february.tsv");

fn trial_balance(
    ledger: &Ledger,
    from: &str,
    to: &str,
    options: &TrialBalanceOptions,
) -> Vec<String> {
    let balance = ledger
        .trial_balance(from.parse().unwrap(), to.parse().unwrap(), options)
        .unwrap();
    let rows = balance.rows.iter().map(|row| {
        let c = &row.columns;
        let pairs = [
            c.initial, c.opening, c.prior, c.current, c.year, c.total, c.closing,
        ];
        let mut fields = vec![row.account.clone(), row.function.code().to_owned()];
        fields.extend(
            pairs
                .iter()
                .flat_map(|p| [p.debit.to_string(), p.credit.to_string()]),
        );
        fields.join("\t")
    });
    rows.collect()
}

#[test]
#[ignore = "needs SAGA_DB_DIR, databases of SAGA C"]
fn trial_balances_are_those_that_saga_c_exported() {
    let january: Vec<&str> = JANUARY
        .lines()
        .filter_map(|l| l.strip_prefix("2026-01\t"))
        .collect();
    let february: Vec<&str> = FEBRUARY.lines().filter(|l| !l.starts_with('#')).collect();
    let (mut compared, mut second) = (0, 0);
    for taken in all().iter().filter(|t| t.moment.ends_with("/0001")) {
        let options = TrialBalanceOptions::default();
        let own = trial_balance(&taken.ledger, "2026-01-01", "2026-01-31", &options);
        assert_eq!(own, january, "{} in January", taken.moment);
        compared += 1;
        if taken.moment.starts_with("march-2") {
            // This one was exported with the analytic accounts.
            let options = TrialBalanceOptions {
                level: Level::Analytic,
                ..options
            };
            let own = trial_balance(&taken.ledger, "2026-02-01", "2026-02-28", &options);
            assert_eq!(own, february, "{} in February", taken.moment);
            second += 1;
        }
    }
    assert!(compared >= 10 && second == 1, "{compared} and {second}");
}

/// The last balance of every company of every moment, exported from SAGA C 3.0.607 by hand, with
/// its analytic accounts: `data/reference-exports/MOMENT-COMPANY-MONTH.tsv`. Do not change them.
#[test]
#[ignore = "needs SAGA_DB_DIR, databases of SAGA C"]
fn the_last_balance_of_every_company_is_the_one_saga_c_exported() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/reference-exports");
    let mut files: Vec<PathBuf> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    let all = all();
    let mut with_export = BTreeMap::new();
    for file in &files {
        let name = file.file_stem().unwrap().to_string_lossy().into_owned();
        let (rest, month) = name.split_at(name.len() - "2026-01".len());
        let (moment, code) = rest.trim_end_matches('-').rsplit_once('-').unwrap();
        let moment = format!("{moment}/{code}");
        let taken = all.iter().find(|t| t.moment == moment).unwrap();
        let month: Month = month.parse().unwrap();
        let options = TrialBalanceOptions {
            level: Level::Analytic,
            ..TrialBalanceOptions::default()
        };
        let own: BTreeMap<String, String> = taken
            .ledger
            .trial_balance(month.first_day(), month.last_day(), &options)
            .unwrap()
            .rows
            .iter()
            .map(|row| {
                let c = &row.columns;
                let pairs = [c.initial, c.prior, c.current, c.total, c.closing];
                let sums = pairs
                    .iter()
                    .flat_map(|p| [p.debit.to_string(), p.credit.to_string()]);
                (row.account.clone(), sums.collect::<Vec<_>>().join("\t"))
            })
            .collect();
        let text = fs::read_to_string(file).unwrap();
        let theirs: BTreeMap<String, String> = text
            .lines()
            .skip(1)
            .map(|line| {
                let fields: Vec<&str> = line.split('\t').collect();
                (fields[0].to_owned(), fields[3..].join("\t"))
            })
            .collect();
        assert!(theirs.len() > 2, "{name}");
        assert_eq!(own, theirs, "{name}");
        *with_export.entry(moment).or_insert(0) += theirs.len();
    }
    let without: Vec<&String> = all
        .iter()
        .map(|t| &t.moment)
        .filter(|m| !with_export.contains_key(*m))
        .collect();
    assert!(without.is_empty(), "no export of {without:?}");
}

/// One amount of the journal changed in the file itself, 1210.00 to 1210.01: the parts of the
/// compound entry no longer make up its head.
#[test]
#[ignore = "needs SAGA_DB_DIR, databases of SAGA C"]
fn one_changed_amount_is_refused_and_its_account_named() {
    let moments = databases();
    let saga = tempfile::tempdir().unwrap();
    let place = saga.path().join("saga");
    laid_out(&moments[0], &place);
    let file = place.join("0001/cont_baza.fdb");
    let whole = fs::read(&file).unwrap();
    let journal = Database::open(&file).unwrap().table("REGISTRU").unwrap().id;
    let page = usize::from(u16::from_le_bytes([whole[16], whole[17]]));
    let amount = &121_000_i32.to_le_bytes()[..3];
    let mut named = 0;
    for at in 0..whole.len() / page {
        let own = &whole[at * page..(at + 1) * page];
        if own[0] != DATA_PAGE || u16::from_le_bytes([own[20], own[21]]) != journal {
            continue;
        }
        for found in own.windows(3).enumerate().filter(|(_, w)| *w == amount) {
            let mut changed = whole.clone();
            changed[at * page + found.0] += 1;
            fs::write(&file, &changed).unwrap();
            let here = tempfile::tempdir().unwrap();
            let mut companies = Companies::open(here.path()).unwrap();
            let listed = companies.saga_companies(&place).unwrap();
            let said = companies.take_from_saga(&admin(), &listed[0], None);
            let said = said.map(|r| r.code).unwrap_err().to_string();
            assert!(companies.list().unwrap().is_empty());
            let amounts = ["1210.01", "1260.01"];
            if said.contains("Contul 401 ") && amounts.iter().any(|a| said.contains(a)) {
                named += 1;
            }
        }
    }
    assert!(named > 0, "the changed account was not named");
}

/// The backups that SAGA C 3.0.607 itself made, one for each kind of company, against the same
/// companies taken from the folder of the program.
#[test]
#[ignore = "needs the databases of SAGA C"]
fn real_backups_give_the_same_books_as_the_folder() {
    let root = PathBuf::from(std::env::var("SAGA_DB_DIR").unwrap());
    let backups = archive::list(&root.join("../backups"));
    assert!(backups.len() >= 6, "{}", backups.len());
    let whole = all();
    for backup in backups {
        let here = tempfile::tempdir().unwrap();
        let mut companies = Companies::open(here.path()).unwrap();
        let mut found = companies.saga_companies(&backup.file).unwrap().remove(0);
        found.name = "Proba SRL".to_owned();
        let report = companies.take_from_saga(&admin(), &found, None).unwrap();
        // The folder of the backup says from which moment of the test company it is.
        let Some(live) = whole
            .iter()
            .find(|t| t.moment == format!("{}/0001", backup.company))
        else {
            continue;
        };
        assert_eq!(report.differs, live.report.differs, "{}", backup.company);
        assert_eq!(
            (
                report.accounts,
                report.debit,
                report.documents,
                report.stock
            ),
            (
                live.report.accounts,
                live.report.debit,
                live.report.documents,
                live.report.stock
            ),
            "{}",
            backup.company
        );
    }
}
