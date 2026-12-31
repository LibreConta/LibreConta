//! A warehouse at sale price next to a plain one: a purchase, a sale, a price change and a
//! transfer, with the figures that the reference program produced.
#![allow(clippy::unwrap_used)]

mod common;

use common::{books, customer, day, header, lei, supplier, user, validated};
use libreconta_core::catalog::{Item, Warehouse};
use libreconta_core::document::{Direction, NewLine};
use libreconta_core::ledger::Ledger;
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::{NewStockLine, StockHeader};

const REFERENCE: &str = include_str!("data/reference-retail.tsv");

fn recorded(kind: &str) -> Vec<Vec<&'static str>> {
    REFERENCE
        .lines()
        .filter_map(|l| l.strip_prefix(kind)?.strip_prefix('\t'))
        .map(|l| l.split('\t').collect())
        .collect()
}

/// The reference program writes its texts without Romanian marks.
fn plain(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'ă' | 'â' => 'a',
            'ț' => 't',
            'ș' => 's',
            'î' => 'i',
            c => c,
        })
        .collect()
}

fn stock_header(kind: StockKind, date: &str) -> StockHeader {
    StockHeader {
        kind,
        number: String::new(),
        date: day(date),
        warehouse: None,
        target: None,
        item: None,
        quantity: Default::default(),
        price: Default::default(),
        notes: String::new(),
    }
}

fn stock_document(ledger: &mut Ledger, header: &StockHeader, line: &NewStockLine) -> i64 {
    let id = ledger
        .save_stock_document(&user(), None, header)
        .unwrap()
        .id;
    ledger.save_stock_line(&user(), id, None, line).unwrap();
    ledger.validate_stock_document(&user(), id).unwrap();
    id
}

#[test]
fn a_warehouse_at_sale_price_books_like_the_reference() {
    let mut ledger = books();
    let (from, to) = (supplier(&mut ledger), customer(&mut ledger));
    let mut place = |name: &str, at_sale_price| {
        let new = Warehouse {
            name: name.into(),
            at_sale_price,
            ..Warehouse::default()
        };
        ledger.save_warehouse(&user(), None, &new).unwrap().id
    };
    let (store, shelf) = (place("DEPOZIT", false), place("RAFT", true));
    let item = Item {
        name: "PRODUS STOC".into(),
        unit: "BUC".into(),
        vat: Some("21".parse().unwrap()),
        item_type: "01".into(),
        price: Some("20".parse().unwrap()),
        ..Item::default()
    };
    let item = ledger.save_item(&user(), None, &item).unwrap().id;
    let line = |warehouse, quantity: &str, price: &str| NewLine {
        item_type: Some("01".into()),
        warehouse: Some(warehouse),
        item: Some(item),
        quantity: quantity.parse().unwrap(),
        price: price.parse().unwrap(),
        ..NewLine::default()
    };
    // The plain warehouse holds pieces at 12.3333, as in the recorded company.
    let head = header(Direction::In, "D1", from, "2026-01-05");
    validated(&mut ledger, &head, &[line(store, "15", "12.3333")]);

    let bought = &recorded("purchase")[0];
    let head = header(Direction::In, bought[1], from, "2026-01-12");
    let bought = validated(&mut ledger, &head, &[line(shelf, bought[3], bought[4])]);
    let note: Vec<String> = ledger
        .document_entries(bought)
        .unwrap()
        .iter()
        .map(|e| {
            let explanation = plain(&e.explanation).replace(" FURNIZOR", "");
            let credit = e.credit.to_string().replace(".00001", "");
            format!("{}\t{credit}\t{}\t{explanation}", e.debit, e.amount)
        })
        .collect();
    let expected: Vec<String> = recorded("note").iter().map(|r| r.join("\t")).collect();
    assert_eq!(note, expected);
    let entries = ledger.document_entries(bought).unwrap();
    let header_of = |at: usize| entries[at].header_explanation.as_deref();
    assert_eq!(header_of(1), None);
    assert_eq!(header_of(2), Some("Adaos+TVA neex. FURNIZOR"));

    let sold = &recorded("sale")[0];
    let head = header(Direction::Out, sold[1], to, "2026-01-13");
    let sale = validated(&mut ledger, &head, &[line(shelf, sold[3], sold[4])]);
    let markups = ledger.sale_markups().unwrap();
    assert_eq!(markups.documents[&sale].to_string(), sold[5]);

    let change = &recorded("price")[0];
    let line = NewStockLine {
        item,
        price: change[4].parse().unwrap(),
        ..NewStockLine::default()
    };
    let head = StockHeader {
        warehouse: Some(shelf),
        ..stock_header(StockKind::Price, "2026-01-14")
    };
    stock_document(&mut ledger, &head, &line);
    let moved = &recorded("transfer")[0];
    let line = NewStockLine {
        item,
        quantity: moved[4].parse().unwrap(),
        ..NewStockLine::default()
    };
    let head = StockHeader {
        warehouse: Some(store),
        target: Some(shelf),
        ..stock_header(StockKind::Transfer, "2026-01-15")
    };
    let transfer = stock_document(&mut ledger, &head, &line);
    let value = ledger.stock_document(transfer).unwrap().0.value;
    assert_eq!(value, lei(moved[5]));

    let booked: Vec<String> = ledger
        .close_stock(&user())
        .unwrap()
        .iter()
        .map(|e| {
            let explanation = plain(&e.explanation).replace("CLIENT", "CLIENT UNU");
            let date = e.date.to_string().replace("-01-", "-03-");
            format!(
                "{date}\t{}\t{}\t{}\t{explanation}",
                e.debit, e.credit, e.amount
            )
        })
        .collect();
    let expected: Vec<String> = recorded("entry")
        .iter()
        .map(|r| [r[0], r[2], r[3], r[4], r[5]].join("\t"))
        .collect();
    let sorted = |mut rows: Vec<String>| {
        rows.sort();
        rows
    };
    assert_eq!(sorted(booked), sorted(expected));
}
