//! The flags of an employee that change contributions, as a real reference program session computed them.
#![allow(clippy::unwrap_used)]

mod common;

use common::payroll::{hire, popescu};
use common::{books, user};
use libreconta_core::Error;
use libreconta_core::employee::Employee;
use libreconta_core::ledger::{Actor, Ledger};

const REFERENCE: &str = include_str!("data/reference-payroll-flags.tsv");

fn session(flag: &str) -> (Ledger, i64) {
    let mut ledger = books();
    hire(&mut ledger, &popescu("4050"));
    let mut second = Employee {
        name: "IONESCU".into(),
        first_name: "ANA".into(),
        cnp: "2900202410018".into(),
        daily_hours: 4,
        contract_number: "2".into(),
        ..popescu("2025")
    };
    match flag {
        "none" => (),
        "pensioner" => second.pensioner = true,
        "no_cam" => second.no_cam = true,
        "no_health" => second.no_health = true,
        "base_is_salary" => second.base_is_salary = true,
        other => panic!("{other}"),
    }
    hire(&mut ledger, &second);
    let id = ledger
        .create_payroll(&user(), "2026-02".parse().unwrap(), None)
        .unwrap()
        .id;
    (ledger, id)
}

#[test]
fn flags_equal_the_reference() {
    let mut rows = 0;
    for line in REFERENCE.lines().filter(|l| !l.starts_with('#')) {
        let row: Vec<&str> = line.split('\t').collect();
        let (ledger, id) = session(row[0]);
        let p = ledger.payroll(id).unwrap();
        let f = ledger.payroll_lines(id).unwrap()[1].figures;
        let actual = [
            p.cas,
            p.cass,
            p.tax,
            p.cam,
            p.cas_difference,
            p.cass_difference,
            f.cass,
            f.net_income,
            f.base,
            f.tax,
            f.net,
        ]
        .map(|m| (m.bani() / 100).to_string());
        for (at, (actual, expected)) in actual.iter().zip(&row[1..]).enumerate() {
            if *expected != "-" {
                assert_eq!(actual, expected, "{}, column {at}", row[0]);
            }
        }
        rows += 1;
    }
    assert_eq!(rows, 5);
}

/// A part-time pensioner without the second flag owes the differences; the validation says
/// which flag lifts them.
#[test]
fn a_pensioner_without_the_second_flag_is_pointed_to_it() {
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let (mut ledger, id) = session("pensioner");
    match ledger.validate_payroll(&careful, id) {
        Err(Error::Confirm(question)) => {
            let text = question.to_string();
            assert!(text.contains("IONESCU ANA"), "{text}");
            assert!(
                text.contains("Baza contribuții egală cu salariul"),
                "{text}"
            );
        }
        other => panic!("{other:?}"),
    }
    ledger.validate_payroll(&user(), id).unwrap();
    let (mut ledger, id) = session("base_is_salary");
    ledger.validate_payroll(&careful, id).unwrap();
}
