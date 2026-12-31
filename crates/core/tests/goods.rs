//! Opening stock from files, lots and chosen receipts, production made by a sale or with a
//! long cycle, purchases paid from the register, and the packaging of billed orders.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;

use common::{books, customer, day, draft, entries, header, lei, supplier, sym, user, validated};
use libreconta_core::Error;
use libreconta_core::catalog::{Group, GroupCategory, Item, ItemType, Warehouse, WarehouseKind};
use libreconta_core::closing::Step;
use libreconta_core::company::{Companies, Company};
use libreconta_core::document::{Direction, NewLine};
use libreconta_core::employee::Employee;
use libreconta_core::import_file::{FileData, read};
use libreconta_core::ledger::{Actor, Ledger, Settings, StockMethod};
use libreconta_core::lots::{Chosen, ItemFlags};
use libreconta_core::numbering::{NumberKind, NumberRange};
use libreconta_core::order::{OrderHeader, OrderLineInput};
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::production::Alternative;
use libreconta_core::purchase_tools::PriceChoice;
use libreconta_core::rules::{ItemExtras, ItemPrice};
use libreconta_core::serial::Serial;
use libreconta_core::sgr::SgrItem;
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::{NewStockLine, RecipeLine, StockHeader};
use libreconta_core::stock_import::OpeningOptions;
use libreconta_core::stock_report::StockFilter;
use libreconta_core::stock_rules::CountType;

/// Refuses every question.
fn undecided() -> Actor {
    Actor {
        confirmed: false,
        ..user()
    }
}

fn warehouse(ledger: &mut Ledger) -> i64 {
    let new = Warehouse {
        name: "DEPOZIT".into(),
        ..Warehouse::default()
    };
    ledger.save_warehouse(&user(), None, &new).unwrap().id
}

fn item(ledger: &mut Ledger, name: &str, item_type: &str) -> i64 {
    let new = Item {
        name: name.into(),
        unit: "BUC".into(),
        item_type: item_type.into(),
        ..Item::default()
    };
    ledger.save_item(&user(), None, &new).unwrap().id
}

fn goods_line(item: i64, item_type: &str, warehouse: i64, quantity: &str, price: &str) -> NewLine {
    NewLine {
        item_type: Some(item_type.into()),
        warehouse: Some(warehouse),
        item: Some(item),
        quantity: quantity.parse().unwrap(),
        price: price.parse().unwrap(),
        ..NewLine::default()
    }
}

fn buy(ledger: &mut Ledger, partner: i64, date: &str, line: NewLine) -> i64 {
    let head = header(Direction::In, date, partner, date);
    validated(ledger, &head, &[line])
}

fn draft_sale(ledger: &mut Ledger, partner: i64, date: &str, line: &NewLine) -> i64 {
    let head = header(Direction::Out, "", partner, date);
    let id = ledger.save_document(&user(), None, &head).unwrap().id;
    ledger.save_line(&user(), id, None, line).unwrap();
    id
}

fn stock_header(kind: StockKind, date: &str, warehouse: i64) -> StockHeader {
    StockHeader {
        kind,
        number: String::new(),
        date: day(date),
        warehouse: Some(warehouse),
        target: None,
        item: None,
        quantity: Default::default(),
        price: Default::default(),
        notes: String::new(),
    }
}

/// Quantity and value of each item left at the end of a day.
fn left(ledger: &Ledger, date: &str) -> Vec<(String, String, String)> {
    let filter = StockFilter {
        from: day("2026-01-01"),
        to: day(date),
        ..StockFilter::default()
    };
    ledger
        .stock_report(&filter)
        .unwrap()
        .into_iter()
        .map(|r| (r.name, r.left.to_string(), r.left_value.to_string()))
        .collect()
}

fn row(name: &str, quantity: &str, value: &str) -> (String, String, String) {
    (name.into(), quantity.into(), value.into())
}

/// An import leaves drafts, which the user validates.
fn validate_opening_stock(ledger: &mut Ledger) {
    let drafts = ledger
        .stock_documents(StockKind::Opening, day("2026-01-01"), day("2026-12-31"))
        .unwrap();
    for draft in drafts {
        ledger.validate_stock_document(&user(), draft.id).unwrap();
    }
}

fn file(rows: &[&str]) -> FileData {
    read("stoc.csv", rows.join("\n").as_bytes()).unwrap()
}

#[test]
fn opening_stock_from_a_file_is_all_or_nothing_and_keeps_lots() {
    let mut ledger = books();
    warehouse(&mut ledger);
    let options = OpeningOptions {
        item_type: Some("02".into()),
        ..OpeningOptions::default()
    };
    let columns = "cod;denumire;cantitate;um;pret;lot;valabilitate";
    let damaged = file(&[
        columns,
        ";FAINA;10;kg;2,5;L1;31.12.2026",
        ";ZAHAR;5;kg;abc;;",
    ]);
    match ledger.import_opening_stock(&user(), &damaged, &options) {
        Err(Error::Report(problems)) => assert!(problems[0].contains("Rândul 3"), "{problems:?}"),
        other => panic!("{other:?}"),
    }
    assert!(ledger.items().unwrap().is_empty());

    let good = file(&[columns, ";FAINA;10;kg;2,5;L1;31.12.2026", ";ZAHAR;5;kg;4;;"]);
    let made = ledger
        .import_opening_stock(&user(), &good, &options)
        .unwrap();
    assert_eq!((made.lines, made.items_added), (2, 2));
    assert_eq!(made.value, lei("45"));
    assert_eq!(made.documents.len(), 1);
    validate_opening_stock(&mut ledger);
    assert_eq!(
        left(&ledger, "2026-01-31"),
        [
            row("FAINA", "10.000", "25.00"),
            row("ZAHAR", "5.000", "20.00")
        ]
    );
    let flour = ledger.items().unwrap()[0].id;
    let flags = ledger.item_flags().unwrap();
    assert!(flags.iter().any(|f| f.item == flour && f.lots));
    // A second import adds to the first one only when the user agrees.
    assert!(matches!(
        ledger.import_opening_stock(&undecided(), &good, &options),
        Err(Error::Confirm(_))
    ));
}

