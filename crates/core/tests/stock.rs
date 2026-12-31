//! Rules of the stock module that the recorded session does not cover.
#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use libreconta_core::Error;
use libreconta_core::catalog::{Item, Warehouse, WarehouseKind};
use libreconta_core::closing::Step;
use libreconta_core::document::{Direction, NewLine};
use libreconta_core::ledger::{Actor, Ledger, Settings, StockMethod};
use libreconta_core::money::Money;
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::{NewStockLine, RecipeLine, StockHeader};
use libreconta_core::stock_report::{Report, StockFilter};

const IN: Direction = Direction::In;
const OUT: Direction = Direction::Out;

struct Shop {
    ledger: Ledger,
    supplier: i64,
    customer: i64,
    warehouse: i64,
}

fn warehouse(ledger: &mut Ledger, name: &str) -> i64 {
    let new = Warehouse {
        name: name.into(),
        ..Warehouse::default()
    };
    ledger.save_warehouse(&user(), None, &new).unwrap().id
}

fn item(ledger: &mut Ledger, name: &str, item_type: &str) -> i64 {
    let new = Item {
        name: name.into(),
        unit: "buc".into(),
        item_type: item_type.into(),
        price: Some("20".parse().unwrap()),
        ..Item::default()
    };
    ledger.save_item(&user(), None, &new).unwrap().id
}

fn shop() -> Shop {
    let mut ledger = books();
    let supplier = supplier(&mut ledger);
    let customer = customer(&mut ledger);
    let warehouse = warehouse(&mut ledger, "DEPOZIT");
    Shop {
        ledger,
        supplier,
        customer,
        warehouse,
    }
}

impl Shop {
    fn line(&self, item: i64, quantity: &str, price: &str) -> NewLine {
        let kind = self
            .ledger
            .items()
            .unwrap()
            .into_iter()
            .find(|i| i.id == item)
            .unwrap()
            .item_type;
        NewLine {
            item_type: Some(kind),
            warehouse: Some(self.warehouse),
            item: Some(item),
            quantity: quantity.parse().unwrap(),
            price: price.parse().unwrap(),
            ..NewLine::default()
        }
    }

    fn buy(&mut self, date: &str, item: i64, quantity: &str, price: &str) -> i64 {
        let header = header(IN, date, self.supplier, date);
        let line = self.line(item, quantity, price);
        validated(&mut self.ledger, &header, &[line])
    }

    fn sell(&mut self, date: &str, item: i64, quantity: &str) -> i64 {
        let header = header(OUT, "", self.customer, date);
        let line = self.line(item, quantity, "20");
        validated(&mut self.ledger, &header, &[line])
    }

    fn document(&mut self, kind: StockKind, date: &str, lines: &[NewStockLine]) -> i64 {
        let header = self.stock_header(kind, date);
        self.stock_document(&header, lines)
    }

    fn stock_header(&self, kind: StockKind, date: &str) -> StockHeader {
        StockHeader {
            kind,
            number: String::new(),
            date: day(date),
            warehouse: Some(self.warehouse),
            target: None,
            item: None,
            quantity: Default::default(),
            price: Default::default(),
            notes: String::new(),
        }
    }

    fn stock_document(&mut self, header: &StockHeader, lines: &[NewStockLine]) -> i64 {
        let id = self
            .ledger
            .save_stock_document(&user(), None, header)
            .unwrap()
            .id;
        for line in lines {
            self.ledger
                .save_stock_line(&user(), id, None, line)
                .unwrap();
        }
        id
    }

    fn validate(&mut self, id: i64) -> Vec<String> {
        self.ledger
            .validate_stock_document(&user(), id)
            .unwrap()
            .warnings
    }

    fn entries_of(&self, id: i64) -> Vec<String> {
        self.ledger
            .stock_document_entries(id)
            .unwrap()
            .iter()
            .map(|p| format!("{}={} {}", p.debit, p.credit, p.amount))
            .collect()
    }

    /// `quantity value` of one item in one warehouse.
    fn stock(&self, warehouse: i64, item: i64) -> String {
        self.ledger
            .current_stock()
            .unwrap()
            .into_iter()
            .find(|s| (s.warehouse, s.item) == (warehouse, item))
            .map_or_else(|| "-".to_owned(), |s| format!("{} {}", s.quantity, s.value))
    }

    fn markup(&self, document: i64) -> String {
        self.ledger.sale_markups().unwrap().documents[&document].to_string()
    }

    fn method(&mut self, stock_method: StockMethod) {
        let settings = Settings {
            stock_method,
            ..self.ledger.settings().unwrap()
        };
        self.ledger.save_settings(&user(), &settings).unwrap();
    }
}

fn pieces(item: i64, quantity: &str) -> NewStockLine {
    NewStockLine {
        item,
        quantity: quantity.parse().unwrap(),
        ..NewStockLine::default()
    }
}

fn priced(item: i64, quantity: &str, price: &str) -> NewStockLine {
    NewStockLine {
        price: price.parse().unwrap(),
        ..pieces(item, quantity)
    }
}

#[test]
fn each_method_takes_its_own_lots() {
    for (method, markup, left) in [
        (StockMethod::Fifo, "140.00", "5.000 60.00"),
        (StockMethod::Lifo, "130.00", "5.000 50.00"),
        (StockMethod::Average, "135.00", "5.000 55.00"),
    ] {
        let mut shop = shop();
        shop.method(method);
        let goods = item(&mut shop.ledger, "Marfa", "01");
        shop.buy("2026-01-05", goods, "10", "10");
        shop.buy("2026-01-06", goods, "10", "12");
        let sale = shop.sell("2026-01-07", goods, "15");
        assert_eq!(shop.markup(sale), markup, "{method:?}");
        assert_eq!(shop.stock(shop.warehouse, goods), left, "{method:?}");
    }
}

#[test]
fn the_last_issue_takes_what_is_left_of_the_value() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    shop.buy("2026-01-05", goods, "3", "3.3333");
    let costs: Vec<String> = ["2026-01-06", "2026-01-07", "2026-01-08"]
        .map(|date| {
            let sale = shop.sell(date, goods, "1");
            shop.markup(sale)
        })
        .into();
    // Costs of 3.33, 3.34 and 3.33 out of 10.00.
    assert_eq!(costs, ["16.67", "16.66", "16.67"]);
    assert_eq!(shop.stock(shop.warehouse, goods), "-");
}

// A validated sale keeps the pieces it took, as the reference program does.
#[test]
fn a_late_receipt_is_for_the_sales_validated_after_it() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    shop.buy("2026-01-10", goods, "10", "12");
    let sale = shop.sell("2026-01-20", goods, "10");
    assert_eq!(shop.markup(sale), "80.00");
    shop.buy("2026-01-05", goods, "10", "10");
    assert_eq!(shop.markup(sale), "80.00");
    let next = shop.sell("2026-01-21", goods, "1");
    assert_eq!(shop.markup(next), "10.00", "from the receipt typed late");
    // A receipt of the same day counts before the sale, whenever it was typed.
    let early = shop.sell("2026-01-02", goods, "1");
    shop.buy("2026-01-02", goods, "1", "7");
    assert_eq!(shop.markup(early), "13.00");
}

