//! The formulas that the user changes in the financial statements, the correlations and the
//! explanatory notes.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::company;
use common::record_event;
use common::{closed_january, day, lei, post, sym, user};
use libreconta_core::Error;
use libreconta_core::account::{Account, Function, Sides};
use libreconta_core::asset::{Asset, AssetEvent, EventKind};
use libreconta_core::ledger::{Actor, Ledger, Opening};
use libreconta_core::statements::{
    Edit, EntityType, FormCode, FormulaEdit, GeneralData, Note, Row, Statement,
};

const END: &str = "2026-12-31";

fn opened(balances: &[(&str, Sides)]) -> Ledger {
    let mut ledger = Ledger::in_memory().unwrap();
    for (account, initial) in balances {
        let line = Opening {
            account: sym(account),
            initial: *initial,
            prior: Sides::default(),
        };
        ledger.set_opening(&user(), &line).unwrap();
    }
    ledger
        .validate_opening(&user(), "2026-01".parse().unwrap())
        .unwrap();
    ledger
}

fn formula(form: FormCode, code: &str, column: usize, text: &str) -> FormulaEdit {
    FormulaEdit {
        entity: EntityType::Small,
        form,
        code: code.into(),
        column,
        formula: text.into(),
    }
}

fn typed(form: FormCode, code: &str, column: usize, value: Option<i64>) -> Edit {
    Edit {
        end: day(END),
        entity: EntityType::Small,
        form,
        code: code.into(),
        column,
        value,
    }
}

fn small(ledger: &Ledger) -> Statement {
    ledger.statement(day(END), Some(EntityType::Small)).unwrap()
}

fn row<'a>(statement: &'a Statement, form: FormCode, code: &str) -> &'a Row {
    let rows = &statement.form(form).rows;
    rows.iter().find(|r| r.code == code).unwrap()
}

fn note(ledger: &Ledger, number: u8) -> Note {
    let notes = ledger
        .statement_notes(&company(), day(END), Some(EntityType::Small))
        .unwrap();
    notes
        .notes
        .into_iter()
        .find(|n| n.number == number)
        .unwrap()
}

fn cells(note: &Note, code: &str) -> Vec<Option<i64>> {
    let row = note.rows.iter().find(|r| r.code == code).unwrap();
    row.values.clone()
}

/// The reference program shows `(5112, d) + (512, d) ...`, `r9 + r11 ...` and `max(..., 0)`.
#[test]
fn formulas_are_shown_and_kept_as_saga_writes_them() {
    let mut ledger = closed_january();
    let statement = small(&ledger);
    let shown = |form, code| row(&statement, form, code).formulas.clone();
    assert_eq!(
        shown(FormCode::F10, "008"),
        ["(5112, d) + (512, d) + (531, d) + (532, d) + (541, d) + (542, d)"]
    );
    assert_eq!(
        shown(FormCode::F10, "014"),
        ["r9 + r11 - r13 - r20 - r23 - r26"]
    );
    assert_eq!(shown(FormCode::F20, "043"), ["max(r16 - r42, 0)"]);
    assert_eq!(shown(FormCode::F20, "004"), ["(709, d)"]);
    // Row 10 of form 40: the same accounts, for balances and for the turnover of the year.
    assert_eq!(
        shown(FormCode::F40, "010"),
        [
            "(213, d) + (223, d)",
            "(213, d) + (223, d)",
            "(213, c) + (223, c)",
            ""
        ]
    );
    // What the program counts, and arrears, have no formula.
    assert_eq!(shown(FormCode::F30, "001"), Vec::<String>::new());
    assert_eq!(shown(FormCode::F30, "004"), Vec::<String>::new());

    ledger
        .save_statement_formula(&user(), &formula(FormCode::F10, "008", 0, "(5121,D)+100"))
        .unwrap();
    let statement = small(&ledger);
    let changed = row(&statement, FormCode::F10, "008");
    assert_eq!(changed.formulas, ["(5121, d) + 100"]);
    assert_ne!(changed.standard, changed.formulas);
    assert_eq!(changed.values, [Some(1601), Some(1601)]);
    // The formula of another size of entity stays.
    let micro = ledger.statement(day(END), Some(EntityType::Micro)).unwrap();
    assert_eq!(row(&micro, FormCode::F10, "008").values[1], Some(1501));
    // The standard text typed again is no change.
    let standard = changed.standard[0].clone();
    ledger
        .save_statement_formula(&user(), &formula(FormCode::F10, "008", 0, &standard))
        .unwrap();
    assert_eq!(
        ledger
            .restore_statement_formulas(&user(), EntityType::Small, day(END))
            .unwrap(),
        (0, 0)
    );
}

