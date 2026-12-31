//! The further payroll rules, the employee details, REGES and the assets. The figures are
//! computed by hand from the law texts named in the data files.
#![allow(clippy::unwrap_used)]

mod common;

use common::record_event;
use std::cell::RefCell;

use common::payroll::{hire, popescu};
use common::{books, day, entries, lei, sym, user};
use libreconta_core::Error;
use libreconta_core::asset::{Asset, AssetEvent, EventKind};
use libreconta_core::bonus::{Assignment, BonusRule};
use libreconta_core::catalog::{Group, GroupCategory};
use libreconta_core::company::{Companies, Company};
use libreconta_core::dashboard::Weight;
use libreconta_core::decimal::Percent;
use libreconta_core::employee::{
    Bonus, Employee, Leave, LeaveKind, Retention, RetentionBase, RetentionSource, SalaryKind,
};
use libreconta_core::employee_setup::{ActivityShare, EmployeeSetup};
use libreconta_core::hr::EmployeeDetail;
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::payroll::{Figures, ItemRequest, LineInput};
use libreconta_core::payroll_extra::{HourKind, LineHour, Redirect, Ticket, TicketKind};
use libreconta_core::payroll_setup::{Holiday, PayrollOptions};
use libreconta_core::per_diem::NewPerDiem;
use libreconta_core::reges::{RegesData, RegesRecord, RegesResult, RegesTransport};
use libreconta_core::reges_online::{
    RegesConnection, RegesHttp, RegesOnline, TOKEN_URL, reges_lists,
};
use libreconta_core::reges_store::RegesStore;
use libreconta_core::sick::{SickLeave, SickPercent};

const CNP: &str = "1960101410019";
const GUID: &str = "BEEE0A8B-4DCA-41BC-906C-E79627452B1E";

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

fn input(ledger: &Ledger, payroll: i64) -> LineInput {
    ledger.payroll_lines(payroll).unwrap()[0].input
}

fn percent(text: &str) -> Percent {
    text.parse().unwrap()
}

/// One person with the payroll of March 2026, which has 22 working days.
fn march(employee: &Employee) -> (Ledger, i64, i64) {
    let mut ledger = books();
    let id = hire(&mut ledger, employee);
    let made = payroll(&mut ledger, "2026-03");
    (ledger, id, made)
}

fn leave(ledger: &mut Ledger, employee: i64, kind: LeaveKind, from: &str, to: &str) -> i64 {
    let new = Leave {
        id: 0,
        employee,
        kind,
        from: day(from),
        to: day(to),
        note: String::new(),
    };
    ledger.save_leave(&user(), None, &new).unwrap().id
}

fn refresh(ledger: &mut Ledger, payroll: i64) -> Figures {
    ledger.refresh_payroll(&user(), payroll).unwrap();
    figures(ledger, payroll)
}

fn certificate(employee: i64, code: &str) -> SickLeave {
    SickLeave {
        employee,
        series: "CCMAA".into(),
        number: code.into(),
        granted: Some(day("2026-03-02")),
        code: code.into(),
        diagnosis: "999".into(),
        place: 1,
        from: Some(day("2026-03-02")),
        to: Some(day("2026-03-13")),
        base_days: Some(121),
        base_income: Some(lei("24300")),
        ..SickLeave::default()
    }
}

#[test]
fn reduced_time_pays_the_difference_up_to_a_quarter_of_the_base() {
    let (mut ledger, employee, id) = march(&worker("5000"));
    ledger
        .save_sick_leave(&user(), None, &certificate(employee, "10"))
        .unwrap();
    let f = refresh(&mut ledger, id);
    // 10 days: base 200.83 x 10 = 2008.30, earned 3750 x 10/22 = 1705, difference 303.
    assert_eq!(
        (f.sick_fund, f.sick_employer, f.sick_hours),
        (lei("303"), lei("0"), 0)
    );
    // The salary loses a quarter of those days: 1250 x 10/22 = 568.
    assert_eq!((f.salary_worked, f.hours), (lei("4432"), 156));
    ledger.validate_payroll(&user(), id).unwrap();
}

#[test]
fn the_other_place_of_work_needs_its_pay_and_is_paid_by_faambp() {
    let (mut ledger, employee, id) = march(&worker("5000"));
    let missing = ledger.save_sick_leave(&user(), None, &certificate(employee, "11"));
    assert!(matches!(missing, Err(Error::MissingField(_))));
    let by_employer = SickLeave {
        payer: "FS".into(),
        new_salary: Some(lei("3000")),
        ..certificate(employee, "11")
    };
    assert!(ledger.save_sick_leave(&user(), None, &by_employer).is_err());
    let saved = ledger
        .save_sick_leave(
            &user(),
            None,
            &SickLeave {
                new_salary: Some(lei("3000")),
                ..certificate(employee, "11")
            },
        )
        .unwrap();
    assert_eq!(saved.payer, "FAAMBP");
    let f = refresh(&mut ledger, id);
    // Difference 2008.30 - 1364 = 644.30, capped at a quarter of the base: 502.
    assert_eq!((f.sick_fund, f.hours), (lei("502"), 176));
}

#[test]
fn a_percentage_of_the_user_replaces_the_one_of_the_law() {
    let (mut ledger, employee, id) = march(&worker("5000"));
    ledger
        .save_sick_leave(&user(), None, &certificate(employee, "01"))
        .unwrap();
    refresh(&mut ledger, id);
    assert_eq!(ledger.payroll_sick(id).unwrap()[0].percent, 65);
    // `Calcul bază` shows the tier of the episode and the typed base: 24 300 / 121.
    let base = ledger.sick_base_summary(1).unwrap();
    assert_eq!(
        (base.percent, base.daily, base.typed),
        (Some(65), lei("200.83"), true)
    );
    let own = SickPercent {
        code: "01".into(),
        since: day("2026-01-01"),
        percent: 80,
    };
    ledger.save_sick_percent(&user(), &own).unwrap();
    refresh(&mut ledger, id);
    assert_eq!(ledger.payroll_sick(id).unwrap()[0].percent, 80);
}

