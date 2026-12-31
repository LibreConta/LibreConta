//! The opening stock as the flat table of the reference program: type, sale price and start month.
#![allow(clippy::unwrap_used)]

mod common;

use common::shop::*;
use common::{books, day, lei, supplier, user};
use libreconta_core::Error;
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::opening_stock::NewOpeningLine;
use libreconta_core::serial::Serial;

fn undecided() -> Actor {
    Actor {
        confirmed: false,
        ..user()
    }
}

fn row(warehouse: i64, item: i64, quantity: &str, price: &str) -> NewOpeningLine {
    NewOpeningLine {
        month: None,
        warehouse,
        item,
        quantity: quantity.parse().unwrap(),
        price: price.parse().unwrap(),
        value: None,
        sale_price: None,
    }
}

fn table(ledger: &Ledger) -> Vec<String> {
    let stock = ledger.opening_stock().unwrap();
    let lines = stock.lines.iter().map(|l| {
        format!(
            "{} {} {} {} {} {} {}",
            l.warehouse_name, l.name, l.type_name, l.quantity, l.price, l.value, l.sale_price
        )
    });
    lines.collect()
}

#[test]
fn lines_of_every_warehouse_stand_in_one_table_and_are_validated_together() {
    let mut ledger = books();
    let depot = warehouse(&mut ledger, "DEPOZIT", false);
    let shop = warehouse(&mut ledger, "MAGAZIN", true);
    let flour = item(&mut ledger, "FAINA", "02", "0");
    let phone = item(&mut ledger, "TELEFON", "01", "0");
    let first = ledger
        .save_opening_line(&user(), None, &row(depot, flour, "10", "2.5"))
        .unwrap();
    let mut second = row(shop, phone, "2", "100");
    second.sale_price = Some("181.5".parse().unwrap());
    let second = ledger.save_opening_line(&user(), None, &second).unwrap();
    assert_eq!(
        table(&ledger),
        [
            "DEPOZIT FAINA Materii prime 10.000 2.5000 25.00 0.0000",
            "MAGAZIN TELEFON Mărfuri 2.000 100.0000 200.00 181.5000",
        ]
    );
    // The value can be typed; the price follows.
    let mut typed = row(depot, flour, "3", "0");
    typed.value = Some(lei("10"));
    ledger
        .save_opening_line(&user(), Some(first), &typed)
        .unwrap();
    assert!(table(&ledger)[0].contains("3.000 3.3333 10.00"));
    let document = ledger.opening_stock().unwrap().lines[1].document;
    let serials = [Serial {
        serial: "IMEI1".into(),
        explanation: "albastru".into(),
    }];
    ledger
        .save_stock_serials(&user(), document, second, &serials)
        .unwrap();
    assert_eq!(ledger.available_serials(phone).unwrap(), serials);

    ledger.validate_opening_stock(&user()).unwrap();
    assert!(
        ledger
            .opening_stock()
            .unwrap()
            .lines
            .iter()
            .all(|l| l.validated)
    );
    assert!(ledger.delete_opening_line(&user(), first).is_err());
    // At sale price the shop holds 2 x 181.50.
    assert_eq!(
        stock(&ledger, "2026-01-31"),
        ["3.000 10.00", "2.000 363.00"]
    );
    ledger.devalidate_opening_stock(&user()).unwrap();
    assert!(stock(&ledger, "2026-01-31").is_empty());
    ledger.delete_opening_line(&user(), first).unwrap();
    ledger.delete_opening_line(&user(), second).unwrap();
    assert!(table(&ledger).is_empty());
}

#[test]
fn another_sale_price_of_a_known_article_is_asked_about() {
    let mut ledger = books();
    let depot = warehouse(&mut ledger, "DEPOZIT", false);
    let goods = item(&mut ledger, "MARFA", "01", "12.10");
    let mut new = row(depot, goods, "1", "5");
    new.sale_price = Some("15".parse().unwrap());
    let asked = ledger.save_opening_line(&undecided(), None, &new);
    assert!(matches!(asked, Err(Error::Confirm(_))));
    assert!(table(&ledger).is_empty());
    ledger.save_opening_line(&user(), None, &new).unwrap();
    assert!(table(&ledger)[0].ends_with("15.0000"));
}

/// The reference program lets the stock start in a later month than the books, also after closed months.
#[test]
fn the_stock_can_start_in_a_later_month_but_not_in_a_closed_one() {
    let mut ledger = books();
    let depot = warehouse(&mut ledger, "DEPOZIT", false);
    let goods = item(&mut ledger, "MARFA", "01", "0");
    let from = supplier(&mut ledger);
    ledger
        .save_opening_line(&user(), None, &row(depot, goods, "4", "10"))
        .unwrap();
    let march = "2026-03".parse().unwrap();
    ledger.set_opening_month(&user(), march).unwrap();
    let stock_table = ledger.opening_stock().unwrap();
    assert_eq!(stock_table.month, march);
    assert_eq!(stock_table.lines[0].date, day("2026-03-01"));
    assert!(
        ledger
            .set_opening_month(&user(), "2025-12".parse().unwrap())
            .is_err(),
        "before the books"
    );

    // Goods bought before the start month are asked about: the stock would be added twice.
    buy(
        &mut ledger,
        from,
        "F1",
        "2026-01-05",
        line(goods, "01", depot, "4", "10"),
    );
    let asked = ledger.validate_opening_stock(&undecided());
    assert!(matches!(asked, Err(Error::Confirm(_))));
    assert!(!ledger.opening_stock().unwrap().lines[0].validated);
    ledger.validate_opening_stock(&user()).unwrap();
    assert_eq!(stock(&ledger, "2026-02-28"), ["4.000 40.00"]);
    assert_eq!(stock(&ledger, "2026-03-31"), ["8.000 80.00"]);
    ledger.devalidate_opening_stock(&user()).unwrap();

    ledger.close_stock(&user()).unwrap();
    ledger.close_vat(&user(), false).unwrap();
    ledger.close_result(&user()).unwrap();
    ledger.close_month(&user()).unwrap();
    assert_eq!(
        ledger.closed_through().unwrap(),
        Some("2026-01".parse().unwrap())
    );
    // Without a line the table proposes the first open month.
    let line = ledger.opening_stock().unwrap().lines[0].id;
    ledger.delete_opening_line(&user(), line).unwrap();
    let february = "2026-02".parse().unwrap();
    assert_eq!(ledger.opening_stock().unwrap().month, february);
    let mut late = row(depot, goods, "1", "1");
    late.month = Some("2026-01".parse().unwrap());
    let refused = ledger.save_opening_line(&user(), None, &late).unwrap_err();
    assert!(refused.to_string().contains("este închisă"), "{refused}");
    late.month = Some(february);
    ledger.save_opening_line(&user(), None, &late).unwrap();
}
