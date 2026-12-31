//! A consumption voucher, a production whose preset price differs from its consumption and a
//! stocktaking, recorded in the reference program: the entries of the stock step must come out the same.
#![allow(clippy::unwrap_used)]

mod common;

use common::shop::*;
use common::{day, lei, partner, user};
use libreconta_core::ledger::{Ledger, StockMethod};
use libreconta_core::partner::PartnerKind;
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::{NewStockLine, RecipeLine, StockHeader};

const REFERENCE: &str = include_str!("data/reference-count.tsv");

fn recorded(kind: &str) -> Vec<Vec<&'static str>> {
    let rows: Vec<Vec<&str>> = REFERENCE
        .lines()
        .filter_map(|l| l.strip_prefix(kind)?.strip_prefix('\t'))
        .map(|l| l.split('\t').collect())
        .collect();
    assert!(!rows.is_empty(), "{kind}");
    rows
}

#[test]
fn vouchers_productions_and_counts_are_booked_as_in_the_reference() {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2026-03".parse().unwrap())
        .unwrap();
    method(&mut ledger, StockMethod::Average);
    let place = warehouse(&mut ledger, "DEPOZIT", false);
    let from = partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR", 0);
    let mut items = Vec::new();
    for bought in recorded("bought") {
        let id = item(&mut ledger, bought[0], bought[1], "0");
        let goods = line(id, bought[1], place, bought[2], bought[3]);
        buy(&mut ledger, from, bought[0], "2026-03-05", goods);
        items.push(id);
    }
    let [goods, flour] = items[..] else { panic!() };
    let bread = item(&mut ledger, "PAINE", "04", "0");

    let voucher = &recorded("voucher")[0];
    let head = StockHeader {
        notes: voucher[1].into(),
        ..stock_header(StockKind::Consumption, "2026-03-25", place)
    };
    let id = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    let used = NewStockLine {
        item: flour,
        quantity: voucher[0].parse().unwrap(),
        ..NewStockLine::default()
    };
    ledger.save_stock_line(&user(), id, None, &used).unwrap();
    // Nothing is asked, and nothing is booked before the stock step.
    let quiet = libreconta_core::ledger::Actor {
        confirmed: false,
        ..user()
    };
    ledger.validate_stock_document(&quiet, id).unwrap();

    let made = &recorded("production")[0];
    let part = RecipeLine {
        component: flour,
        quantity: "0.5".parse().unwrap(),
    };
    ledger.save_recipe(&user(), bread, &[part]).unwrap();
    let head = StockHeader {
        item: Some(bread),
        quantity: made[0].parse().unwrap(),
        price: made[1].parse().unwrap(),
        ..stock_header(StockKind::Production, "2026-03-26", place)
    };
    let id = ledger.save_stock_document(&quiet, None, &head).unwrap().id;
    ledger.validate_stock_document(&quiet, id).unwrap();
    let (document, _) = ledger.stock_document(id).unwrap();
    assert_eq!(document.value, lei(made[3]));
    assert_eq!(document.lines_value, lei(made[4]));

    let tool = &recorded("tool")[0];
    let hammer = item(&mut ledger, tool[0], "06", "0");
    let bought = line(hammer, "06", place, tool[1], tool[2]);
    buy(&mut ledger, from, "OI1", "2026-03-27", bought);
    for (kind, date, quantity, notes) in [
        (StockKind::Use, "2026-03-28", tool[3], tool[4]),
        (StockKind::Scrap, "2026-03-30", tool[5], ""),
    ] {
        let head = StockHeader {
            notes: notes.into(),
            ..stock_header(kind, date, place)
        };
        let id = ledger.save_stock_document(&user(), None, &head).unwrap().id;
        let moved = NewStockLine {
            item: hammer,
            quantity: quantity.parse().unwrap(),
            ..NewStockLine::default()
        };
        ledger.save_stock_line(&user(), id, None, &moved).unwrap();
        ledger.validate_stock_document(&quiet, id).unwrap();
    }

    let head = stock_header(StockKind::Count, "2026-03-31", place);
    let id = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    for (count, item) in recorded("count").iter().zip([goods, flour]) {
        let lines = ledger.stock_document(id).unwrap().1;
        let old = lines.iter().find(|l| l.item == item).unwrap();
        let found = NewStockLine {
            item,
            quantity: count[1].parse().unwrap(),
            price: old.price,
            ..NewStockLine::default()
        };
        ledger
            .save_stock_line(&user(), id, Some(old.id), &found)
            .unwrap();
    }
    ledger.validate_stock_document(&quiet, id).unwrap();

    let entries: Vec<Vec<String>> = ledger
        .close_stock(&user())
        .unwrap()
        .into_iter()
        .filter(|e| e.date >= day("2026-03-25"))
        .map(|e| {
            vec![
                e.date.to_string(),
                e.debit.to_string(),
                e.credit.to_string(),
                e.amount.to_string(),
                e.explanation,
            ]
        })
        .collect();
    assert_eq!(entries, recorded("entry"));
}
