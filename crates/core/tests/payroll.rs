#![allow(clippy::unwrap_used)]

mod common;

use common::payroll::{february_payroll, hire, popescu};
use common::{books, day, entries, lei, sym, user};
use libreconta_core::Error;
use libreconta_core::employee::{
    Bonus, Dependant, Employee, Leave, LeaveKind, Retention, RetentionBase, RetentionSource,
    SalaryKind,
};
use libreconta_core::hr::RaiseBy;
use libreconta_core::ledger::{Actor, Ledger, NewEntry};
use libreconta_core::master::List;
use libreconta_core::money::Money;
use libreconta_core::payroll::{
    DuePayment, Figures, ItemRequest, LineInput, PayrollPayment, Simulation,
};
use libreconta_core::payroll_setup::MinimumWage;
use libreconta_core::period::Month;
use libreconta_core::sick::SickLeave;

fn month(text: &str) -> Month {
    text.parse().unwrap()
}

fn figures(ledger: &Ledger, payroll: i64) -> Figures {
    ledger.payroll_lines(payroll).unwrap()[0].figures
}

fn pay(ledger: &mut Ledger, payroll: i64, account: &str, amount: &str) -> Result<(), Error> {
    ledger.pay_payroll(
        &user(),
        payroll,
        &PayrollPayment {
            date: day("2026-03-01"),
            lines: vec![DuePayment {
                account: sym(account),
                treasury: sym("5121"),
                amount: lei(amount),
            }],
        },
    )
}

fn retention(employee: i64) -> Retention {
    Retention {
        id: 0,
        employee,
        name: "Pensie".into(),
        from: day("2026-02-01"),
        to: None,
        percent: Default::default(),
        applied: RetentionBase::Salary,
        amount: lei("100"),
        source: RetentionSource::Net,
        account: None,
        total: lei("0"),
    }
}

#[test]
fn an_employee_needs_a_county_and_a_contract_number_of_its_own() {
    let mut ledger = books();
    let employee = popescu("5000");
    let refused = ledger.save_employee(&user(), " ", None, &employee);
    assert!(
        refused
            .unwrap_err()
            .to_string()
            .starts_with("Completați județul")
    );
    let saved = ledger
        .save_employee(&user(), "CLUJ", None, &employee)
        .unwrap();
    assert_eq!(saved.code, "000001");
    assert_eq!(saved.health_house, "CLUJ");

    let mut second = Employee {
        first_name: "ANA".into(),
        ..employee.clone()
    };
    let same = ledger.save_employee(&user(), "CLUJ", None, &second);
    assert_eq!(
        same.unwrap_err().to_string(),
        "Numărul de contract există deja"
    );
    second.contract_number = " ".into();
    assert!(matches!(
        ledger.save_employee(&user(), "CLUJ", None, &second),
        Err(Error::MissingField("Nr. contract"))
    ));
    second.contract_number = "2".into();
    second.account_542 = true;
    let second = ledger
        .save_employee(&user(), "CLUJ", None, &second)
        .unwrap();
    assert_eq!(second.code, "000002");
    assert_eq!(
        ledger.account(&sym("542.000002")).unwrap().name,
        "POPESCU ANA"
    );
}

#[test]
fn payroll_entries_are_locked_and_go_with_the_devalidation() {
    let (mut ledger, id) = february_payroll(&popescu("5000"));
    let made = ledger.validate_payroll(&user(), id).unwrap();
    let change = NewEntry {
        date: day("2026-02-28"),
        document: "1".into(),
        debit: sym("641"),
        credit: sym("421"),
        amount: lei("1"),
        explanation: String::new(),
        kind: String::new(),
    };
    assert!(matches!(
        ledger.update_entry(&user(), made[0].id, &change),
        Err(Error::PayrollEntry(1))
    ));
    assert!(matches!(
        ledger.delete_entry(&user(), made[1].id),
        Err(Error::PayrollEntry(1))
    ));
    assert!(matches!(
        ledger.save_payroll_line(&user(), id, 1, &LineInput::default()),
        Err(Error::Validated(_))
    ));
    assert!(ledger.delete_payroll(&user(), id).is_err());
    assert!(matches!(
        ledger.delete_employee(&user(), 1),
        Err(Error::InUse(_))
    ));

    ledger.devalidate_payroll(&user(), id).unwrap();
    assert!(entries(&ledger).is_empty());
    ledger.delete_payroll(&user(), id).unwrap();
    ledger.delete_employee(&user(), 1).unwrap();
}