#[test]
fn a_formula_reads_one_analytic_of_an_account() {
    let mut ledger = opened(&[
        ("5121", Sides::debit(lei("900"))),
        ("1012", Sides::credit(lei("900"))),
    ]);
    for analytic in ["621.01", "621.02"] {
        let account = Account {
            symbol: sym(analytic),
            name: analytic.to_owned(),
            function: Function::Asset,
            blocked: false,
            closing_account: None,
        };
        ledger.add_account(&user(), &account).unwrap();
    }
    post(&mut ledger, "2026-01-10", "1", "621.01", "5121", "300");
    post(&mut ledger, "2026-01-10", "2", "621.02", "5121", "50");
    // The order puts the persons among the wages: rows 23 and 32 of form 20.
    for (code, text) in [
        (
            "023",
            "(641, d) + (642, d) + (643, d) + (644, d) + (621.01, d)",
        ),
        ("032", "(621, d) - (621.01, d)"),
    ] {
        ledger
            .save_statement_formula(&user(), &formula(FormCode::F20, code, 0, text))
            .unwrap();
    }
    let statement = small(&ledger);
    let value = |code| statement.form(FormCode::F20).value(code, 1);
    assert_eq!([value("023"), value("032"), value("042")], [300, 50, 350]);
}

#[test]
fn doubtful_formulas_are_asked_about_and_wrong_ones_refused() {
    let mut ledger = closed_january();
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let mut save = |form, code, column, text: &str| {
        ledger.save_statement_formula(&careful, &formula(form, code, column, text))
    };
    for asked in ["(5999, d)", "(5121, d) + 5311"] {
        let answer = save(FormCode::F10, "008", 0, asked);
        assert!(matches!(answer, Err(Error::Confirm(_))), "{asked}");
    }
    for (form, code, column, text, why) in [
        (FormCode::F10, "009", 0, "r9", "depinde de ea însăși"),
        (FormCode::F10, "009", 0, "r5 + r99", "rândul 99 nu există"),
        (FormCode::F10, "009", 1, "r5", "nu are formulă"),
        (FormCode::F30, "001", 0, "r2", "nu are formulă"),
        (FormCode::F30, "006", 0, "(401, c)", "nu are formulă"),
    ] {
        let said = save(form, code, column, text).unwrap_err().to_string();
        assert!(said.contains(why), "{text}: {said}");
    }
}

#[test]
fn the_reset_brings_back_formulas_and_drops_typed_amounts_of_the_date() {
    let mut ledger = closed_january();
    ledger
        .save_statement_formula(&user(), &formula(FormCode::F10, "008", 0, "(5121, d) + 1"))
        .unwrap();
    for (form, code) in [(FormCode::F10, "007"), (FormCode::N4, "003")] {
        ledger
            .save_statement_value(&user(), &typed(form, code, 1, Some(77)))
            .unwrap();
    }
    let other = Edit {
        end: day("2026-06-30"),
        ..typed(FormCode::F10, "007", 1, Some(5))
    };
    ledger.save_statement_value(&user(), &other).unwrap();
    assert_eq!(
        ledger
            .restore_statement_formulas(&user(), EntityType::Small, day(END))
            .unwrap(),
        (1, 2)
    );
    let statement = small(&ledger);
    let cash = row(&statement, FormCode::F10, "008");
    assert_eq!(
        (cash.values[1], &cash.formulas),
        (Some(1501), &cash.standard)
    );
    assert_eq!(statement.form(FormCode::F10).value("007", 1), 0);
    // The half-year statements keep what was typed for them.
    let june = ledger
        .statement(day("2026-06-30"), Some(EntityType::Small))
        .unwrap();
    assert_eq!(june.form(FormCode::F10).value("007", 1), 5);
    assert_eq!(
        ledger
            .clear_statement_values(&user(), day("2026-06-30"), EntityType::Small)
            .unwrap(),
        1
    );
}

