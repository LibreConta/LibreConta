//! Production orders of the variable production with their hand-overs, the numbers as seen
//! in the reference program, and production notes from a list of products.
#![allow(clippy::unwrap_used)]

mod common;

use common::shop::*;
use common::{books, day, supplier, user};
use libreconta_core::Error;
use libreconta_core::catalog::{Group, GroupCategory};
use libreconta_core::import_file::read;
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::production_order::{OrderState, ProductionImportOptions, ProductionOrder};
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::{NewStockLine, RecipeLine};
use libreconta_core::stock_report::Report;

/// Refuses every question.
fn undecided() -> Actor {
    Actor {
        confirmed: false,
        ..user()
    }
}

struct Bakery {
    ledger: Ledger,
    depot: i64,
    shop: i64,
    bread: i64,
}

/// 100 kg of flour at 3.00 in January, and bread that takes half a kilogram of it.
fn bakery(variable: bool) -> Bakery {
    let mut ledger = books();
    let depot = warehouse(&mut ledger, "DEPOZIT", false);
    let shop = warehouse(&mut ledger, "MAGAZIN", false);
    let flour = item(&mut ledger, "FAINA", "02", "0");
    let bread = item(&mut ledger, "PAINE", "04", "0");
    let from = supplier(&mut ledger);
    let bought = line(flour, "02", depot, "100", "3");
    buy(&mut ledger, from, "MP1", "2026-01-02", bought);
    let part = RecipeLine {
        component: flour,
        quantity: "0.5".parse().unwrap(),
    };
    ledger.save_recipe(&user(), bread, &[part]).unwrap();
    // The flour is taken from the depot, wherever the bread goes.
    let mut card = ledger.recipe_card(bread).unwrap();
    card.lines[0].warehouse = Some(depot);
    ledger.save_recipe_card(&user(), bread, &card).unwrap();
    let mut options = ledger.options().unwrap();
    options.variable_production = variable;
    ledger.save_options(&user(), &options).unwrap();
    Bakery {
        ledger,
        depot,
        shop,
        bread,
    }
}

impl Bakery {
    fn order(&mut self) -> i64 {
        let new = ProductionOrder {
            number: "C-7".into(),
            date: day("2026-01-03"),
            item: self.bread,
            quantity: "100".parse().unwrap(),
            price: "2".parse().unwrap(),
            notes: String::new(),
        };
        let saved = self.ledger.save_production_order(&user(), None, &new);
        saved.unwrap().id
    }

    fn hand_over(&mut self, order: i64, date: &str, quantity: &str) -> i64 {
        let mut head = stock_header(StockKind::Production, date, self.shop);
        head.quantity = quantity.parse().unwrap();
        let made = self.ledger.add_handover(&user(), order, &head).unwrap();
        // The article and the price come from the order.
        assert_eq!(made.header.item, Some(self.bread));
        assert_eq!(made.header.price.to_string(), "2.0000");
        made.id
    }

    fn validate(&mut self, note: i64) {
        self.ledger.validate_consumption(&user(), note).unwrap();
        self.ledger.validate_stock_document(&user(), note).unwrap();
    }

    fn state(&self, order: i64) -> OrderState {
        self.ledger.production_order(order).unwrap()
    }
}

/// Handed value, consumption and pieces of an order.
fn sums(state: &OrderState) -> [String; 3] {
    [
        state.handed_value.to_string(),
        state.consumed.to_string(),
        state.handed.to_string(),
    ]
}

