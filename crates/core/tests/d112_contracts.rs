//! Declaration 112 with medical leave, several contracts of one person, the other
//! contracts and the exemptions. With `FISCAL_XML_DIR` the files are kept, so that the
//! validator of ANAF can check them.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, keep, signed_books};
use common::payroll::{hire, popescu};
use common::{day, lei, user};
use libreconta_core::declaration::Fields;
use libreconta_core::employee::{Contract, Dependant, Employee};
use libreconta_core::ledger::Ledger;
use libreconta_core::other_income::IncomeRecord;
use libreconta_core::payroll::LineInput;
use libreconta_core::sick::SickLeave;

/// Valid personal codes.
const CNP: [&str; 6] = [
    "1960101410019",
    "2900101410011",
    "2960101410010",
    "2850520120039",
    "1800101221144",
    "2850215221155",
];

fn employee(name: &str, contract: &str, salary: &str, cnp: &str) -> Employee {
    Employee {
        name: name.into(),
        cnp: cnp.into(),
        contract_number: contract.into(),
        hired: Some(day("2024-01-08")),
        health_house: "CJ".into(),
        ..popescu(salary)
    }
}

fn leave(employee: i64, code: &str, from: &str, to: &str) -> SickLeave {
    SickLeave {
        employee,
        series: "CCMAA".into(),
        number: from.replace('-', ""),
        granted: Some(day(from)),
        code: code.into(),
        diagnosis: "999".into(),
        place: 1,
        from: Some(day(from)),
        to: Some(day(to)),
        base_days: Some(121),
        base_income: Some(lei("24300")),
        ..SickLeave::default()
    }
}

/// A family doctor gives at most ten days.
fn from_hospital(leave: SickLeave) -> SickLeave {
    SickLeave { place: 2, ..leave }
}

fn payroll(ledger: &mut Ledger, month: &str) -> i64 {
    let id = ledger
        .create_payroll(&user(), month.parse().unwrap(), None)
        .unwrap()
        .id;
    ledger.validate_payroll(&user(), id).unwrap();
    id
}

fn written(ledger: &Ledger, payroll: i64, name: &str) -> String {
    let file = ledger.declaration_112_xml(&company(), payroll).unwrap();
    keep(name, &file);
    file.xml
}

fn count(xml: &str, part: &str) -> usize {
    xml.matches(part).count()
}

fn books() -> Ledger {
    books_from("2026-01")
}

fn books_from(month: &str) -> Ledger {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), month.parse().unwrap())
        .unwrap();
    let declarant = signed_books().declarant().unwrap();
    ledger.save_declarant(&user(), &declarant).unwrap();
    ledger
}

#[test]
fn medical_leave_goes_to_sections_b_and_d() {
    for (month, from, to) in [
        ("2025-09", "2025-09-08", "2025-09-19"),
        ("2026-03", "2026-03-02", "2026-03-13"),
        ("2026-08", "2026-08-03", "2026-08-14"),
    ] {
        let mut ledger = books_from("2025-01");
        let ill = hire(&mut ledger, &employee("BOLNAV", "1", "5000", CNP[0]));
        let mother = hire(&mut ledger, &employee("MATERNITATE", "2", "6000", CNP[1]));
        hire(&mut ledger, &employee("SANATOS", "3", "4800", CNP[4]));
        ledger
            .save_sick_leave(&user(), None, &from_hospital(leave(ill, "01", from, to)))
            .unwrap();
        ledger
            .save_sick_leave(&user(), None, &leave(mother, "08", from, to))
            .unwrap();
        let id = payroll(&mut ledger, month);
        let xml = written(&ledger, id, &format!("d112-leave-{month}"));
        assert_eq!(count(&xml, "<asiguratB1 "), 2, "{xml}");
        assert_eq!(count(&xml, "<asiguratD "), 2);
        assert_eq!(count(&xml, "<asiguratA "), 1);
        assert!(xml.contains("<angajatorC2 "));
        assert!(xml.contains("D_9=\"08\""));
        // The screen of the declaration reads the file back, with its widest elements.
        let (copy, _, _) = ledger.declaration_112_copy(&company(), id).unwrap();
        assert_eq!(count(&copy.xml, "<asiguratD "), 2);
    }
}

