//! Administrators, collaborators and other persons assimilated to employees, recorded in the reference program
//! C: their pay is computed like a salary, but booked on 621 and 401 with a CAM of its own.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, keep, signed_books};
use common::payroll::{hire, popescu};
use common::{lei, user};
use libreconta_core::employee::{Contract, Employee};
use libreconta_core::ledger::Ledger;
use libreconta_core::money::Money;
use libreconta_core::period::Month;
use libreconta_core::tax::{Regime, TaxSettings};

const REFERENCE: &str = include_str!("data/reference-assimilated.tsv");

fn recorded(kind: &str) -> Vec<Vec<&'static str>> {
    let rows: Vec<Vec<&str>> = REFERENCE
        .lines()
        .filter_map(|l| l.strip_prefix(kind)?.strip_prefix('\t'))
        .map(|l| l.split('\t').collect())
        .collect();
    assert!(!rows.is_empty(), "{kind}");
    rows
}

fn february() -> Month {
    "2026-02".parse().unwrap()
}

fn whole(amount: Money) -> String {
    (amount.bani() / 100).to_string()
}

/// The words without diacritics, as the recorded program writes them.
fn plain(text: &str) -> String {
    text.replace(['ă', 'â'], "a")
        .replace('ț', "t")
        .replace('ș', "s")
}

fn other(contract: Contract, salary: &str) -> Employee {
    Employee {
        name: "ASIMILAT".into(),
        first_name: "VASILE".into(),
        cnp: "1850315123455".into(),
        contract,
        main_job: false,
        leave_days: 0,
        contract_number: "2".into(),
        ..popescu(salary)
    }
}

fn employee(salary: &str) -> Employee {
    Employee {
        cnp: "1960101410019".into(),
        ..popescu(salary)
    }
}

/// A part-time employee and the person under test, with the payroll of February validated.
fn paid(person: &Employee) -> (Ledger, i64, i64) {
    let mut ledger = signed_books();
    let half = Employee {
        daily_hours: 4,
        ..employee("2025")
    };
    hire(&mut ledger, &half);
    let id = hire(&mut ledger, person);
    let payroll = ledger.create_payroll(&user(), february(), None).unwrap().id;
    ledger.validate_payroll(&user(), payroll).unwrap();
    (ledger, payroll, id)
}

#[test]
fn assimilated_persons_equal_the_reference() {
    for row in recorded("pay") {
        let contract: Contract = serde_json::from_str(&format!("\"{}\"", row[0])).unwrap();
        let (ledger, payroll, person) = paid(&other(contract, "5000"));
        let line = ledger
            .payroll_lines(payroll)
            .unwrap()
            .into_iter()
            .find(|l| l.employee == person)
            .unwrap();
        let f = line.figures;
        let ours = [f.gross, f.cas, f.cass, f.deduction, f.tax, f.net].map(whole);
        assert_eq!(ours.as_slice(), &row[1..7], "{}", row[0]);

        let mut wanted = recorded("entry");
        if row[7] != "0" {
            wanted.extend(recorded("cam"));
        }
        let note = ledger.payroll_note(payroll).unwrap();
        let ours: Vec<Vec<String>> = note
            .iter()
            .filter(|e| ["621", "401", "6462"].contains(&e.debit.as_str()))
            .map(|e| {
                vec![
                    e.debit.to_string(),
                    e.credit.to_string(),
                    whole(e.amount),
                    plain(&e.explanation),
                ]
            })
            .collect();
        assert_eq!(ours, wanted, "{}", row[0]);
        // The employee stays on the accounts of the salaries.
        let salaries = note.iter().find(|e| e.debit.as_str() == "641").unwrap();
        assert_eq!(salaries.amount, lei("2025"));
        // Each group is owed what it earned.
        let due = ledger.payroll_due(payroll, None).unwrap();
        let owed = |account: &str| {
            let row = due.lines.iter().find(|d| d.account.as_str() == account);
            row.unwrap().total
        };
        assert_eq!(owed("401"), lei("2925"));

        let file = ledger.declaration_112_xml(&company(), payroll).unwrap();
        keep(&format!("d112-{}", row[0]), &file);
    }
}

/// Art. 174^1 (3): 30 000 lei in a year are over six minimum wages of 4 050 lei, so CASS is
/// withheld on 24 300 lei. Under them nothing is asked.
#[test]
fn a_partner_over_six_minimum_wages_is_asked_about_for_health() {
    let careful = libreconta_core::ledger::Actor {
        confirmed: false,
        ..user()
    };
    for (amount, over) in [("24299", false), ("30000", true)] {
        let mut ledger = signed_books();
        hire(&mut ledger, &other(Contract::Association, amount));
        let statement = ledger
            .create_income_payroll(&user(), february(), None)
            .unwrap();
        let done = ledger.validate_income_payroll(&careful, statement.id);
        assert_eq!(done.is_err(), over, "{done:?}");
        if let Err(error) = done {
            let text = match error {
                libreconta_core::Error::Confirm(question) => question.to_string(),
                other => panic!("{other:?}"),
            };
            assert!(text.contains("6 salarii minime, 24300.00 lei"), "{text}");
        }
    }
}

/// Art. 125 (8) and (9) of the Fiscal Code: the person is taxed by the rules of the company.
/// The reference program proposes 10% for both. The income is the monthly amount of `Salariați`.
#[test]
fn a_partner_of_the_company_is_taxed_like_the_company() {
    for (regime, micro_rate, tax, kind) in [
        (Regime::Profit, 1, "160", "C_1=\"27\""),
        (Regime::Micro, 1, "10", "C_1=\"22\""),
    ] {
        let mut ledger = signed_books();
        let settings = TaxSettings {
            regime,
            micro_rate,
            since: None,
        };
        ledger.save_tax_settings(&user(), &settings).unwrap();
        hire(&mut ledger, &other(Contract::Association, "1000"));
        hire(&mut ledger, &employee("5000"));
        ledger
            .create_income_payroll(&user(), february(), None)
            .unwrap();
        let payroll = ledger.create_payroll(&user(), february(), None).unwrap().id;
        ledger.validate_payroll(&user(), payroll).unwrap();
        let statement = ledger.income_of_month(february()).unwrap().unwrap().0;
        let line = &ledger.income_lines(statement).unwrap()[0];
        assert_eq!(whole(line.tax), tax);
        assert_eq!((line.cas, line.cass), (Money::ZERO, Money::ZERO));
        let file = ledger.declaration_112_xml(&company(), payroll).unwrap();
        assert!(file.xml.contains(kind), "{}", file.xml);
        keep(&format!("d112-association-{tax}"), &file);
    }
}