#[test]
fn form_40_takes_a_formula_for_each_column() {
    let mut ledger = opened(&[
        ("2133", Sides::debit(lei("60000"))),
        ("1012", Sides::credit(lei("60000"))),
    ]);
    post(&mut ledger, "2026-02-01", "1", "2131", "404", "5000");
    post(&mut ledger, "2026-03-01", "2", "6583", "2133", "1000");
    let values = |ledger: &Ledger| row(&small(ledger), FormCode::F40, "010").values.clone();
    let plain = [Some(60_000), Some(5000), Some(1000), None, Some(64_000)];
    assert_eq!(values(&ledger), plain);
    for (column, text) in [(1, "(2131, d)"), (3, "(2133, d)")] {
        ledger
            .save_statement_formula(&user(), &formula(FormCode::F40, "010", column, text))
            .unwrap();
    }
    assert_eq!(
        values(&ledger),
        [Some(60_000), Some(5000), Some(1000), None, Some(59_000)]
    );
    // The balance no longer follows from the movements, and the program says so.
    let statement = small(&ledger);
    let fault = statement
        .checks
        .iter()
        .find(|c| !c.ok && c.rule.contains("sold final"))
        .unwrap();
    assert!(
        fault.detail.contains("59 000 lei") && fault.detail.contains("64 000 lei"),
        "{}",
        fault.detail
    );
}

/// The reference program shows a typed 999 against the 1 501 of the rows as `C2:1501 # 999`.
#[test]
fn a_broken_correlation_has_its_rows_and_both_amounts() {
    let mut ledger = closed_january();
    assert!(
        small(&ledger)
            .checks
            .iter()
            .all(|c| c.ok && c.detail.is_empty())
    );
    ledger
        .save_statement_value(&user(), &typed(FormCode::F10, "049", 1, Some(999)))
        .unwrap();
    let statement = small(&ledger);
    let failed: Vec<_> = statement.checks.iter().filter(|c| !c.ok).collect();
    let rules: Vec<_> = failed.iter().map(|c| c.rule.as_str()).collect();
    assert_eq!(
        rules,
        [
            "F10 rd. 49 = 46 + 47 + 48",
            "F10 rd. 49 = rd. 4 + 9 + 10 - 13 - 16 - 17 - 18"
        ]
    );
    assert_eq!(
        failed[0].detail,
        "Sold la 31.12.2026: „CAPITALURI - TOTAL” (F10 rd. 49) este 999 lei, iar rândurile dau \
         2 001 lei. Diferența este de 1 002 lei."
    );
}

/// ANAF's validator refuses a share of the capital below zero, and one above 100.
#[test]
fn a_share_of_the_capital_is_between_0_and_100() {
    let mut ledger = closed_january();
    for share in [-7, 101] {
        ledger
            .save_statement_value(&user(), &typed(FormCode::F30, "145", 1, Some(share)))
            .unwrap();
        let statement = small(&ledger);
        let failed: Vec<_> = statement.checks.iter().filter(|c| !c.ok).collect();
        assert_eq!(failed.len(), 1);
        assert!(
            failed[0]
                .detail
                .contains(&format!("procentul este {share}."))
        );
    }
}