#[test]
fn parent_days_reduced_time_and_oug30_follow_their_limits() {
    let (mut ledger, employee, id) = march(&worker("5000"));
    let parental = leave(
        &mut ledger,
        employee,
        LeaveKind::Parental,
        "2026-03-02",
        "2026-03-06",
    );
    let f = refresh(&mut ledger, id);
    // 75% of 5000 for 5 of 22 days.
    assert_eq!(
        (f.salary_worked, f.extras, f.hours),
        (lei("3864"), lei("852"), 136)
    );
    ledger.delete_leave(&user(), parental).unwrap();

    let half = leave(
        &mut ledger,
        employee,
        LeaveKind::Reduced50,
        "2026-03-02",
        "2026-03-06",
    );
    let f = refresh(&mut ledger, id);
    assert_eq!((f.salary_worked, f.hours), (lei("4432"), 156));
    ledger.delete_leave(&user(), half).unwrap();

    let (mut rich, employee, id) = march(&worker("20000"));
    leave(
        &mut rich,
        employee,
        LeaveKind::TechnicalOug30,
        "2026-03-02",
        "2026-03-06",
    );
    let f = refresh(&mut rich, id);
    // 75% of 20 000 is above 75% of the average wage of 8 620 for 5 of 22 days.
    assert_eq!(f.technical_pay, lei("1469"));
    // No CAM on what a state budget pays.
    assert_eq!(f.cam_base, f.gross - lei("1469"));
}

#[test]
fn unpaid_hours_severance_and_the_percentage_of_a_line() {
    let (mut ledger, employee, id) = march(&worker("5000"));
    leave(
        &mut ledger,
        employee,
        LeaveKind::Technical,
        "2026-03-02",
        "2026-03-06",
    );
    refresh(&mut ledger, id);
    let typed = LineInput {
        unpaid_hours: 8,
        severance: lei("1000"),
        technical_percent: Some(percent("100")),
        ..input(&ledger, id)
    };
    ledger
        .save_payroll_line(&user(), id, employee, &typed)
        .unwrap();
    let f = figures(&ledger, id);
    assert_eq!((f.hours, f.technical_pay), (128, lei("1136")));
    assert_eq!(f.severance, lei("1000"));
    // Severance is due like salary: it is in the gross pay and in the CAM base.
    assert_eq!(f.cam_base, f.gross);
    assert_eq!(f.gross, f.salary_worked + lei("1136") + lei("1000"));
    let low = LineInput {
        technical_percent: Some(percent("50")),
        ..typed
    };
    assert!(
        ledger
            .save_payroll_line(&user(), id, employee, &low)
            .is_err()
    );
}

#[test]
fn tickets_and_benefits_of_the_window() {
    let (mut ledger, employee, id) = march(&worker("5000"));
    let plain = figures(&ledger, id);
    let ticket = |kind, count, unit: &str| Ticket {
        kind,
        note: String::new(),
        count,
        unit: lei(unit),
        ..Ticket::default()
    };
    ledger
        .save_tickets(
            &user(),
            id,
            employee,
            &[
                ticket(TicketKind::Meal, 10, "40"),
                ticket(TicketKind::Benefit, 1, "200"),
            ],
        )
        .unwrap();
    let f = figures(&ledger, id);
    assert!(f.from_window);
    assert_eq!(input(&ledger, id).vouchers, lei("400"));
    // CAS on the benefit only, CASS on the benefit and the tickets.
    assert_eq!(f.cas - plain.cas, lei("50"));
    assert_eq!(f.cass - plain.cass, lei("60"));
    assert_eq!(f.gross - plain.gross, lei("200"));
    // The benefit is not paid in money.
    assert_eq!(f.net, f.gross - f.cas - f.cass - f.tax - lei("200"));
    assert_eq!(refresh(&mut ledger, id), f);

    // An amount typed on the line wins; emptied, the window counts again.
    let typed = LineInput {
        vouchers: lei("500"),
        ..input(&ledger, id)
    };
    ledger
        .save_payroll_line(&user(), id, employee, &typed)
        .unwrap();
    assert!(!figures(&ledger, id).from_window);
    ledger
        .save_payroll_line(
            &user(),
            id,
            employee,
            &LineInput {
                vouchers: lei("0"),
                ..typed
            },
        )
        .unwrap();
    assert_eq!(figures(&ledger, id), f);

    // The benefit in kind is not booked as a salary debt.
    ledger.validate_payroll(&user(), id).unwrap();
    assert!(entries(&ledger).contains(&"641=421 5000.00".to_owned()));
    // The next month takes the meal tickets for the days worked in it.
    let april = payroll(&mut ledger, "2026-04");
    assert_eq!(ledger.copy_meal_tickets(&user(), april).unwrap(), 1);
    let copied = ledger.tickets(april, employee).unwrap();
    assert_eq!((copied.len(), copied[0].count), (1, 20));
}

#[test]
fn overtime_types_of_the_user_and_the_three_values_of_a_pay_item() {
    let (mut ledger, employee, id) = march(&worker("5000"));
    let kind = ledger
        .save_hour_kind(
            &user(),
            None,
            &HourKind {
                id: 0,
                name: "Sărbătoare".into(),
                percent: Some(percent("175")),
                ..HourKind::default()
            },
        )
        .unwrap();
    let hours = [LineHour {
        kind: kind.id,
        hours: 10,
        percent: None,
        amount: lei("0"),
    }];
    ledger
        .save_line_hours(&user(), id, employee, &hours)
        .unwrap();
    // 5000 / 176 x 10 x 175%.
    assert_eq!(figures(&ledger, id).extras, lei("497"));
    assert_eq!(ledger.payroll_parts(id).unwrap()[0].amount, lei("497"));
    assert!(ledger.delete_hour_kind(&user(), kind.id).is_err());

    // A type without a percentage takes only a typed sum.
    let plain = HourKind {
        name: "Gardă".into(),
        ..HourKind::default()
    };
    let plain = ledger.save_hour_kind(&user(), None, &plain).unwrap();
    let guard = |percent_: Option<&str>| {
        [LineHour {
            kind: plain.id,
            hours: 10,
            percent: percent_.map(percent),
            amount: lei("120"),
        }]
    };
    let refused = ledger.save_line_hours(&user(), id, employee, &guard(Some("175")));
    assert!(refused.unwrap_err().to_string().contains("nu are procent"));
    ledger
        .save_line_hours(&user(), id, employee, &guard(None))
        .unwrap();
    assert_eq!(figures(&ledger, id).extras, lei("120"));
    ledger
        .save_line_hours(&user(), id, employee, &hours)
        .unwrap();
    // A percentage kept on a line counts no more when its type has none.
    let typed_percent = [LineHour {
        percent: Some(percent("175")),
        ..hours[0].clone()
    }];
    ledger
        .save_line_hours(&user(), id, employee, &typed_percent)
        .unwrap();
    let without = HourKind {
        percent: None,
        ..kind.clone()
    };
    ledger
        .save_hour_kind(&user(), Some(kind.id), &without)
        .unwrap();
    let line = input(&ledger, id);
    ledger
        .save_payroll_line(&user(), id, employee, &line)
        .unwrap();
    assert_eq!(figures(&ledger, id).extras, lei("0"));
    ledger
        .save_hour_kind(&user(), Some(kind.id), &kind)
        .unwrap();
    ledger
        .save_line_hours(&user(), id, employee, &hours)
        .unwrap();

    let request = ItemRequest {
        item: 5,
        kind: None,
        percent: None,
        net: None,
    };
    let made = ledger
        .pay_item(id, employee, &request, Some(lei("1000")))
        .unwrap();
    assert_eq!(made.percent, Some(percent("20")));
    assert!(made.net > lei("500") && made.net < lei("600"));
}

