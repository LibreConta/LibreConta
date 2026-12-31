//! The sheet and the balance in one currency, and the currency of a typed entry.
#![allow(clippy::unwrap_used)]

mod common;

use common::{books, day, lei, sym, user};
use common::{header, line};
use libreconta_core::account::Sides;
use libreconta_core::catalog::{Group, GroupCategory};
use libreconta_core::currency::Rate;
use libreconta_core::document::Direction;
use libreconta_core::fx::{FxHeader, NewFxLine};
use libreconta_core::ledger::Ledger;
use libreconta_core::ledger::NewEntry;
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::report::{Activities, TrialBalanceOptions};

/// The balance in euro: previous sums, turnover and closing balance of each account.
fn in_euro(ledger: &Ledger, from: &str, to: &str) -> Vec<String> {
    let options = TrialBalanceOptions {
        currency: Some("EUR".into()),
        ..TrialBalanceOptions::default()
    };
    let two = |s: Sides| format!("{} {}", s.debit, s.credit);
    let balance = ledger.trial_balance(day(from), day(to), &options).unwrap();
    balance
        .rows
        .iter()
        .map(|r| {
            let c = &r.columns;
            format!(
                "{} | {} | {} | {}",
                r.account,
                two(c.prior),
                two(c.current),
                two(c.closing)
            )
        })
        .collect()
}

#[test]
fn a_typed_entry_keeps_its_currency_for_the_sheet_and_the_balance() {
    let mut ledger = books();
    let entry =
        |ledger: &mut libreconta_core::ledger::Ledger, date: &str, debit, credit, amount| {
            ledger
                .post(
                    &user(),
                    &NewEntry {
                        date: day(date),
                        document: "1".into(),
                        debit: sym(debit),
                        credit: sym(credit),
                        amount: lei(amount),
                        explanation: String::new(),
                        kind: String::new(),
                    },
                )
                .unwrap()
        };
    let rate = "5.0000".parse().unwrap();
    let received = entry(&mut ledger, "2026-01-10", "5124", "461", "500");
    ledger
        .set_entry_currency(&user(), received, "EUR", rate, lei("100"))
        .unwrap();
    let spent = entry(&mut ledger, "2026-02-10", "401", "5124", "150");
    ledger
        .set_entry_currency(&user(), spent, "EUR", rate, lei("30"))
        .unwrap();
    let lei_only = entry(&mut ledger, "2026-02-11", "628", "371", "10");
    assert!(
        ledger
            .set_entry_currency(&user(), lei_only, "EUR", rate, lei("2"))
            .is_err()
    );

    let sheet = ledger
        .currency_sheet(&sym("5124"), "EUR", day("2026-02-01"), day("2026-02-28"))
        .unwrap();
    assert_eq!(sheet.opening, lei("100"));
    assert_eq!(
        (sheet.lines[0].credit, sheet.lines[0].balance),
        (lei("30"), lei("70"))
    );
    // Each account of an entry takes its amount in currency, also one that keeps none.
    let balance = in_euro(&ledger, "2026-02-01", "2026-02-28");
    assert_eq!(
        balance,
        [
            "401 | 0.00 0.00 | 30.00 0.00 | 0.00 -30.00",
            "461 | 0.00 100.00 | 0.00 0.00 | -100.00 0.00",
            "5124 | 100.00 0.00 | 0.00 30.00 | 70.00 0.00",
        ]
    );
    assert_eq!(ledger.book_currencies().unwrap(), ["EUR"]);
}

#[test]
fn differences_typed_by_hand_are_asked_about_before_the_revaluation() {
    let mut ledger = books();
    common::post(&mut ledger, "2026-01-20", "1", "6651", "5124", "8");
    let careful = libreconta_core::ledger::Actor {
        confirmed: false,
        ..user()
    };
    let asked = ledger
        .close_revaluation(&careful, &Default::default(), &[])
        .unwrap_err();
    assert!(asked.to_string().contains("de mână"), "{asked}");
}

fn rows(ledger: &Ledger, document: i64) -> Vec<String> {
    ledger
        .document_entries(document)
        .unwrap()
        .iter()
        .map(|e| format!("{}={} {}", e.debit, e.credit, e.amount))
        .collect()
}

fn rate(text: &str) -> Rate {
    text.parse().unwrap()
}

fn german(ledger: &mut Ledger) -> i64 {
    let german = Partner {
        name: "LIEFERANT GMBH".into(),
        tax_code: "DE123456789".into(),
        country: "DE".into(),
        ..Partner::default()
    };
    ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &german)
        .unwrap()
        .id
}

fn fx_header(direction: Direction, number: &str, partner: i64, date: &str) -> FxHeader {
    FxHeader {
        header: header(direction, number, partner, date),
        currency: "EUR".into(),
        rate: None,
        reception_rate: None,
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    }
}