#[test]
fn the_pages_and_the_section_rows_of_the_forms() {
    let statement = small(&closed_january());
    let sheet = statement.form(FormCode::F10);
    assert_eq!(sheet.rows[0].above[0].text, "A. ACTIVE IMOBILIZATE");
    assert!(sheet.pages.is_empty());
    let data = statement.form(FormCode::F30);
    let pages: Vec<_> = data.pages.iter().map(|p| p.columns.len()).collect();
    assert_eq!(pages, [2, 3, 2, 1, 2]);
    assert_eq!(data.pages[2].columns, ["31.12.2025", "31.12.2026"]);
    let added = row(&statement, FormCode::F30, "301");
    assert_eq!((added.number.as_str(), added.page), ("17a", 1));
    assert!(
        row(&statement, FormCode::F10, "013")
            .label
            .contains("ct. 161 + 162")
    );
}

/// Rows 19 and 20 of form 30, and the accounts that the order added to it.
#[test]
fn form_30_has_the_employees_and_the_accounts_of_the_order() {
    let mut ledger = opened(&[]);
    post(&mut ledger, "2026-01-31", "1", "646", "436", "117");
    post(&mut ledger, "2026-01-31", "2", "4111", "704", "1000");
    post(&mut ledger, "2026-01-31", "3", "117", "467", "40");
    let data = GeneralData {
        average_employees: Some(4),
        ..GeneralData::default()
    };
    ledger.save_general_data(&user(), &data).unwrap();
    let statement = small(&ledger);
    let value = |code| statement.form(FormCode::F30).value(code, 1);
    assert_eq!([value("019"), value("020")], [4, 0]);
    assert_eq!([value("057"), value("113"), value("122")], [1000, 117, 40]);
    assert_eq!(value("095"), 157);
    assert_eq!(statement.form(FormCode::F10).value("013", 1), 157);
}

/// A machine kept, one bought, and one sold in the year.
fn with_assets() -> Ledger {
    let mut ledger = opened(&[
        ("2132", Sides::debit(lei("20000"))),
        ("2813", Sides::credit(lei("5000"))),
        ("1511", Sides::credit(lei("700"))),
        ("491", Sides::credit(lei("300"))),
        ("1621", Sides::credit(lei("4000"))),
        ("1012", Sides::credit(lei("10000"))),
    ]);
    let asset = |name: &str, date: &str, value: &str, remaining: Option<&str>| Asset {
        name: name.into(),
        class: "2.2.9.".into(),
        date: Some(day(date)),
        value: lei(value),
        months: 100,
        remaining: remaining.map(lei),
        remaining_months: remaining.map(|_| 50),
        ..Asset::default()
    };
    for new in [
        asset("STRUNG", "2024-05-10", "12000", Some("9000")),
        asset("FREZA", "2024-05-10", "8000", Some("6000")),
        asset("LAPTOP", "2026-01-12", "3000", None),
    ] {
        ledger.save_asset(&user(), None, &new).unwrap();
    }
    post(&mut ledger, "2026-01-12", "F1", "2132", "404", "3000");
    for month in 1..=12 {
        if month == 6 {
            let sold = ledger.assets().unwrap()[1].asset.id;
            let event = AssetEvent {
                id: 0,
                asset: sold,
                kind: EventKind::Scrapping,
                date: day("2026-06-20"),
                document: "PV1".into(),
                amount: lei("0"),
                months: 0,
                note: String::new(),
            };
            let event = record_event(&mut ledger, &event).unwrap();
            ledger.book_disposal(&user(), sold, event).unwrap();
        }
        if month == 12 {
            post(&mut ledger, "2026-12-20", "V1", "4111", "707", "90000");
            post(&mut ledger, "2026-12-20", "C1", "607", "401", "30000");
            post(&mut ledger, "2026-12-20", "P1", "6812", "1512", "200");
            post(&mut ledger, "2026-12-20", "P2", "1511", "7812", "500");
            post(&mut ledger, "2026-12-20", "D1", "666", "5186", "400");
        }
        ledger.close_depreciation(&user()).unwrap();
        ledger.close_vat(&user(), false).unwrap();
        ledger.close_result(&user()).unwrap();
        if month == 12 {
            post(&mut ledger, "2026-12-31", "RL", "129", "1061", "2000");
            post(&mut ledger, "2026-12-31", "PR", "129", "117", "150");
        }
        ledger.close_month(&user()).unwrap();
    }
    ledger
}

