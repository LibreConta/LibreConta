//! Declaration 112 from the validated payroll of a month.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, keep, signed_books};
use common::payroll::{hire, popescu};
use common::user;
use libreconta_core::award::{Award, AwardKind};
use libreconta_core::bonus::{Assignment, BonusRule};
use libreconta_core::declaration::Fields;
use libreconta_core::employee::{Bonus, Contract, Dependant, Employee, Leave, LeaveKind};
use libreconta_core::employee_setup::EmployeeSetup;
use libreconta_core::hr::WorkPoint;
use libreconta_core::ledger::Ledger;
use libreconta_core::payroll::LineInput;
use libreconta_core::payroll_extra::Redirect;
use libreconta_core::reminder::Branch;

/// A valid personal code for a birth on 1 March of the year.
const CNP: &str = "1960101410019";

fn employee(name: &str, contract_number: &str, salary: &str, cnp: &str) -> Employee {
    Employee {
        name: name.into(),
        cnp: cnp.into(),
        contract_number: contract_number.into(),
        hired: Some("2026-01-05".parse().unwrap()),
        health_house: "CJ".into(),
        ..popescu(salary)
    }
}

fn payroll(ledger: &mut Ledger, month: &str) -> i64 {
    let id = ledger
        .create_payroll(&user(), month.parse().unwrap(), None)
        .unwrap()
        .id;
    ledger.validate_payroll(&user(), id).unwrap();
    id
}

#[test]
fn a_month_with_a_full_and_a_part_time_employee() {
    let mut ledger = signed_books();
    let dependants = vec![Dependant {
        name: "COPIL".into(),
        cnp: "5150101010010".into(),
        pupil: true,
        ..Dependant::default()
    }];
    let full = Employee {
        dependants,
        ..employee("POPESCU", "1", "5000", CNP)
    };
    let part = Employee {
        daily_hours: 4,
        ..employee("IONESCU", "2", "2000", "2900101410011")
    };
    hire(&mut ledger, &full);
    hire(&mut ledger, &part);
    let id = payroll(&mut ledger, "2026-07");
    let file = ledger.declaration_112_xml(&company(), id).unwrap();
    keep("d112-july", &file);
    assert_eq!(file.name, "D112_98765438_2026-07.xml");
    for part in [
        "luna_r=\"7\"",
        "cnpAsig=\"1960101410019\"",
        "A_codOblig=\"412\"",
        "A_codOblig=\"458\"",
        "A_codOblig=\"480\"",
        "A_3=\"P4\"",
        "B_sal=\"2\"",
    ] {
        assert!(file.xml.contains(part), "{part}: {}", file.xml);
    }
}

#[test]
fn what_is_missing_or_not_built_is_named() {
    let mut ledger = signed_books();
    let manager = Employee {
        contract: Contract::Administrator,
        cnp: "123".into(),
        ..employee("MANAGER", "1", "6000", "")
    };
    let id = hire(&mut ledger, &manager);
    let june = payroll(&mut ledger, "2026-06");
    let message = ledger
        .declaration_112_xml(&company(), june)
        .unwrap_err()
        .to_string();
    assert!(message.contains("CNP"), "{message}");
    // An administrator has a type of his own; another one can be chosen.
    assert!(!message.contains("tipul de asigurat"), "{message}");
    let manager = Employee {
        cnp: CNP.into(),
        ..manager
    };
    ledger
        .save_employee(&user(), "CLUJ", Some(id), &manager)
        .unwrap();
    let typed: Fields = [(format!("type:{id}"), "12".to_owned())]
        .into_iter()
        .collect();
    ledger
        .save_declaration_fields(&user(), "112", "", &typed)
        .unwrap();
    let august = payroll(&mut ledger, "2026-08");
    let file = ledger.declaration_112_xml(&company(), august).unwrap();
    keep("d112-administrator", &file);
    assert!(file.xml.contains("A_1=\"12\""));
}

