//! The screen of declaration 112: typed values, the mobility clause, a rectifying file
//! and the payment orders of the obligations marked `Preluat`.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;

use common::fiscal::{company, keep, signed_books};
use common::payroll::{hire, popescu};
use common::{day, lei, user};
use libreconta_core::Error;
use libreconta_core::bonus::{Assignment, BonusRule};
use libreconta_core::employee::{Bonus, Employee};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::payment_order::{Chosen, OrderSource};

fn books() -> (Ledger, i64) {
    let mut ledger = signed_books();
    let employee = Employee {
        cnp: "1960101410019".into(),
        hired: Some(day("2026-01-05")),
        health_house: "CJ".into(),
        ..popescu("5000")
    };
    let id = hire(&mut ledger, &employee);
    let mobility = Bonus {
        name: "Clauză de mobilitate".into(),
        percent: "10".parse().unwrap(),
        ..Bonus::default()
    };
    let mobility = ledger.save_bonus(&user(), None, &mobility).unwrap().id;
    ledger
        .save_bonus_rule(
            &user(),
            &BonusRule {
                bonus: mobility,
                amount: lei("0"),
                on_worked: true,
                on_salary: false,
                bases: Vec::new(),
                in_leave: false,
                mobility: true,
            },
        )
        .unwrap();
    ledger
        .assign_bonuses(
            &user(),
            id,
            &[Assignment {
                employee: id,
                bonus: mobility,
                from: None,
                to: None,
                percent: None,
                amount: None,
            }],
        )
        .unwrap();
    let payroll = ledger
        .create_payroll(&user(), "2026-09".parse().unwrap(), None)
        .unwrap()
        .id;
    ledger.validate_payroll(&user(), payroll).unwrap();
    (ledger, payroll)
}

fn value<'a>(xml: &'a str, attribute: &str) -> &'a str {
    let start = xml.find(&format!(" {attribute}=\"")).unwrap() + attribute.len() + 3;
    xml[start..].split('"').next().unwrap()
}

#[test]
fn the_mobility_clause_goes_to_rows_8_5_of_the_declaration() {
    let (mut ledger, payroll) = books();
    // The clause is not on the payroll.
    assert_eq!(ledger.payroll(payroll).unwrap().gross, lei("5000"));
    let file = ledger
        .declaration_112_file(&user(), &company(), payroll, day("2026-10-01"))
        .unwrap();
    keep("d112-mobility", &file);
    assert_eq!(value(&file.xml, "E3_91"), "500", "{}", file.xml);
    assert_eq!(value(&file.xml, "E3_90"), "500");
    assert_eq!(value(&file.xml, "E3_8"), "5500");
    assert_eq!(value(&file.xml, "E1_1"), "5500");
}

#[test]
fn typed_values_replace_the_computed_ones_until_refreshed() {
    let (mut ledger, payroll) = books();
    let screen = ledger.declaration_112_screen(&company(), payroll).unwrap();
    assert_eq!(screen.typed, 0);
    let claim = |screen: &libreconta_core::rest_d112::D112Screen, code: &str| {
        screen
            .claims
            .iter()
            .find(|c| c.code == code)
            .cloned()
            .unwrap()
    };
    let field = |fields: &[libreconta_core::rest_d112::D112Field], name: &str| {
        fields.iter().find(|f| f.name == name).cloned().unwrap()
    };
    let tax = claim(&screen, "602");
    assert_eq!(field(&tax.fields, "A_datorat").label, "Datorat");
    let person = &screen.people[0];
    assert_eq!(person.cnp, "1960101410019");
    // The page `E. Date privind impozitul`.
    let detail = person
        .elements
        .iter()
        .find(|e| e.name == "asiguratE3")
        .unwrap();
    assert_eq!(field(&detail.fields, "E3_14").label, "Venit bază de calcul");

    let changes = BTreeMap::from([
        (field(&tax.fields, "A_datorat").path, "999".to_owned()),
        (field(&detail.fields, "E3_15").path, "999".to_owned()),
    ]);
    ledger
        .save_declaration_112(&user(), payroll, &changes)
        .unwrap();
    let screen = ledger.declaration_112_screen(&company(), payroll).unwrap();
    assert_eq!(screen.typed, 2);
    assert_eq!(field(&claim(&screen, "602").fields, "A_plata").value, "999");
    let file = ledger
        .declaration_112_file(&user(), &company(), payroll, day("2026-10-01"))
        .unwrap();
    assert_eq!(value(&file.xml, "E3_15"), "999");
    let total: i64 = file
        .xml
        .split(" A_plata=\"")
        .skip(1)
        .map(|part| part.split('"').next().unwrap().parse::<i64>().unwrap())
        .sum();
    assert_eq!(value(&file.xml, "totalPlata_A"), total.to_string());

    let wrong = BTreeMap::from([("x/asigurat#0@cnpAsig".to_owned(), "1".to_owned())]);
    assert!(
        ledger
            .save_declaration_112(&user(), payroll, &wrong)
            .is_err()
    );
    ledger.reset_declaration_112(&user(), payroll).unwrap();
    let screen = ledger.declaration_112_screen(&company(), payroll).unwrap();
    assert_eq!(screen.typed, 0);
}