#[test]
fn another_company_hands_over_its_stock_at_cost() {
    let folder = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(folder.path()).unwrap();
    let mut make = |name: &str, tax_code: &str, month: &str| {
        let company = Company {
            name: name.into(),
            tax_code: tax_code.into(),
            ..Company::default()
        };
        let code = companies.create(&user(), &company).unwrap().code;
        let mut ledger = companies.ledger(&code).unwrap();
        ledger
            .validate_opening(&user(), month.parse().unwrap())
            .unwrap();
        code
    };
    let old = make("VECHE SRL", "1235", "2026-01");
    let new = make("NOUĂ SRL", "2348", "2026-02");
    let mut ledger = companies.ledger(&old).unwrap();
    let place = warehouse(&mut ledger);
    let flour = item(&mut ledger, "FAINA", "02");
    let partner = supplier(&mut ledger);
    let line = goods_line(flour, "02", place, "8", "3");
    buy(&mut ledger, partner, "2026-01-10", line);
    drop(ledger);

    let made = companies
        .take_over_stock(&user(), &new, &old, None)
        .unwrap();
    assert_eq!(
        (made.lines, made.items_added, made.warehouses_added),
        (1, 1, 1)
    );
    assert_eq!(made.value, lei("24"));
    let mut ledger = companies.ledger(&new).unwrap();
    validate_opening_stock(&mut ledger);
    assert_eq!(
        left(&ledger, "2026-02-28"),
        [row("FAINA", "8.000", "24.00")]
    );
}

#[test]
fn a_sale_of_a_followed_item_names_its_lot() {
    let mut ledger = books();
    let place = warehouse(&mut ledger);
    let medicine = item(&mut ledger, "MEDICAMENT", "01");
    let flags = ItemFlags {
        item: medicine,
        lots: true,
        d394_code: String::new(),
    };
    ledger.save_item_flags(&user(), &flags).unwrap();
    let mut settings = ledger.options().unwrap();
    settings.lot_tracking = true;
    ledger.save_options(&user(), &settings).unwrap();
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    for (date, lot, price) in [("2026-01-05", "A", "10"), ("2026-01-06", "B", "12")] {
        let head = header(Direction::In, date, from, date);
        let id = ledger.save_document(&user(), None, &head).unwrap().id;
        let line = goods_line(medicine, "01", place, "5", price);
        let line = ledger.save_line(&user(), id, None, &line).unwrap().id;
        let chosen = Chosen {
            lot: lot.into(),
            expiry: Some(day("2027-01-01")),
            ..Chosen::default()
        };
        ledger.choose_line(&user(), id, line, &chosen).unwrap();
        ledger.validate_documents(&user(), &[id]).unwrap();
    }

    let line = goods_line(medicine, "01", place, "2", "20");
    let sale = draft_sale(&mut ledger, to, "2026-01-10", &line);
    match ledger.validate_documents(&user(), &[sale]) {
        Err(Error::Report(problems)) => assert!(problems[0].contains("lotul"), "{problems:?}"),
        other => panic!("{other:?}"),
    }
    let line = ledger.lines(sale).unwrap()[0].id;
    let chosen = Chosen {
        lot: "B".into(),
        ..Chosen::default()
    };
    ledger.choose_line(&user(), sale, line, &chosen).unwrap();
    ledger.validate_documents(&user(), &[sale]).unwrap();
    let lots: Vec<(String, String)> = ledger
        .available(medicine, place)
        .unwrap()
        .into_iter()
        .map(|a| (a.lot, a.quantity.to_string()))
        .collect();
    assert_eq!(
        lots,
        [("A".into(), "5.000".into()), ("B".into(), "3.000".into())]
    );
}

#[test]
fn manual_discharge_takes_the_receipt_that_the_user_picks() {
    let mut ledger = books();
    let settings = Settings {
        stock_method: StockMethod::Manual,
        ..ledger.settings().unwrap()
    };
    ledger.save_settings(&user(), &settings).unwrap();
    let place = warehouse(&mut ledger);
    let goods = item(&mut ledger, "MARFĂ", "01");
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    for (date, price) in [("2026-01-05", "10"), ("2026-01-06", "12")] {
        let line = goods_line(goods, "01", place, "5", price);
        buy(&mut ledger, from, date, line);
    }
    let line = goods_line(goods, "01", place, "2", "20");
    let sale = draft_sale(&mut ledger, to, "2026-01-10", &line);
    assert!(matches!(
        ledger.validate_documents(&user(), &[sale]),
        Err(Error::Report(_))
    ));
    let receipts = ledger.available(goods, place).unwrap();
    assert_eq!(receipts.len(), 2);
    let line = ledger.lines(sale).unwrap()[0].id;
    let chosen = Chosen {
        receipt: receipts[1].receipt.clone(),
        ..Chosen::default()
    };
    ledger.choose_line(&user(), sale, line, &chosen).unwrap();
    ledger.validate_documents(&user(), &[sale]).unwrap();
    assert_eq!(
        left(&ledger, "2026-01-31"),
        [row("MARFĂ", "8.000", "86.00")]
    );
}

#[test]
fn a_sale_of_a_product_made_to_order_makes_its_production() {
    let mut ledger = books();
    let place = warehouse(&mut ledger);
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
    let flour = item(&mut ledger, "FAINA", "02");
    let bread = item(&mut ledger, "PÂINE", &kind);
    let part = RecipeLine {
        component: flour,
        quantity: "2".parse().unwrap(),
    };
    ledger.save_recipe(&user(), bread, &[part]).unwrap();
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    let line = goods_line(flour, "02", place, "10", "3");
    buy(&mut ledger, from, "2026-01-05", line);

    let line = goods_line(bread, &kind, place, "2", "20");
    let sale = draft_sale(&mut ledger, to, "2026-01-10", &line);
    ledger.validate_documents(&user(), &[sale]).unwrap();
    let month = |ledger: &Ledger| {
        ledger
            .stock_documents(StockKind::Production, day("2026-01-01"), day("2026-01-31"))
            .unwrap()
    };
    let made = month(&ledger);
    assert_eq!(made.len(), 1);
    assert!(made[0].validated);
    assert_eq!(made[0].lines_value, lei("12"));
    assert_eq!(
        left(&ledger, "2026-01-31"),
        [row("FAINA", "6.000", "18.00")]
    );

    ledger
        .devalidate_documents(&user(), &[sale], false)
        .unwrap();
    assert!(month(&ledger).is_empty());
    assert_eq!(
        left(&ledger, "2026-01-31"),
        [row("FAINA", "10.000", "30.00")]
    );
}

