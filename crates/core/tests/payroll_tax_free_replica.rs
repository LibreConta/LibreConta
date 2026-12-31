//! The tax-free part of the minimum wage in a month that is not paid whole.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, keep, signed_books};
use common::payroll::{february_payroll, hire, popescu};
use common::{day, lei, user};
use libreconta_core::employee::{Employee, Leave, LeaveKind};
use libreconta_core::ledger::Ledger;
use libreconta_core::payroll::{Figures, LineInput};

const REFERENCE: &str = include_str!("data/reference-tax-free.tsv");

fn figures(ledger: &Ledger, payroll: i64) -> Figures {
    ledger.payroll_lines(payroll).unwrap()[0].figures
}

fn unpaid_leave(ledger: &mut Ledger, from: &str, to: &str) {
    let leave = Leave {
        id: 0,
        employee: 1,
        kind: LeaveKind::Unpaid,
        from: day(from),
        to: day(to),
        note: String::new(),
    };
    ledger.save_leave(&user(), None, &leave).unwrap();
}

#[test]
fn unpaid_days_equal_the_reference() {
    for line in REFERENCE.lines().filter(|l| !l.starts_with('#')) {
        let row: Vec<&str> = line.split('\t').collect();
        let (mut ledger, id) = february_payroll(&popescu("4050"));
        unpaid_leave(&mut ledger, "2026-02-02", "2026-02-04");
        ledger.refresh_payroll(&user(), id).unwrap();
        let f = figures(&ledger, id);
        assert_eq!(f.hours.to_string(), row[0]);
        let actual = [
            f.tax_free,
            f.salary_worked,
            f.cas,
            f.cass,
            f.net_income,
            f.deduction,
            f.base,
            f.tax,
            f.net,
        ]
        .map(|m| (m.bani() / 100).to_string());
        assert_eq!(actual.as_slice(), &row[1..]);
    }
}

/// Unpaid and absent hours typed on the line reduce it like days of leave.
#[test]
fn typed_hours_without_pay_reduce_it() {
    let (mut ledger, id) = february_payroll(&popescu("4050"));
    for (unpaid_hours, absence_hours) in [(24, 0), (0, 24), (16, 8)] {
        let typed = LineInput {
            unpaid_hours,
            absence_hours,
            ..LineInput::default()
        };
        ledger.save_payroll_line(&user(), id, 1, &typed).unwrap();
        assert_eq!(figures(&ledger, id).tax_free, lei("255"));
    }
}

/// Art. III (4) b) and d): hired or leaving in the middle of the month.
#[test]
fn a_hire_or_an_end_in_the_middle_of_the_month_gives_the_part_of_it() {
    let hired = Employee {
        hired: Some(day("2026-02-16")),
        ..popescu("4050")
    };
    let left = Employee {
        last_day: Some(day("2026-02-13")),
        ..popescu("4050")
    };
    for employee in [hired, left] {
        let (ledger, id) = february_payroll(&employee);
        let f = figures(&ledger, id);
        assert_eq!(
            (f.hours, f.salary_worked, f.tax_free),
            (80, lei("2025"), lei("150"))
        );
        assert_eq!((f.cas, f.cass), (lei("469"), lei("188")));
    }
}

/// The ceiling of the month is of the whole gross income: over it nothing is left.
#[test]
fn over_the_ceiling_it_is_lost_whole() {
    let (mut ledger, id) = february_payroll(&popescu("4050"));
    let typed = LineInput {
        overtime_1: 10,
        overtime_1_percent: Some("100".parse().unwrap()),
        unpaid_hours: 0,
        ..LineInput::default()
    };
    ledger.save_payroll_line(&user(), id, 1, &typed).unwrap();
    let f = figures(&ledger, id);
    assert_eq!((f.gross, f.tax_free), (lei("4303"), lei("0")));
}

/// Declaration 112 of a month with a reduced amount, for ANAF's validator.
#[test]
fn a_part_month_is_declared() {
    for (month, hired, salary, free) in [
        ("2026-02", "2026-02-16", "4050", "150"),
        ("2026-08", "2026-08-17", "4325", "105"),
    ] {
        let mut ledger = Ledger::in_memory().unwrap();
        ledger
            .validate_opening(&user(), "2026-01".parse().unwrap())
            .unwrap();
        let declarant = signed_books().declarant().unwrap();
        ledger.save_declarant(&user(), &declarant).unwrap();
        let employee = Employee {
            hired: Some(day(hired)),
            cnp: "1960101410019".into(),
            health_house: "CJ".into(),
            ..popescu(salary)
        };
        hire(&mut ledger, &employee);
        let id = ledger
            .create_payroll(&user(), month.parse().unwrap(), None)
            .unwrap()
            .id;
        assert_eq!(figures(&ledger, id).tax_free, lei(free));
        ledger.validate_payroll(&user(), id).unwrap();
        let file = ledger.declaration_112_xml(&company(), id).unwrap();
        keep(&format!("d112-tax-free-part-{month}"), &file);
        // The base of the unemployment pay is that of CAM, without the tax-free part; the
        // gross income stays whole, because ANAF wants A_sal2 equal to E3_8.
        let value = |name: &str| {
            let start = file.xml.find(&format!(" {name}=\"")).unwrap() + name.len() + 3;
            file.xml[start..].split('"').next().unwrap()
        };
        assert_eq!(value("A_9"), value("A_5"));
        assert_eq!(value("A_9"), value("A_13"));
        assert_eq!(value("A_sal2"), value("E3_8"));
        assert_eq!(value("A_sal2"), value("A_13C"));
    }
}
