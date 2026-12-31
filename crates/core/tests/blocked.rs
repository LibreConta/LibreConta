//! A blocked partner or article comes into no record, also not by the ways in which the
//! program writes the lines for the user.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::fmt::Debug;

use common::shop::*;
use common::{books, customer, day, draft, header, supplier, sym, user};
use libreconta_core::Error;
use libreconta_core::account::Symbol;
use libreconta_core::catalog::{Item, ItemType};
use libreconta_core::currency::Rate;
use libreconta_core::detail_import::DetailOptions;
use libreconta_core::document::Direction;
use libreconta_core::fx_treasury::FxCashLine;
use libreconta_core::import_file::{FileData, read};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::partner::{Partner, PartnerKind, PartnerStatus};
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::RecipeLine;
use libreconta_core::stock_import::OpeningOptions;

fn article(ledger: &Ledger, id: i64) -> Item {
    let items = ledger.items().unwrap();
    items.into_iter().find(|i| i.id == id).unwrap()
}

fn block(ledger: &mut Ledger, id: i64) {
    let mut item = article(ledger, id);
    item.blocked = true;
    ledger.save_item(&user(), Some(id), &item).unwrap();
}

fn refused<T: Debug>(result: Result<T, Error>, wanted: &str) {
    let error = result.unwrap_err().to_string();
    assert!(error.contains(wanted), "{error}");
}

fn file(rows: &[&str]) -> FileData {
    read("linii.csv", rows.join("\n").as_bytes()).unwrap()
}

#[test]
fn a_blocked_article_comes_in_by_no_import_recipe_or_voucher() {
    let mut ledger = books();
    let depot = warehouse(&mut ledger, "DEPOZIT", false);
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
    let cake = item(&mut ledger, "COZONAC", "04", "0");
    let part = RecipeLine {
        component: flour,
        quantity: "2".parse().unwrap(),
    };
    for product in [bread, cake] {
        ledger
            .save_recipe(&user(), product, std::slice::from_ref(&part))
            .unwrap();
    }
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    let bought = line(flour, "02", depot, "10", "3");
    let purchase = buy(&mut ledger, from, "F1", "2026-01-05", bought);
    let code = article(&ledger, flour).code;
    block(&mut ledger, flour);
    let blocked = "Articolul FAINA este blocat";

    // "Copiere" makes a new document, so it takes no blocked article either.
    let copied = ledger.duplicate_document(&user(), purchase, day("2026-01-20"));
    refused(copied, blocked);
    // The consumption voucher of the purchase.
    refused(ledger.make_vouchers(&user(), purchase), blocked);
    // The consumption that the recipe fills in a new production.
    let mut head = stock_header(StockKind::Production, "2026-01-10", depot);
    head.item = Some(cake);
    head.quantity = "1".parse().unwrap();
    refused(ledger.save_stock_document(&user(), None, &head), blocked);
    // The consumption that a sale makes.
    let sold = line(bread, &kind, depot, "1", "20");
    let sale = draft(
        &mut ledger,
        &header(Direction::Out, "", to, "2026-01-12"),
        &[sold],
    );
    refused(ledger.validate_documents(&user(), &[sale]), blocked);
    // Lines from a file, in a stock document and in a purchase: the row is named.
    let head = stock_header(StockKind::Consumption, "2026-01-12", depot);
    let consumption = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    let data = file(&["denumire;cantitate", "FAINA;1"]);
    refused(
        ledger.import_stock_lines(&user(), consumption, &data, &BTreeMap::new()),
        "Rândul 2: Articolul FAINA este blocat",
    );
    let head = header(Direction::In, "F2", from, "2026-01-12");
    let next = ledger.save_document(&user(), None, &head).unwrap().id;
    let csv = format!("Cod articol;Cantitate;Pret\n{code};1;3\n");
    let options = DetailOptions {
        warehouse: Some(depot),
        ..DetailOptions::default()
    };
    for preview in [true, false] {
        refused(
            ledger.import_lines(&user(), next, "a.csv", csv.as_bytes(), &options, preview),
            "Rândul 2: Articolul FAINA este blocat",
        );
    }
    assert!(ledger.lines(next).unwrap().is_empty());
    let data = file(&[
        "cod;denumire;cantitate;um;pret",
        &format!("{code};FAINA;1;buc;3"),
    ]);
    let options = OpeningOptions {
        warehouse: Some(depot),
        ..OpeningOptions::default()
    };
    refused(
        ledger.import_opening_stock(&user(), &data, &options),
        "Rândul 2: Articolul FAINA este blocat",
    );
    // A stocktaking already lists what is in stock, so its counted quantity still comes in.
    let head = stock_header(StockKind::Count, "2026-01-20", depot);
    let count = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    let data = file(&["denumire;cantitate", "FAINA;9"]);
    let added = ledger.import_stock_lines(&user(), count, &data, &BTreeMap::new());
    assert_eq!(added.unwrap(), 1);
}

#[test]
fn a_register_in_currency_takes_no_blocked_partner_and_asks_about_a_warned_one() {
    let mut ledger = books();
    ledger
        .save_exchange_rate(
            &user(),
            "EUR",
            day("2026-01-02"),
            "5".parse::<Rate>().unwrap(),
        )
        .unwrap();
    let save = |ledger: &mut Ledger, name: &str, status| {
        let partner = Partner {
            name: name.into(),
            country: "DE".into(),
            status,
            ..Partner::default()
        };
        ledger
            .save_partner(&user(), PartnerKind::Supplier, None, &partner)
            .unwrap()
    };
    let paid = |partner: Option<i64>, other: &Symbol| FxCashLine {
        account: sym("5314"),
        date: day("2026-01-06"),
        number: "D1".into(),
        currency: "EUR".into(),
        rate: None,
        debit: other.clone(),
        credit: sym("5314"),
        amount: "10".parse().unwrap(),
        explanation: String::new(),
        partner,
        settle: Vec::new(),
        project: None,
    };
    let blocked = save(&mut ledger, "Blocat SRL", PartnerStatus::Blocked);
    let own = blocked.account.clone().unwrap();
    // Chosen, or named by the account that the line is on.
    for partner in [Some(blocked.id), None] {
        refused(
            ledger.add_fx_line(&user(), &paid(partner, &own)),
            "Partenerul Blocat SRL este blocat",
        );
    }
    let warned = save(&mut ledger, "Atentie SRL", PartnerStatus::Warning);
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let line = paid(Some(warned.id), warned.account.as_ref().unwrap());
    let asked = ledger.add_fx_line(&careful, &line);
    assert!(
        matches!(&asked, Err(Error::Confirm(q)) if q.contains("avertizare")),
        "{asked:?}"
    );
    ledger.add_fx_line(&user(), &line).unwrap();
}