#[test]
fn a_child_care_certificate_a_part_time_leave_and_a_continuation() {
    let mut ledger = books();
    let parent = hire(&mut ledger, &employee("PARINTE", "1", "5000", CNP[0]));
    let part = Employee {
        daily_hours: 4,
        ..employee("PARTIAL", "2", "2600", CNP[1])
    };
    let part = hire(&mut ledger, &part);
    let care = SickLeave {
        child_cnp: "5200101410012".into(),
        ..leave(parent, "09", "2026-08-05", "2026-08-07")
    };
    ledger.save_sick_leave(&user(), None, &care).unwrap();
    let first = ledger
        .save_sick_leave(
            &user(),
            None,
            &leave(part, "01", "2026-08-03", "2026-08-07"),
        )
        .unwrap()
        .id;
    let next = SickLeave {
        initial: Some(first),
        ..from_hospital(leave(part, "01", "2026-08-10", "2026-08-21"))
    };
    ledger.save_sick_leave(&user(), None, &next).unwrap();
    let id = payroll(&mut ledger, "2026-08");
    let xml = written(&ledger, id, "d112-leave-continued");
    assert_eq!(count(&xml, "<asiguratD "), 3, "{xml}");
    assert!(xml.contains("D_3=\"CCMAA\""));
    assert!(xml.contains("D_8=\"5200101410012\""));
}

#[test]
fn two_contracts_of_one_person_are_one_insured_in_section_b() {
    let mut ledger = books();
    let first = Employee {
        daily_hours: 4,
        ..employee("DUBLU", "1", "3000", CNP[0])
    };
    let second = Employee {
        daily_hours: 2,
        main_job: false,
        ..employee("DUBLU", "2", "1500", CNP[0])
    };
    hire(&mut ledger, &first);
    hire(&mut ledger, &second);
    let id = payroll(&mut ledger, "2026-08");
    let xml = written(&ledger, id, "d112-two-contracts");
    assert_eq!(count(&xml, "<asigurat "), 1, "{xml}");
    assert_eq!(count(&xml, "<asiguratB1 "), 2);
    assert_eq!(count(&xml, "<asiguratE3 "), 2);
}

#[test]
fn the_minimum_wage_keeps_a_part_free_and_part_time_has_its_exemptions() {
    let mut ledger = books();
    let minimum = ledger
        .minimum_wage("2026-08".parse().unwrap())
        .unwrap()
        .to_string();
    hire(&mut ledger, &employee("MINIM", "1", &minimum, CNP[0]));
    let student = Employee {
        daily_hours: 4,
        base_is_salary: true,
        ..employee("STUDENT", "2", "1800", CNP[1])
    };
    let student = hire(&mut ledger, &student);
    let pensioner = Employee {
        daily_hours: 2,
        pensioner: true,
        base_is_salary: true,
        ..employee("PENSIONAR", "3", "900", CNP[2])
    };
    hire(&mut ledger, &pensioner);
    let dependants = vec![Dependant {
        name: "COPIL".into(),
        cnp: "5150101010010".into(),
        pupil: true,
        ..Dependant::default()
    }];
    let parent = Employee {
        dependants,
        ..employee("PARINTE", "4", "6200", CNP[3])
    };
    let parent = hire(&mut ledger, &parent);
    let typed: Fields = [(format!("motive:{student}"), "1".to_owned())].into();
    ledger
        .save_declaration_fields(&user(), "112", "", &typed)
        .unwrap();
    let id = ledger
        .create_payroll(&user(), "2026-08".parse().unwrap(), None)
        .unwrap()
        .id;
    let vouchers = LineInput {
        vouchers: lei("600"),
        ..LineInput::default()
    };
    ledger
        .save_payroll_line(&user(), id, parent, &vouchers)
        .unwrap();
    ledger.validate_payroll(&user(), id).unwrap();
    let xml = written(&ledger, id, "d112-exemptions");
    assert!(xml.contains("A_1=\"51\""), "{xml}");
    assert!(xml.contains("motivExc=\"1\""));
    assert!(xml.contains("motivExc=\"4\""));
}