#[test]
fn missing_pieces_take_the_last_price_and_the_sale_is_still_validated() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    shop.buy("2026-01-05", goods, "1", "10");
    let header = header(OUT, "", shop.customer, "2026-01-06");
    let line = shop.line(goods, "3", "20");
    let id = draft(&mut shop.ledger, &header, &[line]);
    let report = shop.ledger.validate_documents(&user(), &[id]).unwrap();
    assert_eq!(
        report.warnings,
        ["1: Marfa: stoc insuficient. Stoc curent 1.000, de descărcat 3.000, diferență 2.000"]
    );
    assert_eq!(shop.markup(id), "30.00");
    assert_eq!(shop.stock(shop.warehouse, goods), "-2.000 -20.00");

    // The receipt that covers them at another price leaves a value with no pieces.
    shop.buy("2026-01-07", goods, "2", "12");
    assert_eq!(shop.stock(shop.warehouse, goods), "0.000 4.00");
    let fix = shop.document(StockKind::Adjustment, "2026-01-31", &[]);
    assert_eq!(shop.ledger.fill_stock_document(&user(), fix).unwrap(), 1);
    shop.validate(fix);
    assert_eq!(shop.entries_of(fix), ["607=371 4.00"]);
    assert_eq!(shop.stock(shop.warehouse, goods), "-");
}

#[test]
fn leftover_values_are_adjusted_in_every_warehouse_at_once() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    shop.buy("2026-01-05", goods, "10", "10");
    shop.sell("2026-01-06", goods, "12");
    shop.buy("2026-01-07", goods, "2", "12");
    let day = "2026-01-31".parse().unwrap();

    assert_eq!(
        shop.ledger.adjust_every_warehouse(&user(), day).unwrap(),
        (1, 1)
    );
    // The article already waits, so nothing is made twice.
    assert_eq!(
        shop.ledger.adjust_every_warehouse(&user(), day).unwrap(),
        (0, 0)
    );
    let made = shop
        .ledger
        .stock_documents(StockKind::Adjustment, day, day)
        .unwrap();
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].header.warehouse, Some(shop.warehouse));
    shop.validate(made[0].id);
    assert_eq!(shop.entries_of(made[0].id), ["607=371 4.00"]);

    // A line typed without a value takes what is left, as fill would.
    shop.ledger
        .devalidate_stock_document(&user(), made[0].id)
        .unwrap();
    shop.ledger
        .delete_stock_document(&user(), made[0].id)
        .unwrap();
    let typed = shop.document(StockKind::Adjustment, "2026-01-31", &[]);
    let line = NewStockLine {
        item: goods,
        ..NewStockLine::default()
    };
    shop.ledger
        .save_stock_line(&user(), typed, None, &line)
        .unwrap();
    shop.validate(typed);
    assert_eq!(shop.entries_of(typed), ["607=371 4.00"]);
}

// As seen in the reference program: what a validated sale took stays its own.
#[test]
fn a_receipt_typed_later_and_another_method_leave_old_sales_as_they_were() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    shop.buy("2026-01-05", goods, "10", "7");
    let first = shop.sell("2026-01-10", goods, "5");
    assert_eq!(shop.markup(first), "65.00");

    // A receipt of an earlier day, typed after the sale, is for the sales after it.
    shop.buy("2026-01-02", goods, "10", "3");
    assert_eq!(shop.markup(first), "65.00");
    let second = shop.sell("2026-01-12", goods, "5");
    assert_eq!(shop.markup(second), "85.00");
    // A sale typed later for an earlier day does not get what the first one took.
    let between = shop.sell("2026-01-08", goods, "10");
    assert_eq!(shop.markup(between), "150.00", "5 at 3 and 5 at 7");
    assert_eq!(shop.markup(first), "65.00");
    assert_eq!(shop.stock(shop.warehouse, goods), "-");

    // Another method is for the sales from now on.
    shop.buy("2026-01-14", goods, "10", "4");
    shop.buy("2026-01-15", goods, "10", "6");
    let third = shop.sell("2026-01-16", goods, "5");
    shop.method(StockMethod::Lifo);
    assert_eq!(shop.markup(third), "80.00", "taken from the receipt at 4");
    let fourth = shop.sell("2026-01-17", goods, "5");
    assert_eq!(shop.markup(fourth), "70.00");

    // Devalidated and validated again, a sale takes what there is now.
    shop.ledger
        .devalidate_document(&user(), third, false)
        .unwrap();
    shop.ledger.validate_documents(&user(), &[third]).unwrap();
    assert_eq!(shop.markup(third), "70.00", "now the newest receipt, at 6");
}

#[test]
fn under_the_average_cost_the_value_of_a_sale_stays() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    shop.method(StockMethod::Average);
    shop.buy("2026-01-05", goods, "10", "7");
    let sale = shop.sell("2026-01-10", goods, "5");
    shop.buy("2026-01-02", goods, "10", "3");
    assert_eq!(shop.markup(sale), "65.00");
    // What the sale did not take of the dearer average stays with the stock.
    assert_eq!(shop.stock(shop.warehouse, goods), "15.000 65.00");
}

#[test]
fn a_later_sale_does_not_change_what_went_out_before_it_at_the_average_cost() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    shop.method(StockMethod::Average);
    shop.buy("2026-01-05", goods, "10", "7");
    shop.buy("2026-01-06", goods, "10", "3");
    let second = warehouse(&mut shop.ledger, "MAGAZIN");
    let header = StockHeader {
        target: Some(second),
        ..shop.stock_header(StockKind::Transfer, "2026-01-20")
    };
    let moved = shop.stock_document(&header, &[pieces(goods, "15")]);
    shop.validate(moved);
    shop.ledger.close_stock(&user()).unwrap();
    assert_eq!(shop.stock(second, goods), "15.000 75.00");

    // Most of these pieces come in after the transfer, in the same average.
    shop.buy("2026-02-03", goods, "10", "9");
    shop.sell("2026-02-10", goods, "12");
    assert_eq!(shop.stock(second, goods), "15.000 75.00");
    let stock = shop.stock(shop.warehouse, goods);
    assert_eq!(stock, "3.000 23.00", "115.00 less 12 of 15 pieces");
}

