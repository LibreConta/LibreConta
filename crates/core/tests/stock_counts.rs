//! What a stocktaking leaves in the stock and in the books, with lots and under the
//! intermittent inventory.
#![allow(clippy::unwrap_used)]

mod common;

use common::shop::*;
use common::{balance, books, customer, day, supplier, user};
use libreconta_core::ledger::{Ledger, StockMethod};
use libreconta_core::money::Money;
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::{NewStockLine, StockHeader};
use libreconta_core::stock_report::StockFilter;

/// An item followed by lot with 10 pieces of lot A at 10.00 and 5 of lot B at 12.00.
fn two_lots() -> (Ledger, i64, i64) {
    let mut ledger = books();
    let place = warehouse(&mut ledger, "DEPOZIT", false);
    let medicine = item(&mut ledger, "MEDICAMENT", "01", "0");
    follow_lots(&mut ledger, medicine);
    let from = supplier(&mut ledger);
    for (date, lot, quantity, price) in [
        ("2026-01-05", "A", "10", "10"),
        ("2026-01-06", "B", "5", "12"),
    ] {
        buy_lot(
            &mut ledger,
            from,
            date,
            (medicine, place),
            lot,
            quantity,
            price,
        );
    }
    (ledger, place, medicine)
}

#[test]
fn a_stocktaking_of_lots_that_finds_no_difference_changes_nothing() {
    let (mut ledger, place, _) = two_lots();
    assert_eq!(stock(&ledger, "2026-01-31"), ["15.000 160.00"]);
    let head = stock_header(StockKind::Count, "2026-01-20", place);
    let id = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    ledger.validate_stock_document(&user(), id).unwrap();
    assert_eq!(stock(&ledger, "2026-01-31"), ["15.000 160.00"]);
    // Each line still shows the pieces of its own lot.
    let shown: Vec<String> = ledger
        .stock_document(id)
        .unwrap()
        .1
        .iter()
        .map(|l| format!("{} {}", l.book.unwrap(), l.quantity))
        .collect();
    assert_eq!(shown, ["10.000 10.000", "5.000 5.000"]);
}

#[test]
fn a_price_typed_on_a_counted_lot_revalues_that_lot_alone() {
    let (mut ledger, place, _) = two_lots();
    let head = stock_header(StockKind::Count, "2026-01-20", place);
    let id = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    let first = ledger.stock_document(id).unwrap().1.remove(0);
    let carried = NewStockLine {
        item: first.item,
        quantity: first.quantity,
        price: "11".parse().unwrap(),
        ..NewStockLine::default()
    };
    ledger
        .save_stock_line(&user(), id, Some(first.id), &carried)
        .unwrap();
    ledger.validate_stock_document(&user(), id).unwrap();
    // 10 pieces of lot A at 11.00 and 5 of lot B at 12.00.
    assert_eq!(stock(&ledger, "2026-01-31"), ["15.000 170.00"]);
}

/// Intermittent inventory: 10 pieces bought at 5.00, 4 sold, 6 counted on 31 January.
fn counted_periodically() -> (Ledger, i64, i64, i64) {
    let mut ledger = books();
    method(&mut ledger, StockMethod::Intermittent);
    let place = warehouse(&mut ledger, "DEPOZIT", false);
    let goods = item(&mut ledger, "MARFA", "01", "0");
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    buy(
        &mut ledger,
        from,
        "F1",
        "2026-01-05",
        line(goods, "01", place, "10", "5"),
    );
    sell(
        &mut ledger,
        to,
        "2026-01-10",
        line(goods, "01", place, "4", "20"),
    );
    count(&mut ledger, "2026-01-31", place, goods, "6", "5");
    ledger.close_stock(&user()).unwrap();
    (ledger, place, goods, to)
}

#[test]
fn the_stock_report_follows_the_count_of_the_intermittent_inventory() {
    let (ledger, ..) = counted_periodically();
    assert_eq!(balance(&ledger, "371"), "30.00");
    assert_eq!(stock(&ledger, "2026-01-31"), ["6.000 30.00"]);
    // The next month starts from the counted pieces.
    assert_eq!(stock(&ledger, "2026-02-28"), ["6.000 30.00"]);
}

#[test]
fn the_count_is_taken_out_again_while_the_method_stays() {
    let (mut ledger, ..) = counted_periodically();
    close_month(&mut ledger);
    ledger.close_stock(&user()).unwrap();
    assert_eq!(balance(&ledger, "371"), "0.00");
    assert_eq!(stock(&ledger, "2026-02-28"), ["6.000 30.00"]);
}

#[test]
fn leaving_the_intermittent_inventory_keeps_the_books_and_the_stock_equal() {
    let (mut ledger, place, goods, to) = counted_periodically();
    close_month(&mut ledger);
    method(&mut ledger, StockMethod::Fifo);
    sell(
        &mut ledger,
        to,
        "2026-02-10",
        line(goods, "01", place, "6", "20"),
    );
    ledger.close_stock(&user()).unwrap();
    assert_eq!(balance(&ledger, "371"), "0.00");
    assert!(stock(&ledger, "2026-02-28").is_empty());
}