fn other(name: &str, contract: Contract, number: &str, cnp: &str) -> Employee {
    Employee {
        contract,
        // A salary is mandatory for these contracts. Only a day labourer without entries
        // in the register is paid it.
        ..employee(name, number, "100", cnp)
    }
}

#[test]
fn day_labourers_copyright_lease_and_sports_are_declared() {
    for month in ["2026-02", "2026-08"] {
        let mut ledger = books();
        hire(&mut ledger, &employee("SALARIAT", "1", "5000", CNP[0]));
        let day_labourer = hire(
            &mut ledger,
            &other("ZILIER", Contract::DayLabourer, "2", CNP[1]),
        );
        let author = hire(
            &mut ledger,
            &other("AUTOR", Contract::Copyright, "3", CNP[2]),
        );
        let landlord = hire(&mut ledger, &other("ARENDA", Contract::Lease, "4", CNP[3]));
        let player = hire(
            &mut ledger,
            &other("SPORTIV", Contract::Sports, "5", CNP[4]),
        );
        // The employee also signs a copyright contract.
        let writer = hire(
            &mut ledger,
            &other("SALARIAT", Contract::Copyright, "6", CNP[0]),
        );
        let income =
            |employee, date: &str, hours, gross: &str, cas: &str, cass: &str| IncomeRecord {
                employee,
                date: Some(day(&format!("{month}-{date}"))),
                hours,
                gross: lei(gross),
                cas_base: lei(cas),
                cass_base: lei(cass),
                ..IncomeRecord::default()
            };
        for record in [
            income(day_labourer, "09", 8, "300", "0", "0"),
            income(day_labourer, "10", 8, "300", "0", "0"),
            income(author, "15", 0, "10000", "6000", "6000"),
            income(landlord, "15", 0, "3000", "0", "2400"),
            income(player, "15", 0, "4000", "0", "0"),
            income(writer, "20", 0, "2000", "0", "0"),
        ] {
            ledger.save_income_record(&user(), None, &record).unwrap();
        }
        let id = payroll(&mut ledger, month);
        ledger
            .create_income_payroll(&user(), month.parse().unwrap(), None)
            .unwrap();
        let refused = ledger.declaration_112_xml(&company(), id).unwrap_err();
        assert!(refused.to_string().contains("borderoul"), "{refused}");
        // The statement is validated with the payroll of the employees.
        ledger.devalidate_payroll(&user(), id).unwrap();
        ledger.validate_payroll(&user(), id).unwrap();
        let xml = written(&ledger, id, &format!("d112-other-{month}"));
        assert_eq!(count(&xml, "<asigurat "), 5, "{xml}");
        assert_eq!(count(&xml, "<asiguratC "), 4);
        assert!(xml.contains("A_1=\"3\""));
        assert!(xml.contains("casaSn=\"_N\""));
        for obligation in ledger.income_obligations(month.parse().unwrap()).unwrap() {
            let code = format!("A_codOblig=\"{}\"", obligation.code);
            assert!(xml.contains(&code), "{code}");
        }
    }
}

