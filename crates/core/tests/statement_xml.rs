//! The file of the yearly statements for ANAF.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;

use common::fiscal::{company, keep};
use common::{day, lei, post, sym, user};
use libreconta_core::account::Sides;
use libreconta_core::company::Company;
use libreconta_core::ledger::{Ledger, Opening};
use libreconta_core::statements::{Edit, EntityType, FormCode, GeneralData};

/// A year with goods, wages, a car and a bank loan, closed month by month.
fn year() -> Ledger {
    let mut ledger = Ledger::in_memory().unwrap();
    for (account, sides) in [
        ("5121", Sides::debit(lei("50000"))),
        ("2133", Sides::debit(lei("60000"))),
        ("2813", Sides::credit(lei("12000"))),
        ("371", Sides::debit(lei("8000"))),
        ("1012", Sides::credit(lei("40000"))),
        ("1061", Sides::credit(lei("6000"))),
        ("1171", Sides::credit(lei("60000"))),
    ] {
        let line = Opening {
            account: sym(account),
            initial: sides,
            prior: Sides::default(),
        };
        ledger.set_opening(&user(), &line).unwrap();
    }
    ledger
        .validate_opening(&user(), "2025-01".parse().unwrap())
        .unwrap();
    for month in 1..=12 {
        let date = format!("2025-{month:02}-15");
        for (debit, credit, amount) in [
            ("4111", "707", "20000"),
            ("5121", "4111", "18000"),
            ("371", "401", "9000"),
            ("401", "5121", "8500"),
            ("607", "371", "8800"),
            ("641", "421", "6000"),
            ("421", "5121", "6000"),
            ("6811", "2813", "1000"),
            ("6051", "401", "300"),
        ] {
            post(&mut ledger, &date, "1", debit, credit, amount);
        }
        if month == 12 {
            post(&mut ledger, "2025-12-31", "1", "698", "4418", "2400");
        }
        ledger.close_vat(&user(), false).unwrap();
        ledger.close_result(&user()).unwrap();
        ledger.close_month(&user()).unwrap();
    }
    ledger
}

fn firm() -> Company {
    Company {
        trade_register: "J12/1234/2010".into(),
        ..company()
    }
}

fn signed(ledger: &mut Ledger) {
    let data = GeneralData {
        administrator: "Popescu Ion".into(),
        prepared_by: "Ionescu Maria".into(),
        capacity: "11".into(),
        ownership: "35".into(),
        average_employees: Some(3),
        ..GeneralData::default()
    };
    ledger.save_general_data(&user(), &data).unwrap();
    let fields = BTreeMap::from([("approved".to_owned(), "1".to_owned())]);
    ledger
        .save_declaration_fields(&user(), "statements", "2025", &fields)
        .unwrap();
}