#[test]
fn an_order_is_handed_over_in_parts_as_in_the_reference() {
    let mut bakery = bakery(true);
    let order = bakery.order();
    assert_eq!(bakery.state(order).value.to_string(), "200.00");
    let first = bakery.hand_over(order, "2026-01-10", "30");
    let lines = bakery.ledger.stock_document(first).unwrap().1;
    assert_eq!(lines[0].quantity.to_string(), "15.000");
    // Nothing counts before its validation, and the consumption goes first.
    assert_eq!(sums(&bakery.state(order)), ["0.00", "0.00", "0.000"]);
    assert!(
        bakery
            .ledger
            .validate_stock_document(&user(), first)
            .is_err()
    );
    bakery.ledger.validate_consumption(&user(), first).unwrap();
    assert_eq!(sums(&bakery.state(order)), ["0.00", "45.00", "0.000"]);
    bakery
        .ledger
        .validate_stock_document(&user(), first)
        .unwrap();
    assert_eq!(sums(&bakery.state(order)), ["60.00", "45.00", "30.000"]);

    // More than was ordered can be handed over: the output is not known before.
    let second = bakery.hand_over(order, "2026-01-20", "80");
    bakery.validate(second);
    let state = bakery.state(order);
    assert_eq!(sums(&state), ["220.00", "165.00", "110.000"]);
    assert_eq!(state.documents, [first, second]);
    assert_eq!(
        stock(&bakery.ledger, "2026-01-31"),
        ["45.000 135.00", "110.000 220.00"]
    );
    let entries: Vec<String> = bakery
        .ledger
        .close_stock(&user())
        .unwrap()
        .into_iter()
        .map(|e| format!("{} {}={} {}", e.date, e.debit, e.credit, e.amount))
        .collect();
    assert_eq!(
        entries,
        [
            "2026-01-10 601=301 45.00",
            "2026-01-10 345=711 60.00",
            "2026-01-20 601=301 120.00",
            "2026-01-20 345=711 160.00",
        ]
    );
}

/// An order without a hand-over in the month leaves its consumption as production in
/// progress at the month end.
#[test]
fn what_an_order_consumed_before_its_hand_over_is_in_progress() {
    let mut bakery = bakery(true);
    let order = bakery.order();
    let note = bakery.hand_over(order, "2026-02-10", "30");
    let line = bakery.ledger.stock_document(note).unwrap().1.remove(0);
    let change = NewStockLine {
        item: line.item,
        warehouse: line.warehouse,
        quantity: line.quantity,
        date: Some(day("2026-01-25")),
        ..Default::default()
    };
    bakery
        .ledger
        .save_stock_line(&user(), note, Some(line.id), &change)
        .unwrap();
    bakery.ledger.validate_consumption(&user(), note).unwrap();
    let entries: Vec<String> = bakery
        .ledger
        .close_stock(&user())
        .unwrap()
        .into_iter()
        .map(|e| format!("{} {}={} {}", e.date, e.debit, e.credit, e.amount))
        .collect();
    assert_eq!(
        entries,
        [
            "2026-01-25 601=301 45.00",
            "2026-01-31 331=711 45.00",
            "2026-02-01 711=331 45.00",
        ]
    );
}

#[test]
fn an_order_goes_only_without_validated_notes_and_takes_the_others_with_it() {
    let mut bakery = bakery(true);
    let order = bakery.order();
    let note = bakery.hand_over(order, "2026-01-10", "30");
    bakery.validate(note);
    let delete = |b: &mut Bakery| b.ledger.delete_production_order(&user(), order);
    let refused = delete(&mut bakery).unwrap_err().to_string();
    assert!(refused.contains("toate bonurile de producție"), "{refused}");
    bakery
        .ledger
        .devalidate_stock_document(&user(), note)
        .unwrap();
    let refused = delete(&mut bakery).unwrap_err().to_string();
    assert!(refused.contains("toate consumurile"), "{refused}");
    bakery.ledger.devalidate_consumption(&user(), note).unwrap();
    delete(&mut bakery).unwrap();
    assert!(bakery.ledger.stock_document(note).is_err());
    assert!(bakery.ledger.production_order(order).is_err());
}