#[test]
fn payments_fill_what_is_paid_and_hold_the_payroll() {
    let (mut ledger, id) = february_payroll(&popescu("5000"));
    ledger.validate_payroll(&user(), id).unwrap();
    assert!(matches!(
        pay(&mut ledger, id, "421", "2967.01"),
        Err(Error::PaymentAmount(_))
    ));
    assert!(matches!(
        ledger.pay_payroll(
            &user(),
            id,
            &PayrollPayment {
                date: day("2026-03-01"),
                lines: vec![DuePayment {
                    account: sym("444"),
                    treasury: sym("401"),
                    amount: lei("1"),
                }],
            }
        ),
        Err(Error::NotTreasury(_))
    ));
    pay(&mut ledger, id, "421", "1000").unwrap();
    let net = &ledger.payroll_due(id, None).unwrap().lines[0];
    assert_eq!(
        (net.paid, net.total, net.balance),
        (lei("1000"), lei("2967"), lei("1967"))
    );
    let paid = ledger
        .entries(day("2026-03-01"), day("2026-03-01"))
        .unwrap();
    assert_eq!(paid[0].document, "PS1 2/2026");
    assert_eq!(paid[0].explanation, "Plată - Cheltuieli cu salariile");
    assert_eq!(paid[0].kind, "Banca");

    assert!(ledger.devalidate_payroll(&user(), id).is_err());
    ledger.delete_cash_line(&user(), paid[0].id).unwrap();
    ledger.devalidate_payroll(&user(), id).unwrap();
}

#[test]
fn the_minimum_wage_of_the_month_counts() {
    let mut ledger = books();
    hire(&mut ledger, &popescu("4325"));
    let june = ledger
        .create_payroll(&user(), month("2026-06"), None)
        .unwrap();
    let july = ledger
        .create_payroll(&user(), month("2026-07"), None)
        .unwrap();
    assert_eq!(june.minimum_wage, lei("4050"));
    assert_eq!(july.minimum_wage, lei("4325"));
    assert_eq!(july.number, 2);
    assert_eq!(july.payment_date, day("2026-08-01"));
    // June: 275 above the minimum, six steps, 17% of 4050. July: 20% of 4325.
    assert_eq!(figures(&ledger, june.id).deduction, lei("689"));
    assert_eq!(figures(&ledger, july.id).deduction, lei("865"));

    let next = MinimumWage {
        month: month("2027-01"),
        amount: lei("4600"),
        source: "HG de probă".into(),
    };
    ledger.save_minimum_wage(&user(), &next).unwrap();
    assert_eq!(ledger.minimum_wage(month("2027-05")).unwrap(), lei("4600"));
    assert!(
        ledger
            .create_payroll(&user(), month("2024-12"), None)
            .is_err()
    );
    assert!(
        ledger
            .create_payroll(&user(), month("2026-07"), None)
            .is_err()
    );
}

#[test]
fn dependants_and_youth_raise_the_deduction() {
    let child = |pupil: bool, cnp: &str, to: Option<&str>| Dependant {
        name: "COPIL".into(),
        cnp: cnp.into(),
        to: to.map(day),
        pupil,
        ..Dependant::default()
    };
    let employee = Employee {
        // Born on 1 March 2000, so 25 in February 2026.
        cnp: "5000301010010".into(),
        dependants: vec![
            child(true, "5150101010010", None),
            // Over 18: still a dependant, but not a pupil any more.
            child(true, "5050101010015", None),
            // Gone before the month.
            child(true, "", Some("2026-01-31")),
        ],
        ..popescu("4050")
    };
    let (mut ledger, id) = february_payroll(&employee);
    // The figures are without `Venituri fără contribuții`, so it is taken off the line.
    let line = ledger.payroll_lines(id).unwrap()[0].clone();
    let without = LineInput {
        no_tax_free: true,
        ..line.input
    };
    ledger
        .save_payroll_line(&user(), id, line.employee, &without)
        .unwrap();
    // 30% of 4050 for two, 15% for the age, 100 for the pupil.
    assert_eq!(figures(&ledger, id).deduction, lei("1923"));
    assert_eq!(figures(&ledger, id).tax, lei("71"));
}

