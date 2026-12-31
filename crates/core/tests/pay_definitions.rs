//! The definitions of `Configurare salarii`: types of hours, other rights and permanent
//! bonuses, as the reference program uses them (seen on 28.12.2026).
#![allow(clippy::unwrap_used)]

mod common;

use common::payroll::{february_payroll, hire, popescu};
use common::{books, day, lei, user};
use libreconta_core::award::{AwardKind, LineAward};
use libreconta_core::bonus::{Assignment, BonusRule, bonus_types};
use libreconta_core::decimal::Percent;
use libreconta_core::employee::{Bonus, Employee};
use libreconta_core::ledger::Ledger;
use libreconta_core::payroll::{ItemRequest, LineInput};
use libreconta_core::payroll_extra::{HourKind, LineHour};
use libreconta_core::reges::{RegesData, RegesRecord};

fn percent(text: &str) -> Percent {
    text.parse().unwrap()
}

fn session(salary: &str) -> (Ledger, i64, i64) {
    let (ledger, id) = february_payroll(&popescu(salary));
    let employee = ledger.employees().unwrap()[0].id;
    (ledger, employee, id)
}

fn hours(kind: i64, hours: u32) -> LineHour {
    LineHour {
        kind,
        hours,
        ..LineHour::default()
    }
}

/// A locked type is not offered: a line that has it keeps it, another does not get it.
#[test]
fn a_locked_type_of_hours_stays_only_where_it_was_used() {
    let (mut ledger, employee, id) = session("4000");
    let kind = HourKind {
        name: "Ore de noapte 2".into(),
        percent: Some(percent("50")),
        on_bonuses: Some(false),
        at_night: true,
        ..HourKind::default()
    };
    let mut kind = ledger.save_hour_kind(&user(), None, &kind).unwrap();
    assert_eq!(ledger.hour_kinds().unwrap(), [kind.clone()]);
    ledger
        .save_line_hours(&user(), id, employee, &[hours(kind.id, 8)])
        .unwrap();
    // 4 000 / 160 x 8 x 50%.
    assert_eq!(
        ledger.payroll_lines(id).unwrap()[0].figures.extras,
        lei("100")
    );
    // They are night hours in the reports.
    let month = "2026-02".parse().unwrap();
    let shown = &ledger.employee_months(employee, month, month).unwrap()[0];
    assert_eq!((shown.night_hours, shown.overtime_hours), (8, 0));
    assert_eq!(ledger.timesheet(id).unwrap().rows[0].row.night, 8);

    kind.blocked = true;
    ledger
        .save_hour_kind(&user(), Some(kind.id), &kind)
        .unwrap();
    ledger
        .save_line_hours(&user(), id, employee, &[hours(kind.id, 4)])
        .unwrap();
    ledger.save_line_hours(&user(), id, employee, &[]).unwrap();
    let refused = ledger
        .save_line_hours(&user(), id, employee, &[hours(kind.id, 4)])
        .unwrap_err();
    assert!(refused.to_string().contains("blocat"), "{refused}");
}

#[test]
fn the_predefined_types_have_a_name_a_percentage_and_a_lock() {
    let (mut ledger, employee, id) = session("4000");
    let mut settings = ledger.payroll_settings().unwrap();
    let mut kinds = settings.kinds.clone().unwrap();
    assert_eq!(kinds.hours[0].name, "Ore suplimentare 1");
    assert_eq!(kinds.items[4].name, "Depășiri de plan");
    kinds.items[4].name = "Bonus de producție".into();
    kinds.items[4].percent = percent("10");
    kinds.items[5].blocked = true;
    kinds.hours[1].blocked = true;
    // An emptied name is the one of the program.
    kinds.hours[0].name = " ".into();
    settings.kinds = Some(kinds);
    ledger.save_payroll_settings(&user(), &settings).unwrap();
    let kept = ledger.payroll_settings().unwrap().kinds.unwrap();
    assert_eq!(kept.items[4].name, "Bonus de producție");
    assert_eq!(kept.items[4].percent, percent("10"));
    assert_eq!(kept.hours[0].name, "Ore suplimentare 1");
    // A save that does not name them leaves them.
    settings.kinds = None;
    ledger.save_payroll_settings(&user(), &settings).unwrap();
    assert_eq!(ledger.payroll_settings().unwrap().kinds.unwrap(), kept);

    let before = ledger.payroll_lines(id).unwrap()[0].figures;
    let mut input = LineInput::default();
    input.items[5] = lei("100");
    let mut save = |input: &LineInput| ledger.save_payroll_line(&user(), id, employee, input);
    assert!(
        save(&input)
            .unwrap_err()
            .to_string()
            .contains("Alte venituri")
    );
    let overtime = LineInput {
        overtime_2: 4,
        ..LineInput::default()
    };
    assert!(save(&overtime).is_err());
    // The percentage is a proposal: no line changed by itself.
    save(&LineInput::default()).unwrap();
    assert_eq!(ledger.payroll_lines(id).unwrap()[0].figures, before);
}

