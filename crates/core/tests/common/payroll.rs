//! The employee of the recorded payroll session.

use libreconta_core::employee::Employee;
use libreconta_core::ledger::Ledger;

use super::{books, day, lei, user};

/// Permanent, main job, 8 hours a day, hired 01.02.2026, contract 1.
pub fn popescu(salary: &str) -> Employee {
    Employee {
        name: "POPESCU".into(),
        first_name: "ION".into(),
        hired: Some(day("2026-02-01")),
        salary: lei(salary),
        contract_number: "1".into(),
        ..Employee::default()
    }
}

pub fn hire(ledger: &mut Ledger, employee: &Employee) -> i64 {
    ledger
        .save_employee(&user(), "CLUJ", None, employee)
        .unwrap()
        .id
}

/// Books with one employee and the payroll of February 2026.
pub fn february_payroll(employee: &Employee) -> (Ledger, i64) {
    let mut ledger = books();
    hire(&mut ledger, employee);
    let id = ledger
        .create_payroll(&user(), "2026-02".parse().unwrap(), None)
        .unwrap()
        .id;
    (ledger, id)
}