#[test]
fn a_closed_order_takes_no_change_until_it_is_opened_again() {
    let mut bakery = bakery(true);
    let order = bakery.order();
    let note = bakery.hand_over(order, "2026-01-10", "30");
    let close = |b: &mut Bakery, actor: &Actor| {
        let date = day("2026-01-31");
        b.ledger.close_production_order(actor, order, date)
    };
    // The note must be finished first; then a part that is missing is asked about.
    assert!(matches!(close(&mut bakery, &user()), Err(Error::Rule(_))));
    bakery.validate(note);
    match close(&mut bakery, &undecided()) {
        Err(Error::Confirm(question)) => assert!(question.contains("30.000 din 100.000")),
        other => panic!("{other:?}"),
    }
    close(&mut bakery, &user()).unwrap();
    let mut head = stock_header(StockKind::Production, "2026-01-20", bakery.shop);
    head.quantity = "5".parse().unwrap();
    assert!(bakery.ledger.add_handover(&user(), order, &head).is_err());
    assert!(
        bakery
            .ledger
            .devalidate_stock_document(&user(), note)
            .is_err()
    );
    assert!(
        bakery
            .ledger
            .delete_production_order(&user(), order)
            .is_err()
    );
    let listed = |b: &Bakery, from: &str| {
        let orders = b.ledger.production_orders(day(from), day("2026-12-31"));
        orders.unwrap().len()
    };
    // Of the orders before the interval only the open ones show.
    assert_eq!(
        (listed(&bakery, "2026-01-01"), listed(&bakery, "2026-02-01")),
        (1, 0)
    );
    bakery
        .ledger
        .reopen_production_order(&user(), order)
        .unwrap();
    assert_eq!(listed(&bakery, "2026-02-01"), 1);
    bakery.ledger.add_handover(&user(), order, &head).unwrap();
}

#[test]
fn a_hand_over_keeps_the_article_of_its_order_and_its_copy_stays_with_it() {
    let mut bakery = bakery(true);
    let order = bakery.order();
    let note = bakery.hand_over(order, "2026-01-10", "30");
    let other = item(&mut bakery.ledger, "CHIFLA", "04", "0");
    let mut head = bakery.ledger.stock_document(note).unwrap().0.header;
    head.item = Some(other);
    assert!(
        bakery
            .ledger
            .save_stock_document(&user(), Some(note), &head)
            .is_err()
    );
    let mut wanted = bakery.state(order).order;
    wanted.item = other;
    assert!(
        bakery
            .ledger
            .save_production_order(&user(), Some(order), &wanted)
            .is_err()
    );
    // A new price of the order leaves the note as it is, as in the reference program.
    wanted.item = bakery.bread;
    wanted.price = "3".parse().unwrap();
    bakery
        .ledger
        .save_production_order(&user(), Some(order), &wanted)
        .unwrap();
    let kept = bakery.ledger.stock_document(note).unwrap().0.header.price;
    assert_eq!(kept.to_string(), "2.0000");
    let copy = bakery
        .ledger
        .duplicate_stock_document(&user(), note, day("2026-01-15"))
        .unwrap();
    assert_eq!(bakery.state(order).documents, [note, copy]);
    bakery.validate(copy);
}

/// The report of a month names the order, and a product brings along what it consumed in the
/// month before.
#[test]
fn the_production_report_names_the_order_and_all_that_a_product_consumed() {
    let mut bakery = bakery(true);
    let order = bakery.order();
    let note = bakery.hand_over(order, "2026-02-10", "30");
    let line = bakery.ledger.stock_document(note).unwrap().1.remove(0);
    let change = NewStockLine {
        item: line.item,
        warehouse: line.warehouse,
        quantity: line.quantity,
        date: Some(day("2026-01-25")),
        ..NewStockLine::default()
    };
    bakery
        .ledger
        .save_stock_line(&user(), note, Some(line.id), &change)
        .unwrap();
    bakery.validate(note);
    let shown = |from: &str, to: &str| -> Vec<String> {
        let rows = bakery
            .ledger
            .commercial_report(Report::Production, day(from), day(to))
            .unwrap();
        rows.iter()
            .map(|r| format!("{} {} {} {}", r.kind, r.date, r.value, r.order))
            .collect()
    };
    assert_eq!(
        shown("2026-02-01", "2026-02-28"),
        ["Consum 2026-01-25 45.00 C-7", "Produs 2026-02-10 60.00 C-7"]
    );
    // In January the consumption stands alone: its product is not handed over yet.
    assert_eq!(
        shown("2026-01-01", "2026-01-31"),
        ["Consum 2026-01-25 45.00 C-7"]
    );
}