#[test]
fn the_file_has_the_form_of_the_size_of_the_entity() {
    let mut ledger = year();
    signed(&mut ledger);
    let end = day("2025-12-31");
    for (entity, code, control) in [
        (EntityType::Micro, "1005", "F10_0292"),
        (EntityType::Small, "1003", "F10_0292"),
        (EntityType::Large, "1002", "F10_0852"),
    ] {
        let statement = ledger.statement(end, Some(entity)).unwrap();
        let file = ledger.statement_xml(&firm(), end, Some(entity)).unwrap();
        keep(&format!("s{code}"), &file);
        assert_eq!(
            file.name,
            format!("S{code}_{}_2025-12.xml", firm().tax_code)
        );
        assert!(
            file.xml.contains(&format!("<Bilant{code} ")),
            "{}",
            file.xml
        );
        // The capital is the check sum of the file.
        assert!(file.xml.contains(r#"totalPlata_A="40000""#));
        assert!(file.xml.contains(&format!(r#"{control}="40000""#)));
        for form in FormCode::ALL {
            for row in &statement.form(form).rows {
                for (at, value) in row.values.iter().enumerate() {
                    // Depreciation has no column of scrapping.
                    let column = match (form, at) {
                        (FormCode::F40, 3 | 4) if row.code.as_str() > "020" => 4,
                        _ => at + 1,
                    };
                    if column == 4 && at == 3 && form == FormCode::F40 && !row.open[at] {
                        continue;
                    }
                    let cell = format!(" {}_{}{column}=\"", form.code(), row.code);
                    let written = file
                        .xml
                        .split_once(&cell)
                        .map(|(_, rest)| rest.split('"').next().unwrap().parse::<i64>().unwrap());
                    let zero = value.unwrap_or(0) == 0 || !row.open[at];
                    assert_eq!(written, if zero { None } else { *value }, "{cell}");
                }
            }
        }
    }
}

#[test]
fn what_is_missing_is_named_and_other_years_are_refused() {
    let mut ledger = year();
    let end = day("2025-12-31");
    let said = |ledger: &Ledger, firm: &Company, end| {
        let result = ledger.statement_xml(firm, end, Some(EntityType::Micro));
        result.map(|f| f.xml).unwrap_err().to_string()
    };
    let missing = said(
        &ledger,
        &Company {
            trade_register: String::new(),
            ..company()
        },
        end,
    );
    for part in [
        "registrul comerțului",
        "forma de proprietate",
        "administratorului",
        "aprobate",
    ] {
        assert!(missing.contains(part), "{part}: {missing}");
    }
    signed(&mut ledger);
    let interim = said(&ledger, &firm(), day("2025-06-30"));
    assert!(interim.contains("31.12.2025"), "{interim}");
    let next = said(&ledger, &firm(), day("2026-12-31"));
    assert!(next.contains("31.12.2025"), "{next}");

    // A member of CECCAR signs with a fiscal code of its own.
    let mut general = ledger.general_data().unwrap();
    general.capacity = "22".into();
    ledger.save_general_data(&user(), &general).unwrap();
    assert!(said(&ledger, &firm(), end).contains("CECCAR"));
    let fields = BTreeMap::from([
        ("author_code".to_owned(), "RO 1235".to_owned()),
        ("audit".to_owned(), "1".to_owned()),
    ]);
    ledger
        .save_declaration_fields(&user(), "statements", "2025", &fields)
        .unwrap();
    assert!(said(&ledger, &firm(), end).contains("auditorului"));
}

#[test]
fn a_typed_value_reaches_the_file() {
    let mut ledger = year();
    signed(&mut ledger);
    let end = day("2025-12-31");
    let edit = Edit {
        end,
        entity: EntityType::Micro,
        form: FormCode::F30,
        code: "019".into(),
        column: 1,
        value: Some(3),
    };
    ledger.save_statement_value(&user(), &edit).unwrap();
    let file = ledger
        .statement_xml(&firm(), end, Some(EntityType::Micro))
        .unwrap();
    assert!(file.xml.contains(r#"F30_0192="3""#));
}

/// Money on every account that can hold some, a different sum on each: whatever a form
/// misses or takes twice shows in its totals.
#[test]
fn every_account_of_the_chart_reaches_the_forms() {
    let mut ledger = Ledger::in_memory().unwrap();
    // A machine half worn out, for the columns of form 40.
    for (account, sides) in [
        ("2133", Sides::debit(lei("60000"))),
        ("2813", Sides::credit(lei("30000"))),
        ("1171", Sides::credit(lei("30000"))),
    ] {
        let line = Opening {
            account: sym(account),
            initial: sides,
            prior: Sides::default(),
        };
        ledger.set_opening(&user(), &line).unwrap();
    }
    ledger
        .validate_opening(&user(), "2025-01".parse().unwrap())
        .unwrap();
    let chart = ledger.accounts().unwrap();
    let parents: Vec<String> = chart.iter().map(|a| a.symbol.to_string()).collect();
    let mut amount = 1000;
    for symbol in &parents {
        let whole = parents
            .iter()
            .any(|other| other.len() > symbol.len() && other.starts_with(symbol.as_str()));
        // The tax of account 695 ended, and its rows must stay empty.
        if whole || !symbol.starts_with(['6', '7']) || symbol == "695" {
            continue;
        }
        amount += 7;
        let amount = amount.to_string();
        // 709 lowers the income, and 609 the expenses.
        let expense = symbol.starts_with('6') != ["609", "709"].contains(&symbol.as_str());
        let (debit, credit) = if expense {
            (symbol.as_str(), "5121")
        } else {
            ("5121", symbol.as_str())
        };
        post(&mut ledger, "2025-01-15", "1", debit, credit, &amount);
    }
    post(&mut ledger, "2025-01-15", "1", "5121", "1012", "500000");
    for _ in 1..=12 {
        ledger.close_vat(&user(), false).unwrap();
        ledger.close_result(&user()).unwrap();
        ledger.close_month(&user()).unwrap();
    }
    signed(&mut ledger);
    let end = day("2025-12-31");
    for entity in [EntityType::Micro, EntityType::Small, EntityType::Large] {
        let statement = ledger.statement(end, Some(entity)).unwrap();
        assert_eq!(statement.problems, Vec::<String>::new(), "{entity:?}");
        for check in &statement.checks {
            assert!(check.ok, "{entity:?}: {} {}", check.rule, check.detail);
        }
        let file = ledger.statement_xml(&firm(), end, Some(entity)).unwrap();
        keep(&format!("s-all-{}", entity.code()), &file);
    }
}

/// A current account that is overdrawn is a debt of the balance sheet (OMFP 1802/2014 does
/// not let it lower the cash), and no account is left out.
#[test]
fn an_overdraft_stands_with_the_debts() {
    let mut ledger = year();
    post(&mut ledger, "2025-12-30", "OD", "231", "5124", "30000");
    signed(&mut ledger);
    let end = day("2025-12-31");
    for (entity, debts) in [(EntityType::Micro, "013"), (EntityType::Large, "046")] {
        let statement = ledger.statement(end, Some(entity)).unwrap();
        assert_eq!(statement.problems, Vec::<String>::new(), "{entity:?}");
        for check in &statement.checks {
            assert!(check.ok, "{entity:?}: {} {}", check.rule, check.detail);
        }
        let f10 = &statement.forms[0];
        let row = f10.rows.iter().find(|r| r.code == debts).unwrap();
        assert!(
            row.values[1] >= Some(30_000),
            "{entity:?}: {:?}",
            row.values
        );
    }
}