/// The value of the stock account in the books equals the stock report after the stock step,
/// through a chain with negative stock that is filled later, a customer return, a return to
/// the supplier, a transfer into a warehouse at sale price, a sale from it, a price change,
/// a disassembly, a devalidation in the middle of the chain and a stocktaking.
#[test]
fn books_equal_the_stock_report_through_a_mixed_chain() {
    for stock_method in [StockMethod::Fifo, StockMethod::Lifo, StockMethod::Average] {
        let mut ledger = books();
        method(&mut ledger, stock_method);
        let depot = warehouse(&mut ledger, "DEPOZIT", false);
        let shop = warehouse(&mut ledger, "RAFT", true);
        let goods = item(&mut ledger, "MARFA", "01", "24.20");
        let other = item(&mut ledger, "PIESA", "01", "12.10");
        let from = supplier(&mut ledger);
        let to = customer(&mut ledger);
        // Sold before it is bought: the missing pieces take the price that comes later.
        let early = line(goods, "01", depot, "4", "20");
        sell(&mut ledger, to, "2026-01-03", early);
        let new = line(goods, "01", depot, "10", "10");
        let first = buy(&mut ledger, from, "F1", "2026-01-05", new);
        let new = line(goods, "01", depot, "10", "12.50");
        buy(&mut ledger, from, "F2", "2026-01-07", new);
        let new = line(goods, "01", depot, "7", "20");
        sell(&mut ledger, to, "2026-01-09", new);
        let returned = line(goods, "01", depot, "-2", "20");
        sell(&mut ledger, to, "2026-01-11", returned);
        let back = line(goods, "01", depot, "-1", "12.50");
        buy(&mut ledger, from, "F3", "2026-01-12", back);
        let head = StockHeader {
            target: Some(shop),
            ..stock_header(StockKind::Transfer, "2026-01-14", depot)
        };
        let moved = ledger.save_stock_document(&user(), None, &head).unwrap().id;
        let pieces = |goods, quantity: &str| NewStockLine {
            item: goods,
            quantity: quantity.parse().unwrap(),
            ..NewStockLine::default()
        };
        ledger
            .save_stock_line(&user(), moved, None, &pieces(goods, "5"))
            .unwrap();
        ledger.validate_stock_document(&user(), moved).unwrap();
        let new = line(goods, "01", shop, "2", "20");
        sell(&mut ledger, to, "2026-01-16", new);
        let head = stock_header(StockKind::Price, "2026-01-18", shop);
        let price = ledger.save_stock_document(&user(), None, &head).unwrap().id;
        let new_price = NewStockLine {
            item: goods,
            price: "30.25".parse().unwrap(),
            ..NewStockLine::default()
        };
        ledger
            .save_stock_line(&user(), price, None, &new_price)
            .unwrap();
        ledger.validate_stock_document(&user(), price).unwrap();
        let head = StockHeader {
            item: Some(goods),
            quantity: "1".parse().unwrap(),
            ..stock_header(StockKind::Disassembly, "2026-01-20", depot)
        };
        let apart = ledger.save_stock_document(&user(), None, &head).unwrap().id;
        let part = NewStockLine {
            price: "4".parse().unwrap(),
            ..pieces(other, "3")
        };
        ledger.save_stock_line(&user(), apart, None, &part).unwrap();
        ledger.validate_stock_document(&user(), apart).unwrap();
        ledger.devalidate_document(&user(), first, true).unwrap();
        ledger.validate_documents(&user(), &[first]).unwrap();
        count(&mut ledger, "2026-01-31", depot, goods, "7", "0");
        ledger.close_stock(&user()).unwrap();
        let filter = StockFilter {
            from: day("2026-01-01"),
            to: day("2026-01-31"),
            ..StockFilter::default()
        };
        let reported: Money = ledger
            .stock_report(&filter)
            .unwrap()
            .iter()
            .map(|r| r.left_value)
            .sum();
        let current: Money = ledger
            .current_stock()
            .unwrap()
            .iter()
            .map(|s| s.value)
            .sum();
        assert_eq!(
            balance(&ledger, "371"),
            reported.to_string(),
            "{stock_method:?}"
        );
        assert_eq!(reported, current, "{stock_method:?}");
    }
}

/// A stocktaking of an earlier day lists the lots of that day: not what came after it, and
/// also what has left since.
#[test]
fn a_stocktaking_lists_the_lots_of_its_day() {
    let (mut ledger, place, medicine) = two_lots();
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    buy_lot(
        &mut ledger,
        from,
        "2026-01-25",
        (medicine, place),
        "C",
        "3",
        "12",
    );
    // All of lot B goes out after the day of the count.
    let head = common::header(
        libreconta_core::document::Direction::Out,
        "",
        to,
        "2026-01-26",
    );
    let sale = ledger.save_document(&user(), None, &head).unwrap().id;
    let new = line(medicine, "01", place, "5", "20");
    let new = ledger.save_line(&user(), sale, None, &new).unwrap().id;
    let chosen = libreconta_core::lots::Chosen {
        lot: "B".into(),
        ..Default::default()
    };
    ledger.choose_line(&user(), sale, new, &chosen).unwrap();
    ledger.validate_documents(&user(), &[sale]).unwrap();

    let head = stock_header(StockKind::Count, "2026-01-20", place);
    let id = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    let chosen = ledger.line_choices(id, true).unwrap();
    let listed: Vec<String> = ledger
        .stock_document(id)
        .unwrap()
        .1
        .iter()
        .map(|l| format!("{} {}", chosen[&l.id].lot, l.quantity))
        .collect();
    assert_eq!(listed, ["A 10.000", "B 5.000"]);
}
