//! Declaration 700 for the changes that the program records.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, keep, signed_books};
use common::{books, day, user};
use libreconta_core::fiscal_change::FiscalChange;
use libreconta_core::tax_files::{Request700, reasons};

fn change(kind: &str, value: &str) -> FiscalChange {
    FiscalChange {
        id: 0,
        kind: kind.into(),
        value: value.into(),
        effective: day("2026-04-01"),
        note: String::new(),
    }
}

#[test]
fn every_change_has_its_boxes() {
    let mut ledger = signed_books();
    let kinds = [
        ("vat", "monthly"),
        ("vat", "quarterly"),
        ("vat", "none"),
        ("cash_vat", "yes"),
        ("cash_vat", "no"),
        ("tax", "profit"),
        ("tax", "micro"),
    ];
    let mut seen = 0;
    for (kind, value) in kinds {
        let id = ledger
            .save_fiscal_change(&user(), None, &change(kind, value), day("2026-04-01"))
            .unwrap();
        for (reason, label) in reasons(kind, value) {
            let above = matches!((kind, *reason), ("vat" | "cash_vat", "exceeded"));
            let request = Request700 {
                change: id,
                reason: (*reason).to_owned(),
                date: Some(day("2026-04-03")),
                turnover: Some(if above { 6_000_000 } else { 200_000 }),
                turnover_now: Some(50_000),
                from: Some(day("2025-01-01")),
                to: Some(day("2025-12-31")),
                event: Some(day("2026-03-20")),
                profit_period: String::new(),
            };
            let file = ledger.declaration_700_xml(&company(), &request).unwrap();
            keep(&format!("d700-{kind}-{value}-{reason}"), &file);
            let section = if kind == "tax" { "C" } else { "B" };
            assert!(
                file.xml.contains(&format!(r#"Bifa_{section}="1""#)),
                "{label}"
            );
            assert!(
                file.xml.contains("01.04.2026") || reason_without_day(kind, reason),
                "{label}"
            );
            seen += 1;
        }
        let wrong = Request700 {
            change: id,
            reason: "altul".into(),
            ..Request700::default()
        };
        assert!(ledger.declaration_700_xml(&company(), &wrong).is_err());
    }
    assert_eq!(seen, 16);
}

/// These boxes have a month, or no day at all.
fn reason_without_day(kind: &str, reason: &str) -> bool {
    kind == "vat" && !matches!(reason, "1" | "2" | "5")
}

#[test]
fn what_is_missing_is_named() {
    let mut ledger = books();
    let id = ledger
        .save_fiscal_change(&user(), None, &change("cash_vat", "yes"), day("2026-04-01"))
        .unwrap();
    let request = Request700 {
        change: id,
        reason: "start".into(),
        ..Request700::default()
    };
    let said = ledger.declaration_700_xml(&company(), &request);
    let said = said.map(|f| f.xml).unwrap_err().to_string();
    for part in [
        "declarantului",
        "cifra de afaceri",
        "începutul",
        "sfârșitul",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
}