#[test]
fn a_booked_month_keeps_its_costs_when_a_later_sale_is_taken_back() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    let second = warehouse(&mut shop.ledger, "MAGAZIN");
    shop.buy("2026-01-05", goods, "10", "7");
    shop.buy("2026-01-06", goods, "10", "3");
    // The sale of February is typed first and has the pieces at 7.
    let sale = shop.sell("2026-02-10", goods, "10");
    assert_eq!(shop.markup(sale), "130.00");
    let header = StockHeader {
        target: Some(second),
        ..shop.stock_header(StockKind::Transfer, "2026-01-20")
    };
    let moved = shop.stock_document(&header, &[pieces(goods, "10")]);
    shop.validate(moved);
    assert_eq!(shop.stock(second, goods), "10.000 30.00");
    // The report of January says the same as the current stock, and so do the books.
    let filter = StockFilter {
        from: day("2026-01-01"),
        to: day("2026-01-31"),
        ..StockFilter::default()
    };
    let report = shop.ledger.stock_report(&filter).unwrap();
    let left: Vec<String> = report.iter().map(|r| r.left_value.to_string()).collect();
    assert_eq!(left, ["70.00", "30.00"]);
    shop.ledger.close_stock(&user()).unwrap();

    shop.ledger
        .devalidate_document(&user(), sale, false)
        .unwrap();
    assert_eq!(shop.stock(second, goods), "10.000 30.00");
    assert_eq!(shop.stock(shop.warehouse, goods), "10.000 70.00");
    shop.ledger.validate_documents(&user(), &[sale]).unwrap();
    assert_eq!(shop.markup(sale), "130.00");
    assert_eq!(shop.stock(second, goods), "10.000 30.00");

    // Only a month that is opened again is computed anew.
    shop.ledger
        .devalidate_document(&user(), sale, false)
        .unwrap();
    shop.ledger.undo_step(&user(), Step::Stock).unwrap();
    assert_eq!(shop.stock(second, goods), "10.000 70.00");
}

#[test]
fn a_sale_from_a_later_transfer_leaves_the_earlier_one_of_the_same_receipt() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    let depot = shop.warehouse;
    let second = warehouse(&mut shop.ledger, "MAGAZIN");
    shop.buy("2026-01-05", goods, "8", "7");
    let transfer = |shop: &mut Shop, date: &str| {
        let header = StockHeader {
            target: Some(second),
            warehouse: Some(depot),
            ..shop.stock_header(StockKind::Transfer, date)
        };
        let id = shop.stock_document(&header, &[pieces(goods, "4")]);
        shop.validate(id);
    };
    transfer(&mut shop, "2026-01-06");
    shop.warehouse = second;
    shop.buy("2026-01-08", goods, "4", "9");
    let lost = NewStockLine {
        account: Some("6588".parse().unwrap()),
        ..pieces(goods, "-4")
    };
    let used = shop.document(StockKind::Special, "2026-01-10", &[lost]);
    shop.validate(used);
    assert_eq!(shop.entries_of(used), ["6588=371 28.00"]);
    // The other pieces of the first receipt come after that, and are sold.
    transfer(&mut shop, "2026-01-12");
    let sale = shop.sell("2026-01-15", goods, "8");
    assert_eq!(shop.markup(sale), "96.00", "160 less 4 at 9 and 4 at 7");
    assert_eq!(shop.entries_of(used), ["6588=371 28.00"]);
}

#[test]
fn a_sale_keeps_the_value_without_pieces_that_it_took_with_the_last_ones() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    shop.buy("2026-01-05", goods, "10", "10");
    shop.buy("2026-01-06", goods, "-5", "9");
    let sale = shop.sell("2026-01-10", goods, "5");
    assert_eq!(
        shop.markup(sale),
        "45.00",
        "50 and the 5 lost by the return"
    );
    shop.buy("2026-01-08", goods, "10", "7");
    assert_eq!(shop.markup(sale), "45.00");
    assert_eq!(shop.stock(shop.warehouse, goods), "10.000 70.00");
}

#[test]
fn a_corrected_receipt_still_changes_what_was_sold_of_it() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    let bought = shop.buy("2026-01-05", goods, "10", "7");
    let sale = shop.sell("2026-01-10", goods, "5");
    shop.ledger
        .devalidate_document(&user(), bought, false)
        .unwrap();
    let line = shop.ledger.lines(bought).unwrap()[0].id;
    let dearer = shop.line(goods, "10", "8");
    shop.ledger
        .save_line(&user(), bought, Some(line), &dearer)
        .unwrap();
    shop.ledger.validate_documents(&user(), &[bought]).unwrap();
    assert_eq!(shop.markup(sale), "60.00");
    assert_eq!(shop.stock(shop.warehouse, goods), "5.000 40.00");
}

#[test]
fn returned_pieces_keep_the_books_and_the_stock_equal() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    shop.buy("2026-01-05", goods, "10", "10");
    shop.sell("2026-01-06", goods, "4");
    let back = shop.sell("2026-01-07", goods, "-1");
    assert_eq!(shop.markup(back), "-10.00");
    shop.buy("2026-01-08", goods, "-7", "10");
    assert_eq!(shop.stock(shop.warehouse, goods), "-");
    shop.ledger.close_stock(&user()).unwrap();
    assert_eq!(balance(&shop.ledger, "371"), "0.00");
    assert_eq!(balance(&shop.ledger, "607"), "30.00");
}

#[test]
fn the_stock_step_locks_the_month_and_keeps_its_place() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    let bought = shop.buy("2026-01-05", goods, "10", "10");
    shop.sell("2026-01-06", goods, "4");
    shop.ledger.close_vat(&user(), false).unwrap();
    assert!(matches!(
        shop.ledger.close_month(&user()),
        Err(Error::StepMissing(_))
    ));
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    assert!(matches!(
        shop.ledger.close_result(&careful),
        Err(Error::Confirm(_))
    ));
    let entries = shop.ledger.close_stock(&user()).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        (entries[0].date, entries[0].amount),
        (day("2026-01-06"), lei("40"))
    );

    assert!(matches!(
        shop.ledger.devalidate_document(&user(), bought, false),
        Err(Error::StockBooked(_))
    ));
    let header = header(OUT, "", shop.customer, "2026-01-07");
    let line = shop.line(goods, "1", "20");
    let late = draft(&mut shop.ledger, &header, &[line]);
    assert!(matches!(
        shop.ledger.validate_documents(&user(), &[late]),
        Err(Error::Report(_))
    ));
    shop.ledger.close_result(&user()).unwrap();
    assert!(matches!(
        shop.ledger.undo_step(&user(), Step::Stock),
        Err(Error::UndoFirst(_))
    ));
    shop.ledger.undo_step(&user(), Step::Result).unwrap();
    shop.ledger.undo_step(&user(), Step::Stock).unwrap();
    assert_eq!(balance(&shop.ledger, "607"), "0.00");
}