#[test]
fn every_kind_of_certificate_a_whole_month_and_a_difference_for_the_month_before() {
    let mut ledger = books();
    let people: Vec<i64> = [
        ("URGENTA", "06", CNP[0]),
        ("NEOPLAZII", "14", CNP[1]),
        ("RISC", "15", CNP[2]),
        ("IZOLARE", "51", CNP[3]),
        ("ONCOLOGIC", "17", CNP[4]),
        ("CARANTINA", "07", CNP[5]),
    ]
    .into_iter()
    .enumerate()
    .map(|(at, (name, code, cnp))| {
        let number = (at + 1).to_string();
        let id = hire(&mut ledger, &employee(name, &number, "5000", cnp));
        let certificate = SickLeave {
            code: code.into(),
            emergency_code: if code == "06" {
                "12".into()
            } else {
                String::new()
            },
            contagious_code: if code == "51" {
                "24".into()
            } else {
                String::new()
            },
            diagnosis: if code == "15" {
                "RM".into()
            } else {
                "999".into()
            },
            child_cnp: if code == "17" {
                CNP[0].into()
            } else {
                String::new()
            },
            // The whole month of September, so that nothing is worked.
            ..from_hospital(leave(id, code, "2026-09-01", "2026-09-30"))
        };
        ledger.save_sick_leave(&user(), None, &certificate).unwrap();
        id
    })
    .collect();
    assert_eq!(people.len(), 6);
    let id = payroll(&mut ledger, "2026-09");
    let xml = written(&ledger, id, "d112-leave-codes");
    assert_eq!(count(&xml, "<asiguratD "), 6, "{xml}");

    let mut ledger = books();
    let ill = hire(&mut ledger, &employee("BOLNAV", "1", "5000", CNP[0]));
    let first = ledger
        .save_sick_leave(&user(), None, &leave(ill, "01", "2026-07-27", "2026-07-31"))
        .unwrap()
        .id;
    payroll(&mut ledger, "2026-07");
    let next = SickLeave {
        initial: Some(first),
        ..from_hospital(leave(ill, "01", "2026-08-03", "2026-08-14"))
    };
    ledger.save_sick_leave(&user(), None, &next).unwrap();
    let id = payroll(&mut ledger, "2026-08");
    let xml = written(&ledger, id, "d112-leave-difference");
    assert!(xml.contains("Data_CMI=\"27.07.2026\""), "{xml}");
    assert!(!xml.contains("D_20a=\"0\""));
}

#[test]
fn an_employee_who_is_also_a_day_labourer() {
    let mut ledger = books();
    hire(&mut ledger, &employee("AMBELE", "1", "5000", CNP[0]));
    let days = hire(
        &mut ledger,
        &other("AMBELE", Contract::DayLabourer, "2", CNP[0]),
    );
    let record = IncomeRecord {
        employee: days,
        date: Some(day("2026-08-08")),
        hours: 8,
        gross: lei("300"),
        ..IncomeRecord::default()
    };
    ledger.save_income_record(&user(), None, &record).unwrap();
    let statement = ledger
        .create_income_payroll(&user(), "2026-08".parse().unwrap(), None)
        .unwrap()
        .id;
    ledger.validate_income_payroll(&user(), statement).unwrap();
    let id = payroll(&mut ledger, "2026-08");
    let xml = written(&ledger, id, "d112-employee-and-labourer");
    assert_eq!(count(&xml, "<asiguratB1 "), 2, "{xml}");
}

#[test]
fn co_insured_persons_and_the_obligations_of_all_contracts() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &employee("POPESCU", "1", "5000", CNP[0]));
    let typed: Fields = [(
        format!("coinsured:{employee}"),
        format!("S;{};POPESCU;MARIA", CNP[5]),
    )]
    .into();
    ledger
        .save_declaration_fields(&user(), "112", "", &typed)
        .unwrap();
    let day_labourer = hire(
        &mut ledger,
        &other("ZILIER", Contract::DayLabourer, "2", CNP[1]),
    );
    let record = IncomeRecord {
        employee: day_labourer,
        date: Some(day("2026-08-10")),
        hours: 8,
        gross: lei("300"),
        ..IncomeRecord::default()
    };
    ledger.save_income_record(&user(), None, &record).unwrap();
    let statement = ledger
        .create_income_payroll(&user(), "2026-08".parse().unwrap(), None)
        .unwrap()
        .id;
    ledger.validate_income_payroll(&user(), statement).unwrap();
    let id = payroll(&mut ledger, "2026-08");
    let xml = written(&ledger, id, "d112-coinsured");
    assert!(xml.contains("<coAsigurati tip=\"S\""), "{xml}");

    // The screen and the payment orders see the same totals as the file.
    for row in ledger.declaration_112(id).unwrap().rows {
        if row.code != "480" {
            let line = format!("A_codOblig=\"{}\"", row.code);
            let at = xml.find(&line).unwrap();
            let total = format!("A_datorat=\"{}\"", row.amount.bani() / 100);
            assert!(xml[at..at + 200].contains(&total), "{line} {total}");
        }
    }
    let wrong: Fields = [(format!("coinsured:{employee}"), "S;123;A;B".to_owned())].into();
    ledger
        .save_declaration_fields(&user(), "112", "", &wrong)
        .unwrap();
    assert!(ledger.declaration_112_xml(&company(), id).is_err());
}