#[test]
fn pensioners_second_jobs_vouchers_and_unpaid_leave() {
    let mut ledger = signed_books();
    let retired = Employee {
        pensioner: true,
        daily_hours: 6,
        ..employee("PENSIONAR", "1", "2500", "2960101410010")
    };
    let second = Employee {
        main_job: false,
        ..employee("AL DOILEA", "2", "7000", CNP)
    };
    let away = employee("ABSENT", "3", "6000", "2850520120039");
    let retired_id = hire(&mut ledger, &retired);
    hire(&mut ledger, &second);
    let away_id = hire(&mut ledger, &away);
    let leave = Leave {
        id: 0,
        employee: away_id,
        kind: LeaveKind::Unpaid,
        from: "2026-09-07".parse().unwrap(),
        to: "2026-09-11".parse().unwrap(),
        note: String::new(),
    };
    ledger.save_leave(&user(), None, &leave).unwrap();
    let id = ledger
        .create_payroll(&user(), "2026-09".parse().unwrap(), None)
        .unwrap()
        .id;
    let vouchers = LineInput {
        vouchers: "400".parse().unwrap(),
        ..LineInput::default()
    };
    ledger
        .save_payroll_line(&user(), id, retired_id, &vouchers)
        .unwrap();
    ledger.validate_payroll(&user(), id).unwrap();
    let file = ledger.declaration_112_xml(&company(), id).unwrap();
    keep("d112-mixed", &file);
    assert!(file.xml.contains("asigurat"));
    assert!(file.xml.contains("E3_10=\"400\""));
    assert!(file.xml.contains("<asiguratE2"));
}

/// An employee whose FULL norm is 6 hours a day is not part time, so D112 declares no
/// part-time contract and no top-up to the minimum wage.
#[test]
fn a_full_norm_of_six_hours_is_full_time() {
    let mut ledger = signed_books();
    let short = Employee {
        daily_hours: 6,
        ..employee("POPESCU", "1", "3000", CNP)
    };
    let employee = hire(&mut ledger, &short);
    let setup = EmployeeSetup {
        employee,
        full_norm: 6,
        insured_type: Some(1),
        ..EmployeeSetup::default()
    };
    ledger.save_employee_setup(&user(), &setup).unwrap();
    let id = payroll(&mut ledger, "2026-07");
    let file = ledger.declaration_112_xml(&company(), id).unwrap();
    keep("d112-norm6", &file);
    // Its base is under the minimum wage, so it says why no top-up is due: a shorter
    // norm by law (art. 146 alin. (5^7) lit. c).
    for part in [
        "A_3=\"N\"",
        "A_4=\"6\"",
        "A_13P=\"0\"",
        "A_14D=\"0\"",
        "asigExc=\"1\" motivExc=\"3\"",
    ] {
        assert!(file.xml.contains(part), "{part}: {}", file.xml);
    }
}

/// A bonus without CAS stays out of the CAS base of the payroll and of D112 alike.
#[test]
fn a_bonus_without_cas_gives_the_same_base_as_the_payroll() {
    let mut ledger = signed_books();
    let employee = hire(&mut ledger, &employee("POPESCU", "1", "5000", CNP));
    let kind = AwardKind {
        name: "Ajutor".into(),
        cas: false,
        cass: true,
        tax: true,
        cam: true,
        ..AwardKind::default()
    };
    let kind = ledger.save_award_kind(&user(), None, &kind).unwrap();
    let id = ledger
        .create_payroll(&user(), "2026-07".parse().unwrap(), None)
        .unwrap()
        .id;
    let award = Award {
        id: 0,
        employee,
        month: "2026-07".parse().unwrap(),
        kind: kind.id,
        amount: "1000".parse().unwrap(),
    };
    ledger.save_award(&user(), None, &award).unwrap();
    ledger.validate_payroll(&user(), id).unwrap();
    let file = ledger.declaration_112_xml(&company(), id).unwrap();
    keep("d112-bonus", &file);
    for part in [
        "A_13=\"5000\"",
        "A_14=\"1250\"",
        "A_11=\"6000\"",
        "A_12=\"600\"",
    ] {
        assert!(file.xml.contains(part), "{part}: {}", file.xml);
    }
}