#[test]
fn the_ledger_names_both_sides_of_a_transfer_and_follows_a_receipt() {
    let mut shop = shop();
    let other = warehouse(&mut shop.ledger, "MAGAZIN");
    let parts = item(&mut shop.ledger, "Piesa", "15");
    let settings = Settings {
        stock_method: StockMethod::Fifo,
        ..shop.ledger.settings().unwrap()
    };
    shop.ledger.save_settings(&user(), &settings).unwrap();
    shop.buy("2026-01-05", parts, "10", "10");
    let header = StockHeader {
        target: Some(other),
        ..shop.stock_header(StockKind::Transfer, "2026-01-06")
    };
    let moved = shop.stock_document(&header, &[pieces(parts, "4")]);
    shop.validate(moved);
    let card = shop
        .ledger
        .item_card(parts, None, day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    let lines: Vec<String> = card
        .lines
        .iter()
        .map(|l| format!("{} {} {}", l.explanation, l.received, l.issued))
        .collect();
    assert!(lines[0].starts_with("NIR - "), "{lines:?}");
    // As the reference program writes it: the receiving side first.
    assert_eq!(
        lines[1..],
        [
            "Notă transfer - DEPOZIT -> MAGAZIN 4.000 0.000",
            "Notă transfer - DEPOZIT -> MAGAZIN 0.000 4.000"
        ]
    );
    assert_eq!(card.left.to_string(), "10.000");
    let uses: Vec<String> = card.lines[0]
        .uses
        .iter()
        .map(|u| format!("{} {} {}", u.source, u.quantity, u.value))
        .collect();
    assert_eq!(uses, ["Transfer 4.000 40.00"]);
    let goods = shop
        .ledger
        .management_report(other, day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    assert!(
        goods
            .lines
            .iter()
            .all(|l| l.screen == "transfers" && l.document == moved)
    );
}

#[test]
fn the_average_price_shows_and_an_issue_beyond_the_stock_is_asked_about() {
    let mut shop = shop();
    let other = warehouse(&mut shop.ledger, "MAGAZIN");
    let parts = item(&mut shop.ledger, "Piesa", "15");
    let settings = Settings {
        stock_method: StockMethod::Average,
        ..shop.ledger.settings().unwrap()
    };
    shop.ledger.save_settings(&user(), &settings).unwrap();
    // As in the reference program: 185.00 for 15 pieces, of which 5 go for 61.67 at 12.3333.
    shop.buy("2026-01-05", parts, "10", "12");
    shop.buy("2026-01-05", parts, "5", "13");
    let header = StockHeader {
        target: Some(other),
        ..shop.stock_header(StockKind::Transfer, "2026-01-06")
    };
    let moved = shop.stock_document(&header, &[pieces(parts, "5")]);
    shop.validate(moved);
    let line = shop.ledger.stock_document(moved).unwrap().1.remove(0);
    assert_eq!(
        (line.price.to_string(), line.value),
        ("12.3333".to_owned(), lei("61.67"))
    );

    // Listed by date of entry, the pieces stand as they came in, not at the average.
    let entries: Vec<String> = shop
        .ledger
        .stock_report(&StockFilter {
            from: day("2026-01-01"),
            to: day("2026-01-31"),
            warehouse: Some(shop.warehouse),
            by_date: true,
            ..StockFilter::default()
        })
        .unwrap()
        .iter()
        .map(|r| format!("{} {} {}", r.date.unwrap(), r.left, r.left_value))
        .collect();
    assert_eq!(
        entries,
        ["2026-01-05 5.000 60.00", "2026-01-05 5.000 65.00"]
    );

    // Ten pieces stay where they came in: the newest receipt holds them first.
    let left = |ledger: &Ledger, place| -> Vec<String> {
        ledger
            .last_receipts(parts, Some(place), 100, true)
            .unwrap()
            .iter()
            .map(|r| format!("{} of {}", r.left, r.quantity))
            .collect()
    };
    assert_eq!(
        left(&shop.ledger, shop.warehouse),
        ["5.000 of 5.000", "5.000 of 10.000"]
    );
    assert_eq!(left(&shop.ledger, other), ["5.000 of 5.000"]);

    let header = shop.stock_header(StockKind::Consumption, "2026-01-07");
    let used = shop.stock_document(&header, &[pieces(parts, "100")]);
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let Err(Error::Confirm(question)) = shop.ledger.validate_stock_document(&careful, used) else {
        panic!("an issue beyond the stock is asked about");
    };
    assert!(question.contains("diferență 90"), "{question}");
    assert!(!shop.ledger.stock_document(used).unwrap().0.validated);
    assert_eq!(shop.validate(used).len(), 1);
}

#[test]
fn a_transfer_moves_the_cost_and_a_consumption_books_it() {
    let mut shop = shop();
    let other = warehouse(&mut shop.ledger, "ATELIER");
    let parts = item(&mut shop.ledger, "Piesa", "15");
    shop.buy("2026-01-05", parts, "10", "10");
    let header = StockHeader {
        target: Some(other),
        ..shop.stock_header(StockKind::Transfer, "2026-01-06")
    };
    let moved = shop.stock_document(&header, &[pieces(parts, "4")]);
    assert_eq!(shop.stock(other, parts), "-", "not validated yet");
    assert_eq!(
        shop.ledger.stock_document(moved).unwrap().0.value,
        lei("40")
    );
    assert!(shop.validate(moved).is_empty());
    // Observed in the reference program: a transfer is booked even when both sides have one account.
    assert_eq!(shop.entries_of(moved), ["3024=3024 40.00"]);
    assert_eq!(shop.stock(shop.warehouse, parts), "6.000 60.00");
    assert_eq!(shop.stock(other, parts), "4.000 40.00");

    let header = StockHeader {
        warehouse: Some(other),
        ..shop.stock_header(StockKind::Consumption, "2026-01-07")
    };
    let used = shop.stock_document(&header, &[pieces(parts, "5")]);
    let warnings = shop.validate(used);
    assert_eq!(warnings.len(), 1);
    assert_eq!(shop.entries_of(used), ["6024=3024 50.00"]);
    shop.ledger
        .devalidate_stock_document(&user(), used)
        .unwrap();
    assert_eq!(shop.stock(other, parts), "4.000 40.00");

    let goods = item(&mut shop.ledger, "Marfa", "01");
    let header = shop.stock_header(StockKind::Consumption, "2026-01-07");
    let id = shop
        .ledger
        .save_stock_document(&user(), None, &header)
        .unwrap()
        .id;
    assert!(matches!(
        shop.ledger
            .save_stock_line(&user(), id, None, &pieces(goods, "1")),
        Err(Error::Refused(_))
    ));
}

#[test]
fn production_consumes_the_recipe_and_receives_the_product() {
    let mut shop = shop();
    let material = item(&mut shop.ledger, "Lemn", "02");
    let product = item(&mut shop.ledger, "Masa", "04");
    let recipe = [RecipeLine {
        component: material,
        quantity: "2.5".parse().unwrap(),
    }];
    shop.ledger.save_recipe(&user(), product, &recipe).unwrap();
    shop.buy("2026-01-05", material, "10", "8");
    let header = StockHeader {
        item: Some(product),
        quantity: "4".parse().unwrap(),
        ..shop.stock_header(StockKind::Production, "2026-01-06")
    };
    let made = shop.stock_document(&header, &[]);
    let consumed = shop.ledger.stock_document(made).unwrap().1;
    assert_eq!(consumed.len(), 1, "from the recipe");
    assert_eq!(consumed[0].quantity.to_string(), "10.000");
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let Err(Error::Confirm(question)) = shop.ledger.validate_stock_document(&careful, made) else {
        panic!("the price must be asked about");
    };
    assert!(question.contains("20.0000"), "{question}");
    shop.validate(made);
    assert_eq!(shop.entries_of(made), ["601=301 80.00", "345=711 80.00"]);
    assert_eq!(shop.stock(shop.warehouse, material), "-");
    assert_eq!(shop.stock(shop.warehouse, product), "4.000 80.00");
}

#[test]
fn a_stocktaking_books_the_differences() {
    let mut shop = shop();
    let short = item(&mut shop.ledger, "Lipsa", "01");
    let extra = item(&mut shop.ledger, "Plus", "01");
    shop.buy("2026-01-05", short, "10", "10");
    shop.buy("2026-01-05", extra, "2", "5");
    let count = shop.document(StockKind::Count, "2026-01-31", &[]);
    let lines = shop.ledger.stock_document(count).unwrap().1;
    for (line, counted) in lines.iter().zip(["7", "3"]) {
        let new = pieces(line.item, counted);
        shop.ledger
            .save_stock_line(&user(), count, Some(line.id), &new)
            .unwrap();
    }
    shop.validate(count);
    assert_eq!(shop.entries_of(count), ["607=371 30.00", "371=607 5.00"]);
    let (document, lines) = shop.ledger.stock_document(count).unwrap();
    assert_eq!(lines[0].book.unwrap().to_string(), "10.000");
    assert_eq!(document.value, lei("-25"));
    assert_eq!(shop.stock(shop.warehouse, short), "7.000 70.00");
    assert_eq!(shop.stock(shop.warehouse, extra), "3.000 15.00");
}

#[test]
fn objects_are_given_in_use_and_later_scrapped() {
    let mut shop = shop();
    let tool = item(&mut shop.ledger, "Bormasina", "06");
    shop.buy("2026-01-05", tool, "3", "100");
    let given = shop.document(StockKind::Use, "2026-01-06", &[pieces(tool, "2")]);
    shop.validate(given);
    assert_eq!(
        shop.entries_of(given),
        ["603=303 200.00", "8035=999 200.00"]
    );
    let header = StockHeader {
        warehouse: None,
        ..shop.stock_header(StockKind::Scrap, "2026-01-20")
    };
    let scrapped = shop.stock_document(&header, &[pieces(tool, "1")]);
    shop.validate(scrapped);
    assert_eq!(shop.entries_of(scrapped), ["999=8035 100.00"]);
    assert!(matches!(
        shop.ledger.devalidate_stock_document(&user(), given),
        Err(Error::Refused(_))
    ));
    let too_many = shop.stock_document(&header, &[pieces(tool, "5")]);
    assert!(matches!(
        shop.ledger.validate_stock_document(&user(), too_many),
        Err(Error::Refused(_))
    ));
    assert_eq!(shop.stock(shop.warehouse, tool), "1.000 100.00");
}

#[test]
fn disassembly_and_special_operations_book_both_sides() {
    let mut shop = shop();
    let whole = item(&mut shop.ledger, "Set", "01");
    let part = item(&mut shop.ledger, "Piesa", "15");
    shop.buy("2026-01-05", whole, "2", "50");
    let header = StockHeader {
        item: Some(whole),
        quantity: "1".parse().unwrap(),
        ..shop.stock_header(StockKind::Disassembly, "2026-01-06")
    };
    let apart = shop.stock_document(&header, &[priced(part, "5", "8")]);
    shop.validate(apart);
    assert_eq!(shop.entries_of(apart), ["607=371 50.00", "3024=6024 40.00"]);
    assert_eq!(shop.stock(shop.warehouse, part), "5.000 40.00");

    let lost = NewStockLine {
        account: Some(sym("6582")),
        ..pieces(part, "-1")
    };
    let special = shop.document(StockKind::Special, "2026-01-07", &[lost]);
    shop.validate(special);
    assert_eq!(shop.entries_of(special), ["6582=3024 8.00"]);
}

#[test]
fn opening_stock_has_no_entry_and_starts_on_the_first_day_of_an_open_month() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    let opening = shop.document(
        StockKind::Opening,
        "2026-03-09",
        &[priced(goods, "4", "2.5")],
    );
    assert_eq!(
        shop.ledger.stock_document(opening).unwrap().0.header.date,
        day("2026-03-01")
    );
    shop.validate(opening);
    assert!(shop.entries_of(opening).is_empty());
    assert_eq!(shop.stock(shop.warehouse, goods), "4.000 10.00");

    shop.ledger.close_stock(&user()).unwrap();
    shop.ledger.close_vat(&user(), false).unwrap();
    shop.ledger.close_result(&user()).unwrap();
    shop.ledger.close_month(&user()).unwrap();
    let header = shop.stock_header(StockKind::Opening, "2026-01-01");
    let refused = shop.ledger.save_stock_document(&user(), None, &header);
    assert!(refused.unwrap_err().to_string().contains("este închisă"));
}

#[test]
fn a_warehouse_at_sale_price_books_markup_and_vat_and_reprices() {
    let mut shop = shop();
    let retail = Warehouse {
        name: "MAGAZIN".into(),
        at_sale_price: true,
        ..Warehouse::default()
    };
    shop.warehouse = shop
        .ledger
        .save_warehouse(&user(), None, &retail)
        .unwrap()
        .id;
    let goods = item(&mut shop.ledger, "Marfa", "01");
    let bought = shop.buy("2026-01-05", goods, "10", "10");
    let booked: Vec<String> = shop
        .ledger
        .document_entries(bought)
        .unwrap()
        .iter()
        .map(|e| format!("{}={} {}", e.debit, e.credit, e.amount))
        .collect();
    assert_eq!(
        booked,
        [
            "371=401.00001 100.00",
            "4426=401.00001 21.00",
            "371=4428 42.00",
            "371=378 100.00"
        ]
    );
    assert_eq!(shop.stock(shop.warehouse, goods), "10.000 242.00");
    let sale = shop.sell("2026-01-06", goods, "5");
    assert_eq!(shop.markup(sale), "50.00");

    let change = shop.document(
        StockKind::Price,
        "2026-01-07",
        &[priced(goods, "0", "36.3")],
    );
    shop.validate(change);
    assert_eq!(shop.entries_of(change), ["371=378 50.00", "371=4428 10.50"]);
    assert_eq!(shop.stock(shop.warehouse, goods), "5.000 181.50");

    shop.ledger.close_stock(&user()).unwrap();
    assert_eq!(balance(&shop.ledger, "371"), "181.50");
    assert_eq!(balance(&shop.ledger, "378"), "-100.00");
    assert_eq!(balance(&shop.ledger, "4428"), "-31.50");
}

#[test]
fn global_value_goods_are_discharged_with_the_coefficient() {
    let mut shop = shop();
    let store = Warehouse {
        name: "CHIOSC".into(),
        kind: WarehouseKind::GlobalValue,
        analytic_371: Some(sym("371.1")),
        analytic_378: Some(sym("378.1")),
        analytic_4428: Some(sym("4428.1")),
        analytic_607: Some(sym("607.1")),
        analytic_707: Some(sym("707.1")),
        ..Warehouse::default()
    };
    let store = shop
        .ledger
        .save_warehouse(&user(), None, &store)
        .unwrap()
        .id;
    let goods = |quantity: &str, price: &str| NewLine {
        name: "Marfa".into(),
        warehouse: Some(store),
        quantity: quantity.parse().unwrap(),
        price: price.parse().unwrap(),
        ..NewLine::default()
    };
    let bought = NewLine {
        sale_price: Some("24.2".parse().unwrap()),
        ..goods("10", "10")
    };
    let purchase = header(IN, "F1", shop.supplier, "2026-01-05");
    validated(&mut shop.ledger, &purchase, &[bought]);
    let sale = header(OUT, "", shop.customer, "2026-01-06");
    validated(&mut shop.ledger, &sale, &[goods("5", "20")]);

    assert!(matches!(
        shop.ledger.close_discharge(&user()),
        Err(Error::StepMissing(_))
    ));
    shop.ledger.close_stock(&user()).unwrap();
    let calculation = shop.ledger.discharge_calculation().unwrap();
    assert_eq!(calculation[0].coefficient, "0.500000");
    // `Sold final 371` of the sheet is what stays after the discharge.
    assert_eq!(calculation[0].left_371, lei("121"));
    let entries: Vec<String> = shop
        .ledger
        .close_discharge(&user())
        .unwrap()
        .iter()
        .map(|e| format!("{}={} {}", e.debit, e.credit, e.amount))
        .collect();
    assert_eq!(
        entries,
        [
            "607.1=371.1 50.00",
            "378.1=371.1 50.00",
            "4428.1=371.1 21.00"
        ]
    );
    assert_eq!(balance(&shop.ledger, "371.1"), "121.00");
    let report = shop
        .ledger
        .management_report(store, day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    assert_eq!(report.closing, lei("121"));

    // Also in a later month, when the turnovers of the sheet are those of the whole year.
    let mut settings = shop.ledger.settings().unwrap();
    settings.cumulated_markup = true;
    shop.ledger.save_settings(&user(), &settings).unwrap();
    shop.ledger.close_vat(&user(), false).unwrap();
    shop.ledger.close_result(&user()).unwrap();
    shop.ledger.close_month(&user()).unwrap();
    let sale = header(OUT, "", shop.customer, "2026-02-06");
    validated(&mut shop.ledger, &sale, &[goods("2", "20")]);
    shop.ledger.close_stock(&user()).unwrap();
    let sheet = &shop.ledger.discharge_calculation().unwrap()[0];
    assert_eq!(sheet.since, day("2026-01-01"));
    shop.ledger.close_discharge(&user()).unwrap();
    assert_eq!(balance(&shop.ledger, "371.1"), sheet.left_371.to_string());
    assert_eq!(sheet.left_371, lei("72.60"));
}

#[test]
fn reports_add_up() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    shop.buy("2026-01-05", goods, "10", "10");
    shop.buy("2026-02-05", goods, "10", "12");
    shop.sell("2026-02-10", goods, "15");
    let filter = StockFilter {
        from: day("2026-02-01"),
        to: day("2026-02-28"),
        ..StockFilter::default()
    };
    let rows = shop.ledger.stock_report(&filter).unwrap();
    let row = &rows[0];
    assert_eq!(
        format!(
            "{} {} {} {} {} {} {} {} {}",
            row.initial,
            row.received,
            row.issued,
            row.left,
            row.price,
            row.initial_value,
            row.received_value,
            row.issued_value,
            row.left_value
        ),
        "10.000 10.000 15.000 5.000 12.0000 100.00 120.00 160.00 60.00"
    );
    let dated = shop
        .ledger
        .stock_report(&StockFilter {
            by_date: true,
            ..filter.clone()
        })
        .unwrap();
    assert_eq!(dated[0].date, Some(day("2026-02-05")));

    let card = shop
        .ledger
        .item_card(goods, None, filter.from, filter.to)
        .unwrap();
    assert_eq!(card.lines.len(), 2);
    assert_eq!(
        (card.initial_value, card.left_value),
        (lei("100"), lei("60"))
    );

    let report = shop
        .ledger
        .management_report(shop.warehouse, filter.from, filter.to)
        .unwrap();
    assert_eq!(
        (
            report.opening,
            report.received,
            report.issued,
            report.closing
        ),
        (lei("100"), lei("120"), lei("160"), lei("60"))
    );
    for (which, rows) in [
        (Report::Purchases, 1),
        (Report::Sales, 1),
        (Report::Consumption, 0),
        (Report::Objects, 0),
        (Report::Production, 0),
    ] {
        let found = shop
            .ledger
            .commercial_report(which, filter.from, filter.to)
            .unwrap();
        assert_eq!(found.len(), rows, "{which:?}");
    }
    let sold = shop
        .ledger
        .commercial_report(Report::Sales, filter.from, filter.to)
        .unwrap();
    assert_eq!(sold[0].markup, Some(lei("140")));
    assert_eq!(sold[0].percent.unwrap().to_string(), "87.50");
}

#[test]
fn what_holds_stock_cannot_change_its_nature() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    shop.buy("2026-01-05", goods, "1", "10");
    let mut warehouse = shop.ledger.warehouses().unwrap().remove(0);
    warehouse.kind = WarehouseKind::GlobalValue;
    assert!(matches!(
        shop.ledger
            .save_warehouse(&user(), Some(warehouse.id), &warehouse),
        Err(Error::Refused(_))
    ));
    let mut article = shop.ledger.items().unwrap().remove(0);
    article.item_type = "17".into();
    assert!(matches!(
        shop.ledger.save_item(&user(), Some(goods), &article),
        Err(Error::Refused(_))
    ));
}