#[test]
fn a_work_accident_is_declared_apart_from_the_health_fund() {
    let mut ledger = books();
    let worker = hire(&mut ledger, &employee("ACCIDENT", "1", "5000", CNP[0]));
    let certificate = SickLeave {
        percent: Some(80),
        payer: "FAAMBP".into(),
        ..from_hospital(leave(worker, "03", "2026-08-03", "2026-08-14"))
    };
    ledger.save_sick_leave(&user(), None, &certificate).unwrap();
    let id = payroll(&mut ledger, "2026-08");
    let xml = written(&ledger, id, "d112-accident");
    assert!(xml.contains("<angajatorC3 "), "{xml}");
    assert!(!xml.contains("<angajatorC2 "));
    assert!(!xml.contains("<asiguratD "));
    // Ten days, the first three from the employer.
    assert!(xml.contains("B3_4=\"10\""), "{xml}");
    assert!(!xml.contains("B3_10=\"0\""), "{xml}");
}

/// For ANAF's validator: an absence without a suspended contract, whose minimum base is over
/// the one of the days worked, and a certificate that loses no day by its code.
#[test]
fn an_absence_and_a_certificate_of_a_national_programme_are_declared() {
    let mut ledger = signed_books();
    let half = Employee {
        daily_hours: 4,
        ..employee("ABSENT", "1", "2200", CNP[0])
    };
    let absent = hire(&mut ledger, &half);
    let patient = hire(&mut ledger, &employee("PACIENT", "2", "5000", CNP[1]));
    let certificate = from_hospital(leave(patient, "14", "2026-08-03", "2026-08-14"));
    let certificate = SickLeave {
        place: 3,
        ..certificate
    };
    ledger.save_sick_leave(&user(), None, &certificate).unwrap();
    let month = "2026-08".parse().unwrap();
    let id = ledger.create_payroll(&user(), month, None).unwrap().id;
    let typed = LineInput {
        absence_hours: 8,
        ..LineInput::default()
    };
    ledger
        .save_payroll_line(&user(), id, absent, &typed)
        .unwrap();
    ledger.validate_payroll(&user(), id).unwrap();
    let xml = written(&ledger, id, "d112-absence");
    // 4325 - 200, whole although 19 of the 21 days were worked.
    assert!(xml.contains("A_8=\"19\""), "{xml}");
    assert!(xml.contains("A_13P=\"4125\""), "{xml}");
    assert!(xml.contains("D_16=\"10\""), "{xml}");
    assert!(!xml.contains("D_9b="), "{xml}");
}

#[test]
fn the_free_per_diem_is_declared_with_the_month_of_its_payment() {
    let mut ledger = books();
    let traveller = hire(&mut ledger, &employee("DELEGAT", "1", "5000", CNP[0]));
    let trip = libreconta_core::per_diem::NewPerDiem {
        employee: traveller,
        country: libreconta_core::per_diem::HOME.into(),
        currency: String::new(),
        departure: "2026-08-03T08:00".into(),
        arrival: "2026-08-06T08:00".into(),
        rate: None,
        granted: None,
        account: None,
        paid_on: None,
        purpose: "Montaj".into(),
        destination: "Brașov".into(),
    };
    let id = ledger.save_per_diem(&user(), None, &trip).unwrap();
    ledger
        .pay_per_diem(
            &user(),
            id,
            day("2026-08-10"),
            &"5311".parse().unwrap(),
            None,
        )
        .unwrap();
    let paid = ledger.per_diem(id).unwrap().amounts.exempt;
    let run = payroll(&mut ledger, "2026-08");
    let xml = written(&ledger, run, "d112-per-diem");
    let free = format!("E3_62=\"{}\"", (paid.bani() + 50) / 100);
    assert!(xml.contains(&free), "{free}: {xml}");
}