#[test]
fn note_1_follows_each_asset_and_agrees_with_form_40() {
    let mut ledger = with_assets();
    let assets = note(&ledger, 1);
    assert_eq!(assets.hints, Vec::<String>::new());
    let names: Vec<_> = assets.rows.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(names, ["STRUNG", "FREZA", "LAPTOP", "TOTAL"]);
    let lei = |row: &Row| -> Vec<i64> { row.values.iter().map(|v| v.unwrap() / 100).collect() };
    // 9 000 left over 50 months is 180 a month.
    assert_eq!(
        lei(&assets.rows[0]),
        [12_000, 0, 0, 12_000, 3000, 2160, 0, 5160]
    );
    // Six months at 120 were added before it went out.
    assert_eq!(lei(&assets.rows[1]), [8000, 0, 8000, 0, 2000, 720, 2720, 0]);
    // Bought in January, so eleven months at 30.
    assert_eq!(lei(&assets.rows[2]), [0, 3000, 0, 3000, 0, 330, 0, 330]);
    let total = lei(&assets.rows[3]);
    let statement = small(&ledger);
    let form = statement.form(FormCode::F40);
    let of = |code: &str| [0, 1, 2, 4].map(|c| form.value(code, c));
    assert_eq!(total[..4], of("020"));
    assert_eq!(total[4..], of("035"));

    // A typed cell counts in its row and in the total; hundredths, as the table shows them.
    let code = assets.rows[0].code.clone();
    ledger
        .save_statement_value(&user(), &typed(FormCode::N1, &code, 1, Some(50_050)))
        .unwrap();
    let assets = note(&ledger, 1);
    assert_eq!(assets.rows[0].values[3], Some(1_250_050));
    assert_eq!(assets.rows[3].values[3], Some(1_550_050));
    assert!(assets.hints[0].contains("15 501 lei") && assets.hints[0].contains("15 000 lei"));
    let unknown = typed(FormCode::N1, "total", 1, Some(1));
    assert!(ledger.save_statement_value(&user(), &unknown).is_err());
}

#[test]
fn notes_2_to_5_are_filled_from_the_books() {
    let mut ledger = with_assets();
    let provisions = note(&ledger, 2);
    let four = |code: &str| {
        let v = cells(&provisions, code);
        [v[0], v[1], v[2], v[4]].map(Option::unwrap)
    };
    assert_eq!(four("002"), [700, 0, 500, 200]);
    assert_eq!(four("003"), [0, 200, 0, 200]);
    assert_eq!(four("001"), [700, 200, 500, 400]);
    assert_eq!(four("032"), [1000, 200, 500, 700]);

    let statement = small(&ledger);
    let profit = statement.form(FormCode::F20).value("069", 1);
    let shares = note(&ledger, 3);
    let amounts: Vec<_> = shares.rows.iter().map(|r| r.values[0]).collect();
    let left = profit - 2150;
    assert_eq!(
        amounts,
        [
            Some(profit),
            Some(2000),
            Some(150),
            Some(0),
            Some(0),
            Some(left)
        ]
    );
    assert_eq!(shares.hints, Vec::<String>::new());

    // The expenses are not split yet, so no result is shown and the program says how much.
    let analysis = note(&ledger, 4);
    let expenses = statement.form(FormCode::F20).value("042", 1);
    assert_eq!(cells(&analysis, "001")[1], Some(90_000));
    for code in ["002", "006", "010"] {
        assert_eq!(cells(&analysis, code)[1], None, "{code}");
    }
    assert_eq!(analysis.hints.len(), 1, "{:?}", analysis.hints);
    ledger
        .save_statement_formula(&user(), &formula(FormCode::N4, "003", 0, "(607, d)"))
        .unwrap();
    ledger
        .save_statement_value(
            &user(),
            &typed(FormCode::N4, "008", 1, Some(expenses - 30_000)),
        )
        .unwrap();
    let analysis = note(&ledger, 4);
    assert_eq!(analysis.hints, Vec::<String>::new());
    assert_eq!(cells(&analysis, "006")[1], Some(60_000));
    assert_eq!(
        cells(&analysis, "010")[1],
        Some(statement.form(FormCode::F20).value("043", 1))
    );

    // Claims and debts are those of the balance sheet, by term.
    let terms = note(&ledger, 5);
    let sheet = statement.form(FormCode::F10);
    assert_eq!(cells(&terms, "015")[0], Some(sheet.value("006", 1)));
    let debts = cells(&terms, "023")[0].unwrap() + cells(&terms, "032")[0].unwrap();
    assert_eq!(debts, sheet.value("013", 1) + sheet.value("016", 1));
    assert_eq!(
        cells(&terms, "007"),
        [Some(90_000), Some(90_000), None, None]
    );
    assert_eq!(cells(&terms, "019"), [Some(4000), None, None, None]);
    assert!(terms.hints[0].contains("4 000 lei"), "{:?}", terms.hints);
    for (code, column, value) in [("019", 2, 3000), ("019", 3, 1000), ("007", 2, 10_000)] {
        ledger
            .save_statement_value(&user(), &typed(FormCode::N5, code, column, Some(value)))
            .unwrap();
    }
    let terms = note(&ledger, 5);
    assert_eq!(
        cells(&terms, "007"),
        [Some(90_000), Some(80_000), Some(10_000), None]
    );
    assert!(
        !terms.hints.iter().any(|h| h.contains("Rd. 19")),
        "{:?}",
        terms.hints
    );
}

