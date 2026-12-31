//! The `Reținut din` choices of a retention, as computed by a real the reference program session.
#![allow(clippy::unwrap_used)]

mod common;

use common::payroll::{february_payroll, popescu};
use common::{day, lei, user};
use libreconta_core::decimal::Percent;
use libreconta_core::employee::{Retention, RetentionBase, RetentionSource};
use libreconta_core::ledger::Ledger;
use libreconta_core::money::Money;
use libreconta_core::payroll::LineInput;

const REFERENCE: &str = include_str!("data/reference-retention.tsv");

fn retention(source: RetentionSource) -> Retention {
    Retention {
        id: 0,
        employee: 1,
        name: "POPRIRE".into(),
        from: day("2026-02-01"),
        to: Some(day("2026-02-28")),
        percent: "10".parse::<Percent>().unwrap(),
        applied: RetentionBase::Salary,
        amount: lei("0"),
        source,
        account: None,
        total: lei("0"),
    }
}

/// What was typed on the line of the session.
fn typed() -> LineInput {
    LineInput {
        overtime_1: 10,
        overtime_1_percent: Some("100".parse().unwrap()),
        no_tax_free: true,
        ..LineInput::default()
    }
}

/// The line of the session, with its retentions.
fn session(sources: &[RetentionSource]) -> (Ledger, i64) {
    let (mut ledger, id) = february_payroll(&popescu("4050"));
    for &source in sources {
        ledger
            .save_retention(&user(), None, &retention(source))
            .unwrap();
    }
    ledger.save_payroll_line(&user(), id, 1, &typed()).unwrap();
    (ledger, id)
}

fn source(code: &str) -> RetentionSource {
    match code {
        "taxable" => RetentionSource::Taxable,
        "worked" => RetentionSource::Worked,
        "gross" => RetentionSource::Gross,
        "net" => RetentionSource::Net,
        "base_only" => RetentionSource::BaseOnly,
        other => panic!("{other}"),
    }
}

#[test]
fn retentions_equal_the_reference() {
    let mut rows = 0;
    for line in REFERENCE.lines().filter(|l| !l.starts_with('#')) {
        let row: Vec<&str> = line.split('\t').collect();
        let tested = source(row[0]);
        let (ledger, id) = if row[1] == "3898" {
            session(&[RetentionSource::Gross, tested])
        } else {
            session(&[tested])
        };
        let f = ledger.payroll_lines(id).unwrap()[0].clone();
        let actual = [
            f.figures.gross,
            f.figures.cas,
            f.figures.cass,
            f.figures.net_income,
            f.figures.deduction,
            f.figures.base,
            f.figures.tax,
            f.salary_net,
            f.figures.retained,
            f.figures.rest,
        ]
        .map(|m| (m.bani() / 100).to_string());
        for (at, (actual, expected)) in actual.iter().zip(&row[2..]).enumerate() {
            if *expected != "-" {
                assert_eq!(actual, expected, "{}, column {at}", row[0]);
            }
        }
        rows += 1;
    }
    assert_eq!(rows, 5);
}

#[test]
fn a_retention_that_is_not_withheld_does_nothing() {
    let (with, id) = session(&[RetentionSource::None]);
    let (without, other) = session(&[]);
    assert_eq!(
        with.payroll_lines(id).unwrap()[0].figures,
        without.payroll_lines(other).unwrap()[0].figures
    );
    assert!(with.payroll_withheld(id).unwrap().is_empty());
}

/// What lowers the gross pay is in the expense and the contributions, and owed to no one.
#[test]
fn a_retention_from_the_total_salary_is_not_booked_to_anyone() {
    let (mut ledger, id) = session(&[RetentionSource::Gross]);
    let line = &ledger.payroll_lines(id).unwrap()[0];
    assert_eq!(line.figures.retained_gross, lei("405"));
    let booked: Vec<String> = ledger
        .validate_payroll(&user(), id)
        .unwrap()
        .iter()
        .map(|e| format!("{}={} {}", e.debit, e.credit, e.amount))
        .collect();
    assert_eq!(
        booked,
        [
            "641=421 3898.00",
            "421=444 172.00",
            "421=4315 975.00",
            "421=4316 390.00",
            "6461=436 88.00",
        ]
    );
    assert_eq!(
        ledger.declaration_112(id).unwrap().rows[1].amount,
        lei("975")
    );
}

/// A percentage of the net salary is of the amount before the retention, whatever it lowers.
#[test]
fn a_share_of_the_net_salary_is_of_the_net_before_it() {
    let (without, id) = session(&[]);
    let before = without.payroll_lines(id).unwrap()[0].figures.net;
    let part = Money::from_bani((before.bani() * 10 / 100 + 50) / 100 * 100);
    for source in [
        RetentionSource::Taxable,
        RetentionSource::BaseOnly,
        RetentionSource::Gross,
        RetentionSource::Worked,
    ] {
        let (mut ledger, id) = session(&[]);
        let share = Retention {
            applied: RetentionBase::Net,
            ..retention(source)
        };
        ledger.save_retention(&user(), None, &share).unwrap();
        ledger.refresh_payroll(&user(), id).unwrap();
        ledger.save_payroll_line(&user(), id, 1, &typed()).unwrap();
        let withheld = &ledger.payroll_withheld(id).unwrap()[0];
        assert_eq!(
            withheld.from_pay.max(withheld.from_base),
            part,
            "{source:?}"
        );
    }
}

/// A company that pays from the net salary keeps the gross pay and owes the retention.
#[test]
fn a_retention_from_the_net_salary_is_booked_to_its_account() {
    let (mut ledger, id) = session(&[RetentionSource::Net]);
    let entries = ledger.validate_payroll(&user(), id).unwrap();
    assert!(
        entries
            .iter()
            .any(|e| e.credit.as_str() == "427" && e.amount == lei("405"))
    );
}