#[test]
fn an_own_right_is_typed_on_the_line_by_its_gross_percentage_or_net() {
    let (mut ledger, employee, id) = session("5000");
    let kind = AwardKind {
        name: "Prima".into(),
        cas: true,
        cass: true,
        tax: true,
        cam: true,
        percent: percent("10"),
        ..AwardKind::default()
    };
    let mut kind = ledger.save_award_kind(&user(), None, &kind).unwrap();
    let request = |percent: Option<Percent>, net: Option<&str>| ItemRequest {
        item: 0,
        kind: Some(kind.id),
        percent,
        net: net.map(lei),
    };
    let tenth = ledger
        .pay_item(id, employee, &request(Some(percent("10")), None), None)
        .unwrap();
    assert_eq!(tenth.value, lei("500"));
    let net = tenth.net;
    let line = [LineAward {
        kind: kind.id,
        amount: tenth.value,
    }];
    let before = ledger.payroll_lines(id).unwrap()[0].figures;
    ledger
        .save_line_awards(&user(), id, employee, &line)
        .unwrap();
    let after = ledger.payroll_lines(id).unwrap()[0].figures;
    assert_eq!(after.gross - before.gross, lei("500"));
    assert_eq!(after.net - before.net, net);
    assert_eq!(ledger.line_awards(id, employee).unwrap(), line);
    // From the net amount back to the gross one.
    let back = ledger
        .pay_item(id, employee, &request(None, Some(&net.to_string())), None)
        .unwrap();
    assert!(back.net >= net && back.value <= lei("501"), "{back:?}");
    // A right that a payroll used stays in the list.
    assert!(ledger.delete_award_kind(&user(), kind.id).is_err());
    kind.blocked = true;
    ledger
        .save_award_kind(&user(), Some(kind.id), &kind)
        .unwrap();
    ledger
        .save_line_awards(&user(), id, employee, &line)
        .unwrap();
    ledger.save_line_awards(&user(), id, employee, &[]).unwrap();
    assert_eq!(ledger.payroll_lines(id).unwrap()[0].figures, before);
    assert!(
        ledger
            .save_line_awards(&user(), id, employee, &line)
            .is_err()
    );
}

