//! The payroll of a real reference program session: one employee without dependants in February
//! 2026. Every row of the recorded results must come out the same.
#![allow(clippy::unwrap_used)]

mod common;

use common::payroll::{february_payroll, hire, popescu};
use common::{books, day, lei, user};
use libreconta_core::employee::Employee;
use libreconta_core::ledger::Side;
use libreconta_core::sick::SickLeave;

const REFERENCE: &str = include_str!("data/reference-payroll.tsv");

/// The recorded rows of one kind, without the kind.
fn recorded(kind: &str) -> Vec<Vec<&'static str>> {
    let rows: Vec<Vec<&str>> = REFERENCE
        .lines()
        .filter_map(|l| l.strip_prefix(kind)?.strip_prefix('\t'))
        .map(|l| l.split('\t').collect())
        .collect();
    assert!(!rows.is_empty(), "{kind}");
    rows
}

#[test]
fn the_recorded_file_holds_only_the_compared_kinds() {
    let compared: usize = ["pay", "entry", "payment"]
        .map(|kind| recorded(kind).len())
        .iter()
        .sum();
    let all = REFERENCE
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .count();
    assert_eq!(compared, all);
}

#[test]
fn pay_equals_the_reference() {
    for row in recorded("pay") {
        let (mut ledger, id) = february_payroll(&popescu(row[0]));
        // As in the recorded session, the salary is typed on the line.
        let mut typed = ledger.payroll_lines(id).unwrap()[0].clone();
        typed.input.salary = Some(lei(row[0]));
        ledger
            .save_payroll_line(&user(), id, typed.employee, &typed.input)
            .unwrap();
        let line = &ledger.payroll_lines(id).unwrap()[0];
        let f = line.figures;
        let payroll = ledger.payroll(id).unwrap();
        let actual = [
            f.gross,
            f.cas,
            f.cass,
            f.net_income,
            f.deduction,
            f.base,
            f.tax,
            f.net,
            payroll.cam,
        ]
        .map(|m| (m.bani() / 100).to_string());
        assert_eq!(payroll.hours, 160);
        assert_eq!(f.hours, 160);
        for (at, (actual, expected)) in actual.iter().zip(&row).enumerate() {
            if *expected != "-" {
                assert_eq!(actual, expected, "gross {}, column {at}", row[0]);
            }
        }
        assert_eq!(actual.len(), row.len());
    }
}

#[test]
fn entries_equal_the_reference() {
    let (mut ledger, id) = february_payroll(&popescu("5000"));
    let entries = ledger.validate_payroll(&user(), id).unwrap();
    let actual: Vec<Vec<String>> = entries
        .iter()
        .map(|e| {
            vec![
                e.date.to_string(),
                e.document.clone(),
                e.debit.to_string(),
                e.credit.to_string(),
                e.amount.to_string(),
                e.explanation.clone(),
            ]
        })
        .collect();
    assert_eq!(actual, recorded("entry"));
    for e in &entries {
        assert_eq!(e.kind, "Salarii");
        let compound = e.debit.as_str() == "421";
        assert_eq!(e.compound.is_some(), compound, "{}", e.credit);
        if compound {
            assert_eq!(e.compound, Some(entries[1].id));
            assert_eq!(e.header_side, Some(Side::Debit));
            assert_eq!(
                e.header_explanation.as_deref(),
                Some("Rețineri - salariați")
            );
        }
    }
}

#[test]
fn payment_proposal_equals_the_reference() {
    let (mut ledger, id) = february_payroll(&popescu("5000"));
    ledger.validate_payroll(&user(), id).unwrap();
    let proposal = ledger.payroll_due(id, None).unwrap();
    let actual: Vec<Vec<String>> = proposal
        .lines
        .iter()
        .map(|line| {
            vec![
                proposal.date.to_string(),
                proposal.document.clone(),
                line.account.to_string(),
                line.total.to_string(),
            ]
        })
        .collect();
    assert_eq!(actual, recorded("payment"));
    assert_eq!(proposal.lines[0].text, "Plată - Cheltuieli cu salariile");
}

const PART_TIME: &str = include_str!("data/reference-payroll-part-time.tsv");