// February 2026: the floor is 4 050 - 300 (OPANAF 605/2026 and the D112 structure).
#[test]
fn part_time_pays_the_contributions_of_the_minimum_wage() {
    let employee = Employee {
        daily_hours: 4,
        ..popescu("2000")
    };
    let (mut ledger, id) = february_payroll(&employee);
    let f = figures(&ledger, id);
    assert_eq!((f.hours, f.cas, f.cass), (80, lei("500"), lei("200")));
    assert_eq!(
        (f.cas_difference, f.cass_difference),
        (lei("438"), lei("175"))
    );
    ledger.validate_payroll(&user(), id).unwrap();
    let booked = entries(&ledger);
    assert!(
        booked.contains(&"6458=4315 438.00".to_owned()),
        "{booked:?}"
    );
    assert!(
        booked.contains(&"6458=4316 175.00".to_owned()),
        "{booked:?}"
    );
    let declared = ledger.declaration_112(id).unwrap();
    let amounts: Vec<(u32, &str, String)> = declared
        .rows
        .iter()
        .map(|r| (r.position, r.code, r.amount.to_string()))
        .collect();
    let row = |position, code, amount: &str| (position, code, amount.to_owned());
    assert_eq!(
        amounts,
        [
            row(1, "602", "49.00"),
            row(2, "412", "500.00"),
            row(7, "432", "200.00"),
            row(46, "480", "45.00"),
            // D112 declares what the employer adds on rows of its own.
            row(60, "458", "438.00"),
            row(61, "459", "175.00"),
        ]
    );
    assert_eq!(declared.due, day("2026-03-25"));

    // Art. 146 (5^7) d): old-age pensioners only, which the second flag says.
    for (base_is_salary, difference) in [(false, "438"), (true, "0")] {
        let retired = Employee {
            pensioner: true,
            base_is_salary,
            ..employee.clone()
        };
        let (ledger, id) = february_payroll(&retired);
        assert_eq!(figures(&ledger, id).cas_difference, lei(difference));
    }
}

/// Art. 146 (5^6) Cod fiscal: the minimum base follows the days of the active contract. An
/// absence without a suspension leaves it whole; unpaid leave does not.
#[test]
fn an_absence_without_a_suspended_contract_keeps_the_minimum_base() {
    let employee = Employee {
        daily_hours: 4,
        ..popescu("2000")
    };
    let (mut ledger, id) = february_payroll(&employee);
    let who = ledger.payroll_lines(id).unwrap()[0].employee;
    for (absence_hours, unpaid_hours, cas, cass) in [(8, 0, "488", "195"), (0, 8, "394", "158")] {
        let typed = LineInput {
            absence_hours,
            unpaid_hours,
            ..LineInput::default()
        };
        ledger.save_payroll_line(&user(), id, who, &typed).unwrap();
        let f = figures(&ledger, id);
        assert_eq!(
            (f.gross, f.cas, f.cass),
            (lei("1800"), lei("450"), lei("180"))
        );
        assert_eq!((f.cas_difference, f.cass_difference), (lei(cas), lei(cass)));
    }
}

