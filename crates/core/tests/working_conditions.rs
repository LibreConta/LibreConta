//! Work in hard and special conditions: the employer's CAS of 4% and 8% (Cod fiscal art. 138
//! b) and c), 140, 146 (7)) in the payroll, its note, its payment and declaration 112.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, keep, signed_books};
use common::payroll::{hire, popescu};
use common::{books, day, lei, sym, user};
use libreconta_core::declaration::Fields;
use libreconta_core::employee::{Conditions, Employee};
use libreconta_core::ledger::Ledger;
use libreconta_core::money::Money;
use libreconta_core::payment_order::{OrderSource, Treasury};
use libreconta_core::payroll::Simulation;
use libreconta_core::sick::SickLeave;

const REFERENCE: &str = include_str!("data/reference-conditions.tsv");
/// An account with a correct control sum.
const IBAN: &str = "RO49AAAA1B31007593840000";
const CNP: [&str; 4] = [
    "1960101410019",
    "2900202410018",
    "2960101410010",
    "1850315120011",
];

/// A full-time employee since January with the personal code at `at`.
fn worker(at: usize, salary: &str, conditions: Conditions) -> Employee {
    Employee {
        first_name: format!("NR{at}"),
        cnp: CNP[at].into(),
        contract_number: format!("{}", at + 1),
        hired: Some(day("2026-01-05")),
        health_house: "CJ".into(),
        conditions,
        ..popescu(salary)
    }
}

fn certificate(employee: i64, from: &str, to: &str) -> SickLeave {
    SickLeave {
        employee,
        series: "A".into(),
        number: "1".into(),
        granted: Some(day(from)),
        code: "01".into(),
        diagnosis: "999".into(),
        place: 1,
        from: Some(day(from)),
        to: Some(day(to)),
        base_days: Some(120),
        base_income: Some(lei("24300")),
        ..SickLeave::default()
    }
}

fn payroll(ledger: &mut Ledger, month: &str) -> i64 {
    ledger
        .create_payroll(&user(), month.parse().unwrap(), None)
        .unwrap()
        .id
}

fn code(ledger: &mut Ledger, employee: i64, code: &str) {
    let fields: Fields = [(format!("conditions:{employee}"), code.to_owned())]
        .into_iter()
        .collect();
    ledger
        .save_declaration_fields(&user(), "112", "", &fields)
        .unwrap();
}

/// The attributes of the first element with this name.
fn element<'a>(xml: &'a str, name: &str) -> &'a str {
    let from = xml
        .find(&format!("<{name} "))
        .unwrap_or_else(|| panic!("{name} is not in {xml}"));
    &xml[from..from + xml[from..].find('>').unwrap()]
}

#[test]
fn the_payroll_in_hard_conditions_equals_the_reference() {
    let mut ledger = books();
    let first = hire(
        &mut ledger,
        &Employee {
            conditions: Conditions::Hard,
            ..popescu("4050")
        },
    );
    let second = Employee {
        name: "IONESCU".into(),
        cnp: CNP[1].into(),
        daily_hours: 4,
        contract_number: "2".into(),
        ..popescu("2025")
    };
    hire(&mut ledger, &second);
    let leave = certificate(first, "2026-02-16", "2026-02-20");
    ledger.save_sick_leave(&user(), None, &leave).unwrap();
    let id = payroll(&mut ledger, "2026-02");
    let head = ledger.payroll(id).unwrap();
    assert_eq!((head.cas_hard, head.cas_special), (lei("127"), Money::ZERO));
    let entries = ledger.validate_payroll(&user(), id).unwrap();
    let booked: Vec<String> = entries
        .iter()
        .map(|e| format!("{}\t{}\t{}", e.debit, e.credit, e.amount))
        .collect();
    let seen: Vec<&str> = REFERENCE.lines().filter(|l| !l.starts_with('#')).collect();
    assert_eq!(booked, seen);
    assert_eq!(entries.last().unwrap().explanation, "CAS - angajator");
    // `Plată - CAS - angajator` 4311 with 127 to pay.
    let due = ledger.payroll_due(id, None).unwrap().lines;
    let row = due.iter().find(|d| d.account == sym("4311")).unwrap();
    assert_eq!(row.text, "Plată - CAS - angajator");
    assert_eq!((row.balance, row.total), (lei("127"), lei("127")));
    // `47 481-Contributia de asigurari sociale datorata pentru conditii deosebite` 127.
    let rows = ledger.declaration_112(id).unwrap().rows;
    let row = rows.iter().find(|r| r.code == "481").unwrap();
    assert_eq!((row.position, row.amount), (47, lei("127")));
    ledger.devalidate_payroll(&user(), id).unwrap();
    assert!(ledger.payroll_note(id).unwrap().is_empty());
}

