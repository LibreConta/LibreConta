//! What these books make of the databases of SAGA C is held against the rows that SAGA itself
//! wrote. The databases are not part of the program: without `SAGA_DB_DIR` there is nothing
//! to compare.
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use super::rows::{Cell, Maker, Own, Row, Unit};
use super::*;
use crate::firebird::Value;

const TABLES: [&str; 36] = [
    "INTRD",
    "INTRD_DET",
    "EXPORT",
    "EXPORT_DET",
    "INTRARI_ASOC",
    "NOTE_FACTURI_VAL",
    "HISTDOWN",
    "PRED_DET",
    "INVENTAR",
    "INV_DET",
    "INCHIDERI",
    "CONTURI",
    "FURNIZORI",
    "CLIENTI",
    "GESTIUNI",
    "GESTIUNI_GV",
    "ARTICOLE",
    "INTRARI",
    "INTR_DET",
    "IESIRI",
    "IES_DET",
    "FACT_AVIZ",
    "REGISTRU",
    "MISCARI",
    "NOTE_FACTURI",
    "TRANSFERURI",
    "TRAN_DET",
    "BONURI",
    "BON_DET",
    "PV_PV",
    "CASARE",
    "CASARE_DET",
    "PVR",
    "CV_AVANS",
    "ART_ANTE",
    "INCH_CV",
];

/// The value of a cell as text that both sides write the same.
fn shown(cell: &Cell, numbers: &HashMap<Own, i64>) -> String {
    match cell {
        Cell::Null => String::new(),
        Cell::Text(text) => folded(text),
        Cell::Number(units, places) => plain(i128::from(*units), i32::from(*places)),
        Cell::Day(day) => day.to_string(),
        Cell::Of(own) => numbers
            .get(own)
            .map_or(format!("?{own:?}"), ToString::to_string),
    }
}

fn plain(units: i128, places: i32) -> String {
    if units == 0 {
        return String::new();
    }
    let (mut units, mut places) = (units, places);
    while places > 0 && units % 10 == 0 {
        units /= 10;
        places -= 1;
    }
    while places < 0 {
        units *= 10;
        places += 1;
    }
    if places == 0 {
        units.to_string()
    } else {
        format!("{units}e-{places}")
    }
}

fn folded(text: &str) -> String {
    text.trim()
        .to_uppercase()
        .chars()
        .map(|c| match c {
            'Ă' | 'Â' => 'A',
            'Î' => 'I',
            'Ș' | 'Ş' => 'S',
            'Ț' | 'Ţ' => 'T',
            c => c,
        })
        .collect()
}

fn theirs(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Text(text) => folded(text),
        Value::Number(n, scale) => plain(i128::from(*n), -i32::from(*scale)),
        Value::Real(r) => plain((r * 10_000.0).round() as i128, 4),
        Value::Date(day) => day.to_string(),
        Value::Moment(m) => m.date().to_string(),
        Value::Bool(on) => u8::from(*on).to_string(),
        other => format!("{other:?}"),
    }
}

fn numbers_of(units: &[Unit], numbers: &Numbers) -> HashMap<Own, i64> {
    let mut all = HashMap::new();
    all.insert(
        rows::rows_books::opening_own(),
        rows::rows_books::OPENING_NOTE,
    );
    for (kind, map) in numbers.by_kind() {
        for (own, theirs) in map {
            all.insert(Own::of(kind, *own), *theirs);
        }
    }
    for unit in units {
        if let Some(note) = unit.entries.first().and_then(|e| numbers.entries.get(e)) {
            all.entry(unit.own.clone()).or_insert(*note);
        }
    }
    all
}

type Plain = BTreeMap<String, String>;

fn found_in(file: &Path) -> Found {
    Found {
        code: "0001".into(),
        name: "Probă SRL".into(),
        tax_code: String::new(),
        file: file.to_owned(),
        origin: file.to_owned(),
        size: 0,
        here: None,
        taken: None,
        problem: None,
        nameless: false,
    }
}

fn admin() -> Actor {
    Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: true,
    }
}

