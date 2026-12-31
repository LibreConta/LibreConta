//! The free salary calculator of a real reference program session: no employee, December 2026.
#![allow(clippy::unwrap_used)]

mod common;

use common::{books, lei};
use libreconta_core::payroll::Simulation;

const REFERENCE: &str = include_str!("data/reference-salary-simulation.tsv");

#[test]
fn simulation_equals_the_reference() {
    let ledger = books();
    let mut rows = 0;
    for line in REFERENCE.lines().filter(|l| !l.starts_with('#')) {
        let row: Vec<&str> = line.split('\t').collect();
        let [asked, persons, figures @ ..] = &row[..] else {
            panic!("{line}");
        };
        let persons = persons.parse().ok();
        let typed = |column: usize| Some(lei(figures[column]));
        let made = ledger
            .simulate_salary(&Simulation {
                month: "2026-12".parse().unwrap(),
                employee: None,
                deduction: persons.is_some(),
                persons,
                gross: (*asked == "gross").then(|| typed(0)).flatten(),
                net: (*asked == "net").then(|| typed(5)).flatten(),
            })
            .unwrap();
        let actual = [
            made.gross,
            made.cass,
            made.cas,
            made.deduction,
            made.tax,
            made.net,
            made.cam,
            made.total,
        ]
        .map(|m| (m.bani() / 100).to_string());
        assert_eq!(actual.as_slice(), figures, "{line}");
        rows += 1;
    }
    assert_eq!(rows, 9);
}

/// A list left empty gives no deduction, also when the deduction is ticked.
#[test]
fn without_a_number_of_persons_there_is_no_deduction() {
    let made = books()
        .simulate_salary(&Simulation {
            month: "2026-12".parse().unwrap(),
            employee: None,
            deduction: true,
            persons: None,
            gross: Some(lei("5000")),
            net: None,
        })
        .unwrap();
    assert_eq!((made.deduction, made.tax), (lei("0"), lei("325")));
    assert_eq!(made.employee_total, lei("2075"));
    assert_eq!(made.company_total, lei("113"));
}
