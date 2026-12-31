//! Medical leave, the other leave kinds, the tax-free part of the minimum wage and the
//! pay items given as a percentage or a net value. The figures are computed by hand from
//! the rules in `data/sick-leave.tsv` and `data/payroll-rules.tsv`.
#![allow(clippy::unwrap_used)]

mod common;

use common::payroll::{hire, popescu};
use common::{books, day, entries, lei, user};
use libreconta_core::Error;
use libreconta_core::employee::{Employee, Leave, LeaveKind};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::payroll::{Figures, ItemRequest, LineInput};
use libreconta_core::sick::SickLeave;

fn worker(salary: &str) -> Employee {
    Employee {
        hired: Some(day("2025-01-01")),
        ..popescu(salary)
    }
}

fn payroll(ledger: &mut Ledger, month: &str) -> i64 {
    ledger
        .create_payroll(&user(), month.parse().unwrap(), None)
        .unwrap()
        .id
}

fn figures(ledger: &Ledger, payroll: i64) -> Figures {
    ledger.payroll_lines(payroll).unwrap()[0].figures
}

/// An ordinary illness with a typed base of 24 300 lei in 121 days.
fn illness(employee: i64, from: &str, to: &str) -> SickLeave {
    SickLeave {
        employee,
        series: "CCMAA".into(),
        number: from.into(),
        granted: Some(day(from)),
        code: "01".into(),
        diagnosis: "999".into(),
        place: 1,
        from: Some(day(from)),
        to: Some(day(to)),
        base_days: Some(121),
        base_income: Some(lei("24300")),
        ..SickLeave::default()
    }
}

fn record(ledger: &mut Ledger, leave: &SickLeave) -> i64 {
    ledger.save_sick_leave(&user(), None, leave).unwrap().id
}

#[test]
fn employer_and_fund_split_after_the_unpaid_first_day() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &worker("5000"));
    // Monday 2 to Friday 13 March: 12 days of incapacity, so 65%.
    record(&mut ledger, &illness(employee, "2026-03-02", "2026-03-13"));
    let id = payroll(&mut ledger, "2026-03");

    let paid = &ledger.payroll_sick(id).unwrap()[0];
    assert_eq!(
        (paid.percent, paid.days, paid.days_employer, paid.days_fund),
        (65, 10, 4, 5)
    );
    assert_eq!(paid.daily, lei("200.83"));
    assert_eq!((paid.employer, paid.fund), (lei("522"), lei("653")));

    let f = figures(&ledger, id);
    assert_eq!(
        (f.hours, f.sick_hours, f.salary_worked),
        (96, 80, lei("2727"))
    );
    assert_eq!((f.cas, f.cass, f.tax), (lei("976"), lei("390"), lei("173")));
    assert_eq!(f.net, lei("2363"));
    assert_eq!(ledger.payroll(id).unwrap().cam, lei("73"));

    ledger.validate_payroll(&user(), id).unwrap();
    let booked = entries(&ledger);
    for wanted in [
        "641=421 3249.00",
        "4382=423 653.00",
        "423=421 653.00",
        "421=4315 976.00",
    ] {
        assert!(
            booked.contains(&wanted.to_owned()),
            "{wanted} in {booked:?}"
        );
    }
    let due = ledger.payroll_due(id, None).unwrap();
    let salaries = due
        .lines
        .iter()
        .find(|d| d.account.as_str() == "421")
        .unwrap();
    assert_eq!(salaries.total, lei("2363"));
}

#[test]
fn before_february_2026_the_employer_pays_from_the_first_day() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &worker("5000"));
    record(&mut ledger, &illness(employee, "2026-01-12", "2026-01-16"));
    let id = payroll(&mut ledger, "2026-01");
    let paid = &ledger.payroll_sick(id).unwrap()[0];
    assert_eq!(
        (paid.percent, paid.days_employer, paid.days_fund),
        (55, 5, 0)
    );
    assert_eq!((paid.employer, paid.fund), (lei("552"), lei("0")));
}

#[test]
fn maternity_is_paid_by_the_fund_and_is_not_taxed() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &worker("5000"));
    let leave = SickLeave {
        code: "08".into(),
        ..illness(employee, "2026-03-02", "2026-03-31")
    };
    record(&mut ledger, &leave);
    let id = payroll(&mut ledger, "2026-03");
    let paid = &ledger.payroll_sick(id).unwrap()[0];
    // Until June 2026 the first day is cut for maternity too.
    assert_eq!(
        (paid.percent, paid.days, paid.days_employer, paid.days_fund),
        (85, 22, 0, 21)
    );
    let f = figures(&ledger, id);
    assert_eq!(f.sick_fund, lei("3585"));
    assert_eq!((f.cas, f.cass, f.tax), (lei("896"), lei("0"), lei("0")));
    assert_eq!(f.net, lei("2689"));
    assert_eq!(ledger.payroll(id).unwrap().cam, lei("0"));
}

