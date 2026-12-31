//! Warehouses, articles and documents for the tests of single stock and VAT rules.

use libreconta_core::catalog::{Item, Warehouse};
use libreconta_core::document::{Direction, NewLine};
use libreconta_core::ledger::{Ledger, Settings, StockMethod};
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::{NewStockLine, StockHeader};
use libreconta_core::stock_report::StockFilter;

use super::{day, header, user, validated};

pub fn warehouse(ledger: &mut Ledger, name: &str, at_sale_price: bool) -> i64 {
    let new = Warehouse {
        name: name.into(),
        at_sale_price,
        ..Warehouse::default()
    };
    ledger.save_warehouse(&user(), None, &new).unwrap().id
}

/// An item at 21% with a sale price with VAT.
pub fn item(ledger: &mut Ledger, name: &str, item_type: &str, price: &str) -> i64 {
    let new = Item {
        name: name.into(),
        unit: "buc".into(),
        item_type: item_type.into(),
        vat: Some("21".parse().unwrap()),
        price_with_vat: Some(price.parse().unwrap()),
        ..Item::default()
    };
    ledger.save_item(&user(), None, &new).unwrap().id
}

pub fn line(item: i64, item_type: &str, warehouse: i64, quantity: &str, price: &str) -> NewLine {
    NewLine {
        item_type: Some(item_type.into()),
        warehouse: Some(warehouse),
        item: Some(item),
        quantity: quantity.parse().unwrap(),
        price: price.parse().unwrap(),
        ..NewLine::default()
    }
}

pub fn buy(ledger: &mut Ledger, partner: i64, number: &str, date: &str, new: NewLine) -> i64 {
    validated(
        ledger,
        &header(Direction::In, number, partner, date),
        &[new],
    )
}

pub fn sell(ledger: &mut Ledger, partner: i64, date: &str, new: NewLine) -> i64 {
    validated(ledger, &header(Direction::Out, "", partner, date), &[new])
}

pub fn stock_header(kind: StockKind, date: &str, warehouse: i64) -> StockHeader {
    StockHeader {
        kind,
        number: String::new(),
        date: day(date),
        warehouse: Some(warehouse),
        target: None,
        item: None,
        quantity: Default::default(),
        price: Default::default(),
        notes: String::new(),
    }
}

/// `quantity value` of every row of the stock report at the end of a day.
pub fn stock(ledger: &Ledger, to: &str) -> Vec<String> {
    let filter = StockFilter {
        from: day("2026-01-01"),
        to: day(to),
        ..StockFilter::default()
    };
    ledger
        .stock_report(&filter)
        .unwrap()
        .into_iter()
        .filter(|r| r.left.to_string() != "0.000" || r.left_value.to_string() != "0.00")
        .map(|r| format!("{} {}", r.left, r.left_value))
        .collect()
}

pub fn method(ledger: &mut Ledger, stock_method: StockMethod) {
    let settings = Settings {
        stock_method,
        ..ledger.settings().unwrap()
    };
    ledger.save_settings(&user(), &settings).unwrap();
}

/// A stocktaking filled from the books, with one counted quantity and price.
pub fn count(ledger: &mut Ledger, date: &str, place: i64, goods: i64, quantity: &str, price: &str) {
    let head = stock_header(StockKind::Count, date, place);
    let id = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    let lines = ledger.stock_document(id).unwrap().1;
    let found = NewStockLine {
        item: goods,
        quantity: quantity.parse().unwrap(),
        price: price.parse().unwrap(),
        ..NewStockLine::default()
    };
    let old = lines.iter().find(|l| l.item == goods).map(|l| l.id);
    ledger.save_stock_line(&user(), id, old, &found).unwrap();
    ledger.validate_stock_document(&user(), id).unwrap();
}

/// Turns on lots for one article.
pub fn follow_lots(ledger: &mut Ledger, item: i64) {
    let flags = libreconta_core::lots::ItemFlags {
        item,
        lots: true,
        d394_code: String::new(),
    };
    ledger.save_item_flags(&user(), &flags).unwrap();
    let mut options = ledger.options().unwrap();
    options.lot_tracking = true;
    ledger.save_options(&user(), &options).unwrap();
}

/// A purchase of one lot.
#[allow(clippy::too_many_arguments)]
pub fn buy_lot(
    ledger: &mut Ledger,
    partner: i64,
    date: &str,
    (item, warehouse): (i64, i64),
    lot: &str,
    quantity: &str,
    price: &str,
) {
    let head = header(Direction::In, date, partner, date);
    let id = ledger.save_document(&user(), None, &head).unwrap().id;
    let kind = ledger
        .items()
        .unwrap()
        .into_iter()
        .find(|i| i.id == item)
        .unwrap()
        .item_type;
    let new = line(item, &kind, warehouse, quantity, price);
    let new = ledger.save_line(&user(), id, None, &new).unwrap().id;
    let chosen = libreconta_core::lots::Chosen {
        lot: lot.into(),
        expiry: Some(day("2027-01-01")),
        ..libreconta_core::lots::Chosen::default()
    };
    ledger.choose_line(&user(), id, new, &chosen).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
}

pub fn close_month(ledger: &mut Ledger) {
    ledger.close_vat(&user(), false).unwrap();
    ledger.close_result(&user()).unwrap();
    ledger.close_month(&user()).unwrap();
}