/// The recorded purchase EU1: 10 x 10 EUR at 5.0000, type T.
fn eu_purchase(ledger: &mut Ledger) -> i64 {
    ledger
        .save_exchange_rate(&user(), "EUR", day("2026-03-11"), rate("5.0000"))
        .unwrap();
    let german = german(ledger);
    let new = fx_header(Direction::In, "EU1", german, "2026-03-12");
    let document = ledger.save_fx_document(&user(), None, &new).unwrap();
    let goods = NewFxLine {
        line: line("10", "10.0000", "371"),
        ..NewFxLine::default()
    };
    ledger
        .save_fx_line(&user(), document.id, None, &goods)
        .unwrap();
    ledger.validate_documents(&user(), &[document.id]).unwrap();
    document.id
}

// "Copiere" of a purchase in currency: duplicate.rs uses copy_document_fx, which was written
// for the storno and NEGATES the amounts in currency. The copy of EU1 (100 EUR = 500 lei)
// has lines of +500 lei but -100 EUR. Program: after validation the copy owes -100.00 EUR
// while 401 is credited with +500 lei. Right: +100.00 EUR, like the document it copies.
#[test]
fn a_copy_of_a_currency_document_keeps_the_sign_of_its_currency_amounts() {
    let mut ledger = books();
    let original = eu_purchase(&mut ledger);
    assert_eq!(ledger.unpaid_fx(original).unwrap(), lei("100"));
    let copy = ledger
        .duplicate_document(&user(), original, day("2026-03-12"))
        .unwrap();
    let (_, lines) = ledger.fx_document(copy.id).unwrap();
    println!("copy: lei {} fx {}", lines[0].line.value, lines[0].fx.value);
    ledger.validate_documents(&user(), &[copy.id]).unwrap();
    println!("{:?}", rows(&ledger, copy.id));
    assert_eq!(lines[0].line.value, lei("500"));
    assert_eq!(
        lines[0].fx.value,
        lei("100"),
        "value in EUR of the copied line"
    );
    assert_eq!(ledger.unpaid_fx(copy.id).unwrap(), lei("100"));
}

/// Seen in the reference program: `628 (001)` stands under 628 with the part of the activity, and what
/// closes the account is split in the same way.
#[test]
fn the_balance_split_by_activity_shows_the_part_of_each_under_its_account() {
    let mut ledger = books();
    let new = Group {
        id: 0,
        code: "001".into(),
        name: "ACT UNU".into(),
        caen: String::new(),
    };
    let activity = ledger
        .save_group(&user(), GroupCategory::Activities, None, &new)
        .unwrap()
        .id;
    common::post(&mut ledger, "2026-01-15", "A1", "628", "462", "100");
    let part = ledger
        .entries(day("2026-01-01"), day("2026-01-31"))
        .unwrap()[0]
        .id;
    common::post(&mut ledger, "2026-01-15", "A2", "628", "462", "550");
    ledger
        .save_entry_activity(&user(), part, Some(activity))
        .unwrap();
    ledger.close_vat(&user(), false).unwrap();
    ledger.close_result(&user()).unwrap();

    let show = |activities, from: &str, to: &str| -> (Vec<String>, String) {
        let options = TrialBalanceOptions {
            activities,
            ..TrialBalanceOptions::default()
        };
        let two = |s: Sides| format!("{} {}", s.debit, s.credit);
        let balance = ledger.trial_balance(day(from), day(to), &options).unwrap();
        assert!(balance.balanced);
        let rows = balance.rows.iter().map(|r| {
            format!(
                "{} {} {} | {} | {}",
                r.account,
                r.activity,
                r.name,
                two(r.columns.total),
                two(r.columns.closing)
            )
        });
        (rows.collect(), two(balance.totals.total))
    };
    let (rows, totals) = show(Activities::Split, "2026-01-01", "2026-01-31");
    assert_eq!(totals, "1300.00 1300.00");
    assert_eq!(
        rows,
        [
            "121  Profit sau pierdere | 650.00 0.00 | 650.00 0.00",
            "121 001 ACT UNU | 100.00 0.00 | 100.00 0.00",
            "462  Creditori diverși | 0.00 650.00 | 0.00 650.00",
            "462 001 ACT UNU | 0.00 100.00 | 0.00 100.00",
            "628  Alte cheltuieli cu serviciile executate de terți | 650.00 650.00 | 0.00 0.00",
            "628 001 ACT UNU | 100.00 100.00 | 0.00 0.00",
        ]
    );
    let (rows, totals) = show(Activities::One(activity), "2026-01-01", "2026-01-31");
    assert_eq!(totals, "200.00 200.00");
    assert_eq!(rows.len(), 3, "{rows:?}");
    // The month after has the same sums as previous ones.
    let later = show(Activities::Split, "2026-02-01", "2026-02-28");
    assert_eq!(later.1, "1300.00 1300.00");

    // The journal of the activity has the closing entry with its part too.
    let journal = ledger
        .activity_journal(day("2026-01-31"), day("2026-01-31"), activity)
        .unwrap();
    let shares: Vec<String> = journal
        .iter()
        .map(|e| format!("{}={} {}", e.entry.debit, e.entry.credit, e.share))
        .collect();
    assert_eq!(shares, ["121=628 100.00"]);
}
