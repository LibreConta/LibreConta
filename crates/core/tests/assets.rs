//! Fixed assets. The first test repeats what was observed in the reference program.
#![allow(clippy::unwrap_used)]

mod common;

use common::balance;
use common::{books, day, draft, entries, header, lei, line, supplier, sym, user};
use common::{record_event, take_back};
use libreconta_core::Error;
use libreconta_core::asset::{Asset, AssetEvent, AssetState, EventKind, Method};
use libreconta_core::closing::Step;
use libreconta_core::document::Direction;
use libreconta_core::ledger::{Actor, Ledger, VatMode};
use libreconta_core::period::Month;

fn asset(name: &str, date: &str, value: &str, months: u32) -> Asset {
    Asset {
        name: name.into(),
        class: "2.2.9.".into(),
        date: Some(day(date)),
        value: lei(value),
        months,
        ..Asset::default()
    }
}

fn add(ledger: &mut Ledger, asset: &Asset) -> i64 {
    ledger.save_asset(&user(), None, asset).unwrap().id
}

fn state(ledger: &Ledger, id: i64) -> AssetState {
    let all = ledger.assets().unwrap();
    all.into_iter().find(|a| a.asset.id == id).unwrap()
}

/// The amounts of the next `months` of depreciation, closing each month.
fn run(ledger: &mut Ledger, months: usize) -> Vec<String> {
    (0..months)
        .map(|_| {
            let made = ledger.close_depreciation(&user()).unwrap();
            ledger.close_vat(&user(), false).ok();
            ledger.close_result(&user()).unwrap();
            ledger.close_month(&user()).unwrap();
            made.iter()
                .map(|e| e.amount.to_string())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

#[test]
fn laptop_as_the_reference() {
    let mut ledger = books();
    let mut settings = ledger.settings().unwrap();
    settings.vat = VatMode::None;
    ledger.save_settings(&user(), &settings).unwrap();

    let classes = ledger.asset_classes().unwrap();
    for (code, years) in [
        ("1.1.1.", 40),
        ("1.1.1.1.", 28),
        ("1.1.17.", 24),
        ("2.2.9.", 2),
    ] {
        let class = classes.iter().find(|c| c.code == code).unwrap();
        assert_eq!(class.years, Some(years), "{code}");
    }
    let defaults = ledger.class_defaults("2.2.9.").unwrap();
    assert_eq!(defaults.months, 24);
    assert_eq!(defaults.account, Some(sym("2132")));
    assert_eq!(defaults.depreciation_account, Some(sym("2813")));
    assert_eq!(defaults.expense_account, sym("6811"));

    let id = add(&mut ledger, &asset("LAPTOP", "2026-01-10", "6000", 0));
    let new = state(&ledger, id);
    assert_eq!((new.asset.number.as_str(), new.asset.months), ("1", 24));
    assert_eq!(new.asset.account, Some(sym("2132")));
    assert_eq!(new.asset.depreciation_account, Some(sym("2813")));
    assert_eq!(new.asset.expense_account, Some(sym("6811")));

    // January: the asset came in this month, so the note is empty.
    assert!(ledger.close_depreciation(&user()).unwrap().is_empty());
    assert!(ledger.closing_state().unwrap().depreciation_done);
    ledger.close_result(&user()).unwrap();
    ledger.close_month(&user()).unwrap();

    let made = ledger.close_depreciation(&user()).unwrap();
    assert_eq!(made.len(), 1);
    let e = &made[0];
    assert_eq!(e.date, day("2026-02-28"));
    assert_eq!(e.document, "");
    assert_eq!((e.debit.as_str(), e.credit.as_str()), ("6811", "2813"));
    assert_eq!(e.amount, lei("250"));
    assert_eq!(e.explanation, "Amort. LAPTOP");
    let after = state(&ledger, id);
    assert_eq!(after.asset.remaining, Some(lei("5750")));
    assert_eq!(after.asset.remaining_months, Some(23));
    assert_eq!(after.monthly, lei("250"));
    assert_eq!(after.recorded, lei("250"));
    ledger.close_result(&user()).unwrap();
    ledger.close_month(&user()).unwrap();
}

/// The reference program offers the class 2 lines of a purchase to "Imobilizări" after "Validez".
#[test]
fn a_validated_purchase_offers_its_assets() {
    use common::{draft, header, line, supplier};
    use libreconta_core::document::Direction;
    let mut ledger = common::books();
    let from = supplier(&mut ledger);
    let named = |name: &str, value: &str, account: &str| libreconta_core::document::NewLine {
        name: name.into(),
        ..line("1", value, account)
    };
    let id = draft(
        &mut ledger,
        &header(Direction::In, "F7", from, "2026-01-10"),
        &[
            named("STRUNG", "9000", "2131"),
            named("PROGRAM", "3000", "208"),
            named("TEREN", "100", "2111"),
            named("IN CURS", "50", "231"),
            named("SERVICIU", "10", "628"),
        ],
    );
    assert!(ledger.asset_suggestions(id).unwrap().is_empty());
    ledger.validate_documents(&common::user(), &[id]).unwrap();
    let found = ledger.asset_suggestions(id).unwrap();
    let rows: Vec<_> = found
        .iter()
        .map(|a| {
            (
                a.name.as_str(),
                a.value.to_string(),
                a.document.as_str(),
                a.intangible,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("STRUNG", "9000.00".to_owned(), "F7", false),
            ("PROGRAM", "3000.00".to_owned(), "F7", true),
        ]
    );
}

#[test]
fn class_and_accounts_are_mandatory() {
    let mut ledger = books();
    let mut new = asset("X", "2026-01-10", "100", 12);
    new.class = String::new();
    assert!(matches!(
        ledger.save_asset(&user(), None, &new),
        Err(Error::MissingField("Cod clasă"))
    ));
    // A title of a group has no duration.
    new.class = "2.2.".into();
    assert!(ledger.save_asset(&user(), None, &new).is_err());
    // A class of the user's own says nothing about the accounts.
    let own = libreconta_core::asset::AssetClass {
        code: "9.1.".into(),
        name: "Programe informatice".into(),
        years: Some(3),
    };
    ledger.save_asset_class(&user(), &own).unwrap();
    new.class = "9.1.".into();
    assert!(matches!(
        ledger.save_asset(&user(), None, &new),
        Err(Error::MissingField("Cont"))
    ));
    new.account = Some(sym("208"));
    assert!(matches!(
        ledger.save_asset(&user(), None, &new),
        Err(Error::MissingField("Cont amortizare"))
    ));
    new.depreciation_account = Some(sym("2808"));
    add(&mut ledger, &new);
    assert!(matches!(
        ledger.delete_asset_class(&user(), "9.1."),
        Err(Error::InUse(_))
    ));
    assert!(ledger.delete_account(&user(), &sym("208")).is_err());
}

#[test]
fn the_last_month_takes_the_rest_and_undo_goes_back() {
    let mut ledger = books();
    let id = add(&mut ledger, &asset("X", "2026-01-31", "1000", 3));
    assert_eq!(run(&mut ledger, 1), [""]);
    assert_eq!(run(&mut ledger, 2), ["333.33", "333.34"]);
    ledger.close_depreciation(&user()).unwrap();
    assert_eq!(state(&ledger, id).asset.remaining, Some(lei("0")));
    assert_eq!(state(&ledger, id).monthly, lei("0"));
    assert!(matches!(
        ledger.delete_asset(&user(), id),
        Err(Error::InUse(_))
    ));
    ledger.close_result(&user()).unwrap();
    assert!(matches!(
        ledger.undo_step(&user(), Step::Depreciation),
        Err(Error::UndoFirst(_))
    ));
    ledger.undo_step(&user(), Step::Result).unwrap();
    ledger.undo_step(&user(), Step::Depreciation).unwrap();
    assert_eq!(state(&ledger, id).asset.remaining, Some(lei("333.33")));
    assert_eq!(run(&mut ledger, 2), ["333.33", ""]);
    assert_eq!(
        entries(&ledger)
            .iter()
            .filter(|e| e.starts_with("6811=2813"))
            .count(),
        3
    );
}

/// The reference program, 1 000.00 over 24 months: each month is what is left over the months left.
#[test]
fn each_month_rounds_what_is_left() {
    let mut ledger = books();
    let id = add(&mut ledger, &asset("X", "2026-01-10", "1000", 24));
    let plan = ledger.asset_plan(id).unwrap();
    let short: Vec<usize> = (1..=plan.len())
        .filter(|n| plan[n - 1].amount == lei("41.66"))
        .collect();
    assert_eq!(short, [10, 12, 14, 16, 18, 20, 22, 24]);
    let total: libreconta_core::money::Money = plan.iter().map(|l| l.amount).sum();
    assert_eq!(total, lei("1000"));
}

/// An asset bought before the books has had its depreciation of those months, without
/// anybody typing it, and nothing marks it as changed by hand.
#[test]
fn an_asset_taken_over_has_the_months_before_the_books() {
    let mut ledger = books();
    let id = add(&mut ledger, &asset("X", "2025-03-10", "2400", 24));
    let now = state(&ledger, id);
    assert_eq!(now.recorded, lei("900"));
    assert_eq!(now.asset.remaining_months, Some(15));
    assert_eq!((now.monthly, now.hand_edited), (lei("100"), false));
    // Until something is booked, the figures follow what is changed.
    let dearer = asset("X", "2025-03-10", "4800", 24);
    ledger.save_asset(&user(), Some(id), &dearer).unwrap();
    assert_eq!(state(&ledger, id).recorded, lei("1800"));
}

#[test]
fn income_and_expenses_ask_about_missing_depreciation() {
    let mut ledger = books();
    add(&mut ledger, &asset("X", "2026-01-10", "600", 6));
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    assert!(matches!(
        ledger.close_result(&careful),
        Err(Error::Confirm(q)) if q.contains("amortizare")
    ));
    ledger.close_depreciation(&careful).unwrap();
    ledger.close_result(&careful).unwrap();
}

#[test]
fn accelerated_takes_half_in_the_first_year() {
    let mut ledger = books();
    let fast = Asset {
        method: Method::Accelerated,
        ..asset("X", "2025-12-15", "12000", 24)
    };
    let id = add(&mut ledger, &fast);
    let plan = ledger.asset_plan(id).unwrap();
    let amounts: Vec<String> = plan.iter().map(|l| l.amount.to_string()).collect();
    assert_eq!(plan.len(), 24);
    assert_eq!(amounts[..12], vec!["500.00"; 12]);
    assert_eq!(amounts[12..], vec!["500.00"; 12]);

    let longer = Asset { months: 48, ..fast };
    ledger.save_asset(&user(), Some(id), &longer).unwrap();
    let plan = ledger.asset_plan(id).unwrap();
    let total: libreconta_core::money::Money = plan.iter().map(|l| l.amount).sum();
    assert_eq!((plan.len(), total), (48, lei("12000")));
    assert_eq!(plan[11].amount, lei("500"));
    assert_eq!(plan[12].amount, lei("166.67"));
    assert_eq!(plan[47].amount, lei("166.66"));
}

#[test]
fn suspension_modernization_and_scrapping() {
    let mut ledger = books();
    let id = add(&mut ledger, &asset("X", "2025-12-10", "1200", 12));
    let event = |kind, date: &str, amount: &str| AssetEvent {
        id: 0,
        asset: id,
        kind,
        date: day(date),
        document: String::new(),
        amount: lei(amount),
        months: 0,
        note: String::new(),
    };
    assert_eq!(run(&mut ledger, 2), ["100.00", "100.00"]);
    // Each operation takes effect from the next month.
    record_event(
        &mut ledger,
        &event(EventKind::Suspension, "2026-03-05", "0"),
    )
    .unwrap();
    assert!(
        record_event(
            &mut ledger,
            &event(EventKind::Suspension, "2026-03-06", "0")
        )
        .is_err()
    );
    // The suspension takes its own month too.
    assert_eq!(run(&mut ledger, 2), ["", ""]);
    record_event(
        &mut ledger,
        &event(EventKind::Reactivation, "2026-05-02", "0"),
    )
    .unwrap();
    assert_eq!(run(&mut ledger, 2), ["", "100.00"]);
    // A modernization names a purchase; another number is refused.
    let modernized = AssetEvent {
        document: "MOD1".into(),
        ..event(EventKind::Modernization, "2026-07-01", "700")
    };
    assert!(record_event(&mut ledger, &modernized).is_err());
    let from = supplier(&mut ledger);
    let bought = header(Direction::In, "MOD1", from, "2026-07-01");
    draft(&mut ledger, &bought, &[line("1", "700", "2132")]);
    record_event(&mut ledger, &modernized).unwrap();
    assert_eq!(run(&mut ledger, 1), ["100.00"]);
    // 1200 + 700 - 400 recorded = 1500 over the 8 months left.
    assert_eq!(run(&mut ledger, 1), ["187.50"]);
    let now = state(&ledger, id);
    assert_eq!(now.asset.remaining, Some(lei("1312.50")));
    assert_eq!(now.asset.remaining_months, Some(7));
    assert_eq!(now.asset.value, lei("1200"));
    let row = &ledger.asset_register(day("2026-08-31")).unwrap()[0];
    assert_eq!(
        (row.value, row.recorded, row.remaining),
        (lei("1900"), lei("587.50"), lei("1312.50"))
    );
    let early = &ledger.asset_register(day("2026-02-28")).unwrap()[0];
    assert_eq!((early.value, early.recorded), (lei("1200"), lei("200")));

    assert!(record_event(&mut ledger, &event(EventKind::Scrapping, "2026-06-30", "0")).is_err());
    let scrapping =
        record_event(&mut ledger, &event(EventKind::Scrapping, "2026-09-10", "0")).unwrap();
    assert_eq!(ledger.asset_plan(id).unwrap().len(), 1);
    assert_eq!(run(&mut ledger, 2), ["187.50", ""]);
    assert_eq!(state(&ledger, id).monthly, lei("0"));
    assert!(ledger.asset_register(day("2026-10-31")).unwrap().is_empty());
    // The whole register still lists what left, with its day and what was added to it.
    let left = &ledger.asset_register_all(day("2026-10-31")).unwrap()[0];
    assert_eq!(left.gone, Some(day("2026-09-10")));
    assert_eq!(
        (left.entry, left.modernized, left.monthly),
        (lei("1200"), lei("700"), lei("0"))
    );
    // With nothing recorded after it, the scrapping can be taken back.
    take_back(&mut ledger, id, scrapping).unwrap();
    assert_eq!(run(&mut ledger, 1), ["187.50"]);
}

#[test]
fn an_asset_taken_over_keeps_its_typed_remaining_value() {
    let mut ledger = books();
    let old = Asset {
        remaining: Some(lei("900")),
        remaining_months: Some(9),
        ..asset("X", "2025-03-10", "2400", 24)
    };
    let id = add(&mut ledger, &old);
    let plan = ledger.asset_plan(id).unwrap();
    assert_eq!(plan.len(), 9);
    assert_eq!(plan[0].amount, lei("100"));
    let now = state(&ledger, id);
    assert_eq!(now.recorded, lei("1500"));
    assert_eq!(ledger.company_plan().unwrap(), plan);
    let too_much = Asset {
        remaining: Some(lei("2500")),
        ..old
    };
    assert!(ledger.save_asset(&user(), Some(id), &too_much).is_err());
}

#[test]
fn a_remaining_value_that_is_not_the_computed_one_is_asked_about() {
    let mut ledger = books();
    let asking = Actor {
        confirmed: false,
        ..user()
    };
    let typed = |left: &str| Asset {
        remaining: Some(lei(left)),
        remaining_months: Some(10),
        ..asset("X", "2025-12-10", "1200", 12)
    };
    // Two months at 100 a month are what the program computes too.
    ledger
        .confirm_hand_value(&asking, None, &typed("1000"))
        .unwrap();
    assert!(matches!(
        ledger.confirm_hand_value(&asking, None, &typed("500")),
        Err(Error::Confirm(_))
    ));
    ledger
        .confirm_hand_value(&user(), None, &typed("500"))
        .unwrap();
    // The question only tries the asset.
    assert!(ledger.assets().unwrap().is_empty());
}

#[test]
fn a_remaining_value_typed_later_sets_the_monthly_amount() {
    let mut ledger = books();
    let id = add(&mut ledger, &asset("X", "2025-12-10", "1200", 12));
    assert_eq!(run(&mut ledger, 2), ["100.00", "100.00"]);
    let typed = Asset {
        remaining: Some(lei("500")),
        remaining_months: Some(4),
        ..asset("X", "2025-12-10", "1200", 12)
    };
    ledger.save_asset(&user(), Some(id), &typed).unwrap();
    assert_eq!(state(&ledger, id).monthly, lei("125"));
    assert_eq!(run(&mut ledger, 4), ["125.00"; 4]);
    assert_eq!(state(&ledger, id).asset.remaining, Some(lei("0")));
}

fn bal(ledger: &Ledger, accounts: &[&str]) -> Vec<String> {
    accounts
        .iter()
        .map(|a| match ledger.account(&sym(a)) {
            Ok(_) => format!("{a} {}", balance(ledger, a)),
            Err(_) => format!("{a} 0.00"),
        })
        .collect()
}

fn month(text: &str) -> Month {
    text.parse().unwrap()
}

fn laptop(ledger: &mut Ledger) -> i64 {
    let asset = Asset {
        name: "LAPTOP".into(),
        class: "2.2.9.".into(),
        date: Some(day("2026-01-10")),
        value: lei("6000"),
        months: 24,
        ..Asset::default()
    };
    ledger.save_asset(&user(), None, &asset).unwrap().id
}

fn close_all(ledger: &mut Ledger) {
    ledger.close_vat(&user(), false).unwrap();
    ledger.close_depreciation(&user()).unwrap();
    ledger.close_result(&user()).unwrap();
    ledger.close_month(&user()).unwrap();
}

fn event(asset: i64, kind: EventKind, date: &str, amount: &str) -> AssetEvent {
    AssetEvent {
        id: 0,
        asset,
        kind,
        date: day(date),
        document: "D1".into(),
        amount: lei(amount),
        months: 0,
        note: String::new(),
    }
}

// LAPTOP 6 000.00 from 10.01.2026 over 24 months: February 2026 to January 2028, 250.00 a
// month. February is closed and the depreciation step of March (the working month) is
// booked: 500.00 recorded, 22 months left. asset.rs:338 (`plan`) asks `due(March)` again,
// which looks only at the months BEFORE March (asset.rs:286), and adds March a second time.
// "Plan amortizare" starts with April 2026 and ends in January 2028; March is not to
// come any more.
#[test]
fn the_plan_starts_after_the_month_already_booked() {
    let mut ledger = books();
    let id = laptop(&mut ledger);
    close_all(&mut ledger);
    close_all(&mut ledger);
    ledger.close_depreciation(&user()).unwrap();
    assert_eq!(balance(&ledger, "2813"), "-500.00");
    let plan = ledger.asset_plan(id).unwrap();
    let (first, last) = (plan.first().unwrap(), plan.last().unwrap());
    println!("{} lines, {} .. {}", plan.len(), first.month, last.month);
    assert_eq!(plan.len(), 22);
    assert_eq!(
        (first.month, last.month),
        (month("2026-04"), month("2028-01"))
    );
}

// The reference program, trade.md: revaluation of the gross value to 8 000 books 2132 = 105 2 000.00 and
// 105 = 2813 166.67; the plan then spreads exactly what is left, and deleting the operation
// puts everything back. A suspension moves the end of the plan by its months.
#[test]
fn a_revaluation_and_a_suspension_move_the_plan_and_are_undone() {
    let mut ledger = books();
    let id = laptop(&mut ledger);
    close_all(&mut ledger);
    close_all(&mut ledger);
    ledger.close_depreciation(&user()).unwrap();
    let gross = event(id, EventKind::RevaluationGross, "2026-03-31", "8000");
    let made = record_event(&mut ledger, &gross).unwrap();
    assert_eq!(
        bal(&ledger, &["2132", "2813", "105"]),
        ["2132 2000.00", "2813 -666.67", "105 -1833.33"]
    );
    let plan = ledger.asset_plan(id).unwrap();
    let total: i64 = plan.iter().map(|l| l.amount.bani()).sum();
    // 8 000.00 less 666.67.
    assert_eq!(total, 733_333);
    take_back(&mut ledger, id, made).unwrap();
    assert_eq!(
        bal(&ledger, &["2132", "2813", "105"]),
        ["2132 0.00", "2813 -500.00", "105 0.00"]
    );

    let mut ledger = books();
    let id = laptop(&mut ledger);
    close_all(&mut ledger);
    close_all(&mut ledger);
    let stop = event(id, EventKind::Suspension, "2026-03-10", "0");
    record_event(&mut ledger, &stop).unwrap();
    close_all(&mut ledger);
    close_all(&mut ledger);
    let start = event(id, EventKind::Reactivation, "2026-05-10", "0");
    record_event(&mut ledger, &start).unwrap();
    close_all(&mut ledger);
    // February only: the suspension takes March, April and May.
    assert_eq!(balance(&ledger, "2813"), "-250.00");
    let plan = ledger.asset_plan(id).unwrap();
    assert_eq!(plan.len(), 23);
    assert_eq!(plan.last().unwrap().month, month("2028-04"));
}

/// The reference program proposes the highest number and one, and takes any text of 16 characters.
#[test]
fn an_inventory_number_is_proposed_and_can_be_any_text() {
    let mut ledger = books();
    let numbered = |number: &str, name: &str| Asset {
        number: number.into(),
        ..asset(name, "2026-01-10", "6000", 24)
    };
    let next = |ledger: &Ledger| ledger.next_asset_number(&user(), Some(2026)).unwrap();
    assert_eq!(next(&ledger), "1");
    add(&mut ledger, &numbered("9", "CUPTOR"));
    let text = add(&mut ledger, &numbered(" A-12345678901234 ", "MASINA"));
    assert_eq!(state(&ledger, text).asset.number, "A-12345678901234");
    // Another text does not count among the numbers.
    assert_eq!(next(&ledger), "10");
    let ten = add(&mut ledger, &asset("SERVER", "2026-01-10", "6000", 24));
    assert_eq!(state(&ledger, ten).asset.number, "10");
    let refused = |ledger: &mut Ledger, number: &str| {
        let new = numbered(number, "DUBLA");
        ledger.save_asset(&user(), None, &new).unwrap_err()
    };
    assert!(matches!(
        refused(&mut ledger, "A-12345678901234"),
        Error::DuplicateCode(_)
    ));
    assert!(matches!(
        refused(&mut ledger, "A-123456789012345"),
        Error::OutOfRange(_)
    ));
    // It can change, and stays when the change does not say one.
    let mut changed = state(&ledger, ten).asset;
    (changed.remaining, changed.remaining_months) = (None, None);
    changed.number = "2".into();
    ledger.save_asset(&user(), Some(ten), &changed).unwrap();
    changed.number = String::new();
    ledger.save_asset(&user(), Some(ten), &changed).unwrap();
    let register = ledger.asset_register(day("2026-01-31")).unwrap();
    let order: Vec<&str> = register.iter().map(|r| r.number.as_str()).collect();
    assert_eq!(order, ["2", "9", "A-12345678901234"]);

    let file = "nr_inv;denumire;cod_clasa;data;valoare\nMF 7/2;PRESA;2.2.9.;01.01.2026;5000\n\
                ;BANC;2.2.9.;01.01.2026;5000\n";
    ledger.import_assets(&user(), file).unwrap();
    let names: Vec<String> = ledger
        .assets()
        .unwrap()
        .iter()
        .map(|a| format!("{} {}", a.asset.number, a.asset.name))
        .collect();
    assert_eq!(names[1..3], ["9 CUPTOR", "10 BANC"]);
    assert_eq!(names[4], "MF 7/2 PRESA");
}

/// As the reference program, an operation that is only written down changes nothing; validated it counts,
/// and only then can it not be deleted.
#[test]
fn an_operation_counts_only_once_it_is_validated() {
    let mut ledger = books();
    let id = laptop(&mut ledger);
    close_all(&mut ledger);
    close_all(&mut ledger);
    ledger.close_depreciation(&user()).unwrap();
    let gross = event(id, EventKind::RevaluationGross, "2026-03-31", "8000");
    let made = ledger.add_asset_event(&user(), &gross).unwrap();
    assert_eq!(bal(&ledger, &["105"]), ["105 0.00"]);
    assert_eq!(state(&ledger, id).inventory, lei("6000"));
    ledger.validate_asset_event(&user(), id, made).unwrap();
    assert_eq!(state(&ledger, id).inventory, lei("8000"));
    assert!(ledger.validate_asset_event(&user(), id, made).is_err());
    assert!(ledger.delete_asset_event(&user(), id, made).is_err());
    ledger.devalidate_asset_event(&user(), id, made).unwrap();
    assert_eq!(bal(&ledger, &["105"]), ["105 0.00"]);
    assert_eq!(state(&ledger, id).inventory, lei("6000"));
    ledger.delete_asset_event(&user(), id, made).unwrap();
    assert!(ledger.asset_events(id).unwrap().is_empty());
}
