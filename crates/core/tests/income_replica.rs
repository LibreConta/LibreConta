//! Day labourer, copyright and lease as booked in a reference program session of February 2026: three
//! persons of 1 000 lei, with the number of the payroll of the month.
#![allow(clippy::unwrap_used)]

mod common;

use common::payroll::hire;
use common::{books, day, lei, user};
use libreconta_core::Error;
use libreconta_core::employee::{Contract, Employee};
use libreconta_core::other_income::IncomeRecord;

fn person(contract: Contract, number: &str, cnp: &str) -> Employee {
    Employee {
        name: "TERT".into(),
        first_name: number.into(),
        hired: Some(day("2026-02-01")),
        contract,
        contract_number: number.into(),
        salary: lei("1000"),
        cnp: cnp.into(),
        cas_due: contract != Contract::Lease,
        ..Employee::default()
    }
}

#[test]
fn the_three_kinds_are_booked_together_on_the_number_of_the_payroll() {
    let mut ledger = books();
    let lease = hire(&mut ledger, &person(Contract::Lease, "1", "1960101410019"));
    let author = hire(
        &mut ledger,
        &person(Contract::Copyright, "2", "2900202410018"),
    );
    // A day labourer without entries in the register is paid the salary.
    hire(
        &mut ledger,
        &person(Contract::DayLabourer, "3", "1850315120011"),
    );
    let month = "2026-02".parse().unwrap();
    let number = ledger.create_payroll(&user(), month, None).unwrap().number;
    for employee in [lease, author] {
        let record = IncomeRecord {
            employee,
            date: Some(day("2026-02-28")),
            gross: lei("1000"),
            ..IncomeRecord::default()
        };
        ledger.save_income_record(&user(), None, &record).unwrap();
    }
    let statement = ledger.create_income_payroll(&user(), month, None).unwrap();
    let lines = ledger.income_lines(statement.id).unwrap();
    let of = |kind| {
        let l = lines.iter().find(|l| l.kind == kind).unwrap();
        format!(
            "{} {} {} {} {} {} {}",
            l.hours, l.expense, l.cas, l.cass, l.base, l.tax, l.net
        )
    };
    assert_eq!(
        of(Contract::Lease),
        "0 200.00 0.00 0.00 800.00 80.00 920.00"
    );
    assert_eq!(
        of(Contract::Copyright),
        "0 400.00 0.00 0.00 600.00 60.00 940.00"
    );
    assert_eq!(
        of(Contract::DayLabourer),
        "160 0.00 250.00 0.00 750.00 75.00 675.00"
    );

    let entries = ledger
        .validate_income_payroll(&user(), statement.id)
        .unwrap();
    let booked: Vec<String> = entries
        .iter()
        .map(|e| {
            assert_eq!(e.date, day("2026-02-28"));
            assert_eq!(e.document, number.to_string());
            format!("{}={} {} {}", e.debit, e.credit, e.amount, e.explanation)
        })
        .collect();
    assert_eq!(
        booked,
        [
            "621=401 3000.00 Ch. - dr. de autor/arendă/zilieri",
            "401=4315 250.00 CAS - dr. de autor/colaboratori",
            "401=444 215.00 Impozit - dr. de autor/arendă/zilieri",
        ]
    );
    assert_eq!(entries[2].compound, Some(entries[1].id));
    assert_eq!(
        entries[2].header_explanation.as_deref(),
        Some("Rețineri - dr. de autor/arendă/zilieri")
    );
}

#[test]
fn a_salary_and_a_cnp_are_mandatory_outside_the_payroll() {
    let mut ledger = books();
    for (salary, cnp) in [("0", "1960101410019"), ("1000", ""), ("1000", "123")] {
        let employee = Employee {
            salary: lei(salary),
            ..person(Contract::Lease, "1", cnp)
        };
        let refused = ledger.save_employee(&user(), "CLUJ", None, &employee);
        assert!(
            matches!(refused, Err(Error::MissingField(_) | Error::Refused(_))),
            "{salary} {cnp}"
        );
    }
}