#[test]
fn a_line_keeps_the_conditions_it_was_computed_in() {
    let mut ledger = books();
    let who = worker(0, "6000", Conditions::Special);
    let employee = hire(&mut ledger, &who);
    let id = payroll(&mut ledger, "2026-02");
    assert_eq!(ledger.payroll(id).unwrap().cas_special, lei("480"));
    let normal = Employee {
        conditions: Conditions::Normal,
        ..who.clone()
    };
    ledger
        .save_employee(&user(), "CLUJ", Some(employee), &normal)
        .unwrap();
    assert_eq!(ledger.payroll(id).unwrap().cas_special, lei("480"));
    // The validation asks, because a fresh computation would give something else.
    let careful = libreconta_core::ledger::Actor {
        confirmed: false,
        ..user()
    };
    let asked = ledger.validate_payroll(&careful, id).unwrap_err();
    assert!(asked.to_string().contains("s-au schimbat"), "{asked}");
    ledger.refresh_payroll(&user(), id).unwrap();
    assert_eq!(ledger.payroll(id).unwrap().cas_special, Money::ZERO);
    // Without CAS there is no CAS of the employer either (art. 140).
    let none = Employee {
        cas_due: false,
        ..who
    };
    let saved = ledger
        .save_employee(&user(), "CLUJ", Some(employee), &none)
        .unwrap();
    assert_eq!(saved.conditions, Conditions::Normal);
}

#[test]
fn the_simulation_counts_the_employers_cas() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &worker(0, "6000", Conditions::Hard));
    let request = Simulation {
        month: "2026-02".parse().unwrap(),
        employee: Some(employee),
        deduction: false,
        persons: None,
        gross: Some(lei("10000")),
        net: None,
    };
    let pay = ledger.simulate_salary(&request).unwrap();
    assert_eq!(pay.cas_employer, lei("400"));
    assert_eq!(pay.company_total, lei("625"));
    assert_eq!(pay.total, lei("10625"));
}

#[test]
fn declaration_112_names_the_conditions_of_each_person() {
    let mut ledger = signed_books();
    hire(&mut ledger, &worker(0, "6010", Conditions::Hard));
    hire(&mut ledger, &worker(1, "6005", Conditions::Hard));
    let special = hire(&mut ledger, &worker(2, "7000", Conditions::Special));
    hire(&mut ledger, &worker(3, "5000", Conditions::Normal));
    let id = payroll(&mut ledger, "2026-07");
    ledger.validate_payroll(&user(), id).unwrap();
    let refused = ledger.declaration_112_xml(&company(), id).unwrap_err();
    assert!(refused.to_string().contains("indicativul"), "{refused}");
    code(&mut ledger, special, "6");
    let file = ledger.declaration_112_xml(&company(), id).unwrap();
    keep("d112-conditions", &file);
    // 4% of 12 015 is rounded once: 481, not 240 and 240.
    for part in [
        "A_codOblig=\"481\" A_codBugetar=\"5503XXXXXX\" A_datorat=\"481\"",
        "A_codOblig=\"482\" A_codBugetar=\"5503XXXXXX\" A_datorat=\"560\"",
    ] {
        assert!(file.xml.contains(part), "{part}: {}", file.xml);
    }
    let totals = element(&file.xml, "angajatorC1");
    for part in [
        "C1_11=\"5000\"",
        "C1_21=\"12015\"",
        "C1_31=\"7000\"",
        "C1_T1=\"24015\"",
        "C1_T3=\"1041\"",
    ] {
        assert!(totals.contains(part), "{part}: {totals}");
    }
    let first = element(&file.xml, "asiguratB2");
    for part in ["B2_1=\"0\"", "B2_2=\"0\"", "B2_3=\"23\"", "B2_6=\"6010\""] {
        assert!(first.contains(part), "{part}: {first}");
    }
    assert!(file.xml.contains("B2_1=\"6\""), "{}", file.xml);
    // The orders to the treasury carry both obligations in the single account.
    let treasury = Treasury {
        name: "Trezoreria Cluj".into(),
        single_account: IBAN.into(),
        cam_account: IBAN.into(),
        vat_account: String::new(),
    };
    ledger.save_treasury_accounts(&user(), &treasury).unwrap();
    let month = "2026-07".parse().unwrap();
    let source = OrderSource::Declaration112;
    let orders = ledger
        .payment_orders(&company(), source, month, day("2026-08-25"))
        .unwrap();
    let single = orders.iter().find(|o| o.lines.len() > 1).unwrap();
    for (code, amount) in [("481", "481"), ("482", "560")] {
        let line = single.lines.iter().find(|l| l.code == code).unwrap();
        assert_eq!(line.amount, lei(amount));
    }
}