#[test]
fn a_long_production_books_its_unfinished_value_at_the_month_end() {
    let mut ledger = books();
    let place = warehouse(&mut ledger);
    let mut options = ledger.options().unwrap();
    options.long_production = true;
    ledger.save_options(&user(), &options).unwrap();
    let flour = item(&mut ledger, "FAINA", "02");
    let product = item(&mut ledger, "MOBILĂ", "04");
    let from = supplier(&mut ledger);
    let line = goods_line(flour, "02", place, "10", "3");
    buy(&mut ledger, from, "2026-01-05", line);

    let mut head = stock_header(StockKind::Production, "2026-01-06", place);
    (head.item, head.quantity) = (Some(product), "1".parse().unwrap());
    let note = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    let consumed = NewStockLine {
        item: flour,
        quantity: "4".parse().unwrap(),
        date: Some(day("2026-01-08")),
        ..NewStockLine::default()
    };
    ledger
        .save_stock_line(&user(), note, None, &consumed)
        .unwrap();
    ledger
        .save_production_cost(
            &user(),
            note,
            None,
            day("2026-01-09"),
            "Manoperă",
            lei("50"),
        )
        .unwrap();
    ledger.validate_consumption(&user(), note).unwrap();
    assert_eq!(
        left(&ledger, "2026-01-31"),
        [row("FAINA", "6.000", "18.00")]
    );
    ledger.close_stock(&user()).unwrap();
    let booked = entries(&ledger);
    for expected in ["601=301 12.00", "331=711 62.00", "711=331 62.00"] {
        assert!(
            booked.iter().any(|e| e == expected),
            "{expected}: {booked:?}"
        );
    }
    // The booked cost keeps the consumption validated.
    assert!(ledger.devalidate_consumption(&user(), note).is_err());
}

#[test]
fn a_supplier_kept_on_the_cash_account_is_paid_by_validation() {
    let mut ledger = books();
    let place = warehouse(&mut ledger);
    let goods = item(&mut ledger, "MARFĂ", "01");
    let partner = Partner {
        name: "PIAȚĂ".into(),
        account: Some(sym("5311")),
        ..Partner::default()
    };
    let partner = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &partner)
        .unwrap()
        .id;
    let line = goods_line(goods, "01", place, "5", "10");
    buy(&mut ledger, partner, "2026-01-05", line);
    // Returned pieces bring the money back into the register.
    let line = goods_line(goods, "01", place, "-2", "10");
    let back = buy(&mut ledger, partner, "2026-01-06", line);
    assert_eq!(ledger.document(back).unwrap().unpaid, lei("0"));
    let register = ledger
        .cash_register(&sym("5311"), day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    let days: Vec<(String, String)> = register
        .days
        .iter()
        .map(|d| (d.receipts.to_string(), d.payments.to_string()))
        .collect();
    assert_eq!(
        days,
        [
            ("0.00".into(), "60.50".into()),
            ("0.00".into(), "-24.20".into())
        ]
    );
}