fn redirect(employee: i64) -> Redirect {
    Redirect {
        employee,
        name: "Asociația Exemplu".into(),
        tax_code: "1234567897".into(),
        iban: "RO49AAAA1B31007593840000".into(),
        percent: "3.5".parse().unwrap(),
        amount: "0".parse().unwrap(),
        from: "2026-01-01".parse().unwrap(),
        to: "2027-12-31".parse().unwrap(),
    }
}

/// The redirected tax lowers obligation 602, is listed in section E4 of the person, and
/// section F splits the tax between the head office and a secondary office.
#[test]
fn the_tax_is_split_by_office_and_the_redirected_part_is_deducted() {
    let mut ledger = signed_books();
    let head = hire(&mut ledger, &employee("POPESCU", "1", "5000", CNP));
    let away = hire(
        &mut ledger,
        &employee("IONESCU", "2", "6000", "2900101410011"),
    );
    let other = hire(
        &mut ledger,
        &employee("GEORGESCU", "3", "7000", "2960101410010"),
    );
    let branch = Branch {
        id: 0,
        tax_code: "23456783".into(),
        address: "Dej".into(),
    };
    let wrong = Branch {
        tax_code: "12345678".into(),
        ..branch.clone()
    };
    assert!(ledger.save_branch(&user(), None, &wrong).is_err());
    let branch = ledger.save_branch(&user(), None, &branch).unwrap();
    for one in [away, other] {
        ledger
            .set_employee_branch(&user(), one, Some(branch.id))
            .unwrap();
    }
    for one in [head, away] {
        ledger.save_tax_redirect(&user(), &redirect(one)).unwrap();
    }
    let id = payroll(&mut ledger, "2026-07");
    let lines = ledger.payroll_lines(id).unwrap();
    let parts = ledger.payroll_parts(id).unwrap();
    let lei = |m: libreconta_core::money::Money| m.bani() / 100;
    let tax = |who: i64| {
        lei(lines
            .iter()
            .find(|l| l.employee == who)
            .unwrap()
            .figures
            .tax)
    };
    let given = |who: i64| {
        parts
            .iter()
            .filter(|p| p.employee == who && p.kind == "redirect")
            .map(|p| lei(p.amount))
            .sum::<i64>()
    };
    let total = tax(head) + tax(away) + tax(other);
    let redirected = given(head) + given(away);
    let office = tax(away) + tax(other);

    let file = ledger.declaration_112_xml(&company(), id).unwrap();
    keep("d112-offices", &file);
    for part in [
        format!(
            "A_codOblig=\"602\" A_codBugetar=\"5503XXXXXX\" A_datorat=\"{total}\" \
             A_deductibil=\"{redirected}\" A_scutit=\"0\" A_plata=\"{}\"",
            total - redirected
        ),
        format!(
            "<angajatorF1 F1_suma=\"{}\" F1_suma_ded=\"{}\" F1_suma_scut=\"0\" F1_deplata=\"{}\"",
            total - office,
            given(head),
            total - office - given(head)
        ),
        format!(
            "<angajatorF2 F2_cif=\"23456783\" F2_id=\"1\" F2_suma=\"{office}\" \
             F2_suma_ded=\"{}\" F2_suma_scut=\"0\" F2_deplata=\"{}\"",
            given(away),
            office - given(away)
        ),
        "Tcota_E4=\"".to_owned(),
        "<asiguratE4 den=\"Asociația Exemplu\" cui=\"1234567897\"".to_owned(),
        format!("suma=\"{}\"", given(head)),
    ] {
        assert!(file.xml.contains(&part), "{part}: {}", file.xml);
    }
    // What is paid to the treasury is what is left.
    let rows = ledger.declaration_112(id).unwrap().rows;
    let paid = rows.iter().find(|r| r.code == "602").unwrap().amount;
    assert_eq!(lei(paid), total - redirected);

    // A later change of the employee does not move the tax of the month.
    ledger.set_employee_branch(&user(), away, None).unwrap();
    let again = ledger.declaration_112_xml(&company(), id).unwrap();
    assert_eq!(again.xml, file.xml);
}