/// The second recorded session: a full-time employee at the minimum wage and a part-time
/// one, as `Actualizare date` left them.
#[test]
fn minimum_wage_and_part_time_equal_the_reference() {
    let rows = |kind: &str| -> Vec<Vec<&str>> {
        PART_TIME
            .lines()
            .filter_map(|l| l.strip_prefix(kind)?.strip_prefix('\t'))
            .map(|l| l.split('\t').collect())
            .collect()
    };
    let compared: usize = ["pay", "total", "entry"]
        .map(|k| rows(k).len())
        .iter()
        .sum();
    let all = PART_TIME
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .count();
    assert_eq!(compared, all);

    let mut ledger = books();
    hire(&mut ledger, &popescu("4050"));
    let second = Employee {
        name: "IONESCU".into(),
        first_name: "ANA".into(),
        cnp: "2900202410018".into(),
        daily_hours: 4,
        contract_number: "2".into(),
        ..popescu("2025")
    };
    hire(&mut ledger, &second);
    let id = ledger
        .create_payroll(&user(), "2026-02".parse().unwrap(), None)
        .unwrap()
        .id;
    let whole = |m: libreconta_core::money::Money| (m.bani() / 100).to_string();

    let lines = ledger.payroll_lines(id).unwrap();
    assert_eq!(lines.len(), rows("pay").len());
    for (line, row) in lines.iter().zip(rows("pay")) {
        let f = line.figures;
        let mut actual = vec![line.code.clone()];
        actual.extend(
            [
                f.gross,
                f.cas,
                f.cass,
                f.net_income,
                f.deduction,
                f.base,
                f.tax,
                f.net,
            ]
            .map(whole),
        );
        assert_eq!(actual, row);
    }
    assert_eq!(
        (lines[1].figures.hours, lines[0].figures.tax_free),
        (80, lei("300"))
    );

    let p = ledger.payroll(id).unwrap();
    let totals = [
        p.gross,
        p.cas,
        p.cass,
        p.tax,
        p.cam,
        p.cas_difference,
        p.cass_difference,
    ]
    .map(whole);
    assert_eq!(totals.to_vec(), rows("total")[0]);

    let made: Vec<Vec<String>> = ledger
        .validate_payroll(&user(), id)
        .unwrap()
        .iter()
        .map(|e| {
            vec![
                e.date.to_string(),
                e.document.clone(),
                e.debit.to_string(),
                e.credit.to_string(),
                e.amount.to_string(),
                e.explanation.clone(),
            ]
        })
        .collect();
    assert_eq!(made, rows("entry"));
}

const SICK: &str = include_str!("data/reference-payroll-sick-leave.tsv");

/// The same two employees with five days of medical leave of the first one.
#[test]
fn medical_leave_equals_the_reference() {
    let rows = |kind: &str| -> Vec<Vec<&str>> {
        SICK.lines()
            .filter_map(|l| l.strip_prefix(kind)?.strip_prefix('\t'))
            .map(|l| l.split('\t').collect())
            .collect()
    };
    let compared: usize = ["leave", "pay", "total", "entry"]
        .map(|k| rows(k).len())
        .iter()
        .sum();
    let all = SICK
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .count();
    assert_eq!(compared, all);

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
    let id = ledger
        .create_payroll(&user(), "2026-02".parse().unwrap(), None)
        .unwrap()
        .id;
    let whole = |m: libreconta_core::money::Money| (m.bani() / 100).to_string();

    let paid = &ledger.payroll_sick(id).unwrap()[0];
    let leave = rows("leave").remove(0);
    // The daily benefit stays exact, in thousandths of a leu; only the total is rounded.
    let exact = paid.daily.bani() * i64::from(paid.percent) / 10;
    let actual = [
        paid.days.to_string(),
        paid.base_days.to_string(),
        whole(paid.base_income),
        paid.daily.to_string(),
        format!("{}.00", paid.percent),
        format!("{}.{:03}", exact / 1_000, exact % 1_000),
        whole(paid.employer + paid.fund),
    ];
    assert_eq!(actual.to_vec(), leave);
    assert_eq!((paid.days_employer, paid.days_fund), (4, 0));

    let lines = ledger.payroll_lines(id).unwrap();
    assert_eq!(lines.len(), rows("pay").len());
    for (line, row) in lines.iter().zip(rows("pay")) {
        let f = line.figures;
        let mut actual = vec![line.code.clone(), f.hours.to_string()];
        actual.extend(
            [
                f.salary_worked,
                f.sick_employer,
                f.gross,
                f.cas,
                f.cass,
                f.net_income,
                f.deduction,
                f.base,
                f.tax,
                f.net,
            ]
            .map(whole),
        );
        assert_eq!(actual, row);
    }
    let p = ledger.payroll(id).unwrap();
    let totals = [
        p.gross,
        p.cas,
        p.cass,
        p.tax,
        p.cam,
        p.cas_difference,
        p.cass_difference,
    ]
    .map(whole);
    assert_eq!(totals.to_vec(), rows("total")[0]);

    let made: Vec<Vec<String>> = ledger
        .validate_payroll(&user(), id)
        .unwrap()
        .iter()
        .map(|e| {
            vec![
                e.date.to_string(),
                e.document.clone(),
                e.debit.to_string(),
                e.credit.to_string(),
                e.amount.to_string(),
                e.explanation.clone(),
            ]
        })
        .collect();
    assert_eq!(made, rows("entry"));
}
