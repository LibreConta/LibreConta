//! The recorded session of the reference program, continued with stock: two receipts, a sale and the closing
//! of February. Every row of the recorded results must come out the same.
#![allow(clippy::unwrap_used)]

mod common;

use common::february::february;
use common::{day, lei, user, validated};
use libreconta_core::catalog::{Item, Warehouse};
use libreconta_core::document::{Direction, DocumentFilter, NewLine};
use libreconta_core::ledger::{Ledger, Settings, StockMethod};
use libreconta_core::partner::PartnerKind;
use libreconta_core::report::{Level, TrialBalanceOptions};

const REFERENCE: &str = include_str!("data/reference-stock.tsv");

const FROM: &str = "2026-02-01";
const TO: &str = "2026-02-28";

/// The recorded rows of one kind, without the kind.
fn recorded(kind: &str) -> Vec<String> {
    let rows: Vec<String> = REFERENCE
        .lines()
        .filter_map(|l| l.strip_prefix(kind)?.strip_prefix('\t'))
        .map(str::to_owned)
        .collect();
    assert!(!rows.is_empty(), "{kind}");
    rows
}

struct Session {
    ledger: Ledger,
    /// The newest entry and document of the trade part, which the file does not repeat.
    last_entry: i64,
    last_document: i64,
}

fn documents(ledger: &Ledger) -> Vec<(&'static str, libreconta_core::document::Document)> {
    let mut all = Vec::new();
    for (direction, side) in [(Direction::In, "in"), (Direction::Out, "out")] {
        let filter = DocumentFilter::default();
        let found = ledger.documents(direction, &filter).unwrap();
        all.extend(found.into_iter().map(|d| (side, d)));
    }
    all
}

fn session() -> Session {
    let mut ledger = february();
    let entries = ledger.entries(day(FROM), day(TO)).unwrap();
    let last_entry = entries.iter().map(|e| e.id).max().unwrap();
    let last_document = documents(&ledger).iter().map(|(_, d)| d.id).max().unwrap();

    let warehouse = Warehouse {
        name: "DEPOZIT".into(),
        ..Warehouse::default()
    };
    let warehouse = ledger.save_warehouse(&user(), None, &warehouse).unwrap();
    assert_eq!(warehouse.code, "0001");
    let item = Item {
        name: "PRODUS STOC".into(),
        unit: "BUC".into(),
        vat: Some("21".parse().unwrap()),
        item_type: "01".into(),
        price: Some("20".parse().unwrap()),
        ..Item::default()
    };
    let item = ledger.save_item(&user(), None, &item).unwrap();
    assert_eq!(item.code, "00000001");
    assert_eq!(item.price_with_vat.unwrap().to_string(), "24.2000");

    let line = |quantity: &str, price: &str| NewLine {
        item_type: Some("01".into()),
        warehouse: Some(warehouse.id),
        item: Some(item.id),
        quantity: quantity.parse().unwrap(),
        price: price.parse().unwrap(),
        ..NewLine::default()
    };
    let supplier = ledger.partners(PartnerKind::Supplier).unwrap()[0].id;
    let customer = ledger.partners(PartnerKind::Customer).unwrap()[0].id;
    for (number, date, price) in [("S1", "2026-02-17", "10"), ("S2", "2026-02-18", "12")] {
        let header = common::header(Direction::In, number, supplier, date);
        validated(&mut ledger, &header, &[line("10", price)]);
    }
    let header = common::header(Direction::Out, "", customer, "2026-02-19");
    validated(&mut ledger, &header, &[line("15", "20")]);

    ledger.close_stock(&user()).unwrap();
    ledger.close_vat(&user(), true).unwrap();
    ledger.close_result(&user()).unwrap();
    Session {
        ledger,
        last_entry,
        last_document,
    }
}

#[test]
fn the_recorded_file_holds_only_the_compared_kinds() {
    let kinds = ["entry", "markup", "stock", "return", "unpaid", "balance"];
    let compared: usize = kinds.iter().map(|kind| recorded(kind).len()).sum();
    let all = REFERENCE
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .count();
    assert_eq!(compared, all);
}

#[test]
fn entries_equal_the_reference() {
    let session = session();
    let expected = recorded("entry");
    let mut entries = session.ledger.entries(day(FROM), day(TO)).unwrap();
    entries.retain(|e| e.id > session.last_entry);
    assert_eq!(entries.len(), expected.len());
    for (entry, row) in entries.iter().zip(&expected) {
        // A type that was not read in the reference program is written as `-`.
        let kind = if row.ends_with("\t-") {
            "-"
        } else {
            &entry.kind
        };
        let actual = format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{kind}",
            entry.document, entry.date, entry.debit, entry.credit, entry.amount, entry.explanation
        );
        assert_eq!(&actual, row);
    }
}

#[test]
fn the_markup_of_the_sale_equals_the_reference() {
    let session = session();
    let markups = session.ledger.sale_markups().unwrap();
    let actual: Vec<String> = documents(&session.ledger)
        .into_iter()
        .filter_map(|(_, d)| {
            let markup = markups.documents.get(&d.id)?;
            Some(format!("{}\t{markup}", d.header.number))
        })
        .collect();
    assert_eq!(actual, recorded("markup"));
}

