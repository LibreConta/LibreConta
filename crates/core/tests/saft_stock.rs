//! The stock declaration of SAF-T: the movements lead from the opening stock to the closing
//! one, and stock kept at sale price is reported at its cost.
//!
//! The answers of ANAF to the questions on D406 (version 1.2, April 2022) define UnitPrice as
//! the unit cost of the stock records, and leave out goods kept by value alone.
#![allow(clippy::unwrap_used)]

mod common;

use common::shop::*;
use common::{balance, books, dump, supplier, user};
use libreconta_core::decimal::Quantity;
use libreconta_core::ledger::Ledger;
use libreconta_core::money::Money;
use libreconta_core::saft::{Declaration, SaftCompany, SaftData, SaftRequest};
use libreconta_core::statements::GeneralData;
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::NewStockLine;

fn company() -> SaftCompany {
    SaftCompany {
        name: "FIRMA SRL".into(),
        tax_code: "RO1235".into(),
        county: "CJ".into(),
        city: "Cluj-Napoca".into(),
        address: "Str. A 1".into(),
        iban: "RO49AAAA1B31007593840000".into(),
    }
}

/// The stock of January, also written for the validator of the tax office.
fn declared(ledger: &mut Ledger, name: &str) -> SaftData {
    let data = GeneralData {
        contact_first_name: "Ion".into(),
        contact_last_name: "Popescu".into(),
        phone: "0264000000".into(),
        ..GeneralData::default()
    };
    ledger.save_general_data(&user(), &data).unwrap();
    let request = SaftRequest {
        declaration: Declaration::Stock,
        month: "2026-01".parse().unwrap(),
        test: true,
        vat_status: String::new(),
    };
    let mut bytes = Vec::new();
    ledger
        .saft_file(&company(), &request)
        .unwrap()
        .write(&mut bytes)
        .unwrap();
    dump(name, &bytes);
    ledger.saft_preview(&company(), &request).unwrap()
}

/// Opening value, the sum of the movements and closing value. Each line leads from its opening
/// to its closing stock by what came in and what went out.
fn totals(data: &SaftData) -> (Money, Money, Money) {
    for s in &data.stock {
        assert_eq!(
            s.opening_value + s.in_value - s.out_value,
            s.closing_value,
            "{}",
            s.product
        );
        let units = |text: &str| text.parse::<Quantity>().unwrap().units();
        assert_eq!(
            units(&s.opening_quantity) + units(&s.in_quantity) - units(&s.out_quantity),
            units(&s.closing_quantity),
            "{}",
            s.product
        );
    }
    (
        data.stock.iter().map(|s| s.opening_value).sum(),
        data.movements.iter().map(|m| m.change).sum(),
        data.stock.iter().map(|s| s.closing_value).sum(),
    )
}

/// Ten pieces bought at 5.00 and counted at a carried price of 6.00, or of 4.00.
#[test]
fn a_change_of_value_alone_is_a_movement() {
    for (price, closing, code, name) in [
        ("6", "60.00", "100", "d406-stocks-dearer"),
        ("4", "40.00", "101", "d406-stocks-cheaper"),
    ] {
        let mut ledger = books();
        let place = warehouse(&mut ledger, "DEPOZIT", false);
        let goods = item(&mut ledger, "MARFA", "01", "0");
        let from = supplier(&mut ledger);
        let new = line(goods, "01", place, "10", "5");
        buy(&mut ledger, from, "F1", "2026-01-05", new);
        count(&mut ledger, "2026-01-31", place, goods, "10", price);
        let data = declared(&mut ledger, &format!("{name}.xml"));
        let (opening, moved, end) = totals(&data);
        assert_eq!(end.to_string(), closing);
        assert_eq!(opening + moved, end);
        let last = data.movements.last().unwrap();
        assert_eq!((last.code, last.quantity.as_str()), (code, "0.000"));
    }
}

/// 371 holds the sale value; its difference accounts 378 and 4428 hold what is above the
/// cost. The file gives the cost.
#[test]
fn stock_at_sale_price_is_reported_at_cost() {
    let mut ledger = books();
    let shop = warehouse(&mut ledger, "RAFT", true);
    let goods = item(&mut ledger, "MARFA", "01", "24.20");
    let from = supplier(&mut ledger);
    let new = line(goods, "01", shop, "10", "10");
    buy(&mut ledger, from, "F1", "2026-01-05", new);
    let data = declared(&mut ledger, "d406-stocks-retail.xml");
    assert_eq!(
        (
            balance(&ledger, "371"),
            balance(&ledger, "378"),
            balance(&ledger, "4428")
        ),
        (
            "242.00".to_owned(),
            "-100.00".to_owned(),
            "-42.00".to_owned()
        )
    );
    let (opening, moved, closing) = totals(&data);
    assert_eq!(closing.to_string(), "100.00");
    assert_eq!(opening + moved, closing);
    assert_eq!(data.stock[0].unit_price.to_string(), "10.00");
}

/// Objects in use are no longer in a warehouse, so the file lists them leaving it and nothing
/// after that.
#[test]
fn an_object_given_in_use_leaves_the_declared_stock_once() {
    let mut ledger = books();
    let place = warehouse(&mut ledger, "DEPOZIT", false);
    let chair = item(&mut ledger, "SCAUN", "06", "0");
    let from = supplier(&mut ledger);
    let new = line(chair, "06", place, "2", "100");
    buy(&mut ledger, from, "F1", "2026-01-05", new);
    let head = stock_header(StockKind::Use, "2026-01-10", place);
    let id = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    let given = NewStockLine {
        item: chair,
        quantity: "1".parse().unwrap(),
        ..NewStockLine::default()
    };
    ledger.save_stock_line(&user(), id, None, &given).unwrap();
    ledger.validate_stock_document(&user(), id).unwrap();
    let data = declared(&mut ledger, "d406-stocks-in-use.xml");
    let (opening, moved, closing) = totals(&data);
    assert_eq!(closing.to_string(), "100.00");
    assert_eq!(opening + moved, closing);
}