/// 10 days worked, 12 of maternity. The pension contribution on the allowance, which is not
/// taxed, does not lower the taxed pay of the days worked.
#[test]
fn the_pension_share_of_an_untaxed_allowance_stays_out_of_the_taxable_income() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &worker("5000"));
    let leave = SickLeave {
        code: "08".into(),
        ..illness(employee, "2026-03-16", "2026-03-31")
    };
    record(&mut ledger, &leave);
    let id = payroll(&mut ledger, "2026-03");
    let f = figures(&ledger, id);
    // 5000 * 10 / 22 and 24300 / 121 * 85% * 11 days.
    assert_eq!((f.gross, f.sick_fund), (lei("2273"), lei("1878")));
    // 25% of 4151 and 10% of 2273.
    assert_eq!((f.cas, f.cass), (lei("1038"), lei("227")));
    // 2273 - (1038 - 470) - 227 = 1478, less the deduction of 749.
    assert_eq!((f.deduction, f.tax), (lei("749"), lei("73")));
    assert_eq!(f.net, lei("2813"));
}

#[test]
fn the_base_comes_from_six_validated_months_and_a_continuation_raises_the_percent() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &worker("5000"));
    let automatic = |from: &str, to: &str| SickLeave {
        base_days: None,
        base_income: None,
        ..illness(employee, from, to)
    };
    for month in ["2026-01", "2026-02", "2026-03", "2026-04", "2026-05"] {
        let id = payroll(&mut ledger, month);
        ledger.validate_payroll(&user(), id).unwrap();
    }
    let first = record(&mut ledger, &automatic("2026-07-27", "2026-07-31"));
    // June is missing, so the six months are not there yet.
    let refused = ledger.create_payroll(&user(), "2026-07".parse().unwrap(), None);
    assert!(refused.unwrap_err().to_string().contains("din cele 6 luni"));

    let june = payroll(&mut ledger, "2026-06");
    ledger.validate_payroll(&user(), june).unwrap();
    let months = ledger.sick_base(first).unwrap();
    assert_eq!(months.iter().map(|m| m.days).sum::<u32>(), 121);
    let july = payroll(&mut ledger, "2026-07");
    let paid = &ledger.payroll_sick(july).unwrap()[0];
    assert_eq!(paid.daily, lei("247.93"));
    assert_eq!((paid.percent, paid.days_employer), (55, 4));
    assert_eq!(paid.employer, lei("545"));
    ledger.validate_payroll(&user(), july).unwrap();

    let continuation = SickLeave {
        initial: Some(first),
        ..automatic("2026-08-01", "2026-08-07")
    };
    record(&mut ledger, &continuation);
    let august = payroll(&mut ledger, "2026-08");
    let paid = &ledger.payroll_sick(august).unwrap()[0];
    assert_eq!(
        (paid.percent, paid.days_employer, paid.days_fund),
        (65, 0, 5)
    );
    assert_eq!(paid.fund, lei("806"));
    assert_eq!(
        (paid.difference_employer, paid.difference_fund),
        (lei("100"), lei("0"))
    );
    assert_eq!(figures(&ledger, august).sick_employer, lei("100"));
}

#[test]
fn certificates_are_checked_and_do_not_overlap_other_leave() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &worker("5000"));
    let leave = illness(employee, "2026-03-02", "2026-03-06");
    let refused = |ledger: &mut Ledger, leave: &SickLeave| {
        ledger
            .save_sick_leave(&user(), None, leave)
            .unwrap_err()
            .to_string()
    };
    let two_months = SickLeave {
        to: Some(day("2026-04-02")),
        ..leave.clone()
    };
    assert!(refused(&mut ledger, &two_months).contains("aceeași lună"));
    let unknown = SickLeave {
        code: "99".into(),
        ..leave.clone()
    };
    assert!(refused(&mut ledger, &unknown).contains("nu se calculează"));
    record(&mut ledger, &leave);
    let holiday = Leave {
        id: 0,
        employee,
        kind: LeaveKind::Annual,
        from: day("2026-03-06"),
        to: day("2026-03-10"),
        note: String::new(),
    };
    assert!(ledger.save_leave(&user(), None, &holiday).is_err());
}