#[test]
fn the_management_report_is_of_goods_and_points_at_odd_sales() {
    let mut ledger = books();
    let shelf = Warehouse {
        name: "RAFT".into(),
        at_sale_price: true,
        ..Warehouse::default()
    };
    let shelf = ledger.save_warehouse(&user(), None, &shelf).unwrap().id;
    let bulk = Warehouse {
        name: "VRAC".into(),
        kind: WarehouseKind::GlobalValue,
        vat: Some("21".parse().unwrap()),
        ..Warehouse::default()
    };
    let bulk = ledger.save_warehouse(&user(), None, &bulk).unwrap().id;
    let goods = Item {
        name: "MARFĂ".into(),
        unit: "BUC".into(),
        item_type: "01".into(),
        price_with_vat: Some("12.1".parse().unwrap()),
        ..Item::default()
    };
    let goods = ledger.save_item(&user(), None, &goods).unwrap().id;
    let material = Item {
        name: "MATERIAL".into(),
        unit: "BUC".into(),
        item_type: "02".into(),
        price_with_vat: Some("9".parse().unwrap()),
        ..Item::default()
    };
    let material = ledger.save_item(&user(), None, &material).unwrap().id;
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    let line = goods_line(goods, "01", shelf, "10", "5");
    buy(&mut ledger, from, "2026-01-05", line);
    let line = goods_line(material, "02", shelf, "1", "7");
    buy(&mut ledger, from, "2026-01-06", line);
    // Sold above the price of the item, without a price change minute.
    let line = goods_line(goods, "01", shelf, "1", "12");
    let sale = draft_sale(&mut ledger, to, "2026-01-10", &line);
    ledger.validate_documents(&user(), &[sale]).unwrap();
    let report = ledger
        .management_report(shelf, day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    let days: Vec<String> = report.lines.iter().map(|l| l.date.to_string()).collect();
    assert_eq!(days, ["2026-01-05", "2026-01-10"]);
    assert!(
        report.warnings[0].contains("proces verbal"),
        "{:?}",
        report.warnings
    );

    // A warehouse kept by value takes sales at its own VAT rate.
    let line = NewLine {
        warehouse: Some(bulk),
        rate: Some("11".parse().unwrap()),
        ..common::line("1", "10", "707")
    };
    let sale = draft_sale(&mut ledger, to, "2026-01-11", &line);
    ledger.validate_documents(&user(), &[sale]).unwrap();
    let report = ledger
        .management_report(bulk, day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    assert!(
        report.warnings[0].contains("TVA 11"),
        "{:?}",
        report.warnings
    );
}

#[test]
fn stock_documents_take_their_numbers_from_the_ranges() {
    let mut ledger = books();
    let place = warehouse(&mut ledger);
    let product = item(&mut ledger, "PRODUS", "04");
    // Transfers, consumption, production (also for disassembly), use, count and price.
    let kinds = [
        (NumberKind::Transfer, StockKind::Transfer, "TR1"),
        (NumberKind::Consumption, StockKind::Consumption, "BC1"),
        (NumberKind::Production, StockKind::Disassembly, "BP1"),
        (NumberKind::Use, StockKind::Use, "DF1"),
        (NumberKind::Count, StockKind::Count, "IN1"),
    ];
    let other = Warehouse {
        name: "MAGAZIN".into(),
        ..Warehouse::default()
    };
    let other = ledger.save_warehouse(&user(), None, &other).unwrap().id;
    for (number_kind, kind, first) in kinds {
        let range = NumberRange {
            id: 0,
            kind: number_kind,
            year: 2026,
            first: first.into(),
            last: first.replace('1', "9"),
            user: String::new(),
            mode: String::new(),
            marked: false,
        };
        ledger.save_number_range(&user(), None, &range).unwrap();
        let mut head = stock_header(kind, "2026-01-10", place);
        if kind == StockKind::Transfer {
            head.target = Some(other);
        }
        if kind == StockKind::Disassembly {
            (head.item, head.quantity) = (Some(product), "1".parse().unwrap());
        }
        let made = ledger.save_stock_document(&user(), None, &head).unwrap();
        assert_eq!(made.header.number, first);
    }
}

#[test]
fn a_production_keeps_the_serial_numbers_of_what_it_made() {
    let mut ledger = books();
    let place = warehouse(&mut ledger);
    let product = item(&mut ledger, "PRODUS", "04");
    let mut head = stock_header(StockKind::Production, "2026-01-10", place);
    (head.item, head.quantity) = (Some(product), "2".parse().unwrap());
    let note = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    let typed = |list: &[&str]| list.iter().map(|s| Serial::from(*s)).collect::<Vec<_>>();
    assert!(
        ledger
            .save_product_serials(&user(), note, &typed(&["A1", "A2", "A3"]))
            .is_err()
    );
    ledger
        .save_product_serials(&user(), note, &typed(&[" A2", "A1", "A2", ""]))
        .unwrap();
    assert_eq!(ledger.product_serials(note).unwrap(), typed(&["A1", "A2"]));
    assert_eq!(
        ledger.available_serials(product).unwrap(),
        typed(&["A1", "A2"])
    );
    assert_eq!(ledger.find_serial("A1").unwrap()[0].item, "PRODUS");
    // The same piece cannot be made twice.
    let second = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    assert!(
        ledger
            .save_product_serials(&user(), second, &typed(&["A1"]))
            .is_err()
    );
}

#[test]
fn a_missing_component_is_replaced_by_its_alternative_when_the_user_agrees() {
    let mut ledger = books();
    let place = warehouse(&mut ledger);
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
    let flour = item(&mut ledger, "FAINA", "02");
    let rye = item(&mut ledger, "SECARĂ", "02");
    let bread = item(&mut ledger, "PÂINE", &kind);
    let part = RecipeLine {
        component: flour,
        quantity: "2".parse().unwrap(),
    };
    ledger.save_recipe(&user(), bread, &[part]).unwrap();
    // One piece takes three of rye in place of its two of flour.
    let other = Alternative {
        component: flour,
        alternative: rye,
        quantity: "3".parse().unwrap(),
        warehouse: None,
    };
    ledger
        .save_recipe_alternatives(&user(), bread, &[other])
        .unwrap();
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    let line = goods_line(rye, "02", place, "10", "1");
    buy(&mut ledger, from, "2026-01-05", line);

    let line = goods_line(bread, &kind, place, "2", "20");
    let sale = draft_sale(&mut ledger, to, "2026-01-10", &line);
    match ledger.validate_documents(&undecided(), &[sale]) {
        Err(Error::Confirm(question)) => assert!(question.contains("FAINA"), "{question}"),
        other => panic!("{other:?}"),
    }
    ledger.validate_documents(&user(), &[sale]).unwrap();
    assert_eq!(
        left(&ledger, "2026-01-31"),
        [row("SECARĂ", "4.000", "4.00")]
    );
}

#[test]
fn a_shop_is_offered_the_general_prices_of_an_item() {
    let mut ledger = books();
    let goods = item(&mut ledger, "MARFĂ", "01");
    let extras = ItemExtras {
        prices: vec![ItemPrice {
            partner: None,
            group: None,
            price: "10".parse().unwrap(),
        }],
        codes: Vec::new(),
    };
    ledger.save_item_extras(&user(), goods, &extras).unwrap();
    assert_eq!(
        ledger.general_prices(goods).unwrap(),
        ["12.1".parse().unwrap()]
    );
}

/// A counted article of one line, filled from the books.
fn counted(ledger: &mut Ledger, date: &str, place: i64) -> (i64, i64) {
    let head = stock_header(StockKind::Count, date, place);
    let id = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    ledger.fill_stock_document(&user(), id).unwrap();
    let line = ledger.stock_document(id).unwrap().1[0].id;
    (id, line)
}

/// Books the stock of January and gives its entries.
fn stock_step(ledger: &mut Ledger) -> Vec<String> {
    ledger
        .close_stock(&user())
        .unwrap()
        .iter()
        .map(|e| format!("{}={} {}", e.debit, e.credit, e.amount))
        .collect()
}

#[test]
fn a_counted_price_changes_the_value_and_not_the_quantity() {
    let mut ledger = books();
    let place = warehouse(&mut ledger);
    let goods = item(&mut ledger, "MARFĂ", "01");
    let from = supplier(&mut ledger);
    let line = goods_line(goods, "01", place, "10", "5");
    buy(&mut ledger, from, "2026-01-05", line);
    let (count, line) = counted(&mut ledger, "2026-01-31", place);
    let carried = NewStockLine {
        item: goods,
        quantity: "10".parse().unwrap(),
        price: "6".parse().unwrap(),
        ..NewStockLine::default()
    };
    ledger
        .save_stock_line(&user(), count, Some(line), &carried)
        .unwrap();
    ledger.validate_stock_document(&user(), count).unwrap();
    assert_eq!(
        left(&ledger, "2026-01-31"),
        [row("MARFĂ", "10.000", "60.00")]
    );
    assert_eq!(stock_step(&mut ledger), ["371=607 10.00"]);
}

#[test]
fn a_counted_sale_price_changes_the_markup_of_a_shop() {
    let mut ledger = books();
    let shelf = Warehouse {
        name: "RAFT".into(),
        at_sale_price: true,
        ..Warehouse::default()
    };
    let shelf = ledger.save_warehouse(&user(), None, &shelf).unwrap().id;
    let goods = Item {
        name: "MARFĂ".into(),
        unit: "BUC".into(),
        item_type: "01".into(),
        vat: Some("21".parse().unwrap()),
        price_with_vat: Some("12.1".parse().unwrap()),
        ..Item::default()
    };
    let goods = ledger.save_item(&user(), None, &goods).unwrap().id;
    let from = supplier(&mut ledger);
    let line = goods_line(goods, "01", shelf, "10", "5");
    buy(&mut ledger, from, "2026-01-05", line);
    let (count, line) = counted(&mut ledger, "2026-01-31", shelf);
    let priced = NewStockLine {
        item: goods,
        quantity: "10".parse().unwrap(),
        price: "5".parse().unwrap(),
        sale_price: Some("14.52".parse().unwrap()),
        ..NewStockLine::default()
    };
    ledger
        .save_stock_line(&user(), count, Some(line), &priced)
        .unwrap();
    ledger.validate_stock_document(&user(), count).unwrap();
    let booked = stock_step(&mut ledger);
    for expected in ["371=378 20.00", "371=4428 4.20"] {
        assert!(booked.iter().any(|e| e == expected), "{booked:?}");
    }
}

#[test]
fn a_change_of_vat_status_reloads_the_stock_at_cost_without_vat() {
    let mut ledger = books();
    let place = warehouse(&mut ledger);
    let goods = Item {
        name: "MARFĂ".into(),
        unit: "BUC".into(),
        item_type: "01".into(),
        vat: Some("21".parse().unwrap()),
        ..Item::default()
    };
    let goods = ledger.save_item(&user(), None, &goods).unwrap().id;
    let from = supplier(&mut ledger);
    let line = goods_line(goods, "01", place, "10", "12.1");
    buy(&mut ledger, from, "2026-01-05", line);
    let (count, _) = counted(&mut ledger, "2026-01-20", place);
    ledger
        .set_count_type(&user(), count, Some(CountType::ToPayer))
        .unwrap();

    // A document that waits for validation up to the date stops the change.
    let head = stock_header(StockKind::Consumption, "2026-01-10", place);
    let waiting = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    assert!(ledger.validate_stock_document(&user(), count).is_err());
    ledger.delete_stock_document(&user(), waiting).unwrap();

    ledger.validate_stock_document(&user(), count).unwrap();
    assert_eq!(
        left(&ledger, "2026-01-31"),
        [row("MARFĂ", "10.000", "100.00")]
    );
    // The VAT that left the cost is deducted; expenses stay as they were.
    assert_eq!(stock_step(&mut ledger), ["4426=371 21.00"]);
}

#[test]
fn the_move_to_intermittent_inventory_sends_the_stock_to_expense() {
    let mut ledger = books();
    let place = warehouse(&mut ledger);
    let goods = item(&mut ledger, "MARFĂ", "01");
    let from = supplier(&mut ledger);
    let line = goods_line(goods, "01", place, "10", "5");
    buy(&mut ledger, from, "2026-01-05", line);
    let (count, _) = counted(&mut ledger, "2026-01-31", place);
    ledger
        .set_count_type(&user(), count, Some(CountType::Intermittent))
        .unwrap();
    let report = ledger.validate_stock_document(&user(), count).unwrap();
    // The company has not chosen the intermittent inventory yet.
    assert!(!report.warnings.is_empty());
    assert!(left(&ledger, "2026-01-31").iter().all(|r| r.1 == "0.000"));
    assert_eq!(stock_step(&mut ledger), ["607=371 50.00"]);
}

#[test]
fn an_article_changes_its_sale_price_once_a_day() {
    let mut ledger = books();
    let shelf = Warehouse {
        name: "RAFT".into(),
        at_sale_price: true,
        ..Warehouse::default()
    };
    ledger.save_warehouse(&user(), None, &shelf).unwrap();
    let goods = item(&mut ledger, "MARFĂ", "01");
    let range = NumberRange {
        id: 0,
        kind: NumberKind::Price,
        year: 2026,
        first: "PV1".into(),
        last: "PV9".into(),
        user: String::new(),
        mode: String::new(),
        marked: false,
    };
    ledger.save_number_range(&user(), None, &range).unwrap();
    let mut minute = |price: &str| {
        let mut head = stock_header(StockKind::Price, "2026-01-10", 0);
        head.warehouse = None;
        let made = ledger.save_stock_document(&user(), None, &head).unwrap();
        let line = NewStockLine {
            item: goods,
            price: price.parse().unwrap(),
            ..NewStockLine::default()
        };
        ledger
            .save_stock_line(&user(), made.id, None, &line)
            .unwrap();
        let validated = ledger.validate_stock_document(&user(), made.id);
        (made.header.number, validated.is_ok())
    };
    assert_eq!(minute("10"), ("PV1".to_owned(), true));
    assert_eq!(minute("11"), ("PV2".to_owned(), false));
}

#[test]
fn the_price_change_of_the_latest_date_counts_whatever_is_validated_last() {
    let mut ledger = books();
    let shelf = Warehouse {
        name: "RAFT".into(),
        at_sale_price: true,
        ..Warehouse::default()
    };
    ledger.save_warehouse(&user(), None, &shelf).unwrap();
    let goods = item(&mut ledger, "MARFĂ", "01");
    let minute = |ledger: &mut Ledger, date: &str, price: &str| {
        let mut head = stock_header(StockKind::Price, date, 0);
        head.warehouse = None;
        let made = ledger.save_stock_document(&user(), None, &head).unwrap().id;
        let line = NewStockLine {
            item: goods,
            price: price.parse().unwrap(),
            ..NewStockLine::default()
        };
        ledger.save_stock_line(&user(), made, None, &line).unwrap();
        ledger.validate_stock_document(&user(), made).unwrap();
        made
    };
    let price = |ledger: &Ledger| {
        ledger.items().unwrap()[0]
            .price_with_vat
            .unwrap()
            .to_string()
    };
    let april = minute(&mut ledger, "2026-04-10", "40");
    minute(&mut ledger, "2026-04-05", "30");
    assert_eq!(price(&ledger), "40.0000");
    // Without the later one, the earlier one is in force.
    ledger.devalidate_stock_document(&user(), april).unwrap();
    assert_eq!(price(&ledger), "30.0000");
}

/// Observed in the reference program: a purchase line whose sale price differs from the article's
/// changes the list in a warehouse at cost, and is refused in one kept at sale price.
#[test]
fn a_sale_price_of_a_purchase_changes_the_article_only_at_cost() {
    let mut ledger = books();
    let shelf = Warehouse {
        name: "RAFT".into(),
        at_sale_price: true,
        ..Warehouse::default()
    };
    let shelf = ledger.save_warehouse(&user(), None, &shelf).unwrap().id;
    let store = warehouse(&mut ledger);
    let goods = Item {
        name: "PRODUS".into(),
        unit: "BUC".into(),
        item_type: "01".into(),
        price_with_vat: Some("36.30".parse().unwrap()),
        ..Item::default()
    };
    let goods = ledger.save_item(&user(), None, &goods).unwrap().id;
    let from = supplier(&mut ledger);
    let line = |warehouse| NewLine {
        sale_price: Some("40".parse().unwrap()),
        ..goods_line(goods, "01", warehouse, "1", "10")
    };
    let listed = |ledger: &Ledger| {
        let items = ledger.items().unwrap();
        let found = items.iter().find(|i| i.id == goods).unwrap();
        found.price_with_vat.unwrap().to_string()
    };

    let head = header(Direction::In, "R1", from, "2026-01-10");
    let shop = draft(&mut ledger, &head, &[line(shelf)]);
    let refused = ledger.validate_documents(&user(), &[shop]).unwrap_err();
    assert!(refused.to_string().contains("diferă de cel din Articole"));
    assert_eq!(listed(&ledger), "36.3000");

    let head = header(Direction::In, "D1", from, "2026-01-10");
    let cost = draft(&mut ledger, &head, &[line(store)]);
    let report = ledger.validate_documents(&user(), &[cost]).unwrap();
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("a fost înlocuit"))
    );
    assert_eq!(listed(&ledger), "40.0000");
}

