//! The profit tax of a loss, as a real reference program session showed it.
#![allow(clippy::unwrap_used)]

mod common;

use common::{books, lei, post, user};

const REFERENCE: &str = include_str!("data/reference-profit-tax-loss.tsv");

#[test]
fn the_tax_of_a_loss_equals_the_reference() {
    for line in REFERENCE.lines().filter(|l| !l.starts_with('#')) {
        let row: Vec<&str> = line.split('\t').collect();
        let mut ledger = books();
        post(&mut ledger, "2026-01-10", "1", "4111", "704", row[0]);
        post(&mut ledger, "2026-01-11", "2", "628", "401", row[1]);
        // The quarter ends in March.
        for _ in 0..2 {
            ledger.close_vat(&user(), false).unwrap();
            ledger.close_result(&user()).unwrap();
            ledger.close_month(&user()).unwrap();
        }
        let t = ledger.tax_statement().unwrap();
        assert_eq!(
            (t.gross_profit, t.tax_shown),
            (lei(row[2]), lei(row[3])),
            "{line}"
        );
        // Nothing is owed or booked for a loss.
        assert_eq!((t.tax, t.base, t.due), (lei("0"), lei("0"), lei("0")));
        assert!(ledger.close_tax(&user()).unwrap().is_empty());
    }
}
