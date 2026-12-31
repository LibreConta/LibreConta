//! The bases and partner types of declarations 390, 301 and 394 where they used to differ
//! from return 300 and the books.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, keep, partner as fiscal_partner, rated, signed_books};
use common::{balance, day, header, user, validated};
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::fx::{FxHeader, NewFxLine};
use libreconta_core::ledger::{Ledger, Settings, VatMode};
use libreconta_core::partner::PartnerKind;
use libreconta_core::period::Month;

fn march() -> Month {
    "2026-03".parse().unwrap()
}

/// Goods of 1 000 EUR from Germany, invoice rate 5.10, rate of the receiving day 5.00.
fn german_goods(ledger: &mut Ledger) {
    let german = fiscal_partner(
        ledger,
        PartnerKind::Supplier,
        "LIEFERANT GMBH",
        "DE136695976",
        "DE",
    );
    let new = FxHeader {
        header: header(Direction::In, "EU1", german, "2026-03-12"),
        currency: "EUR".into(),
        rate: Some("5.1000".parse().unwrap()),
        reception_rate: Some("5.0000".parse().unwrap()),
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    };
    let document = ledger.save_fx_document(&user(), None, &new).unwrap();
    let goods = NewFxLine {
        line: rated("100.0000", "371", "21"),
        ..NewFxLine::default()
    };
    let goods = NewFxLine {
        line: NewLine {
            quantity: "10".parse().unwrap(),
            ..goods.line
        },
        ..goods
    };
    ledger
        .save_fx_line(&user(), document.id, None, &goods)
        .unwrap();
    ledger.validate_documents(&user(), &[document.id]).unwrap();
}

/// The base in lei is at the rate of the day the tax becomes due (Codul fiscal art. 290),
/// not at the rate at which the goods entered the stock.
#[test]
fn declaration_390_takes_the_vat_base_of_return_300() {
    let mut ledger = signed_books();
    german_goods(&mut ledger);
    let declared = ledger.declaration_390(march()).unwrap();
    let acquisitions: i64 = declared
        .operators
        .iter()
        .filter(|o| o.operation == "A")
        .map(|o| o.amount)
        .sum();
    let filed = ledger
        .vat_return(day("2026-03-01"), day("2026-03-31"))
        .unwrap();
    let row_5 = filed.rows.iter().find(|r| r.row == "5").unwrap().base;
    assert_eq!((acquisitions, row_5), (5100, Some(5100)));
    assert!(declared.notices.is_empty(), "{:?}", declared.notices);
    keep(
        "d390-rate",
        &ledger.declaration_390_xml(&company(), march()).unwrap(),
    );
}

#[test]
fn return_301_gives_the_currency_and_the_base_of_the_invoice_day() {
    let mut ledger = signed_books();
    let settings = Settings {
        vat: VatMode::None,
        ..ledger.settings().unwrap()
    };
    ledger.save_settings(&user(), &settings).unwrap();
    german_goods(&mut ledger);
    let row = ledger.declaration_301(march()).unwrap().acquisitions[0].clone();
    assert_eq!(
        (row.base, row.vat, balance(&ledger, "4427")),
        (5100, 1071, "-1071.00".to_owned())
    );
    assert_eq!(
        (row.value.to_string(), row.currency.as_str()),
        ("1000.00".to_owned(), "EUR")
    );
    let file = ledger.declaration_301_xml(&company(), march()).unwrap();
    keep("d301-currency", &file);
    for part in [
        "val_valuta=\"1000.00\"",
        "tip_valuta=\"EUR\"",
        "curs_valutar=\"5.1000\"",
        "baza=\"5100\"",
        "tva=\"1071\"",
    ] {
        assert!(file.xml.contains(part), "{part}: {}", file.xml);
    }
}

