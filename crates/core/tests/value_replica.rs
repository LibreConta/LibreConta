//! Purchases into a global-value warehouse and its discharge with the K coefficient,
//! recorded in the reference program.
#![allow(clippy::unwrap_used)]

mod common;

use common::{customer, day, header, supplier, sym, user, validated};
use libreconta_core::catalog::{Warehouse, WarehouseKind};
use libreconta_core::document::{Direction, NewLine};
use libreconta_core::ledger::{Entry, Ledger};

const REFERENCE: &str = include_str!("data/reference-value.tsv");

fn recorded(kind: &str) -> Vec<Vec<&'static str>> {
    let rows: Vec<Vec<&str>> = REFERENCE
        .lines()
        .filter_map(|l| l.strip_prefix(kind)?.strip_prefix('\t'))
        .map(|l| l.split('\t').collect())
        .collect();
    assert!(!rows.is_empty(), "{kind}");
    rows
}

fn shown(entries: Vec<Entry>) -> Vec<Vec<String>> {
    entries
        .into_iter()
        .map(|e| {
            vec![
                e.debit.to_string(),
                e.credit.to_string(),
                e.amount.to_string(),
                e.explanation,
            ]
        })
        .collect()
}

#[test]
fn the_discharge_with_the_coefficient_equals_the_reference() {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2026-03".parse().unwrap())
        .unwrap();
    let kiosk = Warehouse {
        name: "CHIOSC".into(),
        kind: WarehouseKind::GlobalValue,
        analytic_371: Some(sym("371.4")),
        analytic_378: Some(sym("378.4")),
        analytic_4428: Some(sym("4428.4")),
        analytic_607: Some(sym("607.4")),
        analytic_707: Some(sym("707.4")),
        vat: Some("21".parse().unwrap()),
        ..Warehouse::default()
    };
    let kiosk = ledger.save_warehouse(&user(), None, &kiosk).unwrap().id;
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    let line = |price: &str, sale: Option<&str>| NewLine {
        warehouse: Some(kiosk),
        name: "MARFA GV".into(),
        unit: "BUC".into(),
        rate: Some("21".parse().unwrap()),
        quantity: "1".parse().unwrap(),
        price: price.parse().unwrap(),
        sale_price: sale.map(|p| p.parse().unwrap()),
        ..NewLine::default()
    };
    for row in recorded("purchase") {
        let head = header(Direction::In, row[0], from, row[1]);
        validated(&mut ledger, &head, &[line(row[2], Some(row[3]))]);
    }
    let note: Vec<Entry> = ledger
        .entries(day("2026-03-13"), day("2026-03-13"))
        .unwrap();
    assert_eq!(shown(note), recorded("note"));
    for row in recorded("sale") {
        let head = header(Direction::Out, "", to, row[0]);
        validated(&mut ledger, &head, &[line(row[1], None)]);
    }
    let booked = ledger.close_discharge(&user()).unwrap();
    assert_eq!(shown(booked), recorded("entry"));
}