/// Codes 10 (reduced time, paid by the health fund) and 11 (other place of work, paid by
/// the fund of work accidents): the person works, and the pay difference is declared.
#[test]
fn reduced_time_and_another_place_of_work_are_declared() {
    let mut ledger = books();
    let reduced = hire(&mut ledger, &employee("REDUS", "1", "5000", CNP[0]));
    let moved = hire(&mut ledger, &employee("MUTAT", "2", "5000", CNP[1]));
    let certificate = from_hospital(leave(reduced, "10", "2026-07-06", "2026-07-17"));
    let saved = ledger.save_sick_leave(&user(), None, &certificate).unwrap();
    let certificate = SickLeave {
        new_salary: Some(lei("3000")),
        ..from_hospital(leave(moved, "11", "2026-07-06", "2026-07-17"))
    };
    ledger.save_sick_leave(&user(), None, &certificate).unwrap();
    let id = payroll(&mut ledger, "2026-07");
    let refused = ledger.declaration_112_xml(&company(), id).unwrap_err();
    assert!(refused.to_string().contains("avizul medicului expert"));
    let noted = SickLeave {
        expert_note: "A123".into(),
        ..saved
    };
    ledger.devalidate_payroll(&user(), id).unwrap();
    ledger
        .save_sick_leave(&user(), Some(noted.id), &noted)
        .unwrap();
    ledger.refresh_payroll(&user(), id).unwrap();
    ledger.validate_payroll(&user(), id).unwrap();
    let xml = written(&ledger, id, "d112-codes-10-11");
    // 23 working days: 10 with an indemnity and 13 worked, for both.
    assert_eq!(count(&xml, "B4_1=\"13\""), 2, "{xml}");
    for part in ["D_9=\"10\"", "D_13=\"A123\"", "angajatorC3", "asiguratB3"] {
        assert!(xml.contains(part), "{part}: {xml}");
    }
    // A certificate of the work accident fund is not listed in section D.
    assert!(!xml.contains("D_9=\"11\""), "{xml}");
}

/// The amount due of one obligation of declaration 112.
fn obligation(xml: &str, code: &str) -> String {
    let (_, rest) = xml
        .split_once(&format!("A_codOblig=\"{code}\""))
        .unwrap_or(("", ""));
    let (_, rest) = rest.split_once("A_datorat=\"").unwrap_or(("", ""));
    rest.split('"').next().unwrap_or_default().to_owned()
}

/// A contract of 4 hours a day with 5 days of medical leave in March 2026. The minimum
/// base is that of the 17 days worked (3 750 x 17/22 = 2 898), and the payroll books the
/// top-up that the declaration carries: there is one computation.
#[test]
fn part_time_with_medical_leave_books_the_top_up_that_is_declared() {
    let mut ledger = books();
    let part = Employee {
        daily_hours: 4,
        ..employee("PARTIAL", "1", "2500", CNP[1])
    };
    let part = hire(&mut ledger, &part);
    let certificate = from_hospital(leave(part, "01", "2026-03-16", "2026-03-20"));
    ledger.save_sick_leave(&user(), None, &certificate).unwrap();
    let id = payroll(&mut ledger, "2026-03");
    let booked = ledger.payroll_lines(id).unwrap()[0].figures;
    assert_eq!(
        (booked.cas_difference, booked.cass_difference),
        (lei("131"), lei("53"))
    );
    let xml = written(&ledger, id, "d112-part-time-leave");
    assert_eq!(obligation(&xml, "458"), "131");
    assert_eq!(obligation(&xml, "459"), "53");
    assert!(xml.contains("B4_7P=\"2898\""), "{xml}");
}