#[test]
fn a_line_takes_the_activity_of_its_warehouse_when_the_item_has_none() {
    let mut ledger = books();
    let group = |ledger: &mut Ledger, code: &str| {
        let group = Group {
            code: code.into(),
            name: code.into(),
            ..Group::default()
        };
        ledger
            .save_group(&user(), GroupCategory::Activities, None, &group)
            .unwrap()
            .id
    };
    let of_place = group(&mut ledger, "1");
    let of_item = group(&mut ledger, "2");
    let place = Warehouse {
        name: "DEPOZIT".into(),
        activity: Some(of_place),
        ..Warehouse::default()
    };
    let place = ledger.save_warehouse(&user(), None, &place).unwrap().id;
    let plain = item(&mut ledger, "SIMPLĂ", "01");
    let own = Item {
        name: "CU ACTIVITATE".into(),
        unit: "BUC".into(),
        item_type: "01".into(),
        activity: Some(of_item),
        ..Item::default()
    };
    let own = ledger.save_item(&user(), None, &own).unwrap().id;
    let from = supplier(&mut ledger);
    let head = header(Direction::In, "F1", from, "2026-01-05");
    let lines = [plain, own].map(|id| goods_line(id, "01", place, "1", "5"));
    let document = common::draft(&mut ledger, &head, &lines);
    let chosen: Vec<i64> = ledger
        .line_activities(document)
        .unwrap()
        .into_values()
        .collect();
    assert_eq!(chosen, [of_place, of_item]);
}

