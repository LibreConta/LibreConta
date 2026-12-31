//! The production notes of sales: what a storno gives back, and which lots a note of an
//! earlier day takes.
#![allow(clippy::unwrap_used)]

mod common;

use common::shop::*;
use common::{balance, books, customer, day, supplier, sym, user, validated};
use libreconta_core::catalog::ItemType;
use libreconta_core::delivery::Taken;
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::ledger::Ledger;
use libreconta_core::lots::Chosen;
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::RecipeLine;
use libreconta_core::stock_report::Report;

struct Kitchen {
    ledger: Ledger,
    customer: i64,
    place: i64,
    bread: i64,
    kind: String,
}

/// A product made to order of 2 units of flour, with 10 units of flour at 3.00 in stock.
fn kitchen() -> Kitchen {
    let mut ledger = books();
    let place = warehouse(&mut ledger, "DEPOZIT", false);
    let kind = ItemType {
        name: "Preparate".into(),
        account: Some(sym("345")),
        income_account: Some(sym("7015")),
        sellable: true,
        produced: true,
        unstocked: true,
        ..ItemType::default()
    };
    let kind = ledger.save_item_type(&user(), None, &kind).unwrap().code;
    let flour = item(&mut ledger, "FAINA", "02", "0");
    let bread = item(&mut ledger, "PAINE", &kind, "24.20");
    let part = RecipeLine {
        component: flour,
        quantity: "2".parse().unwrap(),
    };
    ledger.save_recipe(&user(), bread, &[part]).unwrap();
    let from = supplier(&mut ledger);
    let customer = customer(&mut ledger);
    let new = line(flour, "02", place, "10", "3");
    buy(&mut ledger, from, "F1", "2026-01-05", new);
    Kitchen {
        ledger,
        customer,
        place,
        bread,
        kind,
    }
}

impl Kitchen {
    fn sale(&mut self, date: &str, quantity: &str) -> i64 {
        let new = line(self.bread, &self.kind, self.place, quantity, "20");
        sell(&mut self.ledger, self.customer, date, new)
    }

    /// Takes a sale back, whole or with the given quantity.
    fn storno(&mut self, sale: i64, date: &str, quantity: Option<&str>) -> i64 {
        let storno = self
            .ledger
            .storno_document(&user(), sale, day(date))
            .unwrap()
            .id;
        if let Some(quantity) = quantity {
            let old = self.ledger.lines(storno).unwrap().remove(0);
            let new = NewLine {
                quantity: quantity.parse().unwrap(),
                ..line(self.bread, &self.kind, self.place, "1", "20")
            };
            self.ledger
                .save_line(&user(), storno, Some(old.id), &new)
                .unwrap();
        }
        self.ledger.validate_documents(&user(), &[storno]).unwrap();
        storno
    }

    fn flour(&self) -> Vec<String> {
        stock(&self.ledger, "2026-01-31")
    }
}

#[test]
fn a_storno_gives_back_what_the_sale_consumed() {
    let mut k = kitchen();
    let sale = k.sale("2026-01-10", "2");
    assert_eq!(k.flour(), ["6.000 18.00"]);
    let storno = k.storno(sale, "2026-01-12", None);
    assert_eq!(k.flour(), ["10.000 30.00"]);
    let (from, to) = (day("2026-01-01"), day("2026-01-31"));
    let consumed: Vec<String> = k
        .ledger
        .commercial_report(Report::Consumption, from, to)
        .unwrap()
        .into_iter()
        .map(|r| format!("{} {}", r.quantity, r.value))
        .collect();
    assert_eq!(consumed, ["4.000 12.00", "-4.000 -12.00"]);
    let notes = k
        .ledger
        .stock_documents(StockKind::Production, from, to)
        .unwrap();
    let shown: Vec<String> = notes
        .iter()
        .map(|n| format!("{} {}", n.header.quantity, n.value))
        .collect();
    assert_eq!(shown, ["2.000 12.00", "-2.000 -12.00"]);
    k.ledger.close_stock(&user()).unwrap();
    assert_eq!(balance(&k.ledger, "301"), "30.00");
    assert_eq!(balance(&k.ledger, "601"), "0.00");

    // Without the stock step the storno can be taken back, and its note goes with it.
    k.ledger
        .undo_step(&user(), libreconta_core::closing::Step::Stock)
        .unwrap();
    k.ledger
        .devalidate_documents(&user(), &[storno], false)
        .unwrap();
    assert_eq!(k.flour(), ["6.000 18.00"]);
}

#[test]
fn a_part_storno_gives_back_its_part() {
    let mut k = kitchen();
    let sale = k.sale("2026-01-10", "2");
    k.storno(sale, "2026-01-12", Some("-1"));
    assert_eq!(k.flour(), ["8.000 24.00"]);
    // What is left can be taken back too, and no more than the sale consumed.
    k.storno(sale, "2026-01-13", None);
    assert_eq!(k.flour(), ["10.000 30.00"]);
    k.storno(sale, "2026-01-14", None);
    assert_eq!(k.flour(), ["10.000 30.00"]);
}

/// A negative line that no storno links to a sale has nothing to give back.
#[test]
fn a_negative_line_typed_by_hand_makes_no_note() {
    let mut k = kitchen();
    k.sale("2026-01-10", "2");
    let head = common::header(Direction::Out, "", k.customer, "2026-01-12");
    let new = line(k.bread, &k.kind, k.place, "-1", "20");
    validated(&mut k.ledger, &head, &[new]);
    assert_eq!(k.flour(), ["6.000 18.00"]);
}