#[test]
fn undoing_an_older_price_change_keeps_the_newer_price() {
    let mut shop = shop();
    let retail = Warehouse {
        name: "MAGAZIN".into(),
        at_sale_price: true,
        ..Warehouse::default()
    };
    shop.warehouse = shop
        .ledger
        .save_warehouse(&user(), None, &retail)
        .unwrap()
        .id;
    let goods = item(&mut shop.ledger, "Marfa", "01");
    shop.buy("2026-01-05", goods, "1", "10");
    let [first, second] = [("2026-01-06", "30"), ("2026-01-07", "40")].map(|(date, price)| {
        let id = shop.document(StockKind::Price, date, &[priced(goods, "0", price)]);
        shop.validate(id);
        id
    });
    let price = |shop: &Shop| {
        let item = shop.ledger.items().unwrap().remove(0);
        item.price_with_vat.unwrap().to_string()
    };
    shop.ledger
        .devalidate_stock_document(&user(), first)
        .unwrap();
    assert_eq!(price(&shop), "40.0000");
    shop.ledger
        .devalidate_stock_document(&user(), second)
        .unwrap();
    assert_eq!(price(&shop), "30.0000");
}

#[test]
fn a_returned_object_and_a_manual_debit_keep_their_sign_in_the_reports() {
    let mut shop = shop();
    let tool = item(&mut shop.ledger, "Bormasina", "06");
    shop.buy("2026-01-05", tool, "2", "100");
    shop.buy("2026-01-06", tool, "-1", "100");
    let objects = shop
        .ledger
        .commercial_report(Report::Objects, day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    let quantities: Vec<String> = objects.iter().map(|r| r.quantity.to_string()).collect();
    assert_eq!(quantities, ["2.000", "-1.000"]);

    let store = Warehouse {
        name: "CHIOSC".into(),
        kind: WarehouseKind::GlobalValue,
        analytic_371: Some(sym("371.1")),
        ..Warehouse::default()
    };
    let store = shop
        .ledger
        .save_warehouse(&user(), None, &store)
        .unwrap()
        .id;
    let manual = libreconta_core::ledger::NewEntry {
        date: day("2026-01-10"),
        document: "M1".into(),
        debit: sym("371.1"),
        credit: sym("401"),
        amount: lei("50"),
        explanation: "Ieșire din altă gestiune".into(),
        kind: String::new(),
    };
    shop.ledger.post(&user(), &manual).unwrap();
    let report = shop
        .ledger
        .management_report(store, day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    assert_eq!((report.received, report.issued), (lei("50"), lei("0")));
}

/// A shop at sale price with one item, sold at 24.20 with VAT.
fn retail_shop() -> (Shop, i64) {
    let mut shop = shop();
    let retail = Warehouse {
        name: "MAGAZIN".into(),
        at_sale_price: true,
        ..Warehouse::default()
    };
    shop.warehouse = shop
        .ledger
        .save_warehouse(&user(), None, &retail)
        .unwrap()
        .id;
    let goods = item(&mut shop.ledger, "Marfa", "01");
    (shop, goods)
}

fn set_price(shop: &mut Shop, id: i64, price: &str) {
    let mut goods = shop
        .ledger
        .items()
        .unwrap()
        .into_iter()
        .find(|i| i.id == id)
        .unwrap();
    goods.price = None;
    goods.price_with_vat = Some(price.parse().unwrap());
    shop.ledger.save_item(&user(), Some(id), &goods).unwrap();
}

#[test]
fn a_new_sale_price_in_the_catalog_leaves_the_booked_stock_alone() {
    let (mut shop, goods) = retail_shop();
    let special = NewStockLine {
        account: Some(sym("7588")),
        ..priced(goods, "10", "10")
    };
    let parts = item(&mut shop.ledger, "Piesa", "02");
    let product = item(&mut shop.ledger, "Produs", "04");
    let recipe = RecipeLine {
        component: parts,
        quantity: "1".parse().unwrap(),
    };
    shop.ledger
        .save_recipe(&user(), product, &[recipe])
        .unwrap();
    shop.buy("2026-01-05", parts, "100", "1");
    let received = shop.document(StockKind::Special, "2026-01-06", &[special]);
    shop.validate(received);
    let count = shop.document(StockKind::Count, "2026-01-07", &[priced(goods, "12", "10")]);
    shop.validate(count);
    let production = StockHeader {
        item: Some(product),
        quantity: "3".parse().unwrap(),
        price: "10".parse().unwrap(),
        ..shop.stock_header(StockKind::Production, "2026-01-08")
    };
    let production = shop.stock_document(&production, &[pieces(parts, "3")]);
    shop.validate(production);
    let taken_apart = StockHeader {
        item: Some(parts),
        quantity: "5".parse().unwrap(),
        ..shop.stock_header(StockKind::Disassembly, "2026-01-09")
    };
    let taken_apart = shop.stock_document(&taken_apart, &[priced(goods, "1", "5")]);
    shop.validate(taken_apart);

    let documents = [received, count, production, taken_apart];
    let before = documents.map(|id| shop.entries_of(id));
    assert!(before[0].contains(&"371=4428 42.00".to_owned()));
    let stock = |shop: &Shop| [goods, product].map(|i| shop.stock(shop.warehouse, i));
    assert_eq!(stock(&shop), ["13.000 314.60", "3.000 72.60"]);
    set_price(&mut shop, goods, "36.30");
    set_price(&mut shop, product, "36.30");
    assert_eq!(documents.map(|id| shop.entries_of(id)), before);
    assert_eq!(stock(&shop), ["13.000 314.60", "3.000 72.60"]);

    // A document that is validated again takes the new price.
    shop.ledger
        .devalidate_stock_document(&user(), received)
        .unwrap();
    shop.validate(received);
    assert!(
        shop.entries_of(received)
            .contains(&"371=4428 63.00".to_owned())
    );
}

#[test]
fn a_discharged_month_takes_no_more_goods_by_value() {
    let mut ledger = books();
    let supplier = supplier(&mut ledger);
    let customer = customer(&mut ledger);
    let store = Warehouse {
        name: "CHIOSC".into(),
        kind: WarehouseKind::GlobalValue,
        ..Warehouse::default()
    };
    let store = ledger.save_warehouse(&user(), None, &store).unwrap().id;
    let goods = |quantity: &str, price: &str| NewLine {
        name: "Marfa".into(),
        warehouse: Some(store),
        quantity: quantity.parse().unwrap(),
        price: price.parse().unwrap(),
        ..NewLine::default()
    };
    let bought = NewLine {
        sale_price: Some("24.2".parse().unwrap()),
        ..goods("10", "10")
    };
    let purchase = header(IN, "F1", supplier, "2026-01-05");
    let purchase = validated(&mut ledger, &purchase, &[bought]);
    ledger.close_discharge(&user()).unwrap();

    let sale = header(OUT, "", customer, "2026-01-06");
    let sale = draft(&mut ledger, &sale, &[goods("5", "20")]);
    let refused = ledger.validate_documents(&user(), &[sale]).unwrap_err();
    assert!(refused.to_string().contains("Devalidați mai întâi"));
    assert!(matches!(
        ledger.devalidate_document(&user(), purchase, false),
        Err(Error::UndoFirst(_))
    ));
    ledger.undo_step(&user(), Step::Discharge).unwrap();
    ledger.validate_documents(&user(), &[sale]).unwrap();
}

#[test]
fn stock_cannot_reach_a_month_that_closed_without_its_costs() {
    let mut ledger = books();
    ledger.close_vat(&user(), false).unwrap();
    ledger.close_result(&user()).unwrap();
    ledger.close_month(&user()).unwrap();
    let supplier = supplier(&mut ledger);
    let customer = customer(&mut ledger);
    let warehouse = warehouse(&mut ledger, "DEPOZIT");
    let mut shop = Shop {
        ledger,
        supplier,
        customer,
        warehouse,
    };
    let goods = item(&mut shop.ledger, "Marfa", "01");
    let late = header(IN, "F1", supplier, "2026-01-05");
    let line = shop.line(goods, "10", "10");
    let late = draft(&mut shop.ledger, &late, &[line]);
    let refused = shop
        .ledger
        .validate_documents(&user(), &[late])
        .unwrap_err();
    assert!(refused.to_string().contains("este închisă"), "{refused}");
    shop.buy("2026-02-05", goods, "10", "10");
}

#[test]
fn what_books_expenses_comes_before_the_result() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    shop.buy("2026-01-05", goods, "10", "10");
    shop.sell("2026-01-06", goods, "4");
    shop.ledger.close_vat(&user(), false).unwrap();
    shop.ledger.close_result(&user()).unwrap();
    let ledger = &mut shop.ledger;
    assert!(matches!(
        ledger.close_stock(&user()),
        Err(Error::UndoFirst(_))
    ));
    assert!(matches!(
        ledger.close_depreciation(&user()),
        Err(Error::UndoFirst(_))
    ));
    ledger.undo_step(&user(), Step::Result).unwrap();
    ledger.close_stock(&user()).unwrap();
    ledger.close_result(&user()).unwrap();
    assert_eq!(balance(ledger, "607"), "0.00");
    assert_eq!(balance(ledger, "121"), "-40.00");
}

#[test]
fn quantities_and_values_beyond_any_real_stock_are_refused() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    let purchase = header(IN, "F1", shop.supplier, "2026-01-05");
    let purchase = draft(&mut shop.ledger, &purchase, &[]);
    let line = shop.line(goods, "9223372036854775.807", "0");
    assert!(matches!(
        shop.ledger.save_line(&user(), purchase, None, &line),
        Err(Error::TooLarge)
    ));
    let opening = shop.stock_header(StockKind::Opening, "2026-01-31");
    let opening = shop.stock_document(&opening, &[]);
    let line = NewStockLine {
        value: Some(Money::from_bani(i64::MAX)),
        ..pieces(goods, "1")
    };
    assert!(matches!(
        shop.ledger.save_stock_line(&user(), opening, None, &line),
        Err(Error::TooLarge)
    ));
}