fn compare(file: &Path, seen: &mut BTreeMap<(String, String), (usize, usize, usize, String)>) {
    let folder = tempfile::tempdir().unwrap();
    let companies = Companies::open(folder.path()).unwrap();
    let source = Source::open(file).unwrap();
    let found = found_in(file);
    let work = folder.path().join("w");
    std::fs::create_dir(&work).unwrap();
    let admin = Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: true,
    };
    let (_, _, numbers) = companies.fill(&admin, &source, &found, &work).unwrap();
    let ledger = Ledger::open(&work.join(LEDGER_FILE)).unwrap();
    let left = not_carried(&ledger);
    assert!(left.is_empty(), "{}: {left:?}", file.display());
    let mut maker = Maker::new(&ledger).unwrap();
    let units = maker.units().unwrap();
    let numbers = numbers_of(&units, &numbers);
    for table in TABLES {
        let mut own: Vec<Plain> = units
            .iter()
            .flat_map(|u| &u.rows)
            .filter(|r: &&Row| r.table == table)
            .map(|r| {
                r.cells
                    .iter()
                    .chain(&r.first)
                    .map(|(n, c)| ((*n).to_owned(), shown(c, &numbers)))
                    .collect()
            })
            .collect();
        let mut old: Vec<Plain> = Vec::new();
        source
            .read(table, |r| {
                old.push(
                    r.all()
                        .iter()
                        .map(|(n, v)| (n.clone(), theirs(v)))
                        .collect(),
                );
                Ok(())
            })
            .unwrap();
        let key = |row: &Plain| -> Vec<String> {
            let columns: &[&str] = match table {
                "REGISTRU" => &["ID_NOTA", "CONT_D", "CONT_C", "SUMA", "EXPLICATIE"],
                "NOTE_FACTURI" | "NOTE_FACTURI_VAL" => &["ID_NOTA", "ID_FACTURA"],
                "FACT_AVIZ" => &["ID_FACTURA"],
                "CONTURI" => &["CONT"],
                "INTRARI" | "INTRD" | "INTRARI_ASOC" => &["ID_INTRARE"],
                "IESIRI" | "EXPORT" => &["ID_IESIRE"],
                "MISCARI" => &["ID", "COD_ART", "GESTIUNE", "CANTITATE"],
                "HISTDOWN" => &["ID_NEW", "COD_ART", "GESTIUNE", "ID_DESC"],
                "TRANSFERURI" | "BONURI" | "PRED_DET" | "INVENTAR" | "PV_PV" | "CASARE" | "PVR"
                | "CV_AVANS" => &["ID"],
                "ART_ANTE" => &["COD_ART", "OPERATIE"],
                "INCH_CV" => &["an", "LUNA", "CONT"],
                "INV_DET" => &["ID", "COD"],
                "INCHIDERI" => &["AN_I", "LUNA_I"],
                "TRAN_DET" | "BON_DET" | "INTR_DET" | "IES_DET" | "CASARE_DET" | "INTRD_DET"
                | "EXPORT_DET" => &["ID_U"],
                _ => &["COD"],
            };
            columns
                .iter()
                .map(|c| row.get(*c).cloned().unwrap_or_default())
                .collect()
        };
        own.sort_by_key(key);
        old.sort_by_key(key);
        if table == "INCH_CV" {
            // Accounts of entries that came after the tax was booked.
            own.retain(|r| r["LUNA"] != "3" || old.iter().any(|o| key(o) == key(r)));
        }
        let counts = seen
            .entry((table.to_owned(), "(rows)".to_owned()))
            .or_default();
        counts.0 += own.len();
        counts.1 += old.len();
        let mut rest = old.clone();
        let mut pairs = Vec::new();
        for mine in &own {
            match rest.iter().position(|r| key(r) == key(mine)) {
                Some(at) => pairs.push((mine.clone(), rest.remove(at))),
                None => {
                    counts.2 += 1;
                    if counts.3.len() < 900 {
                        counts
                            .3
                            .push_str(&format!("\n     only here {:?}", key(mine)));
                    }
                }
            }
        }
        for his in &rest {
            if counts.3.len() < 1800 {
                counts
                    .3
                    .push_str(&format!("\n     only there {:?}", key(his)));
            }
        }
        for (mine, his) in &pairs {
            for column in mine
                .keys()
                .chain(his.keys())
                .collect::<std::collections::BTreeSet<_>>()
            {
                if column == "PK" {
                    continue;
                }
                let (a, b) = (
                    mine.get(column).cloned().unwrap_or_default(),
                    his.get(column).cloned().unwrap_or_default(),
                );
                if a.is_empty() && b.is_empty() {
                    continue;
                }
                let counts = seen.entry((table.to_owned(), column.clone())).or_default();
                if a == b {
                    counts.0 += 1;
                } else {
                    if mine.contains_key(column) {
                        counts.1 += 1;
                    } else {
                        counts.2 += 1;
                    }
                    if counts.3.len() < 300 {
                        counts.3.push_str(&format!(
                            " [{a}|{b} @{}]",
                            key(his)
                                .iter()
                                .filter(|k| !k.is_empty())
                                .take(2)
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(",")
                        ));
                    }
                }
            }
        }
    }
}

