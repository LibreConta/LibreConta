//! The operations on a fixed asset as the reference program books them (`data/reference-assets.tsv`). Every
//! operation of the file is compared. One account differs on purpose, see `expected`.
#![allow(clippy::unwrap_used)]

mod common;

use common::record_event;
use common::{books, day, lei, user};
use libreconta_core::asset::{Asset, AssetEvent, EventKind, Method};
use libreconta_core::ledger::{Ledger, VatMode};

const DATA: &str = include_str!("data/reference-assets.tsv");

/// The file writes Romanian letters without their marks.
fn plain(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'ă' | 'â' => 'a',
            'î' => 'i',
            'ș' => 's',
            'ț' => 't',
            c => c,
        })
        .collect()
}

fn rows(kind: &str) -> Vec<Vec<&'static str>> {
    DATA.lines()
        .filter(|l| l.split('\t').next() == Some(kind))
        .map(|l| l.split('\t').skip(1).collect())
        .collect()
}

fn line(debit: &str, credit: &str, amount: &str, text: &str) -> String {
    format!("{debit}={credit} {amount} {text}")
}

/// The entries of one operation in the file.
fn expected(number: &str) -> Vec<String> {
    let mut lines: Vec<String> = rows("entry")
        .into_iter()
        .filter(|r| r[0] == number)
        .map(|r| {
            // The reference program books a decrease on 6813. LibreConta books 655 on purpose: OMFP
            // 1802/2014 keeps the expense of a revaluation there.
            let debit = if r[1] == "6813" { "655" } else { r[1] };
            line(debit, r[2], r[3], r[4])
        })
        .collect();
    lines.sort();
    lines
}

/// The laptop of the file with the depreciation of February and March booked.
fn laptop() -> (Ledger, i64) {
    let mut ledger = books();
    let mut settings = ledger.settings().unwrap();
    settings.vat = VatMode::None;
    ledger.save_settings(&user(), &settings).unwrap();
    let asset = Asset {
        name: "LAPTOP".into(),
        class: "2.2.9.".into(),
        date: Some(day("2026-01-10")),
        value: lei("6000"),
        months: 24,
        ..Asset::default()
    };
    let id = ledger.save_asset(&user(), None, &asset).unwrap().id;
    for _ in 0..2 {
        ledger.close_depreciation(&user()).unwrap();
        ledger.close_vat(&user(), false).ok();
        ledger.close_result(&user()).unwrap();
        ledger.close_month(&user()).unwrap();
    }
    // March stays open: the revaluations are dated in it.
    ledger.close_depreciation(&user()).unwrap();
    assert_eq!(ledger.assets().unwrap()[0].recorded, lei("500"));
    (ledger, id)
}

#[test]
fn every_operation_of_the_file_gives_its_entries() {
    let operations = rows("operation");
    assert_eq!(operations.len(), 5);
    for row in operations {
        let [number, kind, date, document, value] = row[..] else {
            panic!("operation row: {row:?}");
        };
        let kind = match kind {
            "Casare" => EventKind::Scrapping,
            "Vanzare" => EventKind::Sale,
            "Reevaluare brut" => EventKind::RevaluationGross,
            "Reevaluare net" => EventKind::RevaluationNet,
            other => panic!("unknown operation {other}"),
        };
        let (mut ledger, id) = laptop();
        let before = ledger
            .entries(day("2026-01-01"), day("2026-12-31"))
            .unwrap()
            .len();
        let event = AssetEvent {
            id: 0,
            asset: id,
            kind,
            date: day(date),
            document: document.into(),
            amount: lei(value),
            months: 0,
            note: String::new(),
        };
        let added = record_event(&mut ledger, &event).unwrap();
        if matches!(kind, EventKind::Scrapping | EventKind::Sale) {
            ledger.book_disposal(&user(), id, added).unwrap();
        }
        let made = ledger
            .entries(day("2026-01-01"), day("2026-12-31"))
            .unwrap();
        let mut found: Vec<String> = made[before..]
            .iter()
            .map(|e| {
                line(
                    e.debit.as_str(),
                    e.credit.as_str(),
                    &e.amount.to_string(),
                    &plain(&e.explanation),
                )
            })
            .collect();
        found.sort();
        assert_eq!(found, expected(number), "operation {number}");
    }
}

#[test]
fn the_accelerated_plan_equals_the_recorded_one() {
    let mut ledger = books();
    let asset = Asset {
        name: "MASINA".into(),
        class: "2.2.9.".into(),
        date: Some(day("2026-02-10")),
        value: lei("12000"),
        months: 60,
        method: Method::Accelerated,
        ..Asset::default()
    };
    let id = ledger.save_asset(&user(), None, &asset).unwrap().id;
    let mut plan = ledger.asset_plan(id).unwrap().into_iter();
    for row in rows("plan") {
        let [first, months, amount] = row[..] else {
            panic!("plan row: {row:?}");
        };
        let part: Vec<_> = plan.by_ref().take(months.parse().unwrap()).collect();
        assert_eq!(part[0].month.to_string(), first);
        assert_eq!(part.len().to_string(), months);
        assert!(part.iter().all(|l| l.amount == lei(amount)), "{first}");
    }
    assert!(plan.next().is_none());
}