#[test]
fn the_tax_free_part_is_added_by_itself_and_can_be_taken_off() {
    for (month, salary, free, net) in [
        ("2026-02", "4050", "300", "2574"),
        ("2026-07", "4325", "200", "2699"),
    ] {
        let mut ledger = books();
        let employee = hire(&mut ledger, &worker(salary));
        let id = payroll(&mut ledger, month);
        let f = figures(&ledger, id);
        assert_eq!((f.tax_free, f.net), (lei(free), lei(net)), "{month}");

        let mut input = ledger.payroll_lines(id).unwrap()[0].input;
        input.no_tax_free = true;
        ledger
            .save_payroll_line(&user(), id, employee, &input)
            .unwrap();
        ledger.refresh_payroll(&user(), id).unwrap();
        assert_eq!(figures(&ledger, id).tax_free, lei("0"), "stays off");
    }
}

#[test]
fn technical_unemployment_and_child_care() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &worker("5000"));
    let mut leave = Leave {
        id: 0,
        employee,
        kind: LeaveKind::Technical,
        from: day("2026-02-01"),
        to: day("2026-02-28"),
        note: String::new(),
    };
    leave.id = ledger.save_leave(&user(), None, &leave).unwrap().id;
    let id = payroll(&mut ledger, "2026-02");
    let f = figures(&ledger, id);
    assert_eq!(
        (f.technical_pay, f.gross, f.hours),
        (lei("3750"), lei("3750"), 0)
    );

    leave.kind = LeaveKind::ChildCare;
    ledger.save_leave(&user(), Some(leave.id), &leave).unwrap();
    ledger.refresh_payroll(&user(), id).unwrap();
    let f = figures(&ledger, id);
    assert_eq!((f.gross, f.cas_difference), (lei("0"), lei("0")));
}

#[test]
fn a_bonus_from_a_percentage_or_a_net_value() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &worker("5000"));
    let id = payroll(&mut ledger, "2026-02");
    let item = |percent: Option<&str>, net: Option<&str>| ItemRequest {
        item: 5,
        kind: None,
        percent: percent.map(|p| p.parse().unwrap()),
        net: net.map(lei),
    };
    let tenth = ledger.pay_item_value(id, employee, &item(Some("10"), None));
    assert_eq!(tenth.unwrap(), lei("500"));

    let before = figures(&ledger, id).net;
    let gross = ledger
        .pay_item_value(id, employee, &item(None, Some("1000")))
        .unwrap();
    let mut input = ledger.payroll_lines(id).unwrap()[0].input;
    input.items[5] = gross;
    ledger
        .save_payroll_line(&user(), id, employee, &input)
        .unwrap();
    let raised = figures(&ledger, id).net - before;
    assert!(raised >= lei("1000") && raised <= lei("1001"), "{raised}");

    let marks = &ledger.timesheet(id).unwrap().rows[0].row.days;
    assert_eq!(marks.len(), 28);
    assert_eq!((marks[0].as_str(), marks[1].as_str()), ("", "8"));
}

#[test]
fn the_part_time_floor_is_the_full_wage_once_the_tax_free_part_ends() {
    let mut ledger = books();
    let employee = Employee {
        daily_hours: 4,
        ..worker("2000")
    };
    hire(&mut ledger, &employee);
    let id = payroll(&mut ledger, "2027-02");
    let f = figures(&ledger, id);
    assert_eq!(
        (f.cas_difference, f.cass_difference),
        (lei("581"), lei("233"))
    );
}

/// Validates the payrolls of these months, one after the other.
fn validated(ledger: &mut Ledger, months: &[&str]) {
    for month in months {
        let id = payroll(ledger, month);
        ledger.validate_payroll(&user(), id).unwrap();
    }
}

fn without_base(leave: SickLeave) -> SickLeave {
    SickLeave {
        base_days: None,
        base_income: None,
        ..leave
    }
}