#[test]
fn a_rectifying_file_on_the_day_of_the_initial_one_is_asked_about() {
    let (mut ledger, payroll) = books();
    let today = day("2026-10-01");
    let asking = Actor {
        confirmed: false,
        ..user()
    };
    ledger
        .declaration_112_file(&asking, &company(), payroll, today)
        .unwrap();
    let rectifying = BTreeMap::from([("rectifying".to_owned(), "1".to_owned())]);
    ledger
        .save_declaration_112(&user(), payroll, &rectifying)
        .unwrap();
    let asked = ledger.declaration_112_file(&asking, &company(), payroll, today);
    assert!(matches!(asked, Err(Error::Confirm(_))), "{asked:?}");
    let next = ledger
        .declaration_112_file(&asking, &company(), payroll, day("2026-10-02"))
        .unwrap();
    keep("d112-rectifying", &next);
    assert_eq!(value(&next.xml, "d_rec"), "1");
}

#[test]
fn orders_are_made_for_the_obligations_that_are_taken() {
    let (ledger, _) = books();
    let chosen = [Chosen {
        code: "412".into(),
        amount: None,
        ..Chosen::default()
    }];
    let month = "2026-09".parse().unwrap();
    let orders = ledger
        .payment_orders_chosen(
            &company(),
            OrderSource::Declaration112,
            month,
            day("2026-10-20"),
            &chosen,
        )
        .unwrap();
    assert_eq!(orders.len(), 1);
    assert_eq!(orders[0].lines.len(), 1);
    assert_eq!(orders[0].amount, lei("1250"));
    // Declaration 100 can name an obligation that the books do not have, with an amount.
    let typed = [Chosen {
        code: "103".into(),
        amount: Some(lei("70")),
        ..Chosen::default()
    }];
    let orders = ledger
        .payment_orders_chosen(
            &company(),
            OrderSource::Declaration100,
            "2026-09".parse().unwrap(),
            day("2026-10-20"),
            &typed,
        )
        .unwrap();
    assert_eq!(orders[0].amount, lei("70"));
    assert!(orders[0].details.contains("103"));
    let nothing = [Chosen {
        code: "103".into(),
        amount: Some(lei("0")),
        ..Chosen::default()
    }];
    assert!(
        ledger
            .payment_orders_chosen(
                &company(),
                OrderSource::Declaration100,
                "2026-09".parse().unwrap(),
                day("2026-10-20"),
                &nothing,
            )
            .is_err()
    );
}

/// The reference program lists every obligation; one that the payroll does not have can be typed.
#[test]
fn an_obligation_that_the_payroll_lacks_can_be_typed() {
    let (mut ledger, payroll) = books();
    let screen = ledger.declaration_112_screen(&company(), payroll).unwrap();
    assert_eq!(screen.claims.len(), 20);
    assert_eq!(screen.claims[0].code, "602");
    let typed =
        |value: &str| BTreeMap::from([("/angajatorA+611@A_datorat".to_owned(), value.to_owned())]);
    let xml = |ledger: &mut libreconta_core::ledger::Ledger| {
        ledger
            .declaration_112_file(&user(), &company(), payroll, day("2026-10-01"))
            .unwrap()
            .xml
    };
    let before: i64 = value(&xml(&mut ledger), "totalPlata_A").parse().unwrap();
    ledger
        .save_declaration_112(&user(), payroll, &typed("120"))
        .unwrap();
    let file = xml(&mut ledger);
    assert!(file.contains("A_codOblig=\"611\""), "{file}");
    let after: i64 = value(&file, "totalPlata_A").parse().unwrap();
    assert_eq!(after, before + 120);
    ledger
        .save_declaration_112(&user(), payroll, &typed("0"))
        .unwrap();
    assert!(!xml(&mut ledger).contains("A_codOblig=\"611\""));
}

/// `tip_rec` with the `d_rec` that ANAF's validator takes for it.
#[test]
fn the_kind_of_the_return_sets_whether_it_rectifies() {
    let (mut ledger, payroll) = books();
    for (kind, rectifying, d_rec) in [
        ("2", "0", "1"),
        ("3", "0", "0"),
        ("3", "1", "1"),
        ("4", "0", "1"),
        ("5", "1", "0"),
        ("8", "0", "1"),
        ("9", "0", "1"),
    ] {
        let chosen = BTreeMap::from([
            ("kind".to_owned(), kind.to_owned()),
            ("rectifying".to_owned(), rectifying.to_owned()),
        ]);
        ledger
            .save_declaration_112(&user(), payroll, &chosen)
            .unwrap();
        let file = ledger
            .declaration_112_file(&user(), &company(), payroll, day("2026-10-01"))
            .unwrap();
        keep(&format!("d112-kind-{kind}-{d_rec}"), &file);
        assert_eq!(value(&file.xml, "tip_rec"), kind);
        assert_eq!(value(&file.xml, "d_rec"), d_rec, "tip_rec {kind}");
    }
    let state = BTreeMap::from([("kind".to_owned(), "7".to_owned())]);
    assert!(
        ledger
            .save_declaration_112(&user(), payroll, &state)
            .is_err()
    );
}