/// Art. 60: disability and research give no tax, and D112 says why and how much it is.
/// The mobility clause is income free of tax within 33% of the salary (art. 76 (4^1)).
#[test]
fn exemptions_and_the_mobility_clause_are_declared() {
    let mut ledger = signed_books();
    let disabled = hire(&mut ledger, &employee("POPESCU", "1", "5000", CNP));
    let researcher = hire(
        &mut ledger,
        &employee("IONESCU", "2", "6000", "2900101410011"),
    );
    let mobile = hire(
        &mut ledger,
        &employee("GEORGESCU", "3", "7000", "2960101410010"),
    );
    for (who, reason) in [(disabled, "disability"), (researcher, "research")] {
        let setup = EmployeeSetup {
            employee: who,
            exemption: reason.into(),
            insured_type: Some(1),
            ..EmployeeSetup::default()
        };
        ledger.save_employee_setup(&user(), &setup).unwrap();
    }
    mobility(&mut ledger, mobile, "10");
    let id = payroll(&mut ledger, "2026-07");
    let lines = ledger.payroll_lines(id).unwrap();
    let of = |who: i64| lines.iter().find(|l| l.employee == who).unwrap().figures;
    assert_eq!(of(disabled).tax.bani(), 0);
    assert_eq!(of(researcher).tax.bani(), 0);
    let file = ledger.declaration_112_xml(&company(), id).unwrap();
    keep("d112-exempt", &file);
    // What would be due: 5000 has net 3250, deduction 13% of 4325 = 562, tax 269; 6000
    // has net 3900, deduction 3% of 4325 = 130, tax 377.
    let due = of(mobile).tax.bani() / 100 + 269 + 377;
    for part in [
        "asigScu=\"1\"",
        "asigScu=\"3\"",
        "E3_23=\"5000\" E3_24=\"269\"",
        "E3_27=\"6000\" E3_28=\"377\"",
        "E3_90=\"700\" E3_91=\"700\"",
        "A_sal2=\"7700\"",
        &format!("A_datorat=\"{due}\" A_deductibil=\"0\" A_scutit=\"646\""),
        &format!("F1_suma=\"{due}\" F1_suma_ded=\"0\" F1_suma_scut=\"646\""),
    ] {
        assert!(file.xml.contains(part), "{part}: {}", file.xml);
    }
}

/// 40% of 5 000 lei: 1 650 are free of tax, and 350 are taxed like the salary. The clause
/// is paid outside the payroll, so the net pay only loses the contributions and the tax.
#[test]
fn a_mobility_clause_above_the_limit_is_taxed() {
    let mut ledger = signed_books();
    let who = hire(&mut ledger, &employee("POPESCU", "1", "5000", CNP));
    mobility(&mut ledger, who, "40");
    let id = payroll(&mut ledger, "2026-07");
    let line = ledger.payroll_lines(id).unwrap().remove(0).figures;
    // 5 350 gross: CAS 1 337.50, CASS 535, deduction 9.5% of 4 325 = 411.
    assert_eq!(
        [line.gross, line.cas, line.cass, line.benefit].map(|m| m.to_string()),
        ["5350.00", "1338.00", "535.00", "350.00"]
    );
    assert_eq!(
        line.net,
        line.gross - line.cas - line.cass - line.tax - line.benefit
    );
    assert!(
        !entries_have(&ledger, "350.00"),
        "the clause is not booked here"
    );
    let file = ledger.declaration_112_xml(&company(), id).unwrap();
    keep("d112-mobility-over", &file);
    for part in [
        "E3_8=\"7000\"",
        "E3_44=\"350\"",
        "E3_90=\"1650\" E3_91=\"1650\"",
        "A_sal2=\"7000\"",
    ] {
        assert!(file.xml.contains(part), "{part}: {}", file.xml);
    }
}