/// Art. 146 (5^7) e): two part-time contracts of one person are held to the minimum base
/// together. Below it, the first contract carries what is missing, once; a change of one
/// contract computes the other again.
#[test]
fn two_part_time_contracts_of_one_person_owe_the_minimum_once() {
    let mut ledger = books();
    let two_hours = |number: &str| Employee {
        daily_hours: 2,
        ..employee("DUBLU", number, "1000", CNP[0])
    };
    hire(&mut ledger, &two_hours("1"));
    let second = hire(&mut ledger, &two_hours("2"));
    let id = payroll(&mut ledger, "2026-07");
    let differences = |ledger: &Ledger| {
        let lines = ledger.payroll_lines(id).unwrap();
        lines
            .iter()
            .map(|l| (l.figures.cas_difference, l.figures.cass_difference))
            .collect::<Vec<_>>()
    };
    // 4 125 x 25% = 1 031, less 500 paid; 4 125 x 10% = 413, less 200 paid.
    assert_eq!(
        differences(&ledger),
        [(lei("531"), lei("213")), (lei("0"), lei("0"))]
    );
    let xml = written(&ledger, id, "d112-two-part-time");
    assert_eq!(obligation(&xml, "458"), "531");
    assert_eq!(obligation(&xml, "459"), "213");

    ledger.devalidate_payroll(&user(), id).unwrap();
    let raised = LineInput {
        salary: Some(lei("3500")),
        ..LineInput::default()
    };
    ledger
        .save_payroll_line(&user(), id, second, &raised)
        .unwrap();
    assert_eq!(
        differences(&ledger),
        [(lei("0"), lei("0")), (lei("0"), lei("0"))]
    );
    ledger.validate_payroll(&user(), id).unwrap();
}

/// OUG 158/2005 art. 10 (4) a): the base in D_17 and D_18 counts the leave of June with its
/// allowance. D_3, D_4 and `Data_CMI` name a certificate that another employer paid.
#[test]
fn a_base_with_earlier_leave_and_a_certificate_of_another_employer_are_declared() {
    let mut ledger = books();
    let ill = hire(&mut ledger, &employee("BOLNAV", "1", "5000", CNP[0]));
    let moved = hire(&mut ledger, &employee("MUTAT", "2", "6000", CNP[1]));
    let june = leave(ill, "01", "2026-06-08", "2026-06-12");
    ledger.save_sick_leave(&user(), None, &june).unwrap();
    for month in [
        "2026-01", "2026-02", "2026-03", "2026-04", "2026-05", "2026-06",
    ] {
        payroll(&mut ledger, month);
    }
    let later = SickLeave {
        number: "0000002".into(),
        base_days: None,
        base_income: None,
        ..leave(ill, "01", "2026-07-06", "2026-07-10")
    };
    ledger.save_sick_leave(&user(), None, &later).unwrap();
    let continued = SickLeave {
        number: "0000003".into(),
        initial_series: "CCMAB".into(),
        initial_number: "0000001".into(),
        initial_from: Some("2026-06-29".parse().unwrap()),
        ..leave(moved, "01", "2026-07-06", "2026-07-10")
    };
    ledger.save_sick_leave(&user(), None, &continued).unwrap();
    let id = payroll(&mut ledger, "2026-07");
    let paid = ledger.payroll_sick(id).unwrap();
    let own = paid.iter().find(|p| p.employee == ill).unwrap();
    assert_eq!(own.base_days, 121);
    let xml = written(&ledger, id, "d112-base-with-leave");
    assert!(xml.contains(r#"D_18="121""#), "{xml}");
    assert!(
        xml.contains(r#"D_3="CCMAB" D_4="0000001" Data_CMI="29.06.2026""#),
        "{xml}"
    );
}
