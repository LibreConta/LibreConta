//! An import with customs charges and a sale in currency collected at two other rates,
//! recorded in the reference program.
#![allow(clippy::unwrap_used)]

mod common;

use common::{day, header, lei, line, sym, user};
use libreconta_core::document::Direction;
use libreconta_core::fx::{FxHeader, NewFxLine};
use libreconta_core::fx_treasury::FxPayment;
use libreconta_core::ledger::Ledger;
use libreconta_core::partner::{Partner, PartnerKind};

const REFERENCE: &str = include_str!("data/reference-abroad.tsv");

fn recorded(kind: &str) -> Vec<Vec<&'static str>> {
    let rows: Vec<Vec<&str>> = REFERENCE
        .lines()
        .filter_map(|l| l.strip_prefix(kind)?.strip_prefix('\t'))
        .map(|l| l.split('\t').collect())
        .collect();
    assert!(!rows.is_empty(), "{kind}");
    rows
}

fn partner(ledger: &mut Ledger, kind: PartnerKind, name: &str, code: &str, country: &str) -> i64 {
    let new = Partner {
        name: name.into(),
        tax_code: code.into(),
        country: country.into(),
        ..Partner::default()
    };
    ledger.save_partner(&user(), kind, None, &new).unwrap().id
}

/// A validated document in EUR at 5.0000.
fn document(
    ledger: &mut Ledger,
    direction: Direction,
    number: &str,
    partner: i64,
    date: &str,
    new: &NewFxLine,
) -> i64 {
    let head = FxHeader {
        header: header(direction, number, partner, date),
        currency: "EUR".into(),
        rate: Some("5".parse().unwrap()),
        reception_rate: None,
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    };
    let id = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    ledger.save_fx_line(&user(), id, None, new).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    id
}

#[test]
fn an_import_and_a_sale_in_currency_are_booked_as_in_the_reference() {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2026-03".parse().unwrap())
        .unwrap();
    let swiss = partner(
        &mut ledger,
        PartnerKind::Supplier,
        "SWISS AG",
        "CHE123456788",
        "CH",
    );
    let client = partner(
        &mut ledger,
        PartnerKind::Customer,
        "CLIENT UNU",
        "RO1243",
        "RO",
    );
    let goods = NewFxLine {
        line: line("10", "20", "371"),
        duty: Some(lei("50")),
        commission: Some(lei("10")),
        excise: Some(lei("30")),
        ..NewFxLine::default()
    };
    document(
        &mut ledger,
        Direction::In,
        "IMP1",
        swiss,
        "2026-03-13",
        &goods,
    );
    let services = NewFxLine {
        line: line("1", "100", "704"),
        ..NewFxLine::default()
    };
    let sale = document(
        &mut ledger,
        Direction::Out,
        "1",
        client,
        "2026-03-14",
        &services,
    );
    for (date, rate) in [("2026-03-16", "5.1"), ("2026-03-18", "4.9")] {
        let payment = FxPayment {
            date: day(date),
            account: sym("5124"),
            amount: lei("60.50"),
            rate: Some(rate.parse().unwrap()),
            number: "1".into(),
            ..ledger.fx_payment_defaults(sale).unwrap()
        };
        ledger.pay_fx(&user(), sale, &payment).unwrap();
    }

    let (from, to) = (day("2026-03-01"), day("2026-03-31"));
    let entries: Vec<Vec<String>> = ledger
        .entries(from, to)
        .unwrap()
        .into_iter()
        .map(|e| {
            vec![
                e.date.to_string(),
                e.document,
                e.debit.to_string(),
                e.credit.to_string(),
                e.amount.to_string(),
                e.explanation,
            ]
        })
        .collect();
    assert_eq!(entries, recorded("entry"));

    let journal: Vec<Vec<String>> = ledger
        .vat_journal(Direction::In, from, to)
        .unwrap()
        .rows
        .into_iter()
        .map(|r| {
            vec![
                r.reference.to_owned(),
                r.amounts.total.to_string(),
                r.amounts.base.to_string(),
                r.amounts.vat.to_string(),
            ]
        })
        .collect();
    assert_eq!(journal, recorded("journal"));
}