/// A supplier typed without `RO` who charges VAT is registered for VAT: nobody else may
/// charge it. The same holds for both sides of a domestic reverse charge.
#[test]
fn a_supplier_without_the_prefix_who_charges_vat_is_type_1() {
    let mut ledger = signed_books();
    let paying = fiscal_partner(
        &mut ledger,
        PartnerKind::Supplier,
        "FARA PREFIX SRL",
        "1235",
        "RO",
    );
    let small = fiscal_partner(
        &mut ledger,
        PartnerKind::Supplier,
        "NEPLATITOR SRL",
        "1243",
        "RO",
    );
    let grain = fiscal_partner(
        &mut ledger,
        PartnerKind::Supplier,
        "CEREALE SRL",
        "98765438",
        "RO",
    );
    let buy = |ledger: &mut Ledger, partner, number: &str, kind: &str, line: NewLine| {
        let head = DocumentHeader {
            kind: kind.into(),
            ..header(Direction::In, number, partner, "2026-03-10")
        };
        validated(ledger, &head, &[line]);
    };
    buy(&mut ledger, paying, "A1", "", rated("100", "628", "21"));
    buy(&mut ledger, small, "N1", "", rated("70", "628", "0"));
    buy(&mut ledger, grain, "T1", "T", rated("200", "371", "21"));
    let types: Vec<(String, u8, String, String)> = ledger
        .declaration_394(march())
        .unwrap()
        .partners
        .into_iter()
        .map(|p| {
            let operation = p.documents[0].operation.to_owned();
            (p.name, p.partner_type, operation, p.base.to_string())
        })
        .collect();
    let row = |name: &str, kind, operation: &str, base: &str| {
        (name.to_owned(), kind, operation.to_owned(), base.to_owned())
    };
    assert_eq!(
        types,
        [
            row("FARA PREFIX SRL", 1, "A", "100.00"),
            row("NEPLATITOR SRL", 2, "N", "70.00"),
            row("CEREALE SRL", 1, "C", "200.00"),
        ]
    );
}

/// A company with cash VAT ticks TVA I on all its purchases. Operation AI and the amounts
/// deductible from suppliers with cash VAT are only those of the suppliers that apply it.
#[test]
fn declaration_394_of_a_company_with_cash_vat_tells_its_suppliers_apart() {
    let mut ledger = signed_books();
    let normal = fiscal_partner(
        &mut ledger,
        PartnerKind::Supplier,
        "NORMAL SRL",
        "RO1235",
        "RO",
    );
    let waiting = fiscal_partner(
        &mut ledger,
        PartnerKind::Supplier,
        "INCASARE SRL",
        "RO1243",
        "RO",
    );
    let mut options = ledger.trade_options().unwrap();
    options.cash_vat = true;
    options.cash_vat_suppliers = vec![waiting];
    ledger.save_trade_options(&user(), &options).unwrap();
    for (partner, number, value) in [(normal, "N1", "100"), (waiting, "W1", "200")] {
        let head = DocumentHeader {
            cash_vat: true,
            ..header(Direction::In, number, partner, "2026-03-10")
        };
        let id = validated(&mut ledger, &head, &[rated(value, "628", "21")]);
        let all = ledger.document(id).unwrap().unpaid.to_string();
        ledger
            .pay(&user(), id, &common::payment("2026-03-20", "5121", &all))
            .unwrap();
    }
    let operations: Vec<(String, &str)> = ledger
        .declaration_394(march())
        .unwrap()
        .partners
        .into_iter()
        .map(|p| (p.name, p.documents[0].operation))
        .collect();
    assert_eq!(
        operations,
        [
            ("NORMAL SRL".to_owned(), "A"),
            ("INCASARE SRL".to_owned(), "AI"),
        ]
    );
    let mut about = libreconta_core::company::Company {
        caen: "6201".into(),
        ..company()
    };
    about.tax_code = "98765438".into();
    let file = ledger.declaration_394_xml(&about, march()).unwrap();
    keep("d394-cash-company", &file);
    for part in ["sistemTVA=\"1\"", "tvaDed21=\"21\"", "tvaDedAI21=\"42\""] {
        assert!(file.xml.contains(part), "{part}: {}", file.xml);
    }
}