#[test]
fn a_long_service_in_progress_and_a_product_finished_the_next_month() {
    let mut ledger = books();
    let place = warehouse(&mut ledger);
    let mut options = ledger.options().unwrap();
    options.variable_production = true;
    ledger.save_options(&user(), &options).unwrap();
    let kind = ItemType {
        name: "Lucrări".into(),
        account: Some(sym("704")),
        income_account: Some(sym("704")),
        sellable: true,
        produced: true,
        unstocked: true,
        ..ItemType::default()
    };
    let kind = ledger.save_item_type(&user(), None, &kind).unwrap().code;
    let flour = item(&mut ledger, "MATERIAL", "02");
    let service = item(&mut ledger, "LUCRARE", &kind);
    let from = supplier(&mut ledger);
    let line = goods_line(flour, "02", place, "10", "3");
    buy(&mut ledger, from, "2026-01-05", line);

    // The output of a variable production is not known when it starts.
    let mut head = stock_header(StockKind::Production, "2026-03-31", place);
    head.item = Some(service);
    let note = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    let consume = |ledger: &mut Ledger, date: &str, quantity: &str| {
        let line = NewStockLine {
            item: flour,
            quantity: quantity.parse().unwrap(),
            date: Some(day(date)),
            ..NewStockLine::default()
        };
        ledger.save_stock_line(&user(), note, None, &line).unwrap();
        ledger.validate_consumption(&user(), note).unwrap();
    };
    consume(&mut ledger, "2026-01-08", "4");
    let booked = stock_step(&mut ledger);
    assert!(booked.iter().any(|e| e == "332=712 12.00"), "{booked:?}");
    assert!(booked.iter().any(|e| e == "712=332 12.00"), "{booked:?}");

    consume(&mut ledger, "2026-02-03", "3");
    (head.date, head.quantity) = (day("2026-02-20"), "1".parse().unwrap());
    ledger
        .save_stock_document(&user(), Some(note), &head)
        .unwrap();
    ledger.validate_stock_document(&user(), note).unwrap();
    let done = ledger.stock_document(note).unwrap().0;
    assert!(done.validated);
    assert_eq!(done.lines_value, lei("21"));
}

#[test]
fn an_opening_file_names_types_and_groups_by_their_names() {
    let mut ledger = books();
    warehouse(&mut ledger);
    let columns = "cod;denumire;cantitate;pret;den_tip;grupa";
    let options = OpeningOptions::default();
    let unknown = file(&[columns, "X1;FAINA;1;2;Materii prime;Nu există"]);
    match ledger.import_opening_stock(&user(), &unknown, &options) {
        Err(Error::Report(problems)) => assert!(problems[0].contains("grupa"), "{problems:?}"),
        other => panic!("{other:?}"),
    }
    let good = file(&[
        columns,
        "X1;FAINA;1;2;materii prime;",
        "X1;ALTĂ DENUMIRE;1;2;Materii prime;",
    ]);
    let made = ledger
        .import_opening_stock(&user(), &good, &options)
        .unwrap();
    assert_eq!((made.lines, made.items_added), (2, 1));
    assert_eq!(made.warnings.len(), 1, "{:?}", made.warnings);
    assert_eq!(ledger.items().unwrap()[0].item_type, "02");
}

#[test]
fn a_company_that_leaves_vat_takes_it_into_the_cost() {
    let mut ledger = books();
    let place = warehouse(&mut ledger);
    let goods = Item {
        name: "MARFĂ".into(),
        unit: "BUC".into(),
        item_type: "01".into(),
        vat: Some("21".parse().unwrap()),
        ..Item::default()
    };
    let goods = ledger.save_item(&user(), None, &goods).unwrap().id;
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    let line = goods_line(goods, "01", place, "10", "10");
    buy(&mut ledger, from, "2026-01-05", line);
    let (count, _) = counted(&mut ledger, "2026-01-20", place);
    ledger
        .set_count_type(&user(), count, Some(CountType::ToNonPayer))
        .unwrap();
    // Nothing may have left the stock after the day of the change.
    let line = goods_line(goods, "01", place, "1", "20");
    let sale = draft_sale(&mut ledger, to, "2026-01-25", &line);
    ledger.validate_documents(&user(), &[sale]).unwrap();
    assert!(ledger.validate_stock_document(&user(), count).is_err());
    ledger
        .devalidate_documents(&user(), &[sale], false)
        .unwrap();
    ledger.validate_stock_document(&user(), count).unwrap();
    assert_eq!(
        left(&ledger, "2026-01-31"),
        [row("MARFĂ", "10.000", "121.00")]
    );
    // As the reference program books it: only the VAT, which goes back to the state.
    let booked = stock_step(&mut ledger);
    assert!(booked.iter().any(|e| e == "371=4426 21.00"), "{booked:?}");
    assert!(
        booked.iter().all(|e| !e.contains("607=371 100.00")),
        "{booked:?}"
    );
}

#[test]
fn a_file_fills_the_lines_of_a_transfer_and_its_entry_is_optional() {
    let mut ledger = books();
    let place = warehouse(&mut ledger);
    let shop = Warehouse {
        name: "MAGAZIN".into(),
        analytic_371: Some(sym("371.2")),
        ..Warehouse::default()
    };
    let shop = ledger.save_warehouse(&user(), None, &shop).unwrap().id;
    let goods = item(&mut ledger, "MARFĂ", "01");
    let from = supplier(&mut ledger);
    let line = goods_line(goods, "01", place, "10", "5");
    buy(&mut ledger, from, "2026-01-05", line);
    let mut head = stock_header(StockKind::Transfer, "2026-01-10", place);
    head.target = Some(shop);
    let transfer = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    let added = ledger
        .import_stock_lines(
            &user(),
            transfer,
            &file(&["denumire;cantitate", "marfă;4"]),
            &BTreeMap::new(),
        )
        .unwrap();
    assert_eq!(added, 1);
    ledger.validate_stock_document(&user(), transfer).unwrap();
    let planned = |ledger: &mut Ledger, on: bool| -> bool {
        let mut options = ledger.options().unwrap();
        options.transfer_entries = on;
        ledger.save_options(&user(), &options).unwrap();
        stock_step(ledger).iter().any(|e| e == "371.2=371 20.00")
    };
    assert!(!planned(&mut ledger, false));
    ledger.undo_step(&user(), Step::Stock).unwrap();
    assert!(planned(&mut ledger, true));
}