#[test]
fn the_stock_equals_the_reference() {
    let session = session();
    let warehouses = session.ledger.warehouses().unwrap();
    let items = session.ledger.items().unwrap();
    let actual: Vec<String> = session
        .ledger
        .current_stock()
        .unwrap()
        .into_iter()
        .map(|s| {
            let warehouse = warehouses.iter().find(|w| w.id == s.warehouse).unwrap();
            let item = items.iter().find(|i| i.id == s.item).unwrap();
            format!(
                "{}\t{}\t{}\t{}\t{}",
                warehouse.code, item.code, s.quantity, s.price, s.value
            )
        })
        .collect();
    assert_eq!(actual, recorded("stock"));
    assert_eq!(
        session.ledger.current_stock().unwrap()[0].value,
        lei("60.00")
    );
}

#[test]
fn return_300_equals_the_reference() {
    let session = session();
    let cell = |v: Option<i64>| v.map_or_else(|| "-".to_owned(), |v| v.to_string());
    let computed = session.ledger.vat_return(day(FROM), day(TO)).unwrap();
    let actual: Vec<String> = computed
        .rows
        .into_iter()
        .map(|r| format!("{}\t{}\t{}", r.row, cell(r.base), cell(r.vat)))
        .collect();
    assert_eq!(actual, recorded("return"));
    assert!(computed.notice.is_none());
}

#[test]
fn unpaid_amounts_equal_the_reference() {
    let session = session();
    let actual: Vec<String> = documents(&session.ledger)
        .into_iter()
        .filter(|(_, d)| d.id > session.last_document)
        .map(|(side, d)| format!("{side}\t{}\t{}", d.header.number, d.unpaid))
        .collect();
    assert_eq!(actual, recorded("unpaid"));
}

#[test]
fn analytic_balance_equals_the_reference() {
    let session = session();
    let options = TrialBalanceOptions {
        level: Level::Analytic,
        ..TrialBalanceOptions::default()
    };
    let balance = session
        .ledger
        .trial_balance(day(FROM), day(TO), &options)
        .unwrap();
    let actual: Vec<String> = balance
        .rows
        .iter()
        .map(|row| {
            let c = &row.columns;
            let pairs = [
                c.initial, c.opening, c.prior, c.current, c.year, c.total, c.closing,
            ];
            let amounts: Vec<String> = pairs
                .iter()
                .flat_map(|p| [p.debit.to_string(), p.credit.to_string()])
                .collect();
            format!(
                "{}\t{}\t{}",
                row.account,
                row.function.code(),
                amounts.join("\t")
            )
        })
        .collect();
    assert_eq!(actual, recorded("balance"));
    assert!(balance.balanced);
}

/// March with the stock method switched from FIFO to the average cost, after February was
/// closed. The costs of February stay.
#[test]
fn the_average_cost_equals_the_reference() {
    const AVERAGE: &str = include_str!("data/reference-average.tsv");
    let Session { mut ledger, .. } = session();
    ledger.close_month(&user()).unwrap();
    let settings = Settings {
        stock_method: StockMethod::Average,
        ..ledger.settings().unwrap()
    };
    ledger.save_settings(&user(), &settings).unwrap();

    let warehouse = ledger.warehouses().unwrap()[0].id;
    let item = ledger.items().unwrap()[0].id;
    let supplier = ledger.partners(PartnerKind::Supplier).unwrap()[0].id;
    let customer = ledger.partners(PartnerKind::Customer).unwrap()[0].id;
    let rows: Vec<Vec<&str>> = AVERAGE
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.split('\t').collect())
        .collect();
    let mut expected = Vec::new();
    for row in &rows {
        let (direction, partner) = match row[0] {
            "receipt" => (Direction::In, supplier),
            _ => (Direction::Out, customer),
        };
        let line = NewLine {
            item_type: Some("01".into()),
            warehouse: Some(warehouse),
            item: Some(item),
            quantity: row[3].parse().unwrap(),
            price: row[4].parse().unwrap(),
            ..NewLine::default()
        };
        let header = common::header(direction, row[1], partner, row[2]);
        let id = validated(&mut ledger, &header, &[line]);
        if let Some(markup) = row.get(5) {
            expected.push((id, (*markup).to_owned()));
        }
    }
    assert_eq!(expected.len(), 2);
    let markups = ledger.sale_markups().unwrap();
    for (id, markup) in expected {
        assert_eq!(markups.documents[&id].to_string(), markup);
    }
    let stock = &ledger.current_stock().unwrap()[0];
    assert_eq!(
        (stock.quantity.to_string(), stock.value),
        ("15.000".into(), lei("185.00"))
    );

    let sale = documents(&ledger)
        .into_iter()
        .find(|(_, d)| d.header.number == "2")
        .unwrap()
        .1;
    assert_eq!(markups.documents[&sale.id].to_string(), "140.00");
}
