//! The payment orders and cash slips of taxes: what a declaration proposes, what is kept, and
//! the accounts of the treasury.
#![allow(clippy::unwrap_used)]

mod common;

use common::{books, customer, day, header, lei, line, post, user, validated};
use libreconta_core::Error;
use libreconta_core::company::Company;
use libreconta_core::document::Direction;
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::payment_order::{Chosen, OrderSource, PaymentOrder, TaxOrder, Treasury};
use libreconta_core::period::Month;

/// Invented accounts with right check digits: the single account of a treasury unit and one of
/// a bank.
const SINGLE: &str = "RO10TREZ7005503XXXXXXXXX";
const BANK: &str = "RO49AAAA1B31007593840000";

fn month(text: &str) -> Month {
    text.parse().unwrap()
}

fn company() -> Company {
    Company {
        name: "Exemplu SRL".into(),
        tax_code: "1234567897".into(),
        iban_1: BANK.into(),
        ..Company::default()
    }
}

fn chosen(ledger: &Ledger, source: OrderSource, codes: &[(&str, &str)]) -> Vec<PaymentOrder> {
    let lines: Vec<Chosen> = codes
        .iter()
        .map(|(code, amount)| Chosen {
            code: (*code).into(),
            amount: Some(lei(amount)),
            due: None,
        })
        .collect();
    ledger
        .payment_orders_chosen(
            &company(),
            source,
            month("2026-03"),
            day("2026-04-20"),
            &lines,
        )
        .unwrap()
}

fn order(number: &str, date: &str) -> TaxOrder {
    TaxOrder {
        kind: "OP".into(),
        number: number.into(),
        date: day(date),
        source: "100".into(),
        month: "2026-03".into(),
        codes: "103".into(),
        payer_iban: BANK.into(),
        beneficiary: "Bugetul general consolidat".into(),
        beneficiary_code: "1234567897".into(),
        beneficiary_iban: SINGLE.into(),
        amount: lei("1600"),
        details: "Impozit pe profit".into(),
        evidence: "10103010326250426000036".into(),
        ..TaxOrder::default()
    }
}

/// One account of the treasury gives the others: the unit is the same, the budget code and
/// the check digits differ. Nothing is worked out from an account of a bank.
#[test]
fn the_accounts_of_a_treasury_follow_from_one_of_them() {
    let mut ledger = books();
    let excise = |ledger: &Ledger| {
        let made = chosen(ledger, OrderSource::Declaration100, &[("211", "80")]);
        (made[0].beneficiary_iban.clone(), made[0].derived)
    };
    assert_eq!(excise(&ledger), (String::new(), false));
    for (single, expected) in [
        (BANK, (String::new(), false)),
        (SINGLE, ("RO50TREZ70020A140205XXXX".to_owned(), true)),
    ] {
        let treasury = Treasury {
            single_account: single.into(),
            ..Treasury::default()
        };
        ledger.save_treasury_accounts(&user(), &treasury).unwrap();
        assert_eq!(excise(&ledger), expected, "{single}");
    }
    // An account that an order was made with is known from then on.
    let paid = TaxOrder {
        key: Some("20A140205X".into()),
        beneficiary_iban: BANK.into(),
        ..order("1", "2026-04-20")
    };
    ledger.save_tax_order(&user(), &paid).unwrap();
    assert_eq!(excise(&ledger), (BANK.to_owned(), false));
}