/// Codul muncii art. 164 (2) and 169: what is asked about before it is saved or validated.
#[test]
fn low_salaries_and_large_retentions_are_asked_about() {
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let asked = |error: Error| match error {
        Error::Confirm(question) => question.to_string(),
        other => panic!("{other:?}"),
    };
    let mut ledger = books();
    let half = Employee {
        daily_hours: 4,
        ..popescu("2000")
    };
    let low = ledger.save_employee(&careful, "CLUJ", None, &half);
    assert!(asked(low.unwrap_err()).contains("salariul minim pentru 4 ore"));
    // The minimum wage of January 2026, the month of the books: 4050 lei, half of it 2025.
    let enough = Employee {
        salary: lei("2025"),
        ..half
    };
    ledger
        .save_employee(&careful, "CLUJ", None, &enough)
        .unwrap();

    let (mut ledger, id) = february_payroll(&popescu("5000"));
    let employee = ledger.payroll_lines(id).unwrap()[0].employee;
    let held = |source, amount: &str| Retention {
        id: 0,
        employee,
        name: "Poprire".into(),
        from: day("2026-01-01"),
        to: None,
        percent: "0".parse().unwrap(),
        applied: RetentionBase::Salary,
        amount: lei(amount),
        source,
        account: None,
        total: lei("0"),
    };
    let gross = ledger.save_retention(&careful, None, &held(RetentionSource::Gross, "500"));
    assert!(asked(gross.unwrap_err()).contains("salariul net"));
    // The net salary is 2967 lei.
    for (amount, over) in [("1483", false), ("1484", true)] {
        let kept = ledger
            .save_retention(&careful, None, &held(RetentionSource::Net, amount))
            .unwrap();
        ledger.refresh_payroll(&user(), id).unwrap();
        match ledger.validate_payroll(&careful, id) {
            Err(error) => {
                assert!(over);
                assert!(asked(error).contains("jumătate din salariul net"));
            }
            Ok(_) => {
                assert!(!over);
                ledger.devalidate_payroll(&user(), id).unwrap();
            }
        }
        ledger.delete_retention(&user(), kept.id).unwrap();
    }
}

#[test]
fn leave_absence_and_hiring_in_the_month() {
    let mut ledger = books();
    let id = hire(&mut ledger, &popescu("4000"));
    let leave = |kind, from: &str, to: &str| Leave {
        id: 0,
        employee: id,
        kind,
        from: day(from),
        to: day(to),
        note: String::new(),
    };
    // Five working days of annual leave and two without pay.
    ledger
        .save_leave(
            &user(),
            None,
            &leave(LeaveKind::Annual, "2026-02-02", "2026-02-06"),
        )
        .unwrap();
    ledger
        .save_leave(
            &user(),
            None,
            &leave(LeaveKind::Unpaid, "2026-02-09", "2026-02-10"),
        )
        .unwrap();
    assert!(
        ledger
            .save_leave(
                &user(),
                None,
                &leave(LeaveKind::Unpaid, "2026-02-06", "2026-02-06")
            )
            .is_err()
    );
    let payroll = ledger
        .create_payroll(&user(), month("2026-02"), None)
        .unwrap()
        .id;
    let f = figures(&ledger, payroll);
    assert_eq!((f.hours, f.leave_hours), (104, 40));
    assert_eq!(
        (f.salary_worked, f.leave_pay, f.gross),
        (lei("2600"), lei("1000"), lei("3600"))
    );

    let typed = LineInput {
        absence_hours: 8,
        ..LineInput::default()
    };
    ledger
        .save_payroll_line(&user(), payroll, id, &typed)
        .unwrap();
    assert_eq!(figures(&ledger, payroll).salary_worked, lei("2400"));
    // Actualizare date keeps what was typed for the month.
    ledger.refresh_payroll(&user(), payroll).unwrap();
    assert_eq!(figures(&ledger, payroll).salary_worked, lei("2400"));
    let too_much = LineInput {
        absence_hours: 200,
        ..LineInput::default()
    };
    assert!(
        ledger
            .save_payroll_line(&user(), payroll, id, &too_much)
            .is_err()
    );

    let status = &ledger.leave_status(2026).unwrap()[0];
    assert_eq!(status.months[1], 5);
    assert_eq!(status.taken, 5);
    // As the reference program: 20 days for 232 of the 250 working days of the year give 19.
    assert_eq!(status.entitled, 19);
    assert_eq!((status.worked, status.year_days), (232, 250));

    let late = Employee {
        hired: Some(day("2026-02-16")),
        contract_number: "2".into(),
        ..popescu("4000")
    };
    hire(&mut ledger, &late);
    ledger.refresh_payroll(&user(), payroll).unwrap();
    let half = ledger.payroll_lines(payroll).unwrap()[1].figures;
    assert_eq!((half.hours, half.gross), (80, lei("2000")));
}