fn bonus(ledger: &mut Ledger, name: &str, value: &str) -> i64 {
    let new = Bonus {
        id: 0,
        name: name.into(),
        percent: percent(value),
        ..Bonus::default()
    };
    ledger.save_bonus(&user(), None, &new).unwrap().id
}

fn rule(bonus: i64) -> BonusRule {
    BonusRule {
        bonus,
        ..BonusRule::default()
    }
}

#[test]
fn bonuses_stand_on_each_other_and_the_mobility_clause_is_not_paid() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &worker("5000"));
    let seniority = bonus(&mut ledger, "Spor vechime", "5");
    let management = bonus(&mut ledger, "Indemnizație de conducere", "15");
    let mobility = bonus(&mut ledger, "Clauză de mobilitate", "10");
    ledger
        .save_bonus_rule(
            &user(),
            &BonusRule {
                bases: vec![seniority],
                ..rule(management)
            },
        )
        .unwrap();
    let circle = BonusRule {
        bases: vec![management],
        ..rule(seniority)
    };
    assert!(ledger.save_bonus_rule(&user(), &circle).is_err());
    ledger
        .save_bonus_rule(
            &user(),
            &BonusRule {
                mobility: true,
                ..rule(mobility)
            },
        )
        .unwrap();
    let assignments = [seniority, management, mobility].map(|bonus| Assignment {
        employee,
        bonus,
        ..Assignment::default()
    });
    ledger
        .assign_bonuses(&user(), employee, &assignments)
        .unwrap();
    let id = payroll(&mut ledger, "2026-03");
    // 250 and 15% of 5 250; the clause stays out of the pay.
    assert_eq!(figures(&ledger, id).permanent, lei("1038"));
    let parts = ledger.payroll_parts(id).unwrap();
    assert!(
        parts
            .iter()
            .any(|p| p.kind == "mobility" && p.amount == lei("500"))
    );
    let content = ledger.employee(employee).unwrap();
    assert_eq!(content.bonuses.len(), 3);
    ledger.validate_payroll(&user(), id).unwrap();

    // A bonus without `CO` is left out of the annual leave.
    ledger
        .save_bonus_rule(
            &user(),
            &BonusRule {
                in_leave: false,
                bases: vec![seniority],
                ..rule(management)
            },
        )
        .unwrap();
    let april = payroll(&mut ledger, "2026-04");
    leave(
        &mut ledger,
        employee,
        LeaveKind::Annual,
        "2026-04-01",
        "2026-04-03",
    );
    let f = refresh(&mut ledger, april);
    assert!(f.leave_pay > lei("0"));
}

#[test]
fn the_salary_is_split_by_activity_and_part_of_the_tax_is_redirected() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &worker("5000"));
    let activity = |ledger: &mut Ledger, code: &str| {
        let new = Group {
            id: 0,
            code: code.into(),
            name: format!("Atelier {code}"),
            caen: String::new(),
        };
        ledger
            .save_group(&user(), GroupCategory::Activities, None, &new)
            .unwrap()
            .id
    };
    let (first, second) = (activity(&mut ledger, "1"), activity(&mut ledger, "2"));
    let share = |activity, value: &str| ActivityShare {
        activity,
        percent: percent(value),
        value: None,
    };
    let mut setup = EmployeeSetup {
        employee,
        activities: vec![share(first, "60"), share(second, "30")],
        ..EmployeeSetup::default()
    };
    assert!(ledger.save_employee_setup(&user(), &setup).is_err());
    setup.activities[1].percent = percent("40");
    ledger.save_employee_setup(&user(), &setup).unwrap();
    let redirect = Redirect {
        employee,
        name: "Asociația Exemplu".into(),
        tax_code: "1234567897".into(),
        iban: "RO49AAAA1B31007593840000".into(),
        percent: percent("3.5"),
        amount: lei("0"),
        from: day("2026-01-01"),
        to: day("2027-12-31"),
    };
    ledger.save_tax_redirect(&user(), &redirect).unwrap();

    let id = payroll(&mut ledger, "2026-03");
    ledger.validate_payroll(&user(), id).unwrap();
    let made = entries(&ledger);
    for wanted in [
        "641=421 3000.00",
        "641=421 2000.00",
        "6461=436 68.00",
        "6461=436 45.00",
        // 3.5% of 283, rounded down.
        "444=446 9.00",
    ] {
        assert!(made.contains(&wanted.to_owned()), "{wanted}: {made:?}");
    }
    let due = ledger.payroll_due(id, None).unwrap();
    let owed = |account: &str| {
        let line = due.lines.iter().find(|d| d.account == sym(account));
        line.unwrap().total
    };
    assert_eq!((owed("444"), owed("446")), (lei("274"), lei("9")));
    let report = ledger
        .activity_profit(day("2026-03-01"), day("2026-03-31"), Weight::Income)
        .unwrap();
    assert_eq!(report.rows[0].direct_expense, lei("3068"));
}

