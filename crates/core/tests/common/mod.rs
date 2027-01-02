//! The company of the recorded session of the reference program.
#![allow(clippy::unwrap_used, dead_code)]

pub mod february;
pub mod fiscal;
pub mod forms;
pub mod payroll;
pub mod shop;

use chrono::NaiveDate;
use libreconta_core::Result;
use libreconta_core::account::{Sides, Symbol};
use libreconta_core::asset::AssetEvent;
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::ledger::{Actor, CompoundLine, Ledger, NewCompound, NewEntry, Opening, Side};
use libreconta_core::money::Money;
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::report::SheetOptions;
use libreconta_core::treasury::NewPayment;

pub fn user() -> Actor {
    Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: true,
    }
}

pub fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

pub fn sym(text: &str) -> Symbol {
    text.parse().unwrap()
}

pub fn lei(text: &str) -> Money {
    text.parse().unwrap()
}

pub fn post(
    ledger: &mut Ledger,
    date: &str,
    document: &str,
    debit: &str,
    credit: &str,
    amount: &str,
) {
    let entry = NewEntry {
        date: day(date),
        document: document.into(),
        debit: sym(debit),
        credit: sym(credit),
        amount: lei(amount),
        explanation: String::new(),
        kind: String::new(),
    };
    ledger.post(&user(), &entry).unwrap();
}

/// The company after its January documents, before the late ones and the closing.
pub fn january() -> Ledger {
    let mut ledger = Ledger::in_memory().unwrap();
    let amount = lei("1500.50");
    for (account, initial) in [
        ("5121", Sides::debit(amount)),
        ("1012", Sides::credit(amount)),
    ] {
        let line = Opening {
            account: sym(account),
            initial,
            prior: Sides::default(),
        };
        ledger.set_opening(&user(), &line).unwrap();
    }
    ledger
        .validate_opening(&user(), "2026-01".parse().unwrap())
        .unwrap();
    let line = |account: &str, amount: &str| CompoundLine {
        account: sym(account),
        amount: lei(amount),
        explanation: String::new(),
    };
    let purchase = NewCompound {
        date: day("2026-01-05"),
        document: "F1".into(),
        side: Side::Credit,
        account: sym("401"),
        total: lei("1210"),
        explanation: String::new(),
        kind: String::new(),
        lines: vec![line("371", "1000"), line("4426", "210")],
    };
    ledger.post_compound(&user(), &purchase).unwrap();
    post(&mut ledger, "2026-01-20", "D1", "607", "371", "1000");
    post(&mut ledger, "2026-01-20", "F2", "4111", "707", "1500");
    post(&mut ledger, "2026-01-20", "F2", "4111", "4427", "315");
    ledger
}

/// The two late documents of January.
pub fn late_january(ledger: &mut Ledger) {
    post(ledger, "2026-01-25", "R1", "401", "609", "50");
    post(ledger, "2026-01-31", "T1", "628", "401", "50");
}

/// January with its late documents, both closing steps and the month lock.
pub fn closed_january() -> Ledger {
    let mut ledger = january();
    late_january(&mut ledger);
    ledger.close_vat(&user(), false).unwrap();
    ledger.close_result(&user()).unwrap();
    ledger.close_month(&user()).unwrap();
    ledger
}

/// Books that start in January, with no opening balances.
pub fn books() -> Ledger {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2026-01".parse().unwrap())
        .unwrap();
    ledger
}

pub fn partner(ledger: &mut Ledger, kind: PartnerKind, name: &str, days: u32) -> i64 {
    let partner = Partner {
        name: name.into(),
        due_days: days,
        ..Partner::default()
    };
    ledger
        .save_partner(&user(), kind, None, &partner)
        .unwrap()
        .id
}

pub fn supplier(ledger: &mut Ledger) -> i64 {
    partner(ledger, PartnerKind::Supplier, "FURNIZOR", 0)
}

pub fn customer(ledger: &mut Ledger) -> i64 {
    partner(ledger, PartnerKind::Customer, "CLIENT", 0)
}

