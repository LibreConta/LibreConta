//! Cash VAT of invoices taken over from another company still becomes due.
#![allow(clippy::unwrap_used)]

mod common;

use common::{day, lei, sym, user};
use libreconta_core::company::{Companies, Company};
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::treasury::NewPayment;

#[test]
fn taken_over_cash_vat_becomes_due_at_collection() {
    let folder = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(folder.path()).unwrap();
    let company = Company {
        name: "Firma".into(),
        tax_code: "1235".into(),
        ..Company::default()
    };
    let old = companies.create(&user(), &company).unwrap();
    let new = companies.create(&user(), &company).unwrap();
    let mut ledger = companies.ledger(&old.code).unwrap();
    ledger
        .validate_opening(&user(), "2026-01".parse().unwrap())
        .unwrap();
    let customer = Partner {
        name: "Client".into(),
        ..Partner::default()
    };
    let customer = ledger
        .save_partner(&user(), PartnerKind::Customer, None, &customer)
        .unwrap();
    let header = |number: &str| DocumentHeader {
        direction: Direction::Out,
        kind: String::new(),
        number: number.into(),
        partner: customer.id,
        cash_vat: true,
        date: day("2026-03-01"),
        due: None,
        spv_id: String::new(),
        document_date: None,
        notes: String::new(),
        agent: None,
    };
    let line = |price: &str, rate: &str| NewLine {
        name: "Serviciu".into(),
        account: Some(sym("704")),
        quantity: "1".parse().unwrap(),
        price: price.parse().unwrap(),
        rate: Some(rate.parse().unwrap()),
        ..NewLine::default()
    };
    // One rate, unpaid; two rates, half paid before the end of the year.
    let whole = ledger.save_document(&user(), None, &header("V1")).unwrap();
    ledger
        .save_line(&user(), whole.id, None, &line("1000", "21"))
        .unwrap();
    let two = ledger.save_document(&user(), None, &header("V2")).unwrap();
    for (price, rate) in [("200", "21"), ("100", "11")] {
        ledger
            .save_line(&user(), two.id, None, &line(price, rate))
            .unwrap();
    }
    ledger
        .validate_documents(&user(), &[whole.id, two.id])
        .unwrap();
    let half = NewPayment {
        date: day("2026-06-01"),
        account: sym("5121"),
        amount: lei("176.50"),
        number: "OP1".into(),
    };
    ledger.pay(&user(), two.id, &half).unwrap();
    // Income is closed before the year is handed over.
    common::post(&mut ledger, "2026-12-31", "I", "704", "121", "1300");
    drop(ledger);
    companies
        .take_over(&user(), &new.code, &old.code, "2027-01".parse().unwrap())
        .unwrap();

    let mut taken = companies.ledger(&new.code).unwrap();
    let mut open = taken.open_documents(Direction::Out, 1).unwrap();
    open.sort_by(|a, b| a.header.number.cmp(&b.header.number));
    assert_eq!(open[0].unpaid, lei("1210.00"));
    assert_eq!(open[1].unpaid, lei("176.50"));
    assert_eq!(open[1].vat, lei("26.50"));
    for (document, amount, date) in [
        (&open[0], "1210", "2027-01-15"),
        (&open[1], "176.50", "2027-02-15"),
    ] {
        let payment = NewPayment {
            date: day(date),
            account: sym("5121"),
            amount: lei(amount),
            number: "OP2".into(),
        };
        taken.pay(&user(), document.id, &payment).unwrap();
    }
    let due = |from: &str, to: &str| -> Vec<(String, String, String)> {
        taken
            .entries(day(from), day(to))
            .unwrap()
            .into_iter()
            .filter(|e| e.credit == sym("4427"))
            .map(|e| {
                (
                    e.debit.to_string(),
                    e.credit.to_string(),
                    e.amount.to_string(),
                )
            })
            .collect()
    };
    let entry = |amount: &str| ("4428.TI".to_owned(), "4427".to_owned(), amount.to_owned());
    assert_eq!(due("2027-01-01", "2027-01-31"), [entry("210.00")]);
    assert_eq!(due("2027-02-01", "2027-02-28"), [entry("26.50")]);
    let row = |month: &str, wanted: &str| {
        let data = taken.return_300(month.parse().unwrap()).unwrap();
        let row = data.rows.iter().find(|r| r.row == wanted).unwrap();
        (row.base.unwrap_or(0), row.vat.unwrap_or(0))
    };
    assert_eq!(row("2027-01", "9"), (1000, 210));
    assert_eq!(row("2027-01", "15"), (0, 0));
    assert_eq!(row("2027-02", "9"), (100, 21));
    assert_eq!(row("2027-02", "10"), (50, 6));
}