fn entries_have(ledger: &Ledger, amount: &str) -> bool {
    common::entries(ledger).iter().any(|e| e.ends_with(amount))
}

fn mobility(ledger: &mut Ledger, employee: i64, percent: &str) {
    let bonus = Bonus {
        id: 0,
        name: "Clauză de mobilitate".into(),
        percent: percent.parse().unwrap(),
        ..Bonus::default()
    };
    let bonus = ledger.save_bonus(&user(), None, &bonus).unwrap().id;
    let rule = BonusRule {
        bonus,
        mobility: true,
        ..BonusRule::default()
    };
    ledger.save_bonus_rule(&user(), &rule).unwrap();
    let assignment = Assignment {
        employee,
        bonus,
        ..Assignment::default()
    };
    ledger
        .assign_bonuses(&user(), employee, &[assignment])
        .unwrap();
}

/// Legea 273/2006 art. 32: the tax of a secondary office with its own tax code is listed
/// apart (section F). The code can stand on the work point of the employee.
#[test]
fn the_tax_of_a_work_point_with_its_own_tax_code_is_listed_apart() {
    let mut ledger = signed_books();
    let office = WorkPoint {
        name: "PUNCT BRASOV".into(),
        tax_code: "98765454".into(),
        county: "BV".into(),
        city: "Brasov".into(),
        address: "Str. X 1".into(),
        ..WorkPoint::default()
    };
    ledger.save_work_point(&user(), None, &office).unwrap();
    let away = Employee {
        work_point: "PUNCT BRASOV".into(),
        ..employee("BRASOVEAN", "1", "7000", CNP)
    };
    hire(&mut ledger, &away);
    let id = payroll(&mut ledger, "2026-03");
    let file = ledger.declaration_112_xml(&company(), id).unwrap();
    keep("d112-work-point", &file);
    for part in [
        "<angajatorF1 F1_suma=\"0\"",
        "F2_cif=\"98765454\" F2_id=\"1\" F2_suma=\"455\"",
    ] {
        assert!(file.xml.contains(part), "{part}: {}", file.xml);
    }
}

#[test]
fn an_insured_type_without_cas_needs_a_line_without_cas() {
    let mut ledger = signed_books();
    // `8`: the pension system of one's own, as for a lawyer or a military pensioner.
    let lawyer = employee("AVOCAT", "1", "6000", CNP);
    let id = hire(&mut ledger, &lawyer);
    let typed: Fields = [(format!("type:{id}"), "22".to_owned())]
        .into_iter()
        .collect();
    ledger
        .save_declaration_fields(&user(), "112", "", &typed)
        .unwrap();
    let june = payroll(&mut ledger, "2026-06");
    let message = ledger
        .declaration_112_xml(&company(), june)
        .unwrap_err()
        .to_string();
    assert!(
        message.contains("tipul de asigurat 22 nu datorează CAS"),
        "{message}"
    );
    let without = Employee {
        cas_due: false,
        ..lawyer
    };
    ledger
        .save_employee(&user(), "CLUJ", Some(id), &without)
        .unwrap();
    let july = payroll(&mut ledger, "2026-07");
    let file = ledger.declaration_112_xml(&company(), july).unwrap();
    keep("d112-own-pension", &file);
    for part in ["A_1=\"22\"", "A_14=\"0\"", "B_sal=\"0\""] {
        assert!(file.xml.contains(part), "{part}: {}", file.xml);
    }
}