/// Columns that may differ, and why nothing is lost by it.
const MAY_DIFFER: [(&str, &str); 28] = [
    // Ours, for the seal of the document.
    ("INTRARI", "DATORAT"),
    ("IESIRI", "DATORAT"),
    ("INTRARI_ASOC", "DATORAT"),
    // The program adds the stock up from its movements after every script.
    ("ARTICOLE", "STOC"),
    // Shown beside a purchase; no entry and no report of ours needs them.
    ("INTR_DET", "ADAOS"),
    ("INTR_DET", "ADAOS_PROC"),
    ("INTR_DET", "PRET_VANZ"),
    ("INTR_DET", "ID_BC"),
    // Two entries of closings that SAGA marks as made by a document.
    ("REGISTRU", "TIP"),
    // Only a new row gets the user of SAGA.
    ("IESIRI", "TIP_O"),
    ("INTRARI", "TIP_O"),
    // The sums of the moment when the tax was booked; entries came after it.
    ("INCH_CV", "SUMA"),
    ("INCH_CV", "IMPOZITAT"),
    // After two net revaluations SAGA has added their values up. The takeover tells the user.
    ("PVR", "VAL_ZI"),
    ("PVR", "VALRAM"),
    ("INTRD", "TIP_O"),
    ("EXPORT", "TIP_O"),
    // Costs of a piece, rounded at another place.
    ("INV_DET", "PRET"),
    ("TRAN_DET", "PRET"),
    // Of goods bought in currency SAGA takes the base of the VAT, at the rate of the invoice;
    // here it is what the account of the goods got, at the rate of the reception.
    ("MISCARI", "PRET"),
    ("MISCARI", "SUMA_DESC"),
    // Numbers of rows that no other row names.
    ("MISCARI", "ID_U"),
    ("HISTDOWN", "ID_U_NEW"),
    // Numbers of steps, taken from the row itself when the two are linked.
    ("INCHIDERI", "ID_GEST"),
    ("INCHIDERI", "ID_IMP"),
    ("INCHIDERI", "ID_MF"),
    ("INCHIDERI", "ID_TVA"),
    ("INCHIDERI", "ID_CV"),
];