#[test]
fn an_earlier_medical_leave_counts_in_the_base_with_its_allowance() {
    // OUG 158/2005 art. 8 (2) a) and 10 (4) a). The reference program, February 2026: 15 days of work for
    // 3 038 lei and 5 of medical leave for 446 lei are 20 days and 3 484 lei.
    let mut ledger = books();
    let employee = hire(&mut ledger, &worker("4050"));
    let first = SickLeave {
        base_days: Some(120),
        ..illness(employee, "2026-02-16", "2026-02-20")
    };
    record(&mut ledger, &first);
    validated(&mut ledger, &["2026-01"]);
    // That payroll was made without the tax-free part of the minimum wage.
    let february = payroll(&mut ledger, "2026-02");
    let whole = LineInput {
        no_tax_free: true,
        ..LineInput::default()
    };
    ledger
        .save_payroll_line(&user(), february, employee, &whole)
        .unwrap();
    ledger.validate_payroll(&user(), february).unwrap();
    validated(&mut ledger, &["2026-03", "2026-04", "2026-05", "2026-06"]);
    let second = record(
        &mut ledger,
        &without_base(illness(employee, "2026-07-06", "2026-07-10")),
    );

    let months = ledger.sick_base(second).unwrap();
    let names: Vec<String> = months.iter().map(|m| m.month.to_string()).collect();
    assert_eq!(names[0], "2026-01");
    assert_eq!(names[5], "2026-06");
    let february = &months[1];
    assert_eq!(
        (
            february.working,
            february.worked,
            february.sick_days,
            february.days
        ),
        (20, 15, 5, 20)
    );
    assert_eq!(
        (february.salary, february.sick_pay, february.income),
        (lei("3038"), lei("446"), lei("3484"))
    );

    let july = payroll(&mut ledger, "2026-07");
    let paid = &ledger.payroll_sick(july).unwrap()[0];
    let days: u32 = months.iter().map(|m| m.days).sum();
    let income = months.iter().map(|m| m.counted).sum();
    assert_eq!((paid.base_days, paid.base_income), (days, income));
    assert_eq!(paid.base_days, 18 + 20 + 22 + 20 + 20 + 21);
}

#[test]
fn a_month_that_is_not_validated_is_missing_from_the_base_and_no_older_one_takes_its_place() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &worker("5000"));
    validated(&mut ledger, &["2026-01", "2026-02", "2026-03", "2026-04"]);
    validated(&mut ledger, &["2026-05", "2026-06", "2026-07"]);
    payroll(&mut ledger, "2026-08");
    let leave = without_base(illness(employee, "2026-09-07", "2026-09-11"));
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let asked = ledger.save_sick_leave(&careful, None, &leave);
    assert!(
        matches!(&asked, Err(Error::Confirm(text)) if text.contains("cele 6 luni")),
        "{asked:?}"
    );
    let id = record(&mut ledger, &leave);
    let known: Vec<bool> = ledger
        .sick_base(id)
        .unwrap()
        .iter()
        .map(|m| m.known)
        .collect();
    assert_eq!(known, [true, true, true, true, true, false]);
    assert!(!ledger.sick_base_summary(id).unwrap().complete);
    let refused = ledger.create_payroll(&user(), "2026-09".parse().unwrap(), None);
    let text = refused.unwrap_err().to_string();
    assert!(text.contains("dau 5 din cele 6 luni"), "{text}");
}

#[test]
fn a_month_without_pay_stays_in_the_base_as_zero() {
    // Ordinul 15/2018 art. 62, example 3: the income there is, by the days there are.
    let mut ledger = books();
    let employee = hire(&mut ledger, &worker("5000"));
    ledger
        .save_leave(
            &user(),
            None,
            &Leave {
                id: 0,
                employee,
                kind: LeaveKind::Unpaid,
                from: day("2026-04-01"),
                to: day("2026-04-30"),
                note: String::new(),
            },
        )
        .unwrap();
    validated(&mut ledger, &["2026-01", "2026-02", "2026-03", "2026-04"]);
    validated(&mut ledger, &["2026-05", "2026-06", "2026-07"]);
    let leave = without_base(illness(employee, "2026-08-10", "2026-08-14"));
    let id = record(&mut ledger, &leave);
    let base = ledger.sick_base_summary(id).unwrap();
    assert!(base.complete);
    assert_eq!(base.days, 20 + 22 + 20 + 21 + 23);
    assert_eq!(base.income, lei("25000"));
    assert_eq!(base.daily, lei("235.85"));
}

