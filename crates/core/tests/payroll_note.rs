//! The statement of the other persons is booked and undone with the payroll of employees,
//! and the default base of a new permanent bonus.
#![allow(clippy::unwrap_used)]

mod common;

use common::payroll::{hire, popescu};
use common::{books, day, lei, sym, user};
use libreconta_core::Error;
use libreconta_core::bonus::BonusRule;
use libreconta_core::employee::{Bonus, Contract, Employee, Leave, LeaveKind};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::payroll::{DuePayment, PayrollPayment};
use libreconta_core::sick::sick_codes;

fn month() -> libreconta_core::period::Month {
    "2026-02".parse().unwrap()
}

/// A day labourer of 1 000 lei and the statement of February.
fn statement() -> (Ledger, i64) {
    let mut ledger = books();
    let labourer = Employee {
        name: "ZILIER".into(),
        first_name: "DAN".into(),
        hired: Some(day("2026-02-01")),
        contract: Contract::DayLabourer,
        contract_number: "9".into(),
        salary: lei("1000"),
        cnp: "1850315120011".into(),
        ..Employee::default()
    };
    hire(&mut ledger, &labourer);
    let id = ledger
        .create_income_payroll(&user(), month(), None)
        .unwrap()
        .id;
    (ledger, id)
}

fn salaried(ledger: &mut Ledger) -> i64 {
    hire(ledger, &popescu("5000"));
    ledger.create_payroll(&user(), month(), None).unwrap().id
}

fn payment(account: &str, amount: &str) -> PayrollPayment {
    PayrollPayment {
        date: day("2026-03-01"),
        lines: vec![DuePayment {
            account: sym(account),
            treasury: sym("5311"),
            amount: lei(amount),
        }],
    }
}

fn validated(ledger: &Ledger, statement: i64) -> bool {
    ledger.income_payroll(statement).unwrap().validated
}

#[test]
fn the_statement_is_validated_and_undone_with_the_payroll() {
    let (mut ledger, statement) = statement();
    let payroll = salaried(&mut ledger);
    let refused = ledger.validate_income_payroll(&user(), statement);
    assert!(matches!(refused, Err(Error::Refused(_))), "{refused:?}");

    ledger.validate_payroll(&user(), payroll).unwrap();
    assert!(validated(&ledger, statement));
    assert!(!ledger.income_obligations(month()).unwrap().is_empty());
    let alone = ledger.devalidate_income_payroll(&user(), statement);
    assert!(matches!(alone, Err(Error::Refused(_))), "{alone:?}");
    // Each side keeps its own payments.
    let owed: Vec<String> = ledger
        .payroll_due(payroll, None)
        .unwrap()
        .lines
        .iter()
        .map(|d| d.account.to_string())
        .collect();
    assert_eq!(owed, ["421", "444", "4315", "4316", "436"]);
    assert_eq!(
        ledger.payroll_due(payroll, None).unwrap().lines[1].total,
        lei("283")
    );

    ledger
        .pay_income(&user(), statement, &payment("401", "675"))
        .unwrap();
    let paid = ledger.devalidate_payroll(&user(), payroll);
    assert!(matches!(paid, Err(Error::Refused(_))), "{paid:?}");
    assert!(ledger.payroll(payroll).unwrap().validated);
    assert!(validated(&ledger, statement));
}

#[test]
fn devalidating_the_payroll_takes_both_out() {
    let (mut ledger, statement) = statement();
    let payroll = salaried(&mut ledger);
    ledger.validate_payroll(&user(), payroll).unwrap();
    ledger.devalidate_payroll(&user(), payroll).unwrap();
    assert!(!validated(&ledger, statement));
    assert!(ledger.payroll_note(payroll).unwrap().is_empty());
    assert!(ledger.income_entries(statement).unwrap().is_empty());
    assert!(ledger.income_obligations(month()).unwrap().is_empty());
}

/// Without a payroll of employees the statement stands alone. A payroll made afterwards
/// takes it into its note, unless it is already paid.
#[test]
fn a_statement_booked_alone_moves_into_the_note_of_a_later_payroll() {
    for paid in [false, true] {
        let (mut ledger, statement) = statement();
        ledger.validate_income_payroll(&user(), statement).unwrap();
        ledger
            .devalidate_income_payroll(&user(), statement)
            .unwrap();
        ledger.validate_income_payroll(&user(), statement).unwrap();
        if paid {
            ledger
                .pay_income(&user(), statement, &payment("401", "675"))
                .unwrap();
        }
        let payroll = salaried(&mut ledger);
        let note = ledger.validate_payroll(&user(), payroll).unwrap();
        let number = ledger.payroll(payroll).unwrap().number.to_string();
        assert!(note.iter().all(|e| e.document == number));
        let expense = note.iter().any(|e| e.debit.as_str() == "621");
        assert_eq!(expense, !paid);
        assert_eq!(note.last().unwrap().debit.as_str(), "6461");
        // Booked once.
        assert_eq!(ledger.income_entries(statement).unwrap().len(), 3);
    }
}

