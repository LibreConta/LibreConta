//! Five days of annual leave at the minimum wage, recorded in the reference program. The worked salary and
//! the leave pay are rounded apart, so the gross is one leu more than the salary.
#![allow(clippy::unwrap_used)]

mod common;

use common::payroll::{hire, popescu};
use common::{books, day, user};
use libreconta_core::employee::{Leave, LeaveKind};

const REFERENCE: &str = include_str!("data/reference-leave.tsv");

fn recorded(kind: &str) -> Vec<&'static str> {
    REFERENCE
        .lines()
        .find_map(|l| l.strip_prefix(kind)?.strip_prefix('\t'))
        .unwrap()
        .split('\t')
        .collect()
}

#[test]
fn annual_leave_at_the_minimum_wage_equals_the_reference() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &popescu("4050"));
    let row = recorded("leave");
    let leave = Leave {
        id: 0,
        employee,
        kind: LeaveKind::Annual,
        from: day(row[1]),
        to: day(row[2]),
        note: String::new(),
    };
    ledger.save_leave(&user(), None, &leave).unwrap();
    let id = ledger
        .create_payroll(&user(), "2026-02".parse().unwrap(), None)
        .unwrap()
        .id;
    let f = ledger.payroll_lines(id).unwrap()[0].figures;
    let shown = [
        f.hours.to_string(),
        f.salary_worked.to_string(),
        f.leave_hours.to_string(),
        f.leave_pay.to_string(),
        f.gross.to_string(),
        f.cas.to_string(),
        f.cass.to_string(),
        f.net_income.to_string(),
        f.deduction.to_string(),
        f.base.to_string(),
        f.tax.to_string(),
        f.net.to_string(),
    ];
    assert_eq!(shown.to_vec(), recorded("line"));
}