#[test]
fn the_stock_step_names_the_documents_that_are_not_validated() {
    let mut shop = shop();
    let goods = item(&mut shop.ledger, "Marfa", "01");
    shop.buy("2026-01-05", goods, "10", "10");
    let sale = header(OUT, "", shop.customer, "2026-01-06");
    let line = shop.line(goods, "1", "20");
    draft(&mut shop.ledger, &sale, &[line]);
    let material = item(&mut shop.ledger, "Lemn", "02");
    shop.document(
        StockKind::Consumption,
        "2026-01-07",
        &[pieces(material, "1")],
    );
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let Err(Error::Confirm(question)) = shop.ledger.close_stock(&careful) else {
        panic!("a question is expected");
    };
    assert!(
        question.contains("Ieșiri: 1\nBon de consum: 1"),
        "{question}"
    );
    shop.ledger.close_stock(&user()).unwrap();
}

/// Seen in the reference program: with "no negative stock" a sale of pieces that came in later is asked
/// about, one that nothing covers is refused, and the last price is that of the date.
#[test]
fn a_sale_before_its_receipt_is_asked_about() {
    let mut shop = shop();
    let flour = item(&mut shop.ledger, "Faina", "01");
    let mut options = shop.ledger.options().unwrap();
    options.forbid_negative_stock = true;
    options.last_sale_price = true;
    shop.ledger.save_options(&user(), &options).unwrap();
    shop.buy("2026-01-04", flour, "12", "10");
    shop.buy("2026-01-05", flour, "1", "10");
    let asked = Actor {
        confirmed: false,
        ..user()
    };
    let sale = |shop: &mut Shop, quantity: &str| {
        let header = header(OUT, "", shop.customer, "2026-01-04");
        let line = shop.line(flour, quantity, "27");
        draft(&mut shop.ledger, &header, &[line])
    };
    let much = sale(&mut shop, "14");
    assert!(matches!(
        shop.ledger.validate_documents(&user(), &[much]),
        Err(Error::Report(_))
    ));
    shop.ledger.delete_document(&user(), much).unwrap();
    let later = sale(&mut shop, "13");
    assert!(matches!(
        shop.ledger.validate_documents(&asked, &[later]),
        Err(Error::Confirm(question)) if question.contains("dată mai târzie")
    ));
    shop.ledger.validate_documents(&user(), &[later]).unwrap();

    let offered = |shop: &Shop, date: &str| {
        let found = shop
            .ledger
            .offer(flour, Some(shop.customer), Some(day(date)));
        found.unwrap().price.to_string()
    };
    assert_eq!(offered(&shop, "2026-01-04"), "27.0000");
    assert_eq!(offered(&shop, "2026-01-03"), "20.0000");
}