#[test]
fn exemption_full_norm_and_the_hourly_minimum() {
    let mut ledger = books();
    let mut short = worker("3000");
    short.daily_hours = 6;
    let employee = hire(&mut ledger, &short);
    let id = payroll(&mut ledger, "2026-03");
    // As a part-time contract it owes the minimum base.
    assert!(figures(&ledger, id).cas_difference > lei("0"));
    let setup = EmployeeSetup {
        employee,
        exemption: "disability".into(),
        full_norm: 6,
        insured_type: Some(1),
        ..EmployeeSetup::default()
    };
    ledger.save_employee_setup(&user(), &setup).unwrap();
    assert!(!ledger.employee(employee).unwrap().taxed);
    assert_eq!(ledger.employee_setup(employee).unwrap(), setup);
    let f = refresh(&mut ledger, id);
    assert_eq!((f.cas_difference, f.tax), (lei("0"), lei("0")));

    let hourly = Employee {
        contract_number: "2".into(),
        salary_kind: SalaryKind::Hourly,
        hourly: lei("20"),
        ..worker("0")
    };
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let asked = ledger.save_employee(&careful, "CLUJ", None, &hourly);
    assert!(matches!(asked, Err(Error::Confirm(_))), "{asked:?}");
}

#[test]
fn retention_from_the_total_salary_lowers_the_gross_pay() {
    let (mut ledger, employee, id) = march(&worker("5000"));
    let plain = figures(&ledger, id);
    let held = Retention {
        id: 0,
        employee,
        name: "Popriri".into(),
        from: day("2026-01-01"),
        to: None,
        percent: Percent::ZERO,
        applied: RetentionBase::Salary,
        amount: lei("100"),
        source: RetentionSource::Gross,
        account: None,
        total: lei("0"),
    };
    ledger.save_retention(&user(), None, &held).unwrap();
    let f = refresh(&mut ledger, id);
    assert_eq!(
        (f.gross, f.cas, f.retained, f.retained_gross),
        (
            plain.gross - lei("100"),
            plain.cas - lei("25"),
            lei("0"),
            lei("100")
        )
    );
    assert!(f.base < plain.base);
    let listed = &ledger.payroll_withheld(id).unwrap()[0];
    assert_eq!((listed.from_pay, listed.from_base), (lei("0"), lei("100")));
    // Nothing is owed to anyone for it.
    let entries = ledger.validate_payroll(&user(), id).unwrap();
    assert!(entries.iter().all(|e| e.credit.as_str() != "427"));
}

#[test]
fn a_taxable_per_diem_can_go_to_the_payroll_as_net() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &popescu("3000"));
    let options = PayrollOptions {
        per_diem_net: true,
        ..PayrollOptions::default()
    };
    ledger.save_payroll_options(&user(), &options).unwrap();
    let trip = NewPerDiem {
        employee,
        country: "Germania".into(),
        currency: String::new(),
        departure: "2026-07-06T08:00".into(),
        arrival: "2026-07-11T08:00".into(),
        rate: Some("4.9248".parse().unwrap()),
        granted: Some(lei("87.50")),
        account: None,
        paid_on: None,
        purpose: "Montaj".into(),
        destination: "Berlin".into(),
    };
    let id = ledger.save_per_diem(&user(), None, &trip).unwrap();
    ledger
        .pay_per_diem(&user(), id, day("2026-07-13"), &sym("5121"), None)
        .unwrap();
    let made = payroll(&mut ledger, "2026-07");
    let before = figures(&ledger, made).net;
    let gross = ledger.per_diem_to_payroll(&user(), id).unwrap();
    assert!(gross > lei("198"));
    assert!(figures(&ledger, made).net - before >= lei("198"));
}

#[test]
fn leave_documents_days_and_the_payslip_draft() {
    let mut ledger = books();
    let person = Employee {
        email: "ana@example.ro".into(),
        ..worker("5000")
    };
    let employee = hire(&mut ledger, &person);
    let taken = leave(
        &mut ledger,
        employee,
        LeaveKind::Annual,
        "2026-03-05",
        "2026-03-09",
    );
    assert_eq!(ledger.leave_days().unwrap()[0].days, 3);
    let company = Company {
        name: "Exemplu SRL".into(),
        ..Company::default()
    };
    let request = ledger
        .leave_document(&company, taken, day("2026-03-01"))
        .unwrap();
    assert!(
        request
            .body
            .contains("05.03.2026 - 09.03.2026, în număr de 3 zile"),
        "{}",
        request.body
    );
    let id = payroll(&mut ledger, "2026-03");
    assert!(
        ledger
            .payslip_mail(&user(), &company, id, employee)
            .is_err()
    );
    ledger.validate_payroll(&user(), id).unwrap();
    let mail = ledger
        .payslip_mail(&user(), &company, id, employee)
        .unwrap();
    let text = String::from_utf8(mail.content).unwrap();
    assert!(text.starts_with("To: ana@example.ro\r\nSubject: =?UTF-8?B?"));
    assert!(text.contains("filename=\"fluturas-2026-03-000001.html\""));
    let log = ledger.operation_log(5).unwrap();
    assert!(log.iter().all(|l| !l.detail.contains("example.ro")));
    let person = &ledger.payroll_people(id).unwrap()[0];
    assert!(person.has_email && !person.has_card);
    ledger
        .save_employee_detail(
            &user(),
            &EmployeeDetail {
                employee,
                iban: "RO49AAAA1B31007593840000".into(),
                ..EmployeeDetail::default()
            },
        )
        .unwrap();
    assert!(ledger.payroll_people(id).unwrap()[0].has_card);
}