#[test]
fn note_9_computes_only_what_has_a_base() {
    let mut ledger = with_assets();
    let statement = small(&ledger);
    let sheet = statement.form(FormCode::F10);
    let indicators = note(&ledger, 9);
    assert_eq!(indicators.rows.len(), 12);
    // Current liquidity in hundredths, half away from zero.
    let expected =
        (sheet.value("009", 1) * 200 + sheet.value("013", 1)) / (sheet.value("013", 1) * 2);
    assert_eq!(cells(&indicators, "001")[0], Some(expected));
    // (gross profit + interest) / interest, with an interest of 400.
    let gross = statement.form(FormCode::F20).value("064", 1);
    assert_eq!(cells(&indicators, "004")[0], Some((gross + 400 + 2) / 4));
    let stock = indicators.rows.iter().find(|r| r.code == "005").unwrap();
    assert_eq!(stock.values[0], None);
    assert!(stock.detail.contains("nota 4"), "{}", stock.detail);
    ledger
        .save_statement_value(&user(), &typed(FormCode::N4, "003", 1, Some(45_000)))
        .unwrap();
    // Gross margin: (90 000 - 45 000) / 90 000.
    assert_eq!(cells(&note(&ledger, 9), "012")[0], Some(5000));
}

#[test]
fn the_texts_of_the_notes_are_kept_for_their_date() {
    let mut ledger = with_assets();
    let staff = note(&ledger, 8);
    assert!(!staff.own_text && staff.text.contains("Numărul mediu de salariați"));
    let said = "Societatea nu are salariați.\nAdministratorul nu este plătit.";
    ledger
        .save_statement_note(&user(), day(END), 8, Some(said))
        .unwrap();
    let kept = note(&ledger, 8);
    assert_eq!((kept.text.as_str(), kept.own_text), (said, true));
    let june = ledger
        .statement_notes(&company(), day("2026-06-30"), Some(EntityType::Small))
        .unwrap();
    assert!(!june.notes[7].own_text);
    ledger
        .save_statement_note(&user(), day(END), 8, None)
        .unwrap();
    assert_eq!(note(&ledger, 8).text, staff.text);

    assert!(
        ledger
            .save_statement_note(&user(), day(END), 11, Some("x"))
            .is_err()
    );
    assert!(
        ledger
            .statement_notes(&company(), day(END), Some(EntityType::Micro))
            .is_err()
    );
    let large = ledger
        .statement_notes(&company(), day(END), Some(EntityType::Large))
        .unwrap();
    let numbers: Vec<_> = large.notes.iter().map(|n| n.number).collect();
    assert_eq!(numbers, (1..=10).collect::<Vec<u8>>());
}
