//! What the printed papers carry: the expense report of an advance, the invoice with its
//! collections and receipts, and the print forms.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, document, partner, rated};
use common::{books, day, lei, payment, post, sym, user};
use libreconta_core::Error;
use libreconta_core::document::Direction;
use libreconta_core::ledger::Ledger;
use libreconta_core::partner::PartnerKind;
use libreconta_core::print_form::PrintForm;

fn entry(ledger: &mut Ledger, date: &str, number: &str, debit: &str, credit: &str, amount: &str) {
    post(ledger, date, number, debit, credit, amount);
}

#[test]
fn an_expense_report_counts_advances_papers_and_money_given_back() {
    let mut ledger = books();
    // Given before the trip, then more during it, and the rest given back with a receipt.
    entry(&mut ledger, "2026-03-02", "DP1", "542", "5311", "500");
    entry(&mut ledger, "2026-03-05", "B1", "628", "542", "100");
    entry(&mut ledger, "2026-03-10", "DP2", "542", "5311", "50");
    entry(&mut ledger, "2026-03-12", "B2", "401", "542", "300");
    entry(&mut ledger, "2026-03-20", "CH9", "5311", "542", "150");
    let report = ledger
        .expense_report(&sym("542"), day("2026-03-01"), day("2026-03-31"))
        .unwrap();
    assert_eq!(report.carried, lei("0"));
    assert_eq!(report.advance_date, Some(day("2026-03-02")));
    assert_eq!(report.at_departure, lei("500"));
    assert_eq!(report.during, lei("50"));
    assert_eq!(report.spent, lei("400"));
    assert_eq!(report.returned, lei("150"));
    assert_eq!(report.returns, ["CH9"]);
    assert_eq!(report.left, lei("0"));
    let papers: Vec<_> = report
        .lines
        .iter()
        .map(|l| (l.number.as_str(), l.account.to_string(), l.amount))
        .collect();
    assert_eq!(
        papers,
        [
            ("B1", "628".to_owned(), lei("100")),
            ("B2", "401".to_owned(), lei("300"))
        ]
    );
    assert_eq!(report.spent_words, "patru sute de lei");
}

#[test]
fn an_expense_with_no_advance_is_owed_to_the_holder() {
    // As the reference program printed it: 100 spent, nothing received, 100 to receive.
    let mut ledger = books();
    entry(&mut ledger, "2026-12-28", "", "628", "542", "100");
    let report = ledger
        .expense_report(&sym("542"), day("2026-12-01"), day("2026-12-31"))
        .unwrap();
    assert_eq!(report.spent, lei("100"));
    assert_eq!(report.left, lei("-100"));
    assert_eq!(report.spent_words, "o sută de lei");
    // What is left of one period is brought into the next.
    let next = ledger
        .expense_report(&sym("542"), day("2027-01-01"), day("2027-01-31"))
        .unwrap();
    assert_eq!((next.carried, next.left), (lei("-100"), lei("-100")));
    assert!(matches!(
        ledger.expense_report(&sym("628"), day("2026-12-01"), day("2026-12-31")),
        Err(Error::NotTreasury(_))
    ));
}

#[test]
fn the_printed_invoice_knows_its_collections_receipts_and_balance() {
    let mut ledger = books();
    let person = partner(
        &mut ledger,
        PartnerKind::Customer,
        "POPESCU ION",
        "1900101221144",
        "RO",
    );
    let first = document(
        &mut ledger,
        Direction::Out,
        "",
        "AB 1",
        person,
        "2026-02-01",
        &[rated("100", "707", "21")],
    );
    let second = document(
        &mut ledger,
        Direction::Out,
        "",
        "AB 2",
        person,
        "2026-02-10",
        &[rated("200", "707", "21")],
    );
    ledger
        .pay(&user(), first, &payment("2026-02-03", "5121", "21"))
        .unwrap();
    ledger
        .pay(&user(), first, &payment("2026-02-05", "5311", "60"))
        .unwrap();
    let data = ledger.print_invoice(&company(), first).unwrap();
    assert!(data.person);
    let collected: Vec<_> = data.collections.iter().map(|c| c.amount).collect();
    assert_eq!(collected, [lei("21"), lei("60")]);
    // Only the cash has a receipt.
    assert_eq!(data.receipts.len(), 1);
    assert_eq!(data.receipts[0].amount, lei("60"));
    assert_eq!(data.receipts[0].words, "șaizeci de lei");
    assert_eq!(data.receipts[0].settles, ["AB 1 din 01.02.2026"]);
    // Owed at the date of the invoice: without the later one.
    assert_eq!(data.balance, Some(lei("40")));
    let data = ledger.print_invoice(&company(), second).unwrap();
    assert!(data.receipts.is_empty() && data.collections.is_empty());
    assert_eq!(data.balance, Some(lei("282")));
}

#[test]
fn a_print_form_keeps_its_settings_and_refuses_wrong_ones() {
    let mut ledger = books();
    // A form saved before these settings existed reads with the usual ones.
    let old: PrintForm = serde_json::from_str(r#"{"name":"Veche","codes":true}"#).unwrap();
    assert_eq!((old.paper.as_str(), old.copies), ("A5", 1));
    assert_eq!((old.qty_decimals, old.price_decimals), (3, 4));
    assert!(old.notes && old.header_info && !old.cnp && !old.barcode);
    let form = PrintForm {
        name: "Formular facturi 1".into(),
        paper: "A4".into(),
        copies: 2,
        receipt: true,
        barcode: true,
        company_code: "1234".into(),
        places: [("number".to_owned(), (100, 20))].into(),
        ..PrintForm::default()
    };
    ledger.save_print_form(&user(), &form).unwrap();
    assert_eq!(ledger.print_forms().unwrap(), std::slice::from_ref(&form));
    for wrong in [
        PrintForm {
            paper: "A3".into(),
            ..form.clone()
        },
        PrintForm {
            copies: 0,
            ..form.clone()
        },
        PrintForm {
            price_decimals: 5,
            ..form.clone()
        },
        PrintForm {
            company_code: "12 34".into(),
            ..form.clone()
        },
        PrintForm {
            places: [("number".to_owned(), (400, 20))].into(),
            ..form.clone()
        },
    ] {
        assert!(matches!(
            ledger.save_print_form(&user(), &wrong),
            Err(Error::OutOfRange(_))
        ));
    }
}