#[test]
fn a_counted_file_with_an_unknown_code_is_asked_about() {
    let mut ledger = books();
    let place = warehouse(&mut ledger);
    let goods = item(&mut ledger, "MARFĂ", "01");
    let from = supplier(&mut ledger);
    let line = goods_line(goods, "01", place, "10", "5");
    buy(&mut ledger, from, "2026-01-05", line);
    let (count, _) = counted(&mut ledger, "2026-01-20", place);
    let data = file(&["denumire;cantitate", "marfă;8", "altceva;1"]);
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let asked = ledger.import_stock_lines(&careful, count, &data, &BTreeMap::new());
    assert!(
        matches!(&asked, Err(Error::Confirm(q)) if q.contains("altceva")),
        "{asked:?}"
    );
    let added = ledger
        .import_stock_lines(&user(), count, &data, &BTreeMap::new())
        .unwrap();
    assert_eq!(added, 1);
}

#[test]
fn objects_are_scrapped_by_the_employee_who_holds_them() {
    let mut ledger = books();
    let place = warehouse(&mut ledger);
    let chair = item(&mut ledger, "SCAUN", "06");
    let from = supplier(&mut ledger);
    let line = goods_line(chair, "06", place, "2", "100");
    buy(&mut ledger, from, "2026-01-05", line);
    let employee = Employee {
        name: "POPA".into(),
        first_name: "ANA".into(),
        contract_number: "1".into(),
        hired: Some(day("2025-01-01")),
        ..Employee::default()
    };
    let holder = ledger
        .save_employee(&user(), "CLUJ", None, &employee)
        .unwrap()
        .id;
    let one = NewStockLine {
        item: chair,
        quantity: "1".parse().unwrap(),
        ..NewStockLine::default()
    };
    let mut document = |kind: StockKind, date: &str, held_by: Option<i64>| {
        let head = stock_header(kind, date, place);
        let id = ledger.save_stock_document(&user(), None, &head).unwrap().id;
        ledger.save_stock_line(&user(), id, None, &one).unwrap();
        ledger.set_stock_employee(&user(), id, held_by).unwrap();
        ledger.validate_stock_document(&user(), id).is_ok()
    };
    assert!(document(StockKind::Use, "2026-01-10", Some(holder)));
    assert!(!document(StockKind::Scrap, "2026-01-20", None));
    assert!(document(StockKind::Scrap, "2026-01-21", Some(holder)));
    // The list of the minutes names who has the objects of each.
    let listed = ledger
        .stock_documents(StockKind::Use, day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    assert_eq!(listed[0].employee, Some(holder));
}

#[test]
fn the_intermittent_inventory_follows_only_receipts_and_stocktakings() {
    let mut ledger = books();
    let settings = Settings {
        stock_method: StockMethod::Intermittent,
        ..ledger.settings().unwrap()
    };
    ledger.save_settings(&user(), &settings).unwrap();
    let place = warehouse(&mut ledger);
    let goods = item(&mut ledger, "MARFĂ", "01");
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    let line = goods_line(goods, "01", place, "10", "5");
    buy(&mut ledger, from, "2026-01-05", line);
    // The purchase goes to the expense account of the item.
    assert!(entries(&ledger).iter().any(|e| e.starts_with("607=401")));
    let line = goods_line(goods, "01", place, "4", "20");
    let sale = draft_sale(&mut ledger, to, "2026-01-10", &line);
    ledger.validate_documents(&user(), &[sale]).unwrap();
    assert_eq!(
        left(&ledger, "2026-01-20"),
        [row("MARFĂ", "10.000", "50.00")]
    );

    let (count, line) = counted(&mut ledger, "2026-01-31", place);
    let found = NewStockLine {
        item: goods,
        quantity: "6".parse().unwrap(),
        price: "5".parse().unwrap(),
        ..NewStockLine::default()
    };
    ledger
        .save_stock_line(&user(), count, Some(line), &found)
        .unwrap();
    ledger.validate_stock_document(&user(), count).unwrap();
    // What was counted is stock until the first day of the next month, whose stock step
    // takes it out again.
    assert_eq!(stock_step(&mut ledger), ["371=607 30.00"]);
    ledger.close_vat(&user(), false).unwrap();
    ledger.close_result(&user()).unwrap();
    ledger.close_month(&user()).unwrap();
    assert_eq!(stock_step(&mut ledger), ["607=371 30.00"]);
}

#[test]
fn a_billed_order_brings_the_packaging_deposit() {
    let mut ledger = books();
    let kind = ItemType {
        name: "Fără stoc".into(),
        account: Some(sym("371")),
        income_account: Some(sym("707")),
        sellable: true,
        unstocked: true,
        ..ItemType::default()
    };
    let kind = ledger.save_item_type(&user(), None, &kind).unwrap().code;
    let water = item(&mut ledger, "APĂ", &kind);
    let bottle = item(&mut ledger, "PET", "GR");
    let packaging = SgrItem {
        item: bottle,
        volume: Some(500),
        material: "plastic".into(),
        ..SgrItem::default()
    };
    ledger.save_sgr_item(&user(), &packaging).unwrap();
    let linked = SgrItem {
        item: water,
        packaging: Some(bottle),
        ..SgrItem::default()
    };
    ledger.save_sgr_item(&user(), &linked).unwrap();
    assert_eq!(
        ledger.sgr_deposits().unwrap(),
        BTreeMap::from([(water, "0.5".parse().unwrap())])
    );

    let to = customer(&mut ledger);
    let order = OrderHeader {
        direction: Direction::Out,
        number: String::new(),
        date: day("2026-01-05"),
        delivery: None,
        closed: None,
        partner: to,
        currency: String::new(),
        notes: String::new(),
    };
    let order = ledger.save_order(&user(), None, &order).unwrap();
    let line = OrderLineInput {
        item: Some(water),
        quantity: "6".parse().unwrap(),
        price: "2".parse().unwrap(),
        rate: Some("11".parse().unwrap()),
        ..OrderLineInput::default()
    };
    ledger.save_order_line(&user(), order, None, &line).unwrap();
    let invoice = ledger
        .invoice_order(&user(), order, day("2026-01-06"), None)
        .unwrap();
    let lines: Vec<(String, String, String)> = ledger
        .lines(invoice.id)
        .unwrap()
        .into_iter()
        .map(|l| (l.name, l.quantity.to_string(), l.total.to_string()))
        .collect();
    assert_eq!(
        lines,
        [row("APĂ", "6.000", "13.32"), row("PET", "6.000", "3.00")]
    );
}

/// As the reference program, a scrapping can name the voucher that put the objects into use and takes its
/// price; without one the oldest go first. What is in use is not averaged.
#[test]
fn a_scrapping_names_the_voucher_that_put_the_objects_into_use() {
    let mut ledger = books();
    let settings = Settings {
        stock_method: StockMethod::Average,
        ..ledger.settings().unwrap()
    };
    ledger.save_settings(&user(), &settings).unwrap();
    let place = warehouse(&mut ledger);
    let tool = item(&mut ledger, "CIOCAN", "06");
    let from = supplier(&mut ledger);
    let put = |ledger: &mut Ledger, kind: StockKind, date: &str, quantity: &str| {
        let head = stock_header(kind, date, place);
        let id = ledger.save_stock_document(&user(), None, &head).unwrap().id;
        let new = NewStockLine {
            item: tool,
            quantity: quantity.parse().unwrap(),
            ..NewStockLine::default()
        };
        let line = ledger.save_stock_line(&user(), id, None, &new).unwrap();
        (id, line)
    };
    for (date, price) in [("2026-01-05", "40"), ("2026-01-07", "50")] {
        buy(
            &mut ledger,
            from,
            date,
            goods_line(tool, "06", place, "2", price),
        );
        let (used, _) = put(&mut ledger, StockKind::Use, date, "2");
        ledger.validate_stock_document(&user(), used).unwrap();
    }
    let held = ledger.available(tool, 0).unwrap();
    assert_eq!(held.len(), 2);
    let (scrap, line) = put(&mut ledger, StockKind::Scrap, "2026-01-20", "2");
    let value = |ledger: &Ledger| ledger.stock_document(scrap).unwrap().1[0].value;
    assert_eq!(value(&ledger), lei("80"));
    let chosen = Chosen {
        receipt: held[1].receipt.clone(),
        ..Chosen::default()
    };
    ledger
        .choose_stock_line(&user(), scrap, line, &chosen)
        .unwrap();
    assert_eq!(value(&ledger), lei("100"));
    ledger.validate_stock_document(&user(), scrap).unwrap();
}

/// As the reference program, a sale at another price than the article's proposes a change of the price
/// dated the day before.
#[test]
fn a_sale_at_another_price_is_listed_with_the_day_before_it() {
    let mut ledger = books();
    let shelf = Warehouse {
        name: "RAFT".into(),
        at_sale_price: true,
        ..Warehouse::default()
    };
    let shelf = ledger.save_warehouse(&user(), None, &shelf).unwrap().id;
    let goods = Item {
        name: "PRODUS".into(),
        unit: "BUC".into(),
        item_type: "01".into(),
        price_with_vat: Some("36.30".parse().unwrap()),
        ..Item::default()
    };
    let goods = ledger.save_item(&user(), None, &goods).unwrap().id;
    let from = supplier(&mut ledger);
    let bought = NewLine {
        sale_price: Some("36.30".parse().unwrap()),
        ..goods_line(goods, "01", shelf, "2", "10")
    };
    buy(&mut ledger, from, "2026-01-05", bought);
    let to = customer(&mut ledger);
    let sale = draft_sale(
        &mut ledger,
        to,
        "2026-01-20",
        &goods_line(goods, "01", shelf, "1", "20"),
    );
    ledger.validate_documents(&user(), &[sale]).unwrap();

    let found = ledger.sold_prices(shelf, day("2026-01-31")).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].date, day("2026-01-19"));
    assert_eq!(
        (found[0].current, found[0].price),
        ("36.30".parse().unwrap(), "24.20".parse().unwrap())
    );
}