#[test]
fn a_certificate_can_continue_one_of_another_employer() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &worker("5000"));
    let continued = |series: &str, number: &str, from: Option<&str>| SickLeave {
        initial_series: series.into(),
        initial_number: number.into(),
        initial_from: from.map(day),
        ..illness(employee, "2026-07-06", "2026-07-10")
    };
    let refused = |ledger: &mut Ledger, leave: &SickLeave| {
        ledger
            .save_sick_leave(&user(), None, leave)
            .unwrap_err()
            .to_string()
    };
    assert!(refused(&mut ledger, &continued("XX", "", None)).contains("și seria, și numărul"));
    assert!(refused(&mut ledger, &continued("XX", "77", None)).contains("prima lui zi"));
    let id = record(&mut ledger, &continued("XX", "77", Some("2026-06-29")));
    // Seven days before: the episode has 12, so 65%, and the employer pays none of days 8
    // to 12. The unpaid day was the first one of the episode (L. 64/2026).
    let july = payroll(&mut ledger, "2026-07");
    let paid = &ledger.payroll_sick(july).unwrap()[0];
    assert_eq!(
        (paid.percent, paid.days, paid.days_employer, paid.days_fund),
        (65, 5, 0, 5)
    );
    // The next one names the first of these books, or the initial one: both are the episode.
    for (series, number, from, to) in [
        ("ccmaa", "2026-07-06", "2026-07-13", "2026-07-17"),
        ("CCMAA", "2026-07-13", "2026-07-20", "2026-07-24"),
    ] {
        let next = SickLeave {
            initial_series: series.into(),
            initial_number: number.into(),
            ..illness(employee, from, to)
        };
        let next = record(&mut ledger, &next);
        let leaves = ledger.sick_leaves().unwrap();
        let saved = leaves.iter().find(|s| s.id == next).unwrap();
        assert_eq!(saved.initial, Some(id));
        assert_eq!(saved.initial_number, "2026-07-06");
    }
}

/// Law 346/2002 art. 33 and 34: 80%, the first three days from the employer and the others
/// from the fund of work accidents. OUG 91/2025 cuts no day of it.
#[test]
fn a_confirmed_occupational_disease_follows_its_own_law() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &worker("5000"));
    let certificate = SickLeave {
        code: "04".into(),
        base_days: Some(120),
        base_income: Some(lei("24000")),
        payer: "FAAMBP".into(),
        // Monday to the Friday of the next week.
        ..illness(employee, "2026-03-02", "2026-03-13")
    };
    let id = record(&mut ledger, &certificate);
    let sheet = payroll(&mut ledger, "2026-03");
    let paid = &ledger.payroll_sick(sheet).unwrap()[0];
    assert_eq!(
        (paid.percent, paid.days, paid.days_employer, paid.days_fund),
        (80, 10, 3, 7)
    );
    // 200 lei a day at 80%.
    assert_eq!((paid.employer, paid.fund), (lei("480"), lei("1120")));
    // It owes the income tax, but no CAS and no CASS: only the 12 days worked do.
    let f = figures(&ledger, sheet);
    assert_eq!(f.gross, lei("2727") + lei("480"));
    assert_eq!((f.cas, f.cass), (lei("682"), lei("273")));

    // Until it is confirmed it is paid as an ordinary illness: 65% for 12 days, the first
    // one cut.
    let open = SickLeave {
        payer: String::new(),
        ..certificate
    };
    ledger.save_sick_leave(&user(), Some(id), &open).unwrap();
    ledger.refresh_payroll(&user(), sheet).unwrap();
    let paid = &ledger.payroll_sick(sheet).unwrap()[0];
    assert_eq!((paid.percent, paid.days_employer + paid.days_fund), (65, 9));
}

/// OUG 91/2025 art. II (1^1), in force from 18 May 2026: one day for an episode. Tuberculosis,
/// cancer and AIDS are of the national programmes, exempt from June.
#[test]
fn one_day_is_cut_for_an_episode_and_none_for_the_national_programmes() {
    let days = |code: &str, first: (&str, &str), second: Option<(&str, &str)>| {
        let mut ledger = books();
        let employee = hire(&mut ledger, &worker("5000"));
        let start = SickLeave {
            code: code.into(),
            ..illness(employee, first.0, first.1)
        };
        record(&mut ledger, &start);
        if let Some((from, to)) = second {
            let next = SickLeave {
                code: code.into(),
                initial_series: "CCMAA".into(),
                initial_number: first.0.into(),
                ..illness(employee, from, to)
            };
            record(&mut ledger, &next);
        }
        let sheet = payroll(&mut ledger, &first.0[..7]);
        let paid = ledger.payroll_sick(sheet).unwrap();
        paid.iter()
            .map(|p| (p.days, p.days_employer + p.days_fund))
            .collect::<Vec<_>>()
    };
    let parts = |first, second| days("01", first, Some(second));
    assert_eq!(
        parts(("2026-05-04", "2026-05-08"), ("2026-05-09", "2026-05-15")),
        [(5, 4), (5, 4)]
    );
    assert_eq!(
        parts(("2026-05-18", "2026-05-22"), ("2026-05-23", "2026-05-29")),
        [(5, 4), (5, 5)]
    );
    for (code, paid) in [("14", 5), ("12", 5), ("13", 4)] {
        assert_eq!(
            days(code, ("2026-06-08", "2026-06-12"), None),
            [(5, paid)],
            "{code}"
        );
    }
    assert_eq!(days("14", ("2026-05-18", "2026-05-22"), None), [(5, 4)]);
}