pub fn header(direction: Direction, number: &str, partner: i64, date: &str) -> DocumentHeader {
    DocumentHeader {
        direction,
        kind: String::new(),
        number: number.into(),
        partner,
        cash_vat: false,
        date: day(date),
        due: None,
        spv_id: String::new(),
        document_date: None,
        notes: String::new(),
        agent: None,
    }
}

/// A free line at 21%.
pub fn line(quantity: &str, price: &str, account: &str) -> NewLine {
    NewLine {
        name: "ARTICOL".into(),
        rate: Some("21".parse().unwrap()),
        quantity: quantity.parse().unwrap(),
        price: price.parse().unwrap(),
        account: Some(sym(account)),
        ..NewLine::default()
    }
}

pub fn draft(ledger: &mut Ledger, header: &DocumentHeader, lines: &[NewLine]) -> i64 {
    let id = ledger.save_document(&user(), None, header).unwrap().id;
    for new in lines {
        ledger.save_line(&user(), id, None, new).unwrap();
    }
    id
}

pub fn validated(ledger: &mut Ledger, header: &DocumentHeader, lines: &[NewLine]) -> i64 {
    let id = draft(ledger, header, lines);
    ledger.validate_documents(&user(), &[id]).unwrap();
    id
}

pub fn payment(date: &str, account: &str, amount: &str) -> NewPayment {
    NewPayment {
        date: day(date),
        account: sym(account),
        amount: lei(amount),
        number: "P1".into(),
    }
}

pub fn unpaid(ledger: &Ledger, id: i64) -> String {
    ledger.document(id).unwrap().unpaid.to_string()
}

/// Every entry of the year as `debit=credit amount`.
pub fn entries(ledger: &Ledger) -> Vec<String> {
    ledger
        .entries(day("2026-01-01"), day("2026-12-31"))
        .unwrap()
        .iter()
        .map(|e| format!("{}={} {}", e.debit, e.credit, e.amount))
        .collect()
}

/// The closing balance of one account at the end of the year.
pub fn balance(ledger: &Ledger, account: &str) -> String {
    ledger
        .account_sheet(
            &sym(account),
            day("2026-01-01"),
            day("2026-12-31"),
            &SheetOptions::default(),
        )
        .unwrap()
        .total
        .net()
        .to_string()
}

/// Writes a file of a test to the folder `FISCAL_XML_DIR`, when it is set, so that the
/// validators of the tax office can check it. They are not part of the project.
pub fn dump(name: &str, bytes: &[u8]) {
    if let Ok(folder) = std::env::var("FISCAL_XML_DIR") {
        std::fs::write(std::path::Path::new(&folder).join(name), bytes).unwrap();
    }
}

/// Overwrites the first page of a table of books on the disk, as a bad sector does.
pub fn damage(folder: &std::path::Path, code: &str, table: &str) {
    let path = folder.join(code).join("registre.db");
    let (page, size): (usize, usize) = {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        let page: i64 = conn
            .query_row(
                "SELECT rootpage FROM sqlite_schema WHERE type = 'table' AND name = ?1",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        let size: i64 = conn
            .query_row("PRAGMA page_size", [], |r| r.get(0))
            .unwrap();
        (page.try_into().unwrap(), size.try_into().unwrap())
    };
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[(page - 1) * size..page * size].fill(0x5a);
    std::fs::write(&path, &bytes).unwrap();
}

/// Writes down an operation of an asset and validates it; a refusal leaves nothing.
pub fn record_event(ledger: &mut Ledger, event: &AssetEvent) -> Result<i64> {
    let id = ledger.add_asset_event(&user(), event)?;
    if let Err(refused) = ledger.validate_asset_event(&user(), event.asset, id) {
        ledger.delete_asset_event(&user(), event.asset, id)?;
        return Err(refused);
    }
    Ok(id)
}

/// Devalidates and deletes the last operation of an asset.
pub fn take_back(ledger: &mut Ledger, asset: i64, id: i64) -> Result<()> {
    ledger.devalidate_asset_event(&user(), asset, id)?;
    ledger.delete_asset_event(&user(), asset, id)
}