#[test]
fn every_row_is_the_one_that_saga_wrote() {
    let Some(folder) = std::env::var_os("SAGA_DB_DIR") else {
        return;
    };
    let mut seen = BTreeMap::new();
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .flat_map(|d| {
            let place = d.unwrap().path();
            // Some hold a second company, which pays no VAT and has an asset.
            ["0001.fdb", "0002.fdb"].map(|f| place.join(f))
        })
        .filter(|f| f.is_file())
        .collect();
    files.sort();
    if let Ok(only) = std::env::var("ONLY") {
        files.retain(|f| f.display().to_string().contains(&only));
    }
    for file in &files {
        compare(file, &mut seen);
    }
    let mut wrong = Vec::new();
    for ((table, column), (same, other, missing, examples)) in &seen {
        if column == "(rows)" {
            // Titles of the chart, and notes of the stock that stand under another number.
            let known = matches!(table.as_str(), "CONTURI" | "REGISTRU" | "INCHIDERI");
            if (*missing > 0 || same != other) && !known {
                wrong.push(format!("{table}: {same} here, {other} there{examples}"));
            }
        } else if other + missing > 0 && !MAY_DIFFER.contains(&(table.as_str(), column.as_str())) {
            wrong.push(format!(
                "{table}.{column}: {other} different, {missing} not written{examples}"
            ));
        }
    }
    if std::env::var_os("SHOW").is_some() {
        println!("{seen:#?}");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The tables with rows of the takeover that a synchronization would not carry over.
fn not_carried(ledger: &Ledger) -> Vec<String> {
    // The settings have a way of their own; the rest is given to every new company.
    const APART: [&str; 3] = ["setting", "operation_log", "minimum_wage"];
    let mut read = ledger
        .conn
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite%'")
        .unwrap();
    let tables: Vec<String> = read
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|name| name.unwrap())
        .collect();
    let filled = |table: &String| -> bool {
        ledger
            .conn
            .query_row(&format!("SELECT EXISTS (SELECT 1 FROM {table})"), [], |r| {
                r.get(0)
            })
            .unwrap()
    };
    tables
        .into_iter()
        .filter(|t| !merge::known(t) && !APART.contains(&t.as_str()) && filled(t))
        .collect()
}

/// A table that a takeover fills and that the merge does not know would lose what changed in it.
#[test]
fn the_merge_knows_every_table_that_a_takeover_fills() {
    let code = [
        include_str!("books.rs"),
        include_str!("documents.rs"),
        include_str!("lists.rs"),
        include_str!("people.rs"),
        include_str!("rest.rs"),
        include_str!("stock.rs"),
    ]
    .concat();
    let mut unknown = std::collections::BTreeSet::new();
    for part in code.split("INTO ").skip(1) {
        let table: String = part
            .chars()
            .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_')
            .collect();
        // The settings have a way of their own.
        if table.len() > 2 && !merge::known(&table) && table != "setting" {
            unknown.insert(table);
        }
    }
    assert!(unknown.is_empty(), "{unknown:?}");
}

/// Columns that the takeover asks every table of a kind for and that this one does not have,
/// or that say nothing about the record.
const NOT_THERE: [(&str, &str); 81] = [
    // Documents in lei and in currency, purchases and sales are read alike.
    ("EXPORT", "CURS_REF"),
    ("EXPORT", "C_ACCIZE"),
    ("EXPORT", "C_COMISION"),
    ("EXPORT", "C_TAXA"),
    ("EXPORT", "C_TVA"),
    ("EXPORT", "NR_BONURI"),
    ("EXPORT", "NR_NIR"),
    ("EXPORT", "VAL_LEI"),
    ("EXPORT_DET", "ACCIZE"),
    ("EXPORT_DET", "BAZA_TVA"),
    ("EXPORT_DET", "COMISION"),
    ("EXPORT_DET", "ID_PT"),
    ("EXPORT_DET", "PK"),
    ("EXPORT_DET", "TAXA"),
    ("EXPORT_DET", "TIP_DED"),
    ("EXPORT_DET", "TRANSP_LEI"),
    ("INTRARI_ASOC", "ACCIZE"),
    ("INTRARI_ASOC", "CURS_REF"),
    ("INTRARI_ASOC", "ID_SOLICIT"),
    ("INTRARI_ASOC", "INF_SUPLM"),
    ("INTRARI_ASOC", "NR_BONURI"),
    ("INTRARI_ASOC", "NR_NIR"),
    ("INTRD", "CURS_REF"),
    ("INTRD", "NR_BONURI"),
    ("INTRD_DET", "PK"),
    ("INTRD_DET", "TVA_VAL"),
    ("NOTE_FACTURI_VAL", "PK"),
    // SAGA leaves them empty itself: it has the sums beside them.
    ("EXPORT", "TOTAL"),
    ("INTRARI_ASOC", "NEACHITAT"),
    // The rate before a revaluation, which CURS_TVA tells too.
    ("INTRD", "CURS_VECHI"),
    // Only of a shop kept at sale prices: no reference company bought for one in currency.
    ("INTRD_DET", "PRET_VANZ"),
    // A document with these goes over only as a note.
    ("INTRD_DET", "ID_PT"),
    ("INTRD_DET", "TRANSP_LEI"),
    // The place of the row in its table.
    ("BON_DET", "PK"),
    ("IES_DET", "PK"),
    ("INTR_DET", "PK"),
    ("INV_DET", "PK"),
    ("NOTE_FACTURI", "PK"),
    ("PRED_DET", "PK"),
    ("REGISTRU", "PK"),
    ("TRAN_DET", "PK"),
    ("CASARE_DET", "PK"),
    ("PV_PV", "PK"),
    // Vouchers of consumption and of scrapping are read alike.
    ("CASARE", "IS_OI"),
    ("CASARE_DET", "DEN_GEST"),
    ("CASARE_DET", "EXPLICATIE"),
    ("CASARE_DET", "GESTIUNE"),
    ("CASARE_DET", "IS_PROD"),
    // The screen of SAGA names no warehouse; a change for one alone is not written.
    ("PV_PV", "DEN_GEST"),
    ("PV_PV", "GESTIUNE"),
    // Its number is NR_INT.
    ("PV_PV", "NR"),
    // Suppliers and customers are read alike.
    ("CLIENTI", "DATA_TVAI"),
    ("CLIENTI", "D_TVAI_SF"),
    ("CLIENTI", "TIP_IMP"),
    ("FURNIZORI", "BI_NUMAR"),
    ("FURNIZORI", "BI_POL"),
    ("FURNIZORI", "BI_SERIE"),
    ("FURNIZORI", "C_LIMIT"),
    ("FURNIZORI", "DELEGAT"),
    ("FURNIZORI", "DISCOUNT"),
    ("FURNIZORI", "MASINA"),
    // The day of the check at ANAF: here only the answer is kept.
    ("FURNIZORI", "DATA_TVAI"),
    // Purchases and sales are read alike.
    ("IESIRI", "NR_NIR"),
    ("IES_DET", "TIP_DED"),
    ("INTRARI", "ACCIZE"),
    ("INTRARI", "CURS_REF"),
    ("INTRARI", "NR_BONURI"),
    // Lines of the stock are read alike.
    ("INV_DET", "DEN_GEST"),
    ("INV_DET", "EXPLICATIE"),
    ("INV_DET", "GESTIUNE"),
    ("INV_DET", "ID_U"),
    ("PRED_DET", "ID_U"),
    ("TRAN_DET", "DEN_GEST"),
    ("TRAN_DET", "EXPLICATIE"),
    ("TRAN_DET", "GESTIUNE"),
    // Said when a company is taken over, and never made here.
    ("TRANSFERURI", "IS_GV"),
    // The product of a production has its facts on the document here.
    ("PRED_DET", "CATEGORIE"),
    ("PRED_DET", "plan"),
    // Orders and disassembly are not written.
    ("PRED_DET", "ID_CP"),
    ("PRED_DET", "IS_DEZMEB"),
    ("BON_DET", "LOT"),
];

/// What the takeover reads of a record and the writer does not write would be lost when the
/// other side changes the same record.
#[test]
fn every_column_that_is_read_is_written_too() {
    let Some(folder) = std::env::var_os("SAGA_DB_DIR") else {
        return;
    };
    let mut read: BTreeMap<&str, std::collections::BTreeSet<String>> = BTreeMap::new();
    let mut written: BTreeMap<&str, std::collections::BTreeSet<String>> = BTreeMap::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let file = entry.unwrap().path().join("0001.fdb");
        if !file.is_file() {
            continue;
        }
        let folder = tempfile::tempdir().unwrap();
        let companies = Companies::open(folder.path()).unwrap();
        let source = Source::open(&file).unwrap();
        let found = found_in(&file);
        let work = folder.path().join("w");
        std::fs::create_dir(&work).unwrap();
        companies.fill(&admin(), &source, &found, &work).unwrap();
        let ledger = Ledger::open(&work.join(LEDGER_FILE)).unwrap();
        for unit in Maker::new(&ledger).unwrap().units().unwrap() {
            for row in unit.rows {
                let names = row.cells.iter().chain(&row.first).map(|c| c.0.to_owned());
                written.entry(row.table).or_default().extend(names);
            }
        }
        for table in TABLES {
            read.entry(table)
                .or_default()
                .extend(source.odd.asked(table).names());
        }
    }
    let mut lost = Vec::new();
    for (table, names) in &read {
        let known = written.get(table).cloned().unwrap_or_default();
        let missing: Vec<&String> = names
            .difference(&known)
            .filter(|column| !NOT_THERE.contains(&(table, column.as_str())))
            .collect();
        if !missing.is_empty() {
            lost.push(format!("{table}: {missing:?}"));
        }
    }
    assert!(lost.is_empty(), "{}", lost.join("\n"));
}

