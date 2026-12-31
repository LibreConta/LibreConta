//! Permanent bonuses in months with unpaid, annual and medical leave, recorded in the reference program. A
//! percentage is paid for the worked time and the annual leave, a fixed amount is not reduced.
#![allow(clippy::unwrap_used)]

mod common;

use common::payroll::{hire, popescu};
use common::{books, day, lei, user};
use libreconta_core::bonus::{Assignment, BonusRule};
use libreconta_core::employee::{Bonus, Leave, LeaveKind};
use libreconta_core::ledger::Ledger;
use libreconta_core::money::Money;
use libreconta_core::sick::SickLeave;

const REFERENCE: &str = include_str!("data/reference-bonus.tsv");

fn give(ledger: &mut Ledger, name: &str, percent: &str, fixed: &str, on_worked: bool) -> i64 {
    let bonus = Bonus {
        id: 0,
        name: name.into(),
        percent: percent.parse().unwrap(),
        ..Bonus::default()
    };
    let id = ledger.save_bonus(&user(), None, &bonus).unwrap().id;
    let rule = BonusRule {
        bonus: id,
        amount: lei(fixed),
        on_worked,
        on_salary: !on_worked,
        ..BonusRule::default()
    };
    ledger.save_bonus_rule(&user(), &rule).unwrap();
    id
}

fn absent(ledger: &mut Ledger, employee: i64, case: &str) {
    let (kind, from, to) = match case {
        "unpaid" => (LeaveKind::Unpaid, "2026-02-02", "2026-02-04"),
        "annual" => (LeaveKind::Annual, "2026-02-09", "2026-02-13"),
        _ => {
            let certificate = SickLeave {
                employee,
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
            return;
        }
    };
    let leave = Leave {
        id: 0,
        employee,
        kind,
        from: day(from),
        to: day(to),
        note: String::new(),
    };
    ledger.save_leave(&user(), None, &leave).unwrap();
}

#[test]
fn permanent_bonuses_equal_the_reference() {
    for line in REFERENCE.lines().filter(|l| !l.starts_with('#')) {
        let row: Vec<&str> = line.split('\t').collect();
        let mut ledger = books();
        let employee = hire(&mut ledger, &popescu("4050"));
        let held: Vec<Assignment> = [(row[1], row[2], false), (row[3], "0", true)]
            .into_iter()
            .filter(|(percent, fixed, _)| (*percent, *fixed) != ("0", "0"))
            .map(|(percent, fixed, on_worked)| Assignment {
                employee,
                bonus: give(
                    &mut ledger,
                    if on_worked { "Spor 02" } else { "Spor 01" },
                    percent,
                    fixed,
                    on_worked,
                ),
                ..Assignment::default()
            })
            .collect();
        ledger.assign_bonuses(&user(), employee, &held).unwrap();
        absent(&mut ledger, employee, row[0]);
        let id = ledger
            .create_payroll(&user(), "2026-02".parse().unwrap(), None)
            .unwrap()
            .id;
        let f = ledger.payroll_lines(id).unwrap()[0].figures;
        let whole = |m: Money| (m.bani() / 100).to_string();
        let ours = [
            f.hours.to_string(),
            whole(f.permanent),
            whole(f.salary_worked),
            whole(f.leave_pay),
            whole(f.gross),
            whole(f.cas),
            whole(f.cass),
            whole(f.tax),
        ];
        for (ours, recorded) in ours.iter().zip(&row[4..]) {
            assert!(*recorded == "-" || ours == recorded, "{line}: {ours:?}");
        }
    }
}

#[test]
fn a_bonus_stands_on_one_salary() {
    let mut ledger = books();
    let bonus = give(&mut ledger, "Spor 01", "10", "0", true);
    let both = BonusRule {
        bonus,
        on_worked: true,
        on_salary: true,
        ..BonusRule::default()
    };
    assert!(ledger.save_bonus_rule(&user(), &both).is_err());
}
