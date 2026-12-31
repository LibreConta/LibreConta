//! The profit tax of a quarter with protocol expenses, a sponsorship, a loss of earlier
//! years and a legal reserve, recorded in the reference program.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;

use common::{lei, post, user};
use libreconta_core::ledger::Ledger;
use libreconta_core::tax::TaxInput;

const REFERENCE: &str = include_str!("data/reference-profit.tsv");

fn recorded(kind: &str) -> Vec<Vec<&'static str>> {
    let rows: Vec<Vec<&str>> = REFERENCE
        .lines()
        .filter_map(|l| l.strip_prefix(kind)?.strip_prefix('\t'))
        .map(|l| l.split('\t').collect())
        .collect();
    assert!(!rows.is_empty(), "{kind}");
    rows
}

#[test]
fn the_limits_of_the_profit_tax_equal_the_reference() {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2026-03".parse().unwrap())
        .unwrap();
    let mut excluded = BTreeMap::new();
    for row in recorded("turnover") {
        let [account, amount, kept] = row[..] else {
            panic!("turnover row: {row:?}");
        };
        // A negative turnover of 609 is a credit.
        let (debit, credit, amount) = match (account.starts_with('7'), amount.strip_prefix('-')) {
            (false, None) => (account, "5121", amount),
            (false, Some(amount)) => ("5121", account, amount),
            (true, _) => ("5121", account, amount),
        };
        post(&mut ledger, "2026-03-30", account, debit, credit, amount);
        if !["0", "-"].contains(&kept) {
            excluded.insert(account.to_owned(), lei(kept));
        }
    }
    for row in recorded("result") {
        let input = TaxInput {
            losses: lei(row[0]),
            reserve: lei(row[1]),
            excluded: excluded.clone(),
            ..TaxInput::default()
        };
        ledger.save_tax_input(&user(), &input).unwrap();
        let t = ledger.tax_statement().unwrap();
        let shown = [
            t.protocol_limit,
            t.gross_profit,
            t.base,
            t.tax,
            t.sponsorship,
            t.due,
        ]
        .map(|m| m.to_string());
        assert_eq!(shown.to_vec(), row[2..], "{row:?}");
    }
}
