//! March of the recorded session of the reference program: the VAT journals and return 300, with a purchase
//! under reverse charge from another member state. The figures were read on the screen.
#![allow(clippy::unwrap_used)]

mod common;

use common::february::february;
use common::{day, header, lei, line, sym, user, validated};
use libreconta_core::document::{Direction, DocumentFilter, DocumentHeader};
use libreconta_core::ledger::{Ledger, NewEntry};
use libreconta_core::partner::{Partner, PartnerKind};

fn partner_id(ledger: &Ledger, kind: PartnerKind, name: &str) -> i64 {
    let partners = ledger.partners(kind).unwrap();
    partners.iter().find(|p| p.name == name).unwrap().id
}

fn march() -> Ledger {
    let mut ledger = february();
    let supplier = partner_id(&ledger, PartnerKind::Supplier, "FURNIZOR UNU");
    let customer = partner_id(&ledger, PartnerKind::Customer, "CLIENT UNU");
    let foreign = Partner {
        name: "LIEFERANT GMBH".into(),
        tax_code: "DE123456789".into(),
        country: "DE".into(),
        ..Partner::default()
    };
    let foreign = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &foreign)
        .unwrap()
        .id;
    for (number, date, lines) in [
        ("M1", "2026-03-05", vec![line("1", "100", "628")]),
        ("M2", "2026-03-07", vec![line("1", "140", "628")]),
        ("FA1", "2026-03-10", vec![line("1", "100", "628")]),
        (
            "DS1",
            "2026-03-11",
            vec![line("1", "100", "628"), line("-1", "10", "609")],
        ),
    ] {
        validated(
            &mut ledger,
            &header(Direction::In, number, supplier, date),
            &lines,
        );
    }
    let reverse = DocumentHeader {
        kind: "T".into(),
        ..header(Direction::In, "EU1", foreign, "2026-03-12")
    };
    validated(&mut ledger, &reverse, &[line("1", "500", "371")]);
    for date in ["2026-03-13", "2026-03-14"] {
        let sale = header(Direction::Out, "", customer, date);
        validated(&mut ledger, &sale, &[line("1", "100", "704")]);
    }
    ledger
}

#[test]
fn march_journals_equal_the_reference() {
    let ledger = march();
    let (from, to) = (day("2026-03-01"), day("2026-03-31"));
    let totals = |direction| -> Vec<String> {
        ledger
            .vat_journal(direction, from, to)
            .unwrap()
            .totals
            .iter()
            .map(|t| {
                format!(
                    "{} {} {} {} | {}",
                    t.reference, t.amounts.total, t.amounts.base, t.amounts.vat, t.paid.total
                )
            })
            .collect()
    };
    assert_eq!(
        totals(Direction::In),
        [
            "2-3 520.30 430.00 90.30 | 0.00",
            "11-12 605.00 500.00 105.00 | 0.00",
            "33-34 121.00 100.00 21.00 | 0.00",
        ]
    );
    assert_eq!(
        totals(Direction::Out),
        [
            "2-3 242.00 200.00 42.00 | 0.00",
            "10 500.00 500.00 0.00 | 0.00",
        ]
    );
    // The discount line is part of the one row of its document.
    let rows = ledger.vat_journal(Direction::In, from, to).unwrap().rows;
    let discounted: Vec<_> = rows.iter().filter(|r| r.number == "DS1").collect();
    assert_eq!(discounted.len(), 1);
    assert_eq!(discounted[0].amounts.total, lei("108.90"));
    // The cash-VAT purchase of February still has all of its unpaid part.
    let all = DocumentFilter::default();
    let ti1 = ledger.documents(Direction::In, &all).unwrap();
    let ti1 = ti1.iter().find(|d| d.header.number == "TI1").unwrap();
    assert_eq!(ti1.unpaid, lei("60.50"));
}

#[test]
fn march_return_equals_the_reference() {
    let ledger = march();
    let computed = ledger
        .vat_return(day("2026-03-01"), day("2026-03-31"))
        .unwrap();
    let actual: Vec<(&str, Option<i64>, Option<i64>)> = computed
        .rows
        .iter()
        .map(|r| (r.row, r.base, r.vat))
        .collect();
    assert_eq!(
        actual,
        [
            ("5", Some(500), Some(105)),
            ("5.1", Some(500), Some(105)),
            ("9", Some(200), Some(42)),
            ("19", Some(700), Some(147)),
            ("20", Some(500), Some(105)),
            ("20.1", Some(500), Some(105)),
            ("24", Some(430), Some(90)),
            ("30", Some(930), Some(195)),
            ("31", None, Some(195)),
            ("35", None, Some(195)),
            ("36", None, Some(48)),
            ("43", None, Some(48)),
            ("45", None, Some(48)),
        ]
    );
}

#[test]
fn entries_made_by_hand_on_vat_accounts_enter_the_journals() {
    let mut ledger = common::books();
    for (debit, credit, amount) in [
        ("4426", "401", "21"),
        ("4111", "4427", "42"),
        ("4427", "4111", "2.10"),
        // Closing the VAT by hand is neither a sale nor a purchase.
        ("4427", "4426", "5"),
        ("4423", "4427", "1"),
    ] {
        let entry = NewEntry {
            date: day("2026-02-10"),
            document: "N1".into(),
            debit: sym(debit),
            credit: sym(credit),
            amount: lei(amount),
            explanation: "Regularizare".into(),
            kind: String::new(),
        };
        ledger.post(&user(), &entry).unwrap();
    }
    let (from, to) = (day("2026-02-01"), day("2026-02-28"));
    let rows = |direction| -> Vec<(Option<i64>, String, String)> {
        ledger
            .vat_journal(direction, from, to)
            .unwrap()
            .rows
            .iter()
            .map(|r| {
                (
                    r.document,
                    r.amounts.base.to_string(),
                    r.amounts.vat.to_string(),
                )
            })
            .collect()
    };
    let row = |base: &str, vat: &str| (None, base.to_owned(), vat.to_owned());
    assert_eq!(rows(Direction::In), [row("100.00", "21.00")]);
    assert_eq!(
        rows(Direction::Out),
        [row("200.00", "42.00"), row("-10.00", "-2.10")]
    );
}

/// As the reference program, one account that does not say goods or services does not stop the return: the
/// line is a service, and a note names it.
#[test]
fn abroad_without_a_known_account_is_a_service_with_a_note() {
    let mut ledger = common::books();
    let foreign = Partner {
        name: "EXTERN".into(),
        country: "FR".into(),
        ..Partner::default()
    };
    let foreign = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &foreign)
        .unwrap()
        .id;
    let head = DocumentHeader {
        kind: "T".into(),
        ..header(Direction::In, "X1", foreign, "2026-02-05")
    };
    validated(&mut ledger, &head, &[line("1", "100", "473")]);
    let data = ledger.return_300("2026-02".parse().unwrap()).unwrap();
    let row = data.rows.iter().find(|r| r.row == "7.1").unwrap();
    assert_eq!((row.base, row.vat), (Some(100), Some(21)));
    let note = data.notices.iter().find(|n| n.contains("contul 473"));
    assert!(
        note.is_some_and(|n| n.starts_with("X1")),
        "{:?}",
        data.notices
    );
}