#[test]
fn made_orders_are_listed_numbered_changed_and_deleted() {
    let mut ledger = books();
    let period = (day("2026-01-01"), day("2026-12-31"));
    assert_eq!(ledger.next_tax_order(2026).unwrap(), 1);
    let first = ledger
        .save_tax_order(&user(), &order("7", "2026-04-20"))
        .unwrap();
    assert_eq!(first.words, "o mie șase sute de lei");
    let slip = TaxOrder {
        kind: "FV".into(),
        source: "300".into(),
        payer_iban: String::new(),
        evidence: String::new(),
        ..order("8", "2026-05-20")
    };
    ledger.save_tax_order(&user(), &slip).unwrap();
    assert_eq!(ledger.next_tax_order(2026).unwrap(), 9);
    assert_eq!(ledger.next_tax_order(2027).unwrap(), 1);

    let numbers = |ledger: &Ledger, sources: &[&str]| -> Vec<String> {
        let orders = ledger.tax_orders(period.0, period.1, sources).unwrap();
        orders.into_iter().map(|o| o.number).collect()
    };
    assert_eq!(numbers(&ledger, &[]), ["7", "8"]);
    assert_eq!(numbers(&ledger, &["100"]), ["7"]);

    let changed = TaxOrder {
        amount: lei("1500"),
        ..first.clone()
    };
    ledger.save_tax_order(&user(), &changed).unwrap();
    let listed = ledger.tax_orders(period.0, period.1, &["100"]).unwrap();
    assert_eq!((listed.len(), listed[0].amount), (1, lei("1500")));

    assert!(
        ledger
            .delete_tax_orders(&user(), "300", &[first.id])
            .is_err()
    );
    ledger
        .delete_tax_orders(&user(), "100", &[first.id])
        .unwrap();
    assert_eq!(numbers(&ledger, &[]), ["8"]);
}

#[test]
fn an_order_that_cannot_be_paid_is_refused_or_asked_about() {
    let mut ledger = books();
    let good = order("1", "2026-04-20");
    let wrong = [
        TaxOrder {
            number: String::new(),
            ..good.clone()
        },
        TaxOrder {
            amount: lei("0"),
            ..good.clone()
        },
        TaxOrder {
            beneficiary_iban: "RO10TREZ7005503XXXXXXXXY".into(),
            ..good.clone()
        },
        TaxOrder {
            payer_iban: "RO00".into(),
            ..good.clone()
        },
        TaxOrder {
            evidence: "1010301".into(),
            ..good.clone()
        },
        TaxOrder {
            kind: "X".into(),
            ..good.clone()
        },
        TaxOrder {
            source: "205".into(),
            ..good.clone()
        },
        TaxOrder {
            details: " ".into(),
            ..good.clone()
        },
    ];
    for order in &wrong {
        assert!(ledger.save_tax_order(&user(), order).is_err(), "{order:?}");
    }
    let asking = Actor {
        confirmed: false,
        ..user()
    };
    ledger.save_tax_order(&asking, &good).unwrap();
    let without = TaxOrder {
        number: "2".into(),
        beneficiary_iban: String::new(),
        ..good.clone()
    };
    for order in [&good, &without] {
        assert!(matches!(
            ledger.save_tax_order(&asking, order),
            Err(Error::Confirm(_))
        ));
    }
}

/// The order of the VAT carries the payment reference of return 300: obligation 301 for a
/// month, 302 for a quarter.
#[test]
fn the_order_of_the_vat_has_the_reference_of_the_return() {
    let mut ledger = books();
    let customer = customer(&mut ledger);
    let sale = header(Direction::Out, "1", customer, "2026-01-10");
    validated(&mut ledger, &sale, &[line("1", "1000", "704")]);
    let made = ledger
        .payment_orders(
            &company(),
            OrderSource::Return300,
            month("2026-01"),
            day("2026-02-20"),
        )
        .unwrap();
    assert_eq!((made.len(), made[0].amount), (1, lei("210")));
    // 10 301 01 0126 250226 0000 and the sum of the digits, 32.
    assert_eq!(made[0].lines[0].evidence, "10301010126250226000032");
    assert!(made[0].details.contains("10301010126250226000032"));
}

/// The order of declaration 101 is for its row 52, due on the day of the return.
#[test]
fn declaration_101_has_an_order_for_what_remains_to_pay() {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger.validate_opening(&user(), month("2026-12")).unwrap();
    post(&mut ledger, "2026-12-10", "1", "4111", "704", "1000");
    let made = ledger
        .payment_orders(
            &company(),
            OrderSource::Declaration101,
            month("2026-12"),
            day("2027-06-20"),
        )
        .unwrap();
    assert_eq!(made.len(), 1);
    assert_eq!(
        (made[0].amount, made[0].due),
        (lei("160"), day("2027-06-25"))
    );
    // 11, the obligation 103, 01, 1226, 250627, no dissolution, 000 and the sum of the digits.
    assert!(
        made[0].lines[0]
            .evidence
            .starts_with("111030112262506270000"),
        "{}",
        made[0].lines[0].evidence
    );
}
