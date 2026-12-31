//! A production of March 2026 with a recipe at average cost, recorded in the reference program: the price
//! it proposes and the entries of the stock step must come out the same.
#![allow(clippy::unwrap_used)]

mod common;

use common::{day, header, user, validated};
use libreconta_core::Error;
use libreconta_core::catalog::{Item, Warehouse};
use libreconta_core::document::{Direction, NewLine};
use libreconta_core::ledger::{Actor, Ledger, Settings, StockMethod};
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::{RecipeLine, StockHeader};

const REFERENCE: &str = include_str!("data/reference-production.tsv");

/// The recorded rows of one kind, split into their columns.
fn recorded(kind: &str) -> Vec<Vec<&'static str>> {
    let rows: Vec<Vec<&str>> = REFERENCE
        .lines()
        .filter_map(|l| l.strip_prefix(kind)?.strip_prefix('\t'))
        .map(|l| l.split('\t').collect())
        .collect();
    assert!(!rows.is_empty(), "{kind}");
    rows
}

fn item(ledger: &mut Ledger, name: &str, item_type: &str) -> Item {
    let new = Item {
        name: name.into(),
        unit: "BUC".into(),
        item_type: item_type.into(),
        ..Item::default()
    };
    ledger.save_item(&user(), None, &new).unwrap()
}

struct Session {
    ledger: Ledger,
    production: i64,
    /// The question of the validation when it is not answered yet.
    question: String,
}

fn session() -> Session {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2026-03".parse().unwrap())
        .unwrap();
    let settings = Settings {
        stock_method: StockMethod::Average,
        ..ledger.settings().unwrap()
    };
    ledger.save_settings(&user(), &settings).unwrap();
    let warehouse = Warehouse {
        name: "DEPOZIT".into(),
        ..Warehouse::default()
    };
    let warehouse = ledger.save_warehouse(&user(), None, &warehouse).unwrap().id;
    let supplier = Partner {
        name: "FURNIZOR".into(),
        ..Partner::default()
    };
    let supplier = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &supplier)
        .unwrap()
        .id;
    // The item of the earlier part of the session, so the codes come out as recorded.
    item(&mut ledger, "PRODUS STOC", "01");

    let bought = &recorded("purchase")[0];
    let flour = item(&mut ledger, bought[0], "02");
    let line = NewLine {
        item_type: Some(flour.item_type.clone()),
        warehouse: Some(warehouse),
        item: Some(flour.id),
        quantity: bought[2].parse().unwrap(),
        price: bought[3].parse().unwrap(),
        ..NewLine::default()
    };
    let purchase = header(Direction::In, "P1", supplier, "2026-03-05");
    validated(&mut ledger, &purchase, &[line]);

    let recipe = &recorded("recipe")[0];
    let bread = item(&mut ledger, recipe[0], "04");
    assert_eq!(recipe[1], flour.name);
    let part = RecipeLine {
        component: flour.id,
        quantity: recipe[2].parse().unwrap(),
    };
    ledger.save_recipe(&user(), bread.id, &[part]).unwrap();

    let made = &recorded("production")[0];
    let note = StockHeader {
        kind: StockKind::Production,
        number: String::new(),
        date: day("2026-03-10"),
        warehouse: Some(warehouse),
        target: None,
        item: Some(bread.id),
        quantity: made[0].parse().unwrap(),
        price: Default::default(),
        notes: String::new(),
    };
    // The lines come from the recipe as soon as the header is saved.
    let production = ledger.save_stock_document(&user(), None, &note).unwrap().id;
    let undecided = Actor {
        confirmed: false,
        ..user()
    };
    let question = match ledger.validate_stock_document(&undecided, production) {
        Err(Error::Confirm(question)) => question,
        other => panic!("{other:?}"),
    };
    ledger.validate_stock_document(&user(), production).unwrap();
    Session {
        ledger,
        production,
        question,
    }
}

#[test]
fn the_recorded_file_holds_only_the_compared_kinds() {
    let kinds = ["purchase", "recipe", "production", "entry"];
    let compared: usize = kinds.iter().map(|kind| recorded(kind).len()).sum();
    let all = REFERENCE
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .count();
    assert_eq!(compared, all);
}

#[test]
fn the_preset_price_and_the_values_equal_the_reference() {
    let session = session();
    let made = &recorded("production")[0];
    assert!(session.question.contains(made[1]), "{}", session.question);
    let (document, _) = session.ledger.stock_document(session.production).unwrap();
    assert_eq!(document.header.price.to_string(), made[1]);
    assert_eq!(document.value.to_string(), made[2]);
    assert_eq!(document.lines_value.to_string(), made[3]);
}

#[test]
fn the_entries_of_the_stock_step_equal_the_reference() {
    let mut session = session();
    let entries: Vec<Vec<String>> = session
        .ledger
        .close_stock(&user())
        .unwrap()
        .into_iter()
        .map(|e| {
            vec![
                e.debit.to_string(),
                e.credit.to_string(),
                e.amount.to_string(),
                e.explanation,
            ]
        })
        .collect();
    assert_eq!(entries, recorded("entry"));
}