fn import(
    bakery: &mut Bakery,
    actor: &Actor,
    text: &str,
    warehouse: Option<i64>,
) -> Result<libreconta_core::production_order::ProductionImport, Error> {
    let data = read("produse.csv", text.as_bytes()).unwrap();
    let options = ProductionImportOptions {
        warehouse,
        ..Default::default()
    };
    bakery
        .ledger
        .import_productions(actor, &data, &options, day("2026-01-28"))
}

/// The reference program makes a note of each row, dated today without a date, with its recipe.
#[test]
fn a_list_of_products_makes_production_notes() {
    let mut bakery = bakery(false);
    let activity = Group {
        code: "B".into(),
        name: "Brutarie".into(),
        ..Group::default()
    };
    let activity = bakery
        .ledger
        .save_group(&user(), GroupCategory::Activities, None, &activity)
        .unwrap()
        .id;
    let code = &bakery.ledger.items().unwrap();
    let code = code.iter().find(|i| i.id == bakery.bread).unwrap();
    let code = code.code.clone();
    let text = format!(
        "cod;cantitate;pret;data;activitate\n{code};3;2;;\n{code};10;1,5;15.01.2026;brutarie"
    );
    let shop = Some(bakery.shop);
    // Two warehouses: the program does not guess.
    assert!(import(&mut bakery, &user(), &text, None).is_err());
    let made = import(&mut bakery, &undecided(), &text, shop).unwrap();
    assert_eq!(made.ids.len(), 2);
    assert_eq!(
        (made.first, made.last),
        (Some(day("2026-01-15")), Some(day("2026-01-28")))
    );
    let shown: Vec<String> = made
        .ids
        .iter()
        .map(|&id| {
            let (note, lines) = bakery.ledger.stock_document(id).unwrap();
            assert!(!note.validated);
            format!(
                "{} {} {} {}",
                note.header.date, note.header.price, note.value, lines[0].quantity
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            "2026-01-28 2.0000 6.00 1.500",
            "2026-01-15 1.5000 15.00 5.000"
        ]
    );
    let line = bakery.ledger.stock_document(made.ids[1]).unwrap().1[0].id;
    let activities = bakery.ledger.stock_line_activities(made.ids[1]).unwrap();
    assert_eq!(activities.get(&line), Some(&activity));

    // The same list again is asked about, and one wrong row makes nothing.
    let again = import(&mut bakery, &undecided(), &text, shop);
    assert!(matches!(again, Err(Error::Confirm(_))));
    let wrong = format!("cod;cantitate\n{code};4\nX9;1\n{code};-2\n{code};abc");
    let problems = import(&mut bakery, &user(), &wrong, shop).unwrap_err();
    let problems = problems.to_string();
    for row in ["Rândul 3", "Rândul 4", "Rândul 5"] {
        assert!(problems.contains(row), "{problems}");
    }
    let notes = bakery
        .ledger
        .stock_documents(StockKind::Production, day("2026-01-01"), day("2026-12-31"))
        .unwrap();
    assert_eq!(notes.len(), 2);
    // The flour is still in the depot: the notes wait for their validation.
    let levels = bakery.ledger.current_stock().unwrap();
    assert_eq!(levels[0].warehouse, bakery.depot);
    assert_eq!(levels[0].quantity.to_string(), "100.000");
}