#[test]
fn a_storno_of_the_invoice_of_a_delivery_note_gives_back_too() {
    let mut k = kitchen();
    let head = DocumentHeader {
        kind: "A".into(),
        ..common::header(Direction::Out, "AV1", k.customer, "2026-01-10")
    };
    let new = line(k.bread, &k.kind, k.place, "2", "20");
    validated(&mut k.ledger, &head, &[new]);
    let head = common::header(Direction::Out, "", k.customer, "2026-01-11");
    let invoice = k.ledger.save_document(&user(), None, &head).unwrap().id;
    let taken: Vec<Taken> = k
        .ledger
        .open_note_lines(invoice, false)
        .unwrap()
        .iter()
        .map(|o| Taken {
            note_line: o.line.id,
            quantity: o.remaining,
        })
        .collect();
    k.ledger.take_from_notes(&user(), invoice, &taken).unwrap();
    k.ledger.validate_documents(&user(), &[invoice]).unwrap();
    assert_eq!(k.flour(), ["6.000 18.00"]);
    k.storno(invoice, "2026-01-12", None);
    assert_eq!(k.flour(), ["10.000 30.00"]);
}

/// A sale entered later than its date takes the lots that were there on that day.
#[test]
fn a_production_of_an_earlier_day_takes_the_lots_of_that_day() {
    let mut k = kitchen();
    let salt = item(&mut k.ledger, "SARE", "02", "0");
    follow_lots(&mut k.ledger, salt);
    let part = RecipeLine {
        component: salt,
        quantity: "1".parse().unwrap(),
    };
    k.ledger.save_recipe(&user(), k.bread, &[part]).unwrap();
    let from = supplier(&mut k.ledger);
    for (date, lot, expiry) in [
        ("2026-01-05", "A", "2027-06-01"),
        // Expires first, so it would be taken first, but it comes after the sale.
        ("2026-01-20", "B", "2027-01-01"),
    ] {
        let head = common::header(Direction::In, date, from, date);
        let id = k.ledger.save_document(&user(), None, &head).unwrap().id;
        let new = line(salt, "02", k.place, "10", "1");
        let new = k.ledger.save_line(&user(), id, None, &new).unwrap().id;
        let chosen = Chosen {
            lot: lot.into(),
            expiry: Some(day(expiry)),
            ..Chosen::default()
        };
        k.ledger.choose_line(&user(), id, new, &chosen).unwrap();
        k.ledger.validate_documents(&user(), &[id]).unwrap();
    }
    k.sale("2026-01-10", "2");
    let notes = k
        .ledger
        .stock_documents(StockKind::Production, day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    let lots = k.ledger.line_choices(notes[0].id, true).unwrap();
    let taken: Vec<&str> = lots.values().map(|c| c.lot.as_str()).collect();
    assert_eq!(taken, ["A"]);
}

/// While a storno holds what the sale consumed, the sale cannot take its note away.
#[test]
fn a_stornoed_sale_keeps_its_note_until_the_storno_is_taken_back() {
    let mut k = kitchen();
    let sale = k.sale("2026-01-10", "2");
    let storno = k.storno(sale, "2026-01-12", None);
    let refused = k.ledger.devalidate_document(&user(), sale, true);
    assert!(refused.unwrap_err().to_string().contains("stornarea"));
    k.ledger.devalidate_document(&user(), storno, true).unwrap();
    k.ledger.devalidate_document(&user(), sale, true).unwrap();
    assert_eq!(k.flour(), ["10.000 30.00"]);
    // And the storno cannot give back before the sale has consumed again.
    let early = k.ledger.validate_documents(&user(), &[storno]);
    assert!(early.is_err());
    k.ledger.validate_documents(&user(), &[sale]).unwrap();
    k.ledger.validate_documents(&user(), &[storno]).unwrap();
    assert_eq!(k.flour(), ["10.000 30.00"]);
}

/// A later document of the lot keeps it: the sale of the earlier day takes another one.
#[test]
fn a_production_of_an_earlier_day_leaves_the_lot_that_a_later_one_took() {
    let mut k = kitchen();
    let salt = item(&mut k.ledger, "SARE", "02", "0");
    follow_lots(&mut k.ledger, salt);
    let part = RecipeLine {
        component: salt,
        quantity: "1".parse().unwrap(),
    };
    k.ledger.save_recipe(&user(), k.bread, &[part]).unwrap();
    let from = supplier(&mut k.ledger);
    let place = (salt, k.place);
    let ledger = &mut k.ledger;
    buy_lot(ledger, from, "2026-01-05", place, "A", "1", "1");
    buy_lot(ledger, from, "2026-01-06", place, "B", "5", "1");
    // The later sale takes lot A first, as it came first.
    let later = k.sale("2026-01-20", "1");
    let earlier = k.sale("2026-01-10", "1");
    let month = (day("2026-01-01"), day("2026-01-31"));
    let taken: Vec<(String, String)> = k
        .ledger
        .stock_documents(StockKind::Production, month.0, month.1)
        .unwrap()
        .iter()
        .flat_map(|n| {
            let date = n.header.date.to_string();
            let lots = k.ledger.line_choices(n.id, true).unwrap();
            lots.into_values().map(move |c| (date.clone(), c.lot))
        })
        .collect();
    assert_eq!(
        taken,
        [
            ("2026-01-10".to_owned(), "B".to_owned()),
            ("2026-01-20".to_owned(), "A".to_owned()),
        ]
    );
    assert_ne!(later, earlier);
}