#[test]
fn leave_pay_is_not_below_the_average_of_earlier_months() {
    let mut ledger = books();
    let id = hire(&mut ledger, &popescu("5000"));
    let february = ledger
        .create_payroll(&user(), month("2026-02"), None)
        .unwrap()
        .id;
    ledger.validate_payroll(&user(), february).unwrap();
    let mut lower = ledger.employee(id).unwrap();
    lower.salary = lei("4400");
    ledger
        .save_employee(&user(), "CLUJ", Some(id), &lower)
        .unwrap();
    let off = Leave {
        id: 0,
        employee: id,
        kind: LeaveKind::Annual,
        from: day("2026-03-02"),
        to: day("2026-03-06"),
        note: String::new(),
    };
    ledger.save_leave(&user(), None, &off).unwrap();
    let march = ledger
        .create_payroll(&user(), month("2026-03"), None)
        .unwrap()
        .id;
    // February paid 5000 for 160 hours, so 40 hours of leave are 1250.
    assert_eq!(figures(&ledger, march).leave_pay, lei("1250"));
    let report = ledger
        .employee_months(id, month("2026-02"), month("2026-03"))
        .unwrap();
    assert_eq!(report.len(), 2);
    assert_eq!(report[0].figures.gross, lei("5000"));
}

#[test]
fn bonuses_overtime_and_other_items() {
    let mut ledger = books();
    let seniority = ledger
        .save_bonus(
            &user(),
            None,
            &Bonus {
                id: 0,
                name: "Spor vechime".into(),
                percent: "5".parse().unwrap(),
                ..Bonus::default()
            },
        )
        .unwrap();
    let employee = Employee {
        bonuses: vec![seniority.id],
        ..popescu("4800")
    };
    let id = hire(&mut ledger, &employee);
    let payroll = ledger
        .create_payroll(&user(), month("2026-02"), None)
        .unwrap()
        .id;
    // The amounts of this test take overtime on the salary alone, not the preset base
    // with the permanent bonuses.
    let mut settings = ledger.payroll_settings().unwrap();
    settings.bases = None;
    ledger.save_payroll_settings(&user(), &settings).unwrap();
    let mut typed = LineInput {
        overtime_1: 4,
        night_hours: 8,
        ..LineInput::default()
    };
    // Venituri fără contribuții: only the tax is due.
    typed.items[1] = lei("300");
    ledger
        .save_payroll_line(&user(), payroll, id, &typed)
        .unwrap();
    let f = figures(&ledger, payroll);
    // 30 lei an hour: 4 hours at 175% are 210, 8 night hours at 25% are 60.
    assert_eq!(
        (f.permanent, f.extras, f.gross),
        (lei("240"), lei("570"), lei("5610"))
    );
    assert_eq!((f.cas, f.cass), (lei("1328"), lei("531")));
    assert_eq!(f.net_income, lei("3751"));
    assert_eq!(ledger.payroll(payroll).unwrap().cam, lei("119"));
    assert!(matches!(
        ledger.delete_bonus(&user(), seniority.id),
        Err(Error::InUse(_))
    ));
}

#[test]
fn meal_vouchers_pay_cass_and_tax_only() {
    let (mut ledger, id) = february_payroll(&popescu("5000"));
    let typed = LineInput {
        vouchers: lei("800"),
        ..LineInput::default()
    };
    ledger.save_payroll_line(&user(), id, 1, &typed).unwrap();
    let f = figures(&ledger, id);
    assert_eq!(
        (f.gross, f.cas, f.cass),
        (lei("5000"), lei("1250"), lei("580"))
    );
    // Gross with vouchers is 5800: 2.5% of 4050 is deducted.
    assert_eq!((f.deduction, f.tax), (lei("101"), lei("387")));
    assert_eq!(f.rest, lei("2783"));
}

