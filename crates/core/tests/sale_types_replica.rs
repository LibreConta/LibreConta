//! One sale of 100 lei of each type, as the reference program books, declares and numbers it
//! (27.12.2026).
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, keep, partner, signed_books};
use common::{day, entries, header, line, user, validated};
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::ledger::Ledger;
use libreconta_core::partner::PartnerKind;

/// Type, with VAT, account of the customer, reference in the sales journal.
const TYPES: [(&str, bool, &str, &str); 11] = [
    ("A", true, "418.00001", ""),
    ("B", true, "4111.00001", "2-3"),
    ("C", true, "4111.00001", "2-3"),
    ("f", true, "4111.00001", "2-3"),
    ("T", false, "4111.00001", "16"),
    ("e", true, "4111.00001", "2-3"),
    ("S", false, "4111.00001", "16"),
    ("d", false, "4111.00001", "16"),
    ("U", true, "4111.00001", "2-3"),
    ("H", true, "4111.00001", "2-3"),
    ("n", false, "4111.00001", ""),
];

/// The line has no VAT rate of its own: the type of the document decides.
fn sold() -> Ledger {
    let mut ledger = signed_books();
    let to = partner(
        &mut ledger,
        PartnerKind::Customer,
        "CLIENT UNU",
        "RO1243",
        "RO",
    );
    for (kind, ..) in TYPES {
        let header = DocumentHeader {
            kind: kind.into(),
            ..header(Direction::Out, &format!("N{kind}"), to, "2026-03-20")
        };
        let goods = NewLine {
            rate: None,
            ..line("1", "100", "707")
        };
        validated(&mut ledger, &header, &[goods]);
    }
    ledger
}

#[test]
fn entries_of_every_type_equal_the_reference() {
    let ledger = sold();
    let mut expected = Vec::new();
    for (_, with_vat, account, _) in TYPES {
        expected.push(format!("{account}=707 100.00"));
        if with_vat {
            let vat = if account.starts_with("418") {
                "4428"
            } else {
                "4427"
            };
            expected.push(format!("{account}={vat} 21.00"));
        }
    }
    let booked: Vec<String> = entries(&ledger)
        .into_iter()
        .filter(|e| e.starts_with('4'))
        .collect();
    assert_eq!(booked, expected);
}

#[test]
fn journal_and_return_of_every_type_equal_the_reference() {
    let ledger = sold();
    let journal = ledger
        .vat_journal(Direction::Out, day("2026-03-01"), day("2026-03-31"))
        .unwrap();
    let mut listed: Vec<(String, &str)> = journal
        .rows
        .iter()
        .map(|r| (r.kind.clone(), r.reference))
        .collect();
    listed.sort();
    let mut expected: Vec<(String, &str)> = TYPES
        .iter()
        .filter(|(.., reference)| !reference.is_empty())
        .map(|(kind, .., reference)| ((*kind).to_owned(), *reference))
        .collect();
    expected.sort();
    assert_eq!(listed, expected);

    let data = ledger.return_300("2026-03".parse().unwrap()).unwrap();
    let row = |number: &str| {
        let row = data.rows.iter().find(|r| r.row == number).unwrap();
        (row.base.unwrap_or(0), row.vat.unwrap_or(0))
    };
    assert_eq!(row("9"), (600, 126), "B, C, f, e, U and H");
    assert_eq!(row("13"), (100, 0), "T");
    assert_eq!(row("14"), (200, 0), "S and d");
    assert_eq!(row("19"), (900, 126), "A and n are in no row");
    let file = ledger.return_300_xml(&company(), "2026-03".parse().unwrap());
    keep("d300-sale-types", &file.unwrap());
}

/// Receipts (types B and C) are numbered apart from the invoices, a delivery note has no
/// number proposed, and a number without digits at its end gets 1 after it.
#[test]
fn receipts_and_invoices_are_numbered_apart_as_the_reference_proposes() {
    let mut ledger = signed_books();
    let to = partner(
        &mut ledger,
        PartnerKind::Customer,
        "CLIENT UNU",
        "RO1243",
        "RO",
    );
    let sale = |kind: &str, number: &str| DocumentHeader {
        kind: kind.into(),
        ..header(Direction::Out, number, to, "2026-03-20")
    };
    let proposed = |ledger: &Ledger, kind: &str| {
        ledger
            .proposed_sale_number(&user(), kind, day("2026-03-21"))
            .unwrap()
    };
    assert_eq!(
        (proposed(&ledger, ""), proposed(&ledger, "B")),
        ("1".into(), "1".into())
    );

    ledger
        .save_document(&user(), None, &sale("C", "NTIPC"))
        .unwrap();
    assert_eq!(proposed(&ledger, "B"), "NTIPC1");
    assert_eq!(
        proposed(&ledger, ""),
        "1",
        "the invoices have their own run"
    );
    ledger
        .save_document(&user(), None, &sale("n", "NTIPNN"))
        .unwrap();
    assert_eq!(proposed(&ledger, ""), "NTIPNN1");
    assert_eq!(proposed(&ledger, "C"), "NTIPC1");

    let receipt = ledger.save_document(&user(), None, &sale("B", "")).unwrap();
    assert_eq!(receipt.header.number, "NTIPC1");
    assert_eq!(proposed(&ledger, "C"), "NTIPC2");

    // Digits at the end go up from the highest number with the same start.
    ledger
        .save_document(&user(), None, &sale("", "FA0009"))
        .unwrap();
    ledger
        .save_document(&user(), None, &sale("", "FA0007"))
        .unwrap();
    assert_eq!(proposed(&ledger, "T"), "FA0010");
    ledger.save_document(&user(), None, &sale("", "7")).unwrap();
    assert_eq!(proposed(&ledger, ""), "8");

    assert_eq!(proposed(&ledger, "A"), "");
    assert!(ledger.save_document(&user(), None, &sale("A", "")).is_err());
    let note = ledger
        .save_document(&user(), None, &sale("A", "5"))
        .unwrap();
    assert_eq!(note.header.number, "5");
    assert_eq!(
        proposed(&ledger, ""),
        "8",
        "a delivery note is not an invoice"
    );

    // The due date stays when only the date of a saved sale changes.
    let moved = DocumentHeader {
        date: day("2026-03-25"),
        ..note.header.clone()
    };
    let note = ledger
        .save_document(&user(), Some(note.id), &moved)
        .unwrap();
    assert_eq!(note.header.due, Some(day("2026-03-20")));
}