/// As the reference program, a transfer at a new price takes the old value out by the expense account and
/// brings the new one in by it.
#[test]
fn a_transfer_at_a_new_price_goes_through_the_expense_account() {
    let mut shop = shop();
    let other = warehouse(&mut shop.ledger, "ATELIER");
    let goods = item(&mut shop.ledger, "Marfa", "01");
    shop.buy("2026-01-05", goods, "10", "10");
    let header = StockHeader {
        target: Some(other),
        ..shop.stock_header(StockKind::Transfer, "2026-01-06")
    };
    let moved = shop.stock_document(&header, &[pieces(goods, "3")]);
    let line = shop.ledger.stock_document(moved).unwrap().1[0].id;
    let price = Some("20".parse().unwrap());
    shop.ledger
        .set_transfer_price(&user(), moved, line, price, None)
        .unwrap();
    shop.validate(moved);
    assert_eq!(shop.entries_of(moved), ["607=371 30.00", "371=607 60.00"]);
}

/// The pieces that miss leave at the old sale price, then the new price counts for the rest.
#[test]
fn a_count_at_a_new_sale_price_books_the_difference_and_the_change_apart() {
    let (mut shop, goods) = retail_shop();
    set_price(&mut shop, goods, "36.30");
    shop.buy("2026-01-05", goods, "8", "10");
    let counted = NewStockLine {
        sale_price: Some("40".parse().unwrap()),
        ..pieces(goods, "6")
    };
    let count = shop.document(StockKind::Count, "2026-01-07", &[counted]);
    shop.validate(count);
    let mut entries = shop.entries_of(count);
    entries.sort();
    assert_eq!(
        entries,
        [
            "371=378 18.35",
            "371=4428 3.85",
            "378=371 40.00",
            "4428=371 12.60",
            "607=371 20.00",
        ]
    );
}