#[test]
fn retentions_and_advance() {
    let mut ledger = books();
    let employee = Employee {
        advance: lei("1000"),
        ..popescu("5000")
    };
    let id = hire(&mut ledger, &employee);
    let fixed = Retention {
        total: lei("150"),
        ..retention(id)
    };
    let base_only = Retention {
        name: "Sindicat".into(),
        amount: lei("200"),
        source: RetentionSource::BaseOnly,
        ..retention(id)
    };
    let of_net = Retention {
        name: "Poprire".into(),
        amount: lei("0"),
        percent: "10".parse().unwrap(),
        applied: RetentionBase::Net,
        ..retention(id)
    };
    for r in [&fixed, &base_only, &of_net] {
        ledger.save_retention(&user(), None, r).unwrap();
    }
    let payroll = ledger
        .create_payroll(&user(), month("2026-02"), None)
        .unwrap()
        .id;
    let f = figures(&ledger, payroll);
    assert_eq!(
        (f.retained_base, f.base, f.tax),
        (lei("200"), lei("2625"), lei("263"))
    );
    // 100 fixed and 10% of the net 2987.
    assert_eq!(f.retained, lei("399"));
    assert_eq!((f.advance, f.rest), (lei("1000"), lei("1588")));
    ledger.validate_payroll(&user(), payroll).unwrap();
    let booked = entries(&ledger);
    assert!(booked.contains(&"421=425 1000.00".to_owned()), "{booked:?}");
    assert!(booked.contains(&"421=427 399.00".to_owned()), "{booked:?}");
    let due = ledger.payroll_due(payroll, None).unwrap();
    let owed: Vec<String> = due
        .lines
        .iter()
        .map(|d| format!("{} {}", d.account, d.total))
        .collect();
    assert_eq!(
        owed,
        [
            "421 1588.00",
            "444 263.00",
            "4315 1250.00",
            "4316 500.00",
            "427 399.00",
            "436 113.00"
        ]
    );
    assert!(matches!(
        ledger.delete_account(&user(), &sym("427")),
        Err(Error::AccountInUse(_) | Error::InUse(_))
    ));
    // In March only 50 of the fixed total of 150 is left, with 299 of the net.
    let march = ledger
        .create_payroll(&user(), month("2026-03"), None)
        .unwrap()
        .id;
    assert_eq!(figures(&ledger, march).retained, lei("349"));
}

#[test]
fn a_negative_rest_stops_the_validation() {
    let (mut ledger, id) = february_payroll(&popescu("5000"));
    let typed = LineInput {
        advance: Some(lei("4000")),
        ..LineInput::default()
    };
    ledger.save_payroll_line(&user(), id, 1, &typed).unwrap();
    assert!(matches!(
        ledger.validate_payroll(&user(), id),
        Err(Error::Report(_))
    ));
    assert!(entries(&ledger).is_empty());
}

#[test]
fn simulation_from_gross_and_from_net() {
    let ledger = books();
    let ask = |gross: Option<&str>, net: Option<&str>| {
        ledger
            .simulate_salary(&Simulation {
                month: month("2026-02"),
                employee: None,
                deduction: true,
                persons: Some(0),
                gross: gross.map(lei),
                net: net.map(lei),
            })
            .unwrap()
    };
    assert_eq!(ask(Some("5000"), None).net, lei("2967"));
    let back = ask(None, Some("2967"));
    assert!(back.net >= lei("2967"));
    assert!(back.gross <= lei("5000"));
}

/// The hours of absence of a short norm make whole days of that norm, not of 8 hours.
#[test]
fn absence_hours_of_a_four_hour_norm_are_counted_in_days_of_four_hours() {
    let employee = Employee {
        daily_hours: 4,
        ..popescu("2500")
    };
    let (mut ledger, payroll) = february_payroll(&employee);
    let full = figures(&ledger, payroll).insured_days;
    let who = ledger.payroll_lines(payroll).unwrap()[0].employee;
    let absent = LineInput {
        unpaid_hours: 16,
        ..LineInput::default()
    };
    ledger
        .save_payroll_line(&user(), payroll, who, &absent)
        .unwrap();
    assert_eq!(figures(&ledger, payroll).insured_days, full - 4);
}

