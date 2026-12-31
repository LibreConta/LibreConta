//! The same company, entries and closing steps as in a real reference program session. Every
//! figure and generated entry must match what the reference program produced.
#![allow(clippy::unwrap_used)]

mod common;

use common::{closed_january, day, january, late_january, user};
use libreconta_core::ledger::{Entry, Ledger, Side};
use libreconta_core::report::TrialBalanceOptions;

const REFERENCE: &str = include_str!("data/reference-balances.tsv");

fn assert_same_balance(ledger: &Ledger, from: &str, to: &str, label: &str) {
    let expected: Vec<Vec<&str>> = REFERENCE
        .lines()
        .map(|line| line.split('\t').collect::<Vec<_>>())
        .filter(|fields| fields[0] == label)
        .map(|fields| fields[1..].to_vec())
        .collect();
    assert!(!expected.is_empty());
    let balance = ledger
        .trial_balance(day(from), day(to), &TrialBalanceOptions::default())
        .unwrap();
    let actual: Vec<Vec<String>> = balance
        .rows
        .iter()
        .map(|row| {
            let c = &row.columns;
            let pairs = [
                c.initial, c.opening, c.prior, c.current, c.year, c.total, c.closing,
            ];
            let mut fields = vec![row.account.clone(), row.function.code().to_owned()];
            fields.extend(
                pairs
                    .iter()
                    .flat_map(|p| [p.debit.to_string(), p.credit.to_string()]),
            );
            fields
        })
        .collect();
    assert_eq!(actual, expected, "{label}");
}

fn describe(entries: &[Entry]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut last = None;
    for e in entries {
        if e.compound != last && e.compound.is_some() {
            lines.push(match e.header_side {
                Some(Side::Debit) => format!("{} = %", e.debit),
                _ => format!("% = {}", e.credit),
            });
        }
        last = e.compound;
        lines.push(match e.header_side {
            Some(Side::Debit) => format!("  {} {}", e.credit, e.amount),
            Some(Side::Credit) => format!("  {} {}", e.debit, e.amount),
            None => format!("{} = {} {}", e.debit, e.credit, e.amount),
        });
    }
    lines
}

#[test]
fn balances_and_closing_entries_equal_the_reference() {
    let mut ledger = january();
    assert_same_balance(&ledger, "2026-01-01", "2026-01-31", "open");

    late_january(&mut ledger);
    let vat = ledger.close_vat(&user(), false).unwrap();
    assert_eq!(describe(&vat), ["4427 = 4426 210.00", "4427 = 4423 105.00"]);
    let result = ledger.close_result(&user()).unwrap();
    assert_eq!(
        describe(&result),
        [
            "121 = %",
            "  607 1000.00",
            "  628 50.00",
            "% = 121",
            "  609 50.00",
            "  707 1500.00",
        ]
    );
    for (entries, explanation) in [
        (&vat, "Închidere TVA luna Ianuarie 2026"),
        (&result, "Închidere luna Ianuarie 2026"),
    ] {
        for entry in entries {
            assert_eq!(entry.date, day("2026-01-31"));
            assert_eq!(entry.document, "");
            assert_eq!(entry.explanation, explanation);
            assert_eq!(entry.kind, "Închidere");
        }
    }
    ledger.close_month(&user()).unwrap();
    assert_same_balance(&ledger, "2026-01-01", "2026-01-31", "2026-01");
    let shared = closed_january();
    assert_same_balance(&shared, "2026-01-01", "2026-01-31", "2026-01");
    assert_same_balance(&ledger, "2026-02-01", "2026-02-28", "2026-02");
}

/// The reference program books the result as a compound entry even when it has a single line.
#[test]
fn a_single_result_line_is_still_a_compound_entry() {
    let mut ledger = january();
    ledger.close_vat(&user(), false).unwrap();
    let result = ledger.close_result(&user()).unwrap();
    assert_eq!(
        describe(&result),
        ["121 = %", "  607 1000.00", "% = 121", "  707 1500.00"]
    );
}