#[test]
fn medical_leave_and_part_time_in_hard_conditions() {
    let mut ledger = signed_books();
    let ill = hire(&mut ledger, &worker(0, "6000", Conditions::Hard));
    let part = Employee {
        daily_hours: 4,
        ..worker(1, "2000", Conditions::Hard)
    };
    hire(&mut ledger, &part);
    let leave = certificate(ill, "2026-07-06", "2026-07-15");
    ledger.save_sick_leave(&user(), None, &leave).unwrap();
    let id = payroll(&mut ledger, "2026-07");
    ledger.validate_payroll(&user(), id).unwrap();
    let file = ledger.declaration_112_xml(&company(), id).unwrap();
    keep("d112-conditions-sick", &file);
    let sick = element(&file.xml, "asiguratB3");
    assert!(sick.contains("B3_1=\"0\" B3_2=\"7\""), "{sick}");
    assert!(element(&file.xml, "angajatorC1").contains("C1_22="));
    assert!(file.xml.contains("B2_6P=\"4125\""), "{}", file.xml);
}

#[test]
fn the_minimum_wage_with_its_free_part_in_hard_conditions() {
    let mut ledger = signed_books();
    hire(&mut ledger, &worker(0, "4325", Conditions::Hard));
    let id = payroll(&mut ledger, "2026-07");
    // 4% of 4 325 less 200.
    assert_eq!(ledger.payroll(id).unwrap().cas_hard, lei("165"));
    ledger.validate_payroll(&user(), id).unwrap();
    let file = ledger.declaration_112_xml(&company(), id).unwrap();
    keep("d112-conditions-free", &file);
    assert!(file.xml.contains("B1_1=\"51\""), "{}", file.xml);
    let b2 = element(&file.xml, "asiguratB2");
    assert!(b2.contains("B2_6S=\"200\" B2_6C=\"4325\""), "{b2}");
}

/// Section B needs the free part of the minimum wage in normal conditions as well.
#[test]
fn medical_leave_at_the_minimum_wage() {
    let mut ledger = signed_books();
    let ill = hire(&mut ledger, &worker(0, "4325", Conditions::Normal));
    let leave = certificate(ill, "2026-07-06", "2026-07-15");
    ledger.save_sick_leave(&user(), None, &leave).unwrap();
    let id = payroll(&mut ledger, "2026-07");
    ledger.validate_payroll(&user(), id).unwrap();
    let file = ledger.declaration_112_xml(&company(), id).unwrap();
    keep("d112-free-sick", &file);
    let b2 = element(&file.xml, "asiguratB2");
    assert!(b2.contains("B2_5S=\"200\""), "{b2}");
    // The screen reads the file back: its longest element holds the indemnities.
    let (copy, _, _) = ledger.declaration_112_copy(&company(), id).unwrap();
    assert!(copy.xml.contains("angajatorC2"));
    let screen = ledger.declaration_112_screen(&company(), id).unwrap();
    let sick = screen.employer.iter().find(|e| e.name == "angajatorC2");
    assert!(sick.unwrap().fields.len() > 40);
}

#[test]
fn two_contracts_of_one_person_in_different_conditions() {
    let mut ledger = signed_books();
    let half = |number: &str, conditions| Employee {
        daily_hours: 4,
        contract_number: number.into(),
        ..worker(0, "4000", conditions)
    };
    hire(&mut ledger, &half("1", Conditions::Normal));
    let second = Employee {
        main_job: false,
        ..half("2", Conditions::Hard)
    };
    hire(&mut ledger, &second);
    let id = payroll(&mut ledger, "2026-07");
    ledger.validate_payroll(&user(), id).unwrap();
    let file = ledger.declaration_112_xml(&company(), id).unwrap();
    keep("d112-conditions-mixed", &file);
    let b2 = element(&file.xml, "asiguratB2");
    for part in [
        "B2_2=\"1\"",
        "B2_3=\"22\"",
        "B2_5=\"4000\"",
        "B2_6=\"4000\"",
    ] {
        assert!(b2.contains(part), "{part}: {b2}");
    }
}
