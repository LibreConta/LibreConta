//! The note of a scrapped asset and the deductibility limit of passenger cars.
#![allow(clippy::unwrap_used)]

mod common;

use common::{balance, books, day, entries, lei, user};
use common::{record_event, take_back};
use libreconta_core::asset::{Asset, AssetEvent, EventKind};
use libreconta_core::ledger::Ledger;

/// A car of 120 000 lei over 48 months, so 2 500 lei a month, entered in December.
fn car(ledger: &mut Ledger) -> i64 {
    let asset = Asset {
        name: "AUTO".into(),
        class: "2.3.2.1.1.".into(),
        date: Some(day("2026-01-15")),
        value: lei("120000"),
        months: 48,
        ..Asset::default()
    };
    ledger.save_asset(&user(), None, &asset).unwrap().id
}

fn close(ledger: &mut Ledger) {
    ledger.close_vat(&user(), false).unwrap();
    ledger.close_depreciation(&user()).unwrap();
    ledger.close_result(&user()).unwrap();
    ledger.close_month(&user()).unwrap();
}

#[test]
fn car_depreciation_over_1500_is_not_deductible() {
    let mut ledger = books();
    car(&mut ledger);
    close(&mut ledger);
    close(&mut ledger);
    ledger.close_depreciation(&user()).unwrap();
    let t = ledger.tax_statement().unwrap();
    let row = t.rows.iter().find(|r| r.account == "6811").unwrap();
    // February and March: 2 500 booked each, 1 000 of each over the limit.
    assert_eq!((row.turnover, row.excluded), (lei("5000"), lei("2000")));
}

#[test]
fn a_scrapped_asset_leaves_the_books_and_comes_back_with_its_operation() {
    let mut ledger = books();
    let id = car(&mut ledger);
    close(&mut ledger);
    let event = AssetEvent {
        id: 0,
        asset: id,
        kind: EventKind::Scrapping,
        date: day("2026-02-10"),
        document: "PV1".into(),
        amount: lei("0"),
        months: 0,
        note: String::new(),
    };
    let event = record_event(&mut ledger, &event).unwrap();
    let made = ledger.book_disposal(&user(), id, event).unwrap();
    assert_eq!(made.len(), 2);
    // The month of the disposal is still depreciated, at its closing.
    assert!(entries(&ledger).contains(&"2813=2133 2500.00".to_owned()));
    assert!(entries(&ledger).contains(&"6583=2133 117500.00".to_owned()));
    assert!(ledger.book_disposal(&user(), id, event).is_err());
    ledger.close_depreciation(&user()).unwrap();
    assert_eq!(balance(&ledger, "2813"), "0.00");

    ledger
        .undo_step(&user(), libreconta_core::closing::Step::Depreciation)
        .unwrap();
    take_back(&mut ledger, id, event).unwrap();
    assert_eq!(balance(&ledger, "6583"), "0.00");
}