#[test]
fn a_bonus_with_its_official_type_is_kept_by_the_payrolls_that_used_it() {
    let mut ledger = books();
    let who = Employee {
        cnp: "1960101410019".into(),
        cor_code: "522101".into(),
        contract_date: Some(day("2026-01-30")),
        ..popescu("4000")
    };
    let employee = hire(&mut ledger, &who);
    let (kind, name) = *bonus_types()
        .iter()
        .find(|t| t.1 == "Spor de vechime in munca")
        .unwrap();
    let wrong = Bonus {
        name: "X".into(),
        kind: "x".into(),
        ..Bonus::default()
    };
    assert!(ledger.save_bonus(&user(), None, &wrong).is_err());
    let bonus = |name: &str, kind: &str| Bonus {
        name: name.into(),
        percent: percent("5"),
        kind: kind.into(),
        ..Bonus::default()
    };
    let seniority = ledger
        .save_bonus(&user(), None, &bonus("Spor vechime", kind))
        .unwrap();
    let own = ledger
        .save_bonus(&user(), None, &bonus("Spor propriu", ""))
        .unwrap();
    ledger
        .save_bonus_rule(
            &user(),
            &BonusRule {
                bonus: seniority.id,
                on_worked: false,
                on_salary: true,
                ..BonusRule::default()
            },
        )
        .unwrap();
    // `Suma fixă (lunară)` 300 replaces the percentage of the second one.
    let held = [
        Assignment {
            employee,
            bonus: seniority.id,
            ..Assignment::default()
        },
        Assignment {
            employee,
            bonus: own.id,
            amount: Some(lei("300")),
            ..Assignment::default()
        },
    ];
    ledger.assign_bonuses(&user(), employee, &held).unwrap();
    let month = "2026-02".parse().unwrap();
    let id = ledger.create_payroll(&user(), month, None).unwrap().id;
    assert_eq!(
        ledger.payroll_lines(id).unwrap()[0].figures.permanent,
        lei("500")
    );

    // REGES gets the one with a type of its nomenclature.
    let record = RegesRecord {
        employee,
        data: RegesData::default(),
        employee_ref: "11111111-1111-4111-8111-111111111111".into(),
        contract_ref: String::new(),
    };
    ledger.save_reges_record(&user(), &record).unwrap();
    ledger
        .push_reges_history(&user(), "Cluj", "Cluj-Napoca", day("2026-02-01"))
        .unwrap();
    let operations = ledger.reges_operations().unwrap();
    let ids: Vec<i64> = operations.iter().map(|o| o.id).collect();
    let file = ledger.reges_file(&user(), "Cluj", &ids).unwrap();
    let text = String::from_utf8(file).unwrap();
    for wanted in [
        "<IsProcent>true</IsProcent>",
        kind,
        &format!("<Nume>{name}</Nume>"),
        "<Valoare>5.00</Valoare>",
    ] {
        assert!(text.contains(wanted), "{wanted}: {text}");
    }
    assert!(!text.contains("Spor propriu"), "{text}");

    // Nobody has the bonus any more, but the payroll of February paid it.
    ledger.assign_bonuses(&user(), employee, &[]).unwrap();
    let refused = ledger.delete_bonus(&user(), own.id).unwrap_err();
    assert!(refused.to_string().contains("Spor propriu"), "{refused}");
    ledger.delete_payroll(&user(), id).unwrap();
    ledger.delete_bonus(&user(), own.id).unwrap();
}

/// `Situatie sporuri permanente` of the reference program: 10% of the salary for the time worked, 3 443, is
/// 344 for 136 of 160 hours. A fixed amount has no percentage and no base.
#[test]
fn a_line_keeps_the_base_of_each_bonus() {
    let mut ledger = books();
    let employee = hire(&mut ledger, &popescu("4050"));
    let mut give = |name: &str, percent: &str, on_worked: bool, bases: Vec<i64>| {
        let bonus = Bonus {
            name: name.into(),
            percent: percent.parse().unwrap(),
            ..Bonus::default()
        };
        let bonus = ledger.save_bonus(&user(), None, &bonus).unwrap().id;
        let rule = BonusRule {
            bonus,
            on_worked,
            on_salary: !on_worked,
            bases,
            ..BonusRule::default()
        };
        ledger.save_bonus_rule(&user(), &rule).unwrap();
        bonus
    };
    let worked = give("Spor 02", "10", true, Vec::new());
    let above = give("Spor 03", "5", false, vec![worked]);
    let fixed = give("Spor 04", "7", false, Vec::new());
    let held = [(worked, None), (above, None), (fixed, Some(lei("300")))];
    let held = held.map(|(bonus, amount)| Assignment {
        employee,
        bonus,
        amount,
        ..Assignment::default()
    });
    ledger.assign_bonuses(&user(), employee, &held).unwrap();
    let month = "2026-02".parse().unwrap();
    let id = ledger.create_payroll(&user(), month, None).unwrap().id;
    let input = LineInput {
        unpaid_hours: 24,
        ..LineInput::default()
    };
    ledger
        .save_payroll_line(&user(), id, employee, &input)
        .unwrap();
    let parts = ledger.payroll_parts(id).unwrap();
    let shown: Vec<_> = parts
        .iter()
        .map(|p| (p.name.as_str(), p.percent, p.base, p.amount))
        .collect();
    assert_eq!(
        shown,
        [
            (
                "Spor 02",
                Some(percent("10")),
                Some(lei("3443")),
                lei("344")
            ),
            // 5% of 3 443 and of the 344 of the first one.
            ("Spor 03", Some(percent("5")), Some(lei("3787")), lei("189")),
            ("Spor 04", None, None, lei("300")),
        ]
    );
    let sum: libreconta_core::money::Money = parts.iter().map(|p| p.amount).sum();
    assert_eq!(ledger.payroll_lines(id).unwrap()[0].figures.permanent, sum);
}