#[test]
fn legal_holidays_hold_for_every_company() {
    let folder = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(folder.path()).unwrap();
    let company = |name: &str| Company {
        name: name.into(),
        tax_code: "1234567897".into(),
        ..Company::default()
    };
    companies.create(&user(), &company("Una")).unwrap();
    companies.create(&user(), &company("Doua")).unwrap();
    let free = Holiday {
        date: day("2026-03-03"),
        name: "Zi liberă".into(),
        free: true,
    };
    companies.save_holiday_everywhere(&user(), &free).unwrap();
    companies.create(&user(), &company("Trei")).unwrap();
    let march = "2026-03".parse().unwrap();
    for code in ["0001", "0002", "0003"] {
        let days = companies.ledger(code).unwrap().working_days(march).unwrap();
        assert_eq!(days.len(), 21, "{code}");
    }
    companies
        .delete_holiday_everywhere(&user(), free.date)
        .unwrap();
    let days = companies.ledger("0002").unwrap().working_days(march);
    assert_eq!(days.unwrap().len(), 22);
}

/// The service as the documentation describes it, without any network.
#[derive(Default)]
struct Service {
    calls: RefCell<Vec<(String, String)>>,
}

impl RegesHttp for Service {
    fn post(
        &self,
        url: &str,
        bearer: Option<&str>,
        _: &str,
        body: &[u8],
    ) -> libreconta_core::Result<(u16, Vec<u8>)> {
        let body = String::from_utf8_lossy(body).into_owned();
        self.calls.borrow_mut().push((url.to_owned(), body));
        if url == TOKEN_URL {
            return Ok((200, br#"{"access_token":"T"}"#.to_vec()));
        }
        assert_eq!(bearer, Some("T"));
        let answer = if url.contains("ReadBatch") {
            let read = self
                .calls
                .borrow()
                .iter()
                .filter(|c| c.0.contains("ReadBatch"))
                .count();
            if read > 1 {
                return Ok((204, Vec::new()));
            }
            format!(
                "<ArrayOfMessageResult><MessageResult><ResponseId>{GUID}</ResponseId><Result>\
                 <Code>SUCCES</Code><Description>Înregistrat</Description><Ref>{GUID}</Ref>\
                 </Result></MessageResult></ArrayOfMessageResult>"
            )
        } else {
            format!("<MessageResponse><ResponseId>{GUID}</ResponseId></MessageResponse>")
        };
        Ok((200, answer.into_bytes()))
    }
}

fn registered() -> Employee {
    Employee {
        cnp: CNP.into(),
        street: "Str. Doi".into(),
        city: "Cluj-Napoca".into(),
        county: "Cluj".into(),
        cor_code: "251204".into(),
        contract_date: Some(day("2025-01-01")),
        ..worker("5000")
    }
}

/// `reges.json` of a data folder of its own, for one company.
fn reges() -> (tempfile::TempDir, RegesStore, Company) {
    let folder = tempfile::tempdir().unwrap();
    let store = RegesStore::new(folder.path());
    let company = Company {
        code: "0001".into(),
        tax_code: "RO 1235".into(),
        ..Company::default()
    };
    (folder, store, company)
}

fn connection(enabled: bool) -> RegesConnection {
    RegesConnection {
        employer_id: "angajator".into(),
        user: "utilizator".into(),
        password: "parola&secretă".into(),
        client_secret: "secret".into(),
        since: None,
        enabled,
    }
}

#[test]
fn the_connection_is_off_until_an_admin_turns_it_on_and_keeps_its_secrets() {
    let mut ledger = books();
    let (_folder, store, company) = reges();
    let clerk = Actor {
        admin: false,
        ..user()
    };
    let save = |ledger: &mut Ledger, actor: &Actor, new: &RegesConnection| {
        store.save(ledger, actor, &company, new)
    };
    assert!(save(&mut ledger, &clerk, &connection(true)).is_err());
    save(&mut ledger, &clerk, &connection(false)).unwrap();
    assert!(store.in_use(&company).is_err());
    save(&mut ledger, &user(), &connection(true)).unwrap();
    let seen = serde_json::to_string(&store.setup(&company).unwrap()).unwrap();
    // Neither the password nor the client secret leaves, only that each is stored.
    assert!(
        !seen.contains("parola") && !seen.contains("\"secret\""),
        "{seen}"
    );
    // An empty password keeps the stored one.
    let again = RegesConnection {
        password: String::new(),
        client_secret: String::new(),
        ..connection(true)
    };
    save(&mut ledger, &user(), &again).unwrap();
    assert_eq!(store.in_use(&company).unwrap().password, "parola&secretă");
    assert!(save(&mut ledger, &clerk, &connection(false)).is_err());
    let log = ledger.operation_log(10).unwrap();
    assert!(log.iter().any(|l| l.action == "conexiune REGES"));
    assert!(log.iter().all(|l| !l.detail.contains("parola")));
    // Another company, also one that took the code later, has no connection.
    let other = Company {
        tax_code: "98765438".into(),
        ..company.clone()
    };
    assert!(!store.setup(&other).unwrap().has_password);
    assert!(store.delete(&mut ledger, &clerk, &company).is_err());
    store.delete(&mut ledger, &user(), &company).unwrap();
    assert!(!store.setup(&company).unwrap().has_password);
}

#[test]
fn the_history_is_filled_sent_and_answered() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &registered());
    let pushed = ledger
        .push_reges_history(&user(), "Cluj", "Cluj-Napoca", day("2026-03-01"))
        .unwrap();
    assert_eq!((pushed.added, pushed.missing.len()), (2, 0));
    let record = ledger.reges_record(employee).unwrap();
    assert_eq!(
        (record.data.siruta, record.data.study_level.as_str()),
        (Some(54984), "NA")
    );
    // Nothing changed: nothing more to add.
    let again = ledger
        .push_reges_history(&user(), "Cluj", "Cluj-Napoca", day("2026-03-02"))
        .unwrap();
    assert_eq!(again.added, 0);

