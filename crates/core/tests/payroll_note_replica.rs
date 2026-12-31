//! The payroll of a month with other persons, as a real reference program session booked and showed it.
#![allow(clippy::unwrap_used)]

mod common;

use common::payroll::{hire, popescu};
use common::{books, day, lei, user};
use libreconta_core::employee::{Contract, Employee};
use libreconta_core::ledger::Ledger;
use libreconta_core::other_income::IncomeRecord;
use libreconta_core::payroll_extra::{Ticket, TicketKind};
use libreconta_core::sick::SickLeave;

const REFERENCE: &str = include_str!("data/reference-payroll-note.tsv");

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

/// The two employees, the three other persons and the statement of these, not validated.
fn session() -> (Ledger, i64, i64) {
    let mut ledger = books();
    let first = hire(&mut ledger, &popescu("4050"));
    let second = Employee {
        name: "IONESCU".into(),
        first_name: "ANA".into(),
        cnp: "2900202410018".into(),
        daily_hours: 4,
        contract_number: "2".into(),
        ..popescu("2025")
    };
    hire(&mut ledger, &second);
    let certificate = SickLeave {
        employee: first,
        series: "A".into(),
        number: "1".into(),
        granted: Some(day("2026-02-16")),
        code: "01".into(),
        diagnosis: "999".into(),
        place: 1,
        from: Some(day("2026-02-16")),
        to: Some(day("2026-02-20")),
        base_days: Some(120),
        base_income: Some(lei("24300")),
        ..SickLeave::default()
    };
    ledger.save_sick_leave(&user(), None, &certificate).unwrap();
    let lease = hire(&mut ledger, &person(Contract::Lease, "11", "1960101410019"));
    let author = hire(
        &mut ledger,
        &person(Contract::Copyright, "12", "2960101410010"),
    );
    hire(
        &mut ledger,
        &person(Contract::DayLabourer, "13", "1850315120011"),
    );
    for employee in [lease, author] {
        let record = IncomeRecord {
            employee,
            date: Some(day("2026-02-28")),
            gross: lei("1000"),
            ..IncomeRecord::default()
        };
        ledger.save_income_record(&user(), None, &record).unwrap();
    }
    let month = "2026-02".parse().unwrap();
    let payroll = ledger.create_payroll(&user(), month, None).unwrap().id;
    ledger.create_income_payroll(&user(), month, None).unwrap();
    (ledger, first, payroll)
}

#[test]
fn the_note_equals_the_reference() {
    let (mut ledger, _, payroll) = session();
    let number = ledger.payroll(payroll).unwrap().number.to_string();
    let entries = ledger.validate_payroll(&user(), payroll).unwrap();
    let booked: Vec<String> = entries
        .iter()
        .map(|e| {
            assert_eq!(e.date, day("2026-02-28"));
            assert_eq!(e.document, number);
            format!("{}\t{}\t{}", e.debit, e.credit, e.amount)
        })
        .collect();
    let seen: Vec<&str> = REFERENCE.lines().filter(|l| !l.starts_with('#')).collect();
    assert_eq!(booked, seen);
    assert_eq!(entries, ledger.payroll_note(payroll).unwrap());
}

/// `Chelt. cu salariile 8 509 (5 509 + 3 000)`, CAS 1 552.
#[test]
fn the_head_counts_the_other_persons() {
    let (ledger, _, payroll) = session();
    let head = ledger.payroll(payroll).unwrap().head;
    assert_eq!(
        [head.gross, head.cas, head.cass, head.tax],
        ["8509", "1552", "521", "392"].map(lei)
    );
}

/// 800 lei of meal tickets and 100 of benefit in kind: `Venit brut realizat 4 384` and
/// `Rest plată` without the 900 that `Salariu net` holds. The reference program shows 2 968 and 2 068;
/// here CAS and CASS count the benefit (art. 139 and 157 Cod fiscal), so both are 32 less.
#[test]
fn the_figures_of_a_line_with_tickets_equal_the_reference() {
    let (mut ledger, first, payroll) = session();
    let ticket = |kind, count, unit: &str| Ticket {
        kind,
        note: String::new(),
        count,
        unit: lei(unit),
        ..Ticket::default()
    };
    let tickets = [
        ticket(TicketKind::Meal, 20, "40"),
        ticket(TicketKind::Benefit, 1, "100"),
    ];
    ledger
        .save_tickets(&user(), payroll, first, &tickets)
        .unwrap();
    let line = &ledger.payroll_lines(payroll).unwrap()[0];
    assert_eq!(line.earned, lei("4384"));
    assert_eq!(line.figures.deduction, lei("668"));
    assert_eq!(
        (line.salary_net, line.figures.rest),
        (lei("2936"), lei("2036"))
    );
    assert_eq!(line.salary_net, line.figures.net_income - line.figures.tax);
    // The benefit is not in the head.
    assert_eq!(ledger.payroll(payroll).unwrap().head.gross, lei("8509"));
}