#[test]
fn a_payroll_keeps_the_salary_it_was_made_with() {
    // As the reference program: `Salariu brut` changed from 5 500 to 6 000 leaves the payroll at 5 500,
    // also after `Actualizare date`. A payroll made after the change takes 6 000.
    let (mut ledger, id) = february_payroll(&popescu("5500"));
    let employee = ledger.employees().unwrap().remove(0);
    let raised = Employee {
        salary: lei("6000"),
        ..employee.clone()
    };
    ledger
        .save_employee(&user(), "CLUJ", Some(employee.id), &raised)
        .unwrap();
    ledger.refresh_payroll(&user(), id).unwrap();
    assert_eq!(figures(&ledger, id).salary, lei("5500"));
    // A salary typed on the line holds. Emptied, the line takes that of the employee.
    for (typed, salary) in [(Some("7000"), "7000"), (None, "6000")] {
        let input = LineInput {
            salary: typed.map(lei),
            ..LineInput::default()
        };
        ledger
            .save_payroll_line(&user(), id, employee.id, &input)
            .unwrap();
        ledger.refresh_payroll(&user(), id).unwrap();
        assert_eq!(figures(&ledger, id).salary, lei(salary));
    }
    ledger.delete_payroll(&user(), id).unwrap();
    let again = ledger
        .create_payroll(&user(), month("2026-02"), None)
        .unwrap()
        .id;
    assert_eq!(figures(&ledger, again).salary, lei("6000"));
    // A later change does not stop the validation of what was computed.
    ledger
        .save_employee(&user(), "CLUJ", Some(employee.id), &employee)
        .unwrap();
    ledger.validate_payroll(&user(), again).unwrap();
}

#[test]
fn a_raise_to_the_minimum_wage_follows_the_norm() {
    // 4 325 lei from July 2026, and half of it in whole lei for four hours.
    let mut ledger = books();
    hire(&mut ledger, &popescu("4050"));
    let part = Employee {
        first_name: "ANA".into(),
        daily_hours: 4,
        contract_number: "2".into(),
        ..popescu("2025")
    };
    hire(&mut ledger, &part);
    let above = Employee {
        first_name: "DAN".into(),
        contract_number: "3".into(),
        ..popescu("9000")
    };
    hire(&mut ledger, &above);
    let proposed = ledger
        .raise_proposal(RaiseBy::Minimum, Money::ZERO, day("2026-07-01"))
        .unwrap();
    let salaries: Vec<Money> = proposed.iter().map(|l| l.new_salary).collect();
    assert_eq!(salaries, [lei("4325"), lei("2163"), lei("9000")]);
}

#[test]
fn a_typed_employee_needs_a_cnp_and_is_asked_about_a_second_contract() {
    let mut ledger = books();
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    for cnp in ["", "1960101410018"] {
        let employee = Employee {
            cnp: cnp.into(),
            ..popescu("5000")
        };
        let refused = ledger.confirm_employee(&user(), None, &employee);
        assert_eq!(refused.unwrap_err().to_string(), "CNP-ul nu este corect");
    }
    let known = Employee {
        cnp: "1960101410019".into(),
        ..popescu("5000")
    };
    ledger.confirm_employee(&careful, None, &known).unwrap();
    let id = hire(&mut ledger, &known);
    ledger.confirm_employee(&careful, Some(id), &known).unwrap();
    let asked = ledger.confirm_employee(&careful, None, &known);
    assert!(
        matches!(&asked, Err(Error::Confirm(text)) if text.contains("la codul 000001")),
        "{asked:?}"
    );
    // A typed code is kept, as the reference program keeps it.
    let second = Employee {
        code: "000009".into(),
        contract_number: "2".into(),
        ..known
    };
    let saved = ledger
        .save_employee(&user(), "CLUJ", None, &second)
        .unwrap();
    assert_eq!(saved.code, "000009");
    assert_eq!(
        ledger.next_code(List::Employees).unwrap(),
        "000010",
        "the next one follows the highest"
    );
}

#[test]
fn a_percentage_is_of_the_salary_for_the_time_worked() {
    // As the reference program: 10% of `Depășiri de plan` for 136 of 160 hours of 4 050 lei is 344.
    let (mut ledger, id) = february_payroll(&popescu("4050"));
    let employee = ledger.employees().unwrap().remove(0).id;
    let absent = LineInput {
        absence_hours: 24,
        ..LineInput::default()
    };
    ledger
        .save_payroll_line(&user(), id, employee, &absent)
        .unwrap();
    let tenth = ItemRequest {
        item: 2,
        kind: None,
        percent: Some("10".parse().unwrap()),
        net: None,
    };
    let value = ledger.pay_item_value(id, employee, &tenth).unwrap();
    assert_eq!(figures(&ledger, id).salary_worked, lei("3443"));
    assert_eq!(value, lei("344"));
}