/// Books that start in a month with the bank and the capital taken over.
fn opened(start: &str, prior: &str) -> Ledger {
    use crate::account::Sides;
    use crate::ledger::Opening;
    let mut ledger = Ledger::in_memory().unwrap();
    let sum = |text: &str| -> crate::money::Money { text.parse().unwrap() };
    for (account, side) in [
        ("5121", Sides::debit as fn(_) -> _),
        ("1012", Sides::credit as fn(_) -> _),
    ] {
        let line = Opening {
            account: account.parse().unwrap(),
            initial: side(sum("100")),
            prior: side(sum(prior)),
        };
        ledger.set_opening(&admin(), &line).unwrap();
    }
    ledger
        .validate_opening(&admin(), start.parse().unwrap())
        .unwrap();
    ledger
}

#[test]
fn opening_balances_stand_against_891_when_the_books_start_in_january() {
    let opening = |ledger: &Ledger| {
        let units = Maker::new(ledger).unwrap().units().unwrap();
        let own = rows::rows_books::opening_own();
        units.into_iter().find(|u| u.own == own).unwrap()
    };
    let shown: Vec<String> = opening(&opened("2026-01", "100"))
        .rows
        .iter()
        .map(|r| {
            let of = |c| super::rows_tests::shown(r.cell(c), &HashMap::new());
            format!(
                "{} {} {}={} {}",
                r.table,
                of("DATA"),
                of("CONT_D"),
                of("CONT_C"),
                of("SUMA")
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            "REGISTRU 2025-12-31 5121=891 100",
            "REGISTRU 2025-12-31 891=1012 100"
        ]
    );
    // How SAGA keeps the turnovers of earlier months was never seen.
    let later = opening(&opened("2026-03", "250"));
    assert!(later.rows.iter().all(|r| r.table == rows::ONLY_HERE));
}

#[test]
fn an_account_that_saga_lacks_is_idle_until_something_uses_it() {
    let mut ledger = opened("2026-01", "100");
    let idle = |ledger: &Ledger, there: bool| {
        let units = Maker::new(ledger).unwrap().units().unwrap();
        let idle = rows::rows_books::idle_accounts(ledger, &units, |s| there || s != "6351");
        idle.unwrap()
    };
    let own = Own("account", "6351".into());
    assert_eq!(idle(&ledger, false), [own].into());
    assert!(idle(&ledger, true).is_empty());
    let entry = crate::ledger::NewEntry {
        date: "2026-01-05".parse().unwrap(),
        document: "1".into(),
        debit: "6351".parse().unwrap(),
        credit: "5121".parse().unwrap(),
        amount: "10".parse().unwrap(),
        explanation: String::new(),
        kind: String::new(),
    };
    ledger.post(&admin(), &entry).unwrap();
    assert!(idle(&ledger, false).is_empty());
}
