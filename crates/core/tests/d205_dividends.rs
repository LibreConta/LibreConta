//! The dividends of the shareholders in declaration 205.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, signed_books};
use common::{day, dump, lei, user};
use libreconta_core::d205::{D205Row, d205_xml, d205_xml_of};
use libreconta_core::payroll_setup::Representative;
use libreconta_core::shareholder::{NewDividend, Shareholder};

#[test]
fn a_shareholder_dividend_is_declared_with_what_was_paid() {
    let mut ledger = signed_books();
    let owner = Shareholder {
        name: "ASOCIAT".into(),
        first_name: "UNIC".into(),
        tax_code: "1800101221144".into(),
        share: "100".parse().unwrap(),
        ..Shareholder::default()
    };
    ledger.save_shareholder(&user(), None, &owner).unwrap();
    common::post(&mut ledger, "2026-01-05", "1", "5121", "117", "10000");
    let dividend = NewDividend {
        number: "1".into(),
        date: day("2026-03-10"),
        year: 2025,
        total: lei("1000"),
        exempt: Vec::new(),
    };
    ledger.distribute_dividend(&user(), &dividend).unwrap();
    common::post(&mut ledger, "2026-04-02", "OP", "457.0001", "5121", "420");
    let rows = ledger.refresh_d205(&user(), 2026).unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(
        (row.base, row.tax, row.distributed, row.paid),
        (lei("1000"), lei("160"), lei("1000"), lei("500"))
    );
    let signer = Representative {
        name: "POPESCU".into(),
        first_name: "ION".into(),
        function: "Administrator".into(),
    };
    let xml = d205_xml(&company(), &signer, 2026, &rows).unwrap();
    dump("d205-dividends.xml", &xml);
}

/// The rectifying return, for ANAF's validator: a correction and a position taken out with
/// its amounts at zero.
#[test]
fn a_rectifying_return_says_so() {
    let signer = Representative {
        name: "POPESCU".into(),
        first_name: "ION".into(),
        function: "Administrator".into(),
    };
    let corrected = D205Row {
        year: 2026,
        kind: "08".into(),
        name: "Ionescu Ana".into(),
        cnp: "1960101410019".into(),
        regime: 2,
        base: lei("900"),
        tax: lei("144"),
        distributed: lei("900"),
        paid: lei("900"),
        ..D205Row::default()
    };
    let taken_out = D205Row {
        name: "Popescu Ion".into(),
        cnp: "1800101221144".into(),
        base: lei("0"),
        tax: lei("0"),
        distributed: lei("0"),
        paid: lei("0"),
        ..corrected.clone()
    };
    let rows = [corrected, taken_out];
    for (rectifying, flag) in [(false, "d_rec=\"0\""), (true, "d_rec=\"1\"")] {
        let xml = d205_xml_of(&company(), &signer, 2026, &rows, rectifying).unwrap();
        dump(&format!("d205-rectifying-{rectifying}.xml"), &xml);
        assert!(String::from_utf8(xml).unwrap().contains(flag));
    }
}