    let (_folder, store, company) = reges();
    store
        .save(&mut ledger, &user(), &company, &connection(true))
        .unwrap();
    let http = Service::default();
    let service = RegesOnline::new(&http, store.in_use(&company).unwrap());
    let first = ledger.reges_operations().unwrap()[0].id;
    assert_eq!(
        ledger
            .send_reges(&user(), "Cluj", &service, None, &[first])
            .unwrap(),
        1
    );
    assert_eq!(ledger.poll_reges(&user(), &service).unwrap(), 1);
    let line = &ledger.reges_operations().unwrap()[0];
    assert_eq!(line.status, "confirmed");
    assert_eq!(ledger.reges_record(employee).unwrap().employee_ref, GUID);
    let kept = ledger.reges_messages_kept().unwrap();
    assert_eq!(
        (kept.len(), kept[0].employee, kept[0].success),
        (1, Some(employee), true)
    );
    let calls = http.calls.borrow();
    let paths: Vec<&str> = calls
        .iter()
        .map(|c| c.0.rsplit('/').next().unwrap())
        .collect();
    assert_eq!(paths, ["token", "Salariat", "ReadBatch", "CommitReadBatch"]);
    assert!(calls[0].1.contains("password=parola%26secret%C4%83"));
    assert!(calls[3].1.contains("<Messages>1</Messages>"));
    drop(calls);
    // A new consumer reads the queue from the start and keeps each answer once.
    let fresh = Service::default();
    let service = RegesOnline::new(&fresh, store.in_use(&company).unwrap());
    let all: Vec<RegesResult> = service.poll_all().unwrap();
    assert_eq!(all.len(), 1);
    assert!(fresh.calls.borrow()[1].0.contains("consumerId="));
}

/// The history has no line for a person and a contract that REGES already had, so the
/// take-over compares with what was imported or typed.
#[test]
fn a_take_over_finds_what_changed_after_the_identifiers_came_in() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &registered());
    let push = |ledger: &mut Ledger, on: &str| {
        ledger
            .push_reges_history(&user(), "Cluj", "Cluj-Napoca", day(on))
            .unwrap();
        ledger
            .reges_operations()
            .unwrap()
            .into_iter()
            .map(|o| o.operation)
            .collect::<Vec<_>>()
    };
    let change = |ledger: &mut Ledger, salary: &str, city: &str| {
        let mut who = ledger.employee(employee).unwrap();
        who.salary = lei(salary);
        who.city = city.into();
        ledger
            .save_employee(&user(), "Cluj", Some(employee), &who)
            .unwrap();
    };
    let typed = RegesRecord {
        employee,
        employee_ref: GUID.into(),
        contract_ref: GUID.into(),
        ..RegesRecord::default()
    };
    ledger.save_reges_record(&user(), &typed).unwrap();
    change(&mut ledger, "6000", "Turda");
    let found = push(&mut ledger, "2026-03-01");
    assert_eq!(found, ["ModificareSalariat", "ModificareContract"]);
    assert_eq!(push(&mut ledger, "2026-03-02"), found);

    // An export of REGES says what it holds now: nothing is new until the next change.
    let export = format!(
        "<Contracte><Contract><ReferintaContract><Id>{GUID}</Id></ReferintaContract>\
         <Continut><NumarContract>1</NumarContract><Salariu>7000</Salariu></Continut>\
         </Contract></Contracte>"
    );
    let export = export.replace(
        "<Contracte>",
        "<Contracte><Header><Timestamp>2026-03-02T08:00:00Z</Timestamp></Header>",
    );
    let made = ledger.import_reges(&user(), "Cluj", &[export]).unwrap();
    assert_eq!(made.generated, Some(day("2026-03-02")));
    let shown = ledger.screen_setting("reges_import").unwrap();
    assert_eq!(shown.as_deref(), Some(r#"{"generated":"2026-03-02"}"#));
    assert_eq!(push(&mut ledger, "2026-03-03").len(), 2);
    change(&mut ledger, "7500", "Turda");
    assert_eq!(
        push(&mut ledger, "2026-03-04").last().unwrap(),
        "ModificareContract"
    );
    assert_eq!(ledger.reges_operations().unwrap().len(), 3);
}

/// An earlier version saved the identifiers alone: the first take-over keeps what it
/// finds, and the next one sees the change.
#[test]
fn identifiers_without_a_kept_state_count_from_the_first_take_over() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("books.db");
    let mut ledger = Ledger::create(&path).unwrap();
    ledger
        .validate_opening(&user(), "2026-01".parse().unwrap())
        .unwrap();
    let employee = hire(&mut ledger, &registered());
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute(
            "INSERT INTO reges_record VALUES (?1, '{}', ?2, ?2)",
            rusqlite::params![employee, GUID],
        )
        .unwrap();
    let push = |ledger: &mut Ledger, on: &str| {
        ledger
            .push_reges_history(&user(), "Cluj", "Cluj-Napoca", day(on))
            .unwrap()
            .added
    };
    assert_eq!(push(&mut ledger, "2026-03-01"), 0);
    let mut who = ledger.employee(employee).unwrap();
    who.salary = lei("6000");
    ledger
        .save_employee(&user(), "Cluj", Some(employee), &who)
        .unwrap();
    assert_eq!(push(&mut ledger, "2026-03-02"), 1);
}

#[test]
fn an_operation_typed_by_hand_takes_the_locality_of_the_company() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &registered());
    let new = serde_json::from_value(serde_json::json!({
        "employee": employee, "operation": "AdaugareContract", "recorded": "2026-03-01"
    }))
    .unwrap();
    ledger
        .add_reges_operation(&user(), "Cluj", "Cluj-Napoca", &new)
        .unwrap();
    let record = ledger.reges_record(employee).unwrap();
    assert_eq!(
        (record.data.county.as_str(), record.data.siruta),
        ("Cluj", Some(54984))
    );
}

#[test]
fn an_export_of_reges_updates_and_adds_contracts() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &registered());
    let contract = |number: &str, salary: &str| {
        format!(
            "<Contract><ReferintaContract><Id>{GUID}</Id></ReferintaContract><Continut>\
             <ReferintaSalariat><Id>A</Id></ReferintaSalariat><Cor><Cod>251204</Cod></Cor>\
             <DataContract>2025-01-01T00:00:00</DataContract>\
             <DataInceputContract>2025-01-01T00:00:00</DataInceputContract>\
             <NumarContract>{number}</NumarContract><Salariu>{salary}</Salariu></Continut>\
             </Contract>"
        )
    };
    let people = format!(
        "<Salariati><Salariat><ReferintaSalariat><Id>A</Id></ReferintaSalariat><Info>\
         <Cnp>{CNP}</Cnp><Nume>POPESCU</Nume><Prenume>ION</Prenume></Info></Salariat>\
         </Salariati>"
    );
    let files = [
        people,
        format!(
            "<Contracte>{}{}</Contracte>",
            contract("1", "6000"),
            contract("7", "4500")
        ),
    ];
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    assert!(matches!(
        ledger.import_reges(&careful, "Cluj", &files),
        Err(Error::Confirm(_))
    ));
    let made = ledger.import_reges(&user(), "Cluj", &files).unwrap();
    assert_eq!((made.updated, made.added, made.generated), (1, 1, None));
    assert_eq!(ledger.employee(employee).unwrap().salary, lei("6000"));
    assert_eq!(ledger.employees().unwrap().len(), 2);
    assert_eq!(ledger.reges_record(employee).unwrap().contract_ref, GUID);
}