/// As the reference program, the components that the stock does not cover can be named for removal.
#[test]
fn a_production_names_the_components_that_are_not_in_stock() {
    let mut ledger = books();
    let place = warehouse(&mut ledger);
    let kind = ItemType {
        name: "Preparate".into(),
        account: Some(sym("345")),
        expense_account: Some(sym("711")),
        sellable: true,
        produced: true,
        ..ItemType::default()
    };
    let kind = ledger.save_item_type(&user(), None, &kind).unwrap().code;
    let flour = item(&mut ledger, "FAINA", "02");
    let salt = item(&mut ledger, "SARE", "02");
    let bread = item(&mut ledger, "PÂINE", &kind);
    let from = supplier(&mut ledger);
    for goods in [flour, salt] {
        buy(
            &mut ledger,
            from,
            "2026-01-05",
            goods_line(goods, "02", place, "80", "1"),
        );
    }
    let head = StockHeader {
        item: Some(bread),
        quantity: "1".parse().unwrap(),
        price: "1".parse().unwrap(),
        ..stock_header(StockKind::Production, "2026-01-10", place)
    };
    let note = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    for (component, quantity) in [(flour, "200"), (salt, "1")] {
        let line = NewStockLine {
            item: component,
            quantity: quantity.parse().unwrap(),
            ..NewStockLine::default()
        };
        ledger.save_stock_line(&user(), note, None, &line).unwrap();
    }
    let short = ledger.short_lines(note).unwrap();
    let names: Vec<&str> = short.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["FAINA"]);
}

#[test]
fn the_price_panel_of_an_article_shows_its_purchase_prices_and_saves_two_prices() {
    let mut ledger = books();
    let place = warehouse(&mut ledger);
    let goods = item(&mut ledger, "MARFĂ", "01");
    let from = supplier(&mut ledger);
    for (date, quantity, price) in [("2026-01-05", "2", "10"), ("2026-01-08", "1", "13")] {
        let line = goods_line(goods, "01", place, quantity, price);
        buy(&mut ledger, from, date, line);
    }
    let shown = ledger.price_panel(goods).unwrap();
    assert_eq!(
        (shown.min, shown.average, shown.max),
        (
            Some("10".parse().unwrap()),
            Some("11".parse().unwrap()),
            Some("13".parse().unwrap())
        )
    );
    let chosen = PriceChoice {
        price_with_vat: "24.20".parse().unwrap(),
        second: Some("15".parse().unwrap()),
    };
    ledger.save_price_panel(&user(), goods, &chosen).unwrap();
    let again = ledger.price_panel(goods).unwrap();
    assert_eq!(again.second, chosen.second);
    let saved = ledger.items().unwrap().remove(0);
    assert_eq!(saved.price, Some("20".parse().unwrap()));
    // An empty second price takes it away.
    let chosen = PriceChoice {
        second: None,
        ..chosen
    };
    ledger.save_price_panel(&user(), goods, &chosen).unwrap();
    assert_eq!(ledger.price_panel(goods).unwrap().second, None);
}