/// A statement that was paid on its own stays apart: the payroll is undone without it.
#[test]
fn a_statement_paid_on_its_own_does_not_follow_the_payroll() {
    let (mut ledger, statement) = statement();
    ledger.validate_income_payroll(&user(), statement).unwrap();
    ledger
        .pay_income(&user(), statement, &payment("401", "675"))
        .unwrap();
    let payroll = salaried(&mut ledger);
    ledger.validate_payroll(&user(), payroll).unwrap();
    ledger.devalidate_payroll(&user(), payroll).unwrap();
    assert!(validated(&ledger, statement));
    assert_eq!(ledger.income_entries(statement).unwrap().len(), 3);
}

/// Without its statement the payroll would close the door on the other persons.
#[test]
fn the_validation_asks_when_the_statement_is_missing() {
    let (mut ledger, statement) = statement();
    ledger.delete_income_payroll(&user(), statement).unwrap();
    let payroll = salaried(&mut ledger);
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    match ledger.validate_payroll(&careful, payroll) {
        Err(Error::Confirm(question)) => {
            assert!(question.to_string().contains("fără borderou"))
        }
        other => panic!("{other:?}"),
    }
    ledger
        .create_income_payroll(&user(), month(), None)
        .unwrap();
    ledger.validate_payroll(&careful, payroll).unwrap();
}

/// An empty payroll is not one of employees.
#[test]
fn a_payroll_without_lines_leaves_the_statement_alone() {
    let (mut ledger, statement) = statement();
    ledger.create_payroll(&user(), month(), None).unwrap();
    ledger.validate_income_payroll(&user(), statement).unwrap();
    assert!(validated(&ledger, statement));
}

#[test]
fn a_new_permanent_bonus_stands_on_the_salary_of_the_contract() {
    let mut ledger = books();
    let bonus = Bonus {
        id: 0,
        name: "Spor vechime".into(),
        percent: "10".parse().unwrap(),
        ..Bonus::default()
    };
    let saved = ledger.save_bonus(&user(), None, &bonus).unwrap();
    let rule = ledger.bonus_rules().unwrap().remove(0);
    assert_eq!((rule.on_salary, rule.on_worked), (true, false));
    let employee = Employee {
        bonuses: vec![saved.id],
        ..popescu("4800")
    };
    let id = hire(&mut ledger, &employee);
    let leave = Leave {
        id: 0,
        employee: id,
        kind: LeaveKind::Unpaid,
        from: day("2026-02-02"),
        to: day("2026-02-13"),
        note: String::new(),
    };
    ledger.save_leave(&user(), None, &leave).unwrap();
    let payroll = ledger.create_payroll(&user(), month(), None).unwrap().id;
    let permanent = |l: &Ledger| l.payroll_lines(payroll).unwrap()[0].figures.permanent;
    assert_eq!(permanent(&ledger), lei("240"));

    // A rule that was chosen stays, also when the bonus is changed.
    let own = BonusRule {
        bonus: saved.id,
        on_worked: true,
        on_salary: false,
        ..BonusRule::default()
    };
    ledger.save_bonus_rule(&user(), &own).unwrap();
    ledger.save_bonus(&user(), Some(saved.id), &saved).unwrap();
    let kept = ledger.bonus_rules().unwrap().remove(0);
    assert_eq!((kept.on_salary, kept.on_worked), (false, true));
    ledger.refresh_payroll(&user(), payroll).unwrap();
    assert_eq!(permanent(&ledger), lei("240"));
}

/// The percentages that the law gives: 100% for a child in quarantine (OUG 158/2005
/// art. 30 (2)). Work accidents and occupational diseases that nobody confirmed are paid as an
/// ordinary illness (Ordinul 15/2018 art. 67); a confirmed one has the 80% of its own law.
#[test]
fn the_certificates_propose_the_percentages_of_the_law() {
    let codes = sick_codes(day("2026-09-01"));
    let percent = |code: &str| codes.iter().find(|c| c.code == code).unwrap().percent;
    assert_eq!(
        ["02", "03", "04", "92"].map(percent),
        ["55/65/75", "55/65/75", "55/65/75", "100"]
    );
}