#[test]
fn lines_of_the_history_make_their_documents_and_the_evolution() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &registered());
    ledger
        .save_reges_record(
            &user(),
            &RegesRecord {
                employee,
                data: RegesData {
                    invalidity: "Grad2".into(),
                    handicap_kind: "Fizic".into(),
                    ..RegesData::default()
                },
                employee_ref: GUID.into(),
                contract_ref: GUID.into(),
            },
        )
        .unwrap();
    ledger
        .push_reges_history(&user(), "Cluj", "Cluj-Napoca", day("2026-03-01"))
        .unwrap();
    let id = ledger
        .add_reges_operation(
            &user(),
            "Cluj",
            "Cluj-Napoca",
            &serde_json::from_value(serde_json::json!({
                "employee": employee, "operation": "PropunereDetasareContract",
                "recorded": "2026-03-02", "effective": "2026-04-01", "end": "2026-05-01",
                "target_code": "1234567897", "target_name": "Alta SRL"
            }))
            .unwrap(),
        )
        .unwrap()
        .id;
    let file = ledger.reges_file(&user(), "Cluj", &[id]).unwrap();
    let text = String::from_utf8(file).unwrap();
    assert!(text.contains("<CUIAngajatorDestinatie>1234567897</CUIAngajatorDestinatie>"));
    let ended = ledger
        .add_reges_operation(
            &user(),
            "Cluj",
            "Cluj-Napoca",
            &serde_json::from_value(serde_json::json!({
                "employee": employee, "operation": "IncetareContract",
                "recorded": "2026-05-02", "effective": "2026-06-01", "ground": "Art55LitB"
            }))
            .unwrap(),
        )
        .unwrap()
        .id;
    let company = Company::default();
    let decision = ledger
        .reges_document(&company, ended, day("2026-05-02"))
        .unwrap();
    assert!(
        decision.body.contains("Acordul părților"),
        "{}",
        decision.body
    );
    let events = ledger
        .contract_evolution(employee, day("2026-07-01"))
        .unwrap();
    assert_eq!(events[0].from, day("2025-01-01"));
    assert!(events.len() >= 3);
    assert!(reges_lists().iter().any(|n| n.list == "state"));
}

#[test]
fn a_value_typed_by_hand_is_marked_and_takes_no_modernization() {
    let mut ledger = books();
    let new = Asset {
        name: "PRESĂ".into(),
        class: "2.2.9.".into(),
        date: Some(day("2025-03-10")),
        value: lei("2400"),
        months: 24,
        ..Asset::default()
    };
    let computed = Asset {
        remaining: Some(lei("1500")),
        remaining_months: Some(15),
        ..new.clone()
    };
    let typed = Asset {
        name: "STRUNG".into(),
        remaining: Some(lei("900")),
        remaining_months: Some(15),
        ..new
    };
    ledger
        .save_asset_flagged(&user(), None, &computed, true)
        .unwrap();
    let id = ledger.save_asset(&user(), None, &typed).unwrap().id;
    let all = ledger.assets().unwrap();
    assert_eq!(
        all.iter()
            .map(|a| (a.hand_edited, a.intangible))
            .collect::<Vec<_>>(),
        [(false, true), (true, false)]
    );
    let change = AssetEvent {
        id: 0,
        asset: id,
        kind: EventKind::Modernization,
        date: day("2026-01-15"),
        document: "F 1".into(),
        amount: lei("100"),
        months: 0,
        note: String::new(),
    };
    let refused = record_event(&mut ledger, &change).unwrap_err();
    assert!(refused.to_string().contains("modificată manual"));
    let register = ledger.asset_register(day("2026-03-31")).unwrap();
    assert!(register.iter().any(|r| r.hand_edited));
}

#[test]
fn employees_come_from_an_xml_file() {
    let mut ledger = books();
    let file = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Salariati><Linie><Nume>POP</Nume>\
                <Prenume>DAN</Prenume><Data_angajarii>01.02.2026</Data_angajarii>\
                <Nr_contract>9</Nr_contract><Salariu>5000</Salariu></Linie></Salariati>";
    let made = ledger.import_employees(&user(), "CLUJ", file).unwrap();
    assert_eq!(made.added, 1);
    assert_eq!(
        ledger
            .import_employees(&user(), "CLUJ", file)
            .unwrap()
            .skipped,
        1
    );
    assert_eq!(ledger.employees().unwrap()[0].salary, lei("5000"));
}

#[test]
fn validation_asks_when_the_pay_would_change() {
    let (mut ledger, employee, id) = march(&worker("5000"));
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    // Typed after the payroll was made, and not yet taken by `Actualizare date`.
    leave(
        &mut ledger,
        employee,
        LeaveKind::Unpaid,
        "2026-03-02",
        "2026-03-13",
    );
    let asked = ledger.validate_payroll(&careful, id);
    let Err(Error::Confirm(question)) = asked else {
        panic!("no question: {asked:?}");
    };
    assert!(question.contains("POPESCU ION"), "{question}");
    assert!(entries(&ledger).is_empty(), "nothing is booked");
    let log = ledger.operation_log(10).unwrap();
    assert!(log.iter().all(|l| !l.detail.contains("POPESCU")));
    // A yes books the payroll as it stands, as the reference program computes only on request.
    ledger.validate_payroll(&user(), id).unwrap();
    assert!(entries(&ledger).contains(&"641=421 5000.00".to_owned()));
    ledger.devalidate_payroll(&user(), id).unwrap();
    assert_eq!(refresh(&mut ledger, id).gross, lei("2727"));
    // Nothing left to say after the data are up to date.
    ledger.validate_payroll(&careful, id).unwrap();
}

