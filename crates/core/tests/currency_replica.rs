//! The foreign currency cycle recorded in the reference program: an EU purchase, a part payment at another
//! rate and the revaluation of the month. Every row of the data file is compared.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;

use common::{day, header, lei, line, sym, user};
use libreconta_core::account::Sides;
use libreconta_core::currency::Rate;
use libreconta_core::document::Direction;
use libreconta_core::fx::{FxHeader, NewFxLine};
use libreconta_core::fx_treasury::FxPayment;
use libreconta_core::ledger::{Entry, Ledger};
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::report::TrialBalanceOptions;

const DATA: &str = include_str!("data/reference-currency.tsv");

fn rows(kind: &str) -> Vec<Vec<&'static str>> {
    DATA.lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .filter(|f| f[0] == kind)
        .collect()
}

fn rate(text: &str) -> Rate {
    text.parse().unwrap()
}

fn books() -> Ledger {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2026-03".parse().unwrap())
        .unwrap();
    ledger
}

#[test]
fn the_currency_cycle_gives_the_recorded_figures() {
    let mut ledger = books();
    for (published, value) in [("2026-03-11", "5.0000"), ("2026-03-31", "5.0500")] {
        ledger
            .save_exchange_rate(&user(), "EUR", day(published), rate(value))
            .unwrap();
    }
    common::supplier(&mut ledger);
    let german = Partner {
        name: "LIEFERANT GMBH".into(),
        tax_code: "DE123456789".into(),
        country: "DE".into(),
        ..Partner::default()
    };
    let german = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &german)
        .unwrap();
    assert_eq!(german.code, "00002");

    let new = FxHeader {
        header: header(Direction::In, "EU1", german.id, "2026-03-12"),
        currency: "EUR".into(),
        rate: None,
        reception_rate: None,
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    };
    let document = ledger.save_fx_document(&user(), None, &new).unwrap();
    assert_eq!(document.header.kind, "T", "set by the program for the EU");
    assert_eq!(document.internal, Some(1));
    let mut goods = line("10", "10.0000", "371");
    goods.name = "MARFA UE".into();
    goods.unit = "BUC".into();
    let goods = NewFxLine {
        line: goods,
        ..NewFxLine::default()
    };
    ledger
        .save_fx_line(&user(), document.id, None, &goods)
        .unwrap();

    let [_, number, value_fx, price, value, vat, total] = rows("line")[0][..] else {
        panic!("line row");
    };
    let (shown, lines) = ledger.fx_document(document.id).unwrap();
    assert_eq!(shown.document.header.number, number);
    assert_eq!(lines[0].fx.value, lei(value_fx));
    assert_eq!(lines[0].line.price, price.parse().unwrap());
    assert_eq!(lines[0].line.value, lei(value));
    assert_eq!(lines[0].line.vat, lei(vat));
    assert_eq!(lines[0].line.total, lei(total));

    ledger.validate_documents(&user(), &[document.id]).unwrap();
    let [_, _, before, after] = rows("unpaid")[0][..] else {
        panic!("unpaid row");
    };
    assert_eq!(ledger.unpaid_fx(document.id).unwrap(), lei(before));

    let start = ledger.fx_payment_defaults(document.id).unwrap();
    assert_eq!(start.date, day("2026-03-12"), "the date of the document");
    assert_eq!(start.account, sym("5314"));
    assert_eq!(start.amount, lei("100"));
    assert_eq!(start.rate, Some(rate("5")));
    let payment = FxPayment {
        date: day("2026-03-16"),
        account: sym("5124"),
        amount: lei("60"),
        rate: Some(rate("5.1000")),
        number: "OPV1".into(),
        ..start
    };
    ledger.pay_fx(&user(), document.id, &payment).unwrap();
    assert_eq!(ledger.unpaid_fx(document.id).unwrap(), lei(after));

    let currencies = ledger
        .revaluation_currencies("2026-03".parse().unwrap())
        .unwrap();
    assert_eq!(currencies, [("EUR".to_owned(), Some(rate("5.05")))]);
    let rates = BTreeMap::from([("EUR".to_owned(), rate("5.05"))]);
    let found = ledger.revaluation(&rates).unwrap();
    let expected = rows("revaluation");
    assert_eq!(found.len(), expected.len());
    for (row, fields) in found.iter().zip(&expected) {
        let [_, account, currency, fx, booked, recomputed, difference] = fields[..] else {
            panic!("revaluation row");
        };
        assert_eq!(row.account, sym(account));
        assert_eq!(row.currency, currency, "{account}");
        assert_eq!(row.balance_fx, lei(fx), "{account}");
        assert_eq!(row.balance_lei, lei(booked), "{account}");
        assert_eq!(row.recomputed, lei(recomputed), "{account}");
        assert_eq!(row.difference, lei(difference), "{account}");
    }
    assert!(
        ledger
            .close_revaluation(&user(), &BTreeMap::new(), &[])
            .is_err()
    );
    let accounts: Vec<_> = found.iter().map(|r| r.account.clone()).collect();
    ledger
        .close_revaluation(&user(), &rates, &accounts)
        .unwrap();

    let entries: Vec<Entry> = ledger
        .entries(day("2026-03-01"), day("2026-03-31"))
        .unwrap();
    let expected = rows("entry");
    assert_eq!(entries.len(), expected.len());
    let bank = ledger.account(&sym("5124")).unwrap().name;
    // The list is by date, and within a date in the order of booking.
    for (entry, fields) in entries.iter().zip(&expected) {
        let [
            _,
            document,
            date,
            debit,
            credit,
            amount,
            currency,
            at,
            in_currency,
            explanation,
            kind,
        ] = fields[..]
        else {
            panic!("entry row");
        };
        let what = format!("{debit}={credit} {amount}");
        let document = if document == "-" { "" } else { document };
        assert_eq!(entry.document, document, "{what}");
        assert_eq!(entry.date, day(date), "{what}");
        assert_eq!(entry.debit, sym(debit), "{what}");
        assert_eq!(entry.credit, sym(credit), "{what}");
        assert_eq!(entry.amount, lei(amount), "{what}");
        assert_eq!(
            entry.explanation,
            explanation.replace("<name of account 5124>", &bank),
            "{what}"
        );
        if kind != "-" {
            assert_eq!(entry.kind, kind, "{what}");
        }
        let found = ledger.entry_currency(entry.id).unwrap();
        if currency == "-" {
            assert_eq!(found, None, "{what}");
        } else {
            let found = found.unwrap();
            assert_eq!(found.currency, currency, "{what}");
            assert_eq!(found.rate, rate(at), "{what}");
            assert_eq!(found.amount, lei(in_currency), "{what}");
        }
    }

    // The balance in euro has the accounts and columns of the one in lei: goods too.
    let options = TrialBalanceOptions {
        currency: Some("EUR".into()),
        ..TrialBalanceOptions::default()
    };
    let balance = ledger
        .trial_balance(day("2026-12-01"), day("2026-12-31"), &options)
        .unwrap();
    let total: Vec<_> = balance
        .rows
        .iter()
        .map(|r| (r.account.as_str(), r.columns.prior))
        .collect();
    assert_eq!(
        total,
        [
            ("371", Sides::new(lei("100"), lei("0"))),
            ("401", Sides::new(lei("60"), lei("100"))),
            ("5124", Sides::new(lei("0"), lei("60"))),
        ]
    );
    assert_eq!(
        balance.totals.prior,
        Sides::new(lei("160"), lei("160")),
        "the totals"
    );

    // A revalued document stays validated until the step is undone.
    let refused = ledger.devalidate_document(&user(), document.id, true);
    assert!(refused.is_err());
    ledger.undo_revaluation(&user()).unwrap();
    assert_eq!(
        ledger
            .entries(day("2026-03-01"), day("2026-03-31"))
            .unwrap()
            .len(),
        4
    );
    ledger
        .devalidate_document(&user(), document.id, true)
        .unwrap();
    assert!(
        ledger
            .entries(day("2026-03-01"), day("2026-03-31"))
            .unwrap()
            .is_empty()
    );
}
