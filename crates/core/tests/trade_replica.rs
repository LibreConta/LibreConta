//! February of the recorded session of the reference program: purchases, a sale, payments and receipts.
//! Every row of the recorded results must come out the same.
#![allow(clippy::unwrap_used)]

mod common;

use common::day;
use common::february::february;
use libreconta_core::document::{Direction, DocumentFilter};
use libreconta_core::money::Money;
use libreconta_core::report::{Level, TrialBalanceOptions};
use libreconta_core::vat::Amounts;

const REFERENCE: &str = include_str!("data/reference-trade.tsv");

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

#[test]
fn the_recorded_file_holds_only_the_compared_kinds() {
    let kinds = ["entry", "purchase", "sale", "return", "unpaid", "balance"];
    let mut compared = 0;
    for kind in kinds {
        compared += recorded(kind).len();
    }
    let all = REFERENCE
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .count();
    assert_eq!(compared, all);
}

#[test]
fn entries_equal_the_reference() {
    let ledger = february();
    let actual: Vec<String> = ledger
        .entries(day(FROM), day(TO))
        .unwrap()
        .into_iter()
        .map(|e| {
            format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}",
                e.document, e.date, e.debit, e.credit, e.amount, e.explanation, e.kind
            )
        })
        .collect();
    assert_eq!(actual, recorded("entry"));
}

#[test]
fn vat_journals_equal_the_reference() {
    let ledger = february();
    for (direction, kind) in [(Direction::In, "purchase"), (Direction::Out, "sale")] {
        let journal = ledger.vat_journal(direction, day(FROM), day(TO)).unwrap();
        let actual: Vec<String> = journal
            .rows
            .iter()
            .map(|r| {
                let cells = |a: Amounts| format!("{}\t{}\t{}", a.total, a.base, a.vat);
                let rate = r.rate.to_string();
                format!(
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    r.reference,
                    r.date,
                    r.number,
                    rate.trim_end_matches('0').trim_end_matches('.'),
                    cells(r.amounts),
                    r.paid.map_or_else(|| "-\t-\t-".to_owned(), cells),
                )
            })
            .collect();
        assert_eq!(actual, recorded(kind), "{kind}");
    }
}

#[test]
fn return_300_equals_the_reference() {
    let ledger = february();
    let cell = |v: Option<i64>| v.map_or_else(|| "-".to_owned(), |v| v.to_string());
    let computed = ledger.vat_return(day(FROM), day(TO)).unwrap();
    let mut actual: Vec<String> = computed
        .rows
        .into_iter()
        .map(|r| format!("{}\t{}\t{}", r.row, cell(r.base), cell(r.vat)))
        .collect();
    // Row 43 was not read on the screen of the reference program. It is the only row not in the file.
    let at = actual.iter().position(|r| r.starts_with("43\t")).unwrap();
    assert_eq!(actual.remove(at), "43\t-\t62");
    assert_eq!(actual, recorded("return"));
    assert!(computed.notice.is_some(), "VAT of February is not closed");
}

#[test]
fn unpaid_amounts_equal_the_reference() {
    let ledger = february();
    let mut actual = Vec::new();
    for (direction, side) in [(Direction::In, "in"), (Direction::Out, "out")] {
        let documents = ledger
            .documents(direction, &DocumentFilter::default())
            .unwrap();
        actual.extend(
            documents
                .iter()
                .map(|d| format!("{side}\t{}\t{}", d.header.number, d.unpaid)),
        );
    }
    assert_eq!(actual, recorded("unpaid"));
}

#[test]
fn analytic_balance_equals_the_reference() {
    let ledger = february();
    let options = TrialBalanceOptions {
        level: Level::Analytic,
        ..TrialBalanceOptions::default()
    };
    let balance = ledger.trial_balance(day(FROM), day(TO), &options).unwrap();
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
    let synthetic: Money = balance
        .rows
        .iter()
        .filter(|r| !r.detail)
        .map(|r| r.columns.closing.debit)
        .sum();
    assert_eq!(balance.totals.closing.debit, synthetic);
}