#[test]
fn validation_names_who_was_hired_after_the_payroll_was_made() {
    let (mut ledger, _, id) = march(&worker("5000"));
    let late = Employee {
        name: "IONESCU".into(),
        first_name: "ANA".into(),
        contract_number: "2".into(),
        ..worker("5000")
    };
    hire(&mut ledger, &late);
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let asked = ledger.validate_payroll(&careful, id);
    let Err(Error::Confirm(question)) = asked else {
        panic!("no question: {asked:?}");
    };
    assert!(
        question.contains("IONESCU ANA") && !question.contains("POPESCU"),
        "{question}"
    );
}

#[test]
fn norm_zero_plan_salary_and_the_hours_of_the_timesheet() {
    // 80 hours a month: ten days of eight hours count as worked days.
    let by_month = Employee {
        daily_hours: 0,
        monthly_hours: 80,
        ..worker("5000")
    };
    let (ledger, _, id) = march(&by_month);
    let f = figures(&ledger, id);
    assert_eq!((f.hours, f.insured_days), (80, 10));

    let planned = Employee {
        salary_kind: SalaryKind::Plan,
        ..worker("5000")
    };
    let (mut ledger, employee, id) = march(&planned);
    assert_eq!(figures(&ledger, id).salary_worked, lei("5000"));
    let typed = LineInput {
        plan: Some(percent("80")),
        ..input(&ledger, id)
    };
    ledger
        .save_payroll_line(&user(), id, employee, &typed)
        .unwrap();
    assert_eq!(figures(&ledger, id).salary_worked, lei("4000"));
    // Without hours of their own the employee takes those of the settings.
    let options = PayrollOptions {
        start_hour: "08:00".into(),
        end_hour: "16:30".into(),
        ..PayrollOptions::default()
    };
    ledger.save_payroll_options(&user(), &options).unwrap();
    let row = &ledger.timesheet(id).unwrap().rows[0].row;
    assert_eq!(
        (row.start_hour.as_str(), row.end_hour.as_str()),
        ("08:00", "16:30")
    );
}

#[test]
fn four_fifths_off_a_fixed_bonus_and_the_other_leave_documents() {
    let (mut ledger, employee, id) = march(&worker("5000"));
    let reduced = leave(
        &mut ledger,
        employee,
        LeaveKind::Reduced80,
        "2026-03-02",
        "2026-03-06",
    );
    assert_eq!(refresh(&mut ledger, id).hours, 144);
    let company = Company::default();
    let title = |ledger: &Ledger, id| {
        let made = ledger.leave_document(&company, id, day("2026-03-01"));
        made.unwrap()
    };
    assert!(title(&ledger, reduced).body.contains("se reduce cu 80%"));
    let unpaid = leave(
        &mut ledger,
        employee,
        LeaveKind::Unpaid,
        "2026-03-16",
        "2026-03-17",
    );
    let idle = leave(
        &mut ledger,
        employee,
        LeaveKind::Technical,
        "2026-03-23",
        "2026-03-24",
    );
    assert!(title(&ledger, unpaid).title.contains("fără plată"));
    assert!(
        title(&ledger, idle)
            .body
            .contains("23.03.2026 - 24.03.2026")
    );

    let fixed = bonus(&mut ledger, "Spor de izolare", "0");
    let rule = BonusRule {
        amount: lei("440"),
        ..rule(fixed)
    };
    ledger.save_bonus_rule(&user(), &rule).unwrap();
    let held = Assignment {
        employee,
        bonus: fixed,
        ..Assignment::default()
    };
    ledger.assign_bonuses(&user(), employee, &[held]).unwrap();
    // 176 - 32 - 16 - 16 = 112 hours are worked. A fixed amount is not reduced.
    let f = refresh(&mut ledger, id);
    assert_eq!((f.hours, f.permanent), (112, lei("440")));
}

#[test]
fn the_messages_carry_the_mobility_clause_the_locality_and_the_invalidity() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &registered());
    let mobility = bonus(&mut ledger, "Clauză de mobilitate", "10");
    ledger
        .save_bonus_rule(
            &user(),
            &BonusRule {
                mobility: true,
                ..rule(mobility)
            },
        )
        .unwrap();
    let held = Assignment {
        employee,
        bonus: mobility,
        ..Assignment::default()
    };
    ledger.assign_bonuses(&user(), employee, &[held]).unwrap();
    ledger
        .save_reges_record(
            &user(),
            &RegesRecord {
                employee,
                data: RegesData {
                    handicap_kind: "Fizic".into(),
                    invalidity: "Grad2".into(),
                    ..RegesData::default()
                },
                employee_ref: GUID.into(),
                contract_ref: String::new(),
            },
        )
        .unwrap();
    ledger
        .push_reges_history(&user(), "Cluj", "Cluj-Napoca", day("2026-03-01"))
        .unwrap();
    let ids: Vec<i64> = ledger
        .reges_operations()
        .unwrap()
        .iter()
        .map(|o| o.id)
        .collect();
    let file = ledger.reges_file(&user(), "Cluj", &ids).unwrap();
    let text = String::from_utf8(file).unwrap();
    for wanted in [
        "<Nume>Spor de mobilitate</Nume>",
        "<Valoare>500</Valoare>",
        "<CodSiruta>54984</CodSiruta>",
        "<GradInvaliditate>Grad2</GradInvaliditate>",
    ] {
        assert!(text.contains(wanted), "{wanted}: {text}");
    }
}

#[test]
fn the_oug30_allowance_is_taxed_without_the_personal_deduction() {
    let (mut ledger, employee, id) = march(&worker("5000"));
    leave(
        &mut ledger,
        employee,
        LeaveKind::TechnicalOug30,
        "2026-03-02",
        "2026-03-31",
    );
    let f = refresh(&mut ledger, id);
    assert_eq!((f.gross, f.cam_base), (lei("3750"), lei("0")));
    // OUG 30/2020 art. XI: taxed as pay outside the main job. 3750 - 938 - 375 = 2437.
    assert_eq!((f.deduction, f.tax), (lei("0"), lei("244")));
}