#[test]
fn severance_without_a_last_day_is_asked_about() {
    let (mut ledger, id) = february_payroll(&popescu("5000"));
    let employee = ledger.employees().unwrap().remove(0).id;
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let severance = LineInput {
        severance: lei("1000"),
        ..LineInput::default()
    };
    let asked = ledger.save_payroll_line(&careful, id, employee, &severance);
    assert!(
        matches!(&asked, Err(Error::Confirm(text)) if text.contains("ultima zi")),
        "{asked:?}"
    );
}

#[test]
fn a_long_certificate_of_the_family_doctor_is_asked_about_and_the_fund_keeps_its_codes() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &popescu("5000"));
    let certificate = |code: &str, to: &str, payer: &str| SickLeave {
        employee,
        series: "AB".into(),
        number: "1".into(),
        granted: Some(day("2026-03-02")),
        code: code.into(),
        diagnosis: "999".into(),
        place: 1,
        from: Some(day("2026-03-02")),
        to: Some(day(to)),
        base_days: Some(120),
        base_income: Some(lei("24000")),
        child_cnp: "5150101010010".into(),
        payer: payer.into(),
        ..SickLeave::default()
    };
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let long = ledger.save_sick_leave(&careful, None, &certificate("01", "2026-03-13", ""));
    assert!(
        matches!(&long, Err(Error::Confirm(text)) if text.contains("10 zile")),
        "{long:?}"
    );
    let employer = ledger.save_sick_leave(&user(), None, &certificate("09", "2026-03-06", "FS"));
    assert_eq!(
        employer.unwrap_err().to_string(),
        "Indemnizația acestui cod se suportă numai din FNUASS"
    );
}

#[test]
fn a_bonus_on_the_salary_stays_whole_on_technical_unemployment() {
    // The reference program, March 2026: 5 000 lei with a bonus of 10% and three days of technical
    // unemployment give 4 318 for the time worked, 500 of bonus and 511: 5 329 in all.
    let mut ledger = books();
    let bonus = ledger
        .save_bonus(
            &user(),
            None,
            &Bonus {
                id: 0,
                name: "Vechime".into(),
                percent: "10".parse().unwrap(),
                ..Bonus::default()
            },
        )
        .unwrap()
        .id;
    let employee = Employee {
        bonuses: vec![bonus],
        ..popescu("5000")
    };
    let id = hire(&mut ledger, &employee);
    let idle = Leave {
        id: 0,
        employee: id,
        kind: LeaveKind::Technical,
        from: day("2026-03-16"),
        to: day("2026-03-18"),
        note: String::new(),
    };
    ledger.save_leave(&user(), None, &idle).unwrap();
    let march = ledger
        .create_payroll(&user(), month("2026-03"), None)
        .unwrap()
        .id;
    let line = figures(&ledger, march);
    assert_eq!(
        (line.salary_worked, line.permanent, line.technical_pay),
        (lei("4318"), lei("500"), lei("511"))
    );
    assert_eq!(line.gross, lei("5329"));
}

#[test]
fn an_hourly_bonus_is_of_the_contract_salary() {
    // The reference program: 160 hours at 30 lei give 4 800; 10% on `Salariu brut` 5 000 gives 500.
    let mut ledger = books();
    let bonus = Bonus {
        id: 0,
        name: "Vechime".into(),
        percent: "10".parse().unwrap(),
        ..Bonus::default()
    };
    let bonus = ledger.save_bonus(&user(), None, &bonus).unwrap().id;
    let employee = Employee {
        bonuses: vec![bonus],
        salary_kind: SalaryKind::Hourly,
        hourly: lei("30"),
        ..popescu("5000")
    };
    hire(&mut ledger, &employee);
    let id = ledger
        .create_payroll(&user(), month("2026-02"), None)
        .unwrap()
        .id;
    let line = figures(&ledger, id);
    assert_eq!(
        (line.salary_worked, line.permanent),
        (lei("4800"), lei("500"))
    );
}
