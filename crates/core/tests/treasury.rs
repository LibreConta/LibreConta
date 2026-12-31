//! Payments, cash VAT, devalidation, storno, the cash register and partner statements.
#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use libreconta_core::Error;
use libreconta_core::account::{Account, Function};
use libreconta_core::currency::Rate;
use libreconta_core::document::{Direction, DocumentHeader};
use libreconta_core::fx_treasury::FxPayment;
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::treasury::{Allocation, CashLine, Source};

const IN: Direction = Direction::In;
const OUT: Direction = Direction::Out;

/// A 121.00 purchase or sale.
fn invoice(ledger: &mut Ledger, direction: Direction, number: &str, partner: i64) -> i64 {
    let account = if direction == IN { "628" } else { "707" };
    let head = header(direction, number, partner, "2026-02-05");
    validated(ledger, &head, &[line("1", "100", account)])
}

fn cash_invoice(ledger: &mut Ledger, direction: Direction, number: &str, partner: i64) -> i64 {
    let account = if direction == IN { "628" } else { "707" };
    let head = DocumentHeader {
        cash_vat: true,
        ..header(direction, number, partner, "2026-02-05")
    };
    validated(ledger, &head, &[line("1", "100", account)])
}

fn kinds(ledger: &Ledger) -> Vec<String> {
    ledger
        .entries(day("2026-01-01"), day("2026-12-31"))
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect()
}

#[test]
fn payments_are_partial_never_more_than_unpaid_and_named_after_the_account() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let id = invoice(&mut ledger, IN, "F1", from);
    let start = ledger.payment_defaults(id, day("2026-02-20")).unwrap();
    assert_eq!(
        (start.account.as_str(), start.date, start.number.as_str()),
        ("5311", day("2026-02-20"), "F1")
    );
    assert_eq!(start.amount, lei("121"));
    let mut pay = |account: &str, amount: &str| {
        ledger.pay(&user(), id, &payment("2026-02-06", account, amount))
    };
    for amount in ["0", "-1", "121.01"] {
        assert!(matches!(
            pay("5121", amount),
            Err(Error::PaymentAmount(left)) if left == lei("121")
        ));
    }
    assert!(matches!(pay("628", "1"), Err(Error::NotTreasury(_))));
    pay("5121", "50").unwrap();
    pay("5311", "40").unwrap();
    pay("542", "20").unwrap();
    assert!(matches!(pay("5121", "12"), Err(Error::PaymentAmount(_))));
    assert_eq!(unpaid(&ledger, id), "11.00");
    assert_eq!(kinds(&ledger)[2..], ["Banca", "Casa", "Deconturi"]);
    let start = ledger.payment_defaults(id, day("2026-02-20")).unwrap();
    assert_eq!(
        start.account,
        sym("542"),
        "the last one used for the partner"
    );
    assert_eq!(start.amount, lei("11"));
    assert_eq!(ledger.payments(id).unwrap().len(), 3);
}

#[test]
fn cash_vat_moves_with_each_payment_and_closes_to_zero() {
    let mut ledger = books();
    let to = customer(&mut ledger);
    let id = cash_invoice(&mut ledger, OUT, "1", to);
    assert!(matches!(
        ledger.pay(&user(), id, &payment("2026-02-04", "5121", "10")),
        Err(Error::Refused(_))
    ));
    for (date, amount) in [
        ("2026-02-10", "40"),
        ("2026-03-02", "40"),
        ("2026-04-01", "41"),
    ] {
        ledger
            .pay(&user(), id, &payment(date, "5121", amount))
            .unwrap();
    }
    let vat: Vec<String> = ledger
        .entries(day("2026-01-01"), day("2026-12-31"))
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "TVA - încasare")
        .map(|e| format!("{}={} {} {}", e.debit, e.credit, e.amount, e.explanation))
        .collect();
    let note = "TVA colectată la încasare CLIENT nr.: 1";
    // 40 x 21 / 121 is 6.94 twice, and the last payment takes the 7.12 that is left.
    assert_eq!(
        vat,
        ["6.94", "6.94", "7.12"].map(|v| format!("4428.TI=4427 {v} {note}"))
    );
    assert_eq!(balance(&ledger, "4428.TI"), "0.00");

    let month = |from: &str, to: &str| {
        let journal = ledger.vat_journal(OUT, day(from), day(to)).unwrap();
        journal
            .rows
            .iter()
            .map(|r| {
                let paid = r.paid.unwrap();
                format!(
                    "{} {} {} {}",
                    r.reference, r.amounts.vat, paid.total, paid.vat
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        month("2026-02-01", "2026-02-28"),
        ["33-34 21.00 40.00 6.94"]
    );
    assert_eq!(
        month("2026-03-01", "2026-03-31"),
        ["33-34 21.00 40.00 6.94"]
    );
    assert_eq!(
        month("2026-04-01", "2026-04-30"),
        ["33-34 21.00 41.00 7.12"]
    );
    assert!(month("2026-05-01", "2026-05-31").is_empty());
    let rows = ledger
        .vat_return(day("2026-03-01"), day("2026-03-31"))
        .unwrap()
        .rows;
    let nine = rows.iter().find(|r| r.row == "9").unwrap();
    assert_eq!((nine.base, nine.vat), (Some(33), Some(7)));
}

#[test]
fn an_unpaid_cash_vat_document_stays_in_the_journal() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    cash_invoice(&mut ledger, IN, "F1", from);
    let journal = ledger
        .vat_journal(IN, day("2026-06-01"), day("2026-06-30"))
        .unwrap();
    assert_eq!(journal.rows.len(), 1);
    assert_eq!(journal.rows[0].paid.unwrap().total, lei("0"));
    assert!(
        ledger
            .vat_return(day("2026-02-01"), day("2026-02-28"))
            .unwrap()
            .rows
            .is_empty()
    );
}

#[test]
fn devalidation_asks_first_and_keeps_or_deletes_the_payments() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let id = cash_invoice(&mut ledger, IN, "F1", from);
    ledger
        .pay(&user(), id, &payment("2026-02-10", "5121", "60.50"))
        .unwrap();
    let asked = Actor {
        confirmed: false,
        ..user()
    };
    let Err(Error::Confirm(question)) = ledger.devalidate_document(&asked, id, true) else {
        panic!("a question");
    };
    for part in ["F1", "10.02.2026", "P1", "60.50", "5121"] {
        assert!(question.contains(part), "{part}: {question}");
    }
    assert_eq!(ledger.payments(id).unwrap().len(), 1, "nothing changed");

    ledger.devalidate_document(&user(), id, false).unwrap();
    assert_eq!(entries(&ledger), ["401.00001=5121 60.50"]);
    assert_eq!(unpaid(&ledger, id), "0.00");
    assert!(matches!(
        ledger.delete_document(&user(), id),
        Err(Error::HasPayments(_))
    ));
    let other = partner(
        &mut ledger,
        libreconta_core::partner::PartnerKind::Supplier,
        "ALTUL",
        0,
    );
    let head = ledger.document(id).unwrap().header;
    let moved = DocumentHeader {
        partner: other,
        ..head
    };
    assert!(matches!(
        ledger.save_document(&user(), Some(id), &moved),
        Err(Error::HasPayments(_))
    ));
    ledger.validate_documents(&user(), &[id]).unwrap();
    assert_eq!(unpaid(&ledger, id), "60.50");
    assert_eq!(balance(&ledger, "4428.TP"), "10.50");
    assert_eq!(balance(&ledger, "4426"), "10.50");

    // A document that got smaller than what was paid is not validated again.
    ledger.devalidate_document(&user(), id, false).unwrap();
    let old = ledger.lines(id).unwrap()[0].id;
    ledger
        .save_line(&user(), id, Some(old), &line("1", "40", "628"))
        .unwrap();
    assert!(matches!(
        ledger.validate_documents(&user(), &[id]),
        Err(Error::Report(_))
    ));
    ledger
        .save_line(&user(), id, Some(old), &line("1", "100", "628"))
        .unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();

    ledger.devalidate_document(&user(), id, true).unwrap();
    assert!(entries(&ledger).is_empty());
    assert!(ledger.payments(id).unwrap().is_empty());
}

#[test]
fn vat_goes_to_the_chosen_analytics_and_deferred_vat_leaves_the_account_it_entered() {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2026-02".parse().unwrap())
        .unwrap();
    let (from, to) = (supplier(&mut ledger), customer(&mut ledger));
    for (symbol, function) in [
        ("4423.01", Function::Liability),
        ("4426.01", Function::Asset),
        ("4427.01", Function::Liability),
        ("4428.PL", Function::Both),
    ] {
        let account = Account {
            symbol: sym(symbol),
            name: "TVA".into(),
            function,
            blocked: false,
            closing_account: None,
        };
        ledger.add_account(&user(), &account).unwrap();
    }
    let mut chosen = ledger.auto_accounts().unwrap();
    chosen.vat_collected = "4426.01".into();
    assert!(matches!(
        ledger.save_auto_accounts(&user(), &chosen),
        Err(Error::WrongAnalytic(_, "4427"))
    ));
    chosen.vat_collected = "4427.01".into();
    chosen.vat_deductible = "4426.01".into();
    chosen.vat_payable = "4423.01".into();
    chosen.vat_deferred_paid = "4428.PL".into();
    // Left empty, an account is the usual one.
    chosen.vat_deferred_collected = String::new();
    ledger.save_auto_accounts(&user(), &chosen).unwrap();
    assert_eq!(
        ledger.auto_accounts().unwrap().vat_deferred_collected,
        "4428.TI"
    );

    let bought = cash_invoice(&mut ledger, IN, "F1", from);
    cash_invoice(&mut ledger, OUT, "7", to);
    let sold = DocumentHeader {
        date: day("2026-02-06"),
        ..header(OUT, "8", to, "2026-02-06")
    };
    validated(&mut ledger, &sold, &[line("1", "200", "707")]);
    ledger
        .pay(&user(), bought, &payment("2026-02-10", "5121", "60.50"))
        .unwrap();
    let made = entries(&ledger);
    for entry in [
        "4428.PL=401.00001 21.00",
        "4111.00001=4428.TI 21.00",
        "4111.00001=4427.01 42.00",
        "4426.01=4428.PL 10.50",
    ] {
        assert!(made.contains(&entry.to_owned()), "{entry} in {made:?}");
    }
    chosen.vat_deferred_paid = "4428.TP".into();
    assert!(matches!(
        ledger.save_auto_accounts(&user(), &chosen),
        Err(Error::Refused(_))
    ));

    ledger.close_vat(&user(), false).unwrap();
    assert_eq!(balance(&ledger, "4426"), "0.00");
    assert_eq!(balance(&ledger, "4427"), "0.00");
    assert_eq!(balance(&ledger, "4423.01"), "-31.50");
}

#[test]
fn storno_copies_with_negative_amounts_and_settles_without_money() {
    let mut ledger = books();
    let (from, to) = (supplier(&mut ledger), customer(&mut ledger));
    let purchase = invoice(&mut ledger, IN, "F1", from);
    let sale = invoice(&mut ledger, OUT, "7", to);
    let today = day("2026-02-20");
    let back = ledger.storno_document(&user(), purchase, today).unwrap();
    assert_eq!(back.header.number, "F1S");
    assert_eq!(
        (back.internal, back.header.due),
        (
            ledger.document(purchase).unwrap().internal,
            Some(back.header.date)
        )
    );
    assert_eq!((back.header.date, back.validated), (today, false));
    assert_eq!(back.total, lei("-121"));
    assert_eq!(
        ledger.lines(back.id).unwrap()[0].quantity.to_string(),
        "-1.000"
    );
    let sold_back = ledger.storno_document(&user(), sale, today).unwrap();
    assert_eq!(sold_back.header.number, "8");
    assert!(matches!(
        ledger.storno_document(&user(), back.id, today),
        Err(Error::NotValidated(_))
    ));

    ledger.validate_documents(&user(), &[back.id]).unwrap();
    assert_eq!(unpaid(&ledger, back.id), "-121.00");
    let settle = |ledger: &mut Ledger, id, document, amount: &str| {
        let line = Allocation {
            document,
            amount: lei(amount),
        };
        ledger.settle_storno(&user(), id, &[line])
    };
    assert!(settle(&mut ledger, back.id, sale, "1").is_err());
    assert!(settle(&mut ledger, back.id, purchase, "121.01").is_err());
    assert!(settle(&mut ledger, back.id, purchase, "-1").is_err());
    assert!(settle(&mut ledger, purchase, back.id, "1").is_err());
    let before = entries(&ledger);
    settle(&mut ledger, back.id, purchase, "100").unwrap();
    assert_eq!(entries(&ledger), before, "no cash entry");
    assert_eq!(unpaid(&ledger, purchase), "21.00");
    assert_eq!(unpaid(&ledger, back.id), "-21.00");

    ledger.devalidate_document(&user(), back.id, true).unwrap();
    assert_eq!(unpaid(&ledger, purchase), "121.00");
    assert!(ledger.payments(purchase).unwrap().is_empty());
}

#[test]
fn a_cash_vat_storno_settlement_makes_both_parts_due() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let purchase = cash_invoice(&mut ledger, IN, "F1", from);
    let back = ledger
        .storno_document(&user(), purchase, day("2026-02-20"))
        .unwrap();
    ledger.validate_documents(&user(), &[back.id]).unwrap();
    let line = Allocation {
        document: purchase,
        amount: lei("121"),
    };
    ledger.settle_storno(&user(), back.id, &[line]).unwrap();
    assert_eq!(balance(&ledger, "4428.TP"), "0.00");
    assert_eq!(balance(&ledger, "4426"), "0.00");
    let journal = ledger
        .vat_journal(IN, day("2026-02-01"), day("2026-02-28"))
        .unwrap();
    let paid: Vec<String> = journal
        .rows
        .iter()
        .map(|r| r.paid.unwrap().vat.to_string())
        .collect();
    assert_eq!(paid, ["21.00", "-21.00"]);
}

fn cash_line(account: &str, debit: &str, credit: &str, amount: &str) -> CashLine {
    CashLine {
        account: sym(account),
        date: day("2026-02-10"),
        number: "C1".into(),
        debit: sym(debit),
        credit: sym(credit),
        amount: lei(amount),
        explanation: String::new(),
        partner: None,
        settle: Vec::new(),
        project: None,
    }
}

fn settling(partner: i64, lines: &[(i64, &str)], base: CashLine) -> CashLine {
    CashLine {
        partner: Some(partner),
        settle: lines
            .iter()
            .map(|&(document, amount)| Allocation {
                document,
                amount: lei(amount),
            })
            .collect(),
        ..base
    }
}

#[test]
fn a_register_line_settles_documents_of_the_partner() {
    let mut ledger = books();
    let (from, to) = (supplier(&mut ledger), customer(&mut ledger));
    let first = invoice(&mut ledger, IN, "F1", from);
    let second = invoice(&mut ledger, IN, "F2", from);
    let sale = invoice(&mut ledger, OUT, "1", to);
    let out = |amount| cash_line("5311", "401", "5311", amount);
    for (refused, line) in [
        ("sides", cash_line("5311", "401", "5121", "1")),
        ("both", cash_line("5311", "5311", "5311", "1")),
        (
            "account",
            settling(from, &[], cash_line("5311", "628", "5311", "1")),
        ),
        ("too much", settling(from, &[(first, "100")], out("99"))),
        ("over unpaid", settling(from, &[(first, "122")], out("200"))),
        (
            "twice",
            settling(from, &[(first, "1"), (first, "1")], out("2")),
        ),
        ("other partner", settling(from, &[(sale, "1")], out("1"))),
    ] {
        assert!(ledger.add_cash_line(&user(), &line).is_err(), "{refused}");
    }
    assert!(matches!(
        ledger.add_cash_line(&user(), &cash_line("628", "628", "5311", "1")),
        Err(Error::NotTreasury(_))
    ));

    let line = settling(from, &[(first, "121"), (second, "79")], out("200"));
    let id = ledger.add_cash_line(&user(), &line).unwrap();
    let entry = ledger.entry(id).unwrap();
    assert_eq!(entry.debit, sym("401.00001"), "the partner's analytic");
    assert_eq!(entry.explanation, "Achit. FURNIZOR nr.: F1,F2");
    assert_eq!(entry.kind, "Casa");
    assert_eq!(unpaid(&ledger, first), "0.00");
    assert_eq!(unpaid(&ledger, second), "42.00");
    assert!(matches!(
        ledger.delete_entry(&user(), id),
        Err(Error::DocumentEntry(_))
    ));
    // An advance keeps a part that settles nothing.
    let advance = settling(from, &[(second, "2")], out("10"));
    let advance = ledger.add_cash_line(&user(), &advance).unwrap();
    let collect = cash_line("5121", "5121", "4111.00001", "121");
    let collected = settling(to, &[(sale, "121")], collect);
    ledger.add_cash_line(&user(), &collected).unwrap();

    // Deleting a document's payments takes its share and leaves the other one.
    ledger.devalidate_document(&user(), first, true).unwrap();
    assert!(ledger.entry(id).is_ok());
    assert_eq!(unpaid(&ledger, second), "40.00");
    ledger.delete_cash_line(&user(), id).unwrap();
    assert!(ledger.entry(id).is_err());
    assert_eq!(unpaid(&ledger, second), "119.00");
    ledger.delete_cash_line(&user(), advance).unwrap();
    assert_eq!(unpaid(&ledger, second), "121.00");
}

#[test]
fn cash_vat_partners_need_the_whole_amount_on_documents() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let id = cash_invoice(&mut ledger, IN, "F1", from);
    let line = |amount| cash_line("5311", "401", "5311", amount);
    assert!(matches!(
        ledger.add_cash_line(&user(), &settling(from, &[], line("50"))),
        Err(Error::Refused(_))
    ));
    let whole = settling(from, &[(id, "121")], line("121"));
    ledger.add_cash_line(&user(), &whole).unwrap();
    assert_eq!(balance(&ledger, "4428.TP"), "0.00");
}

#[test]
fn the_register_lists_every_movement_by_day() {
    let mut ledger = january();
    let to = customer(&mut ledger);
    let sale = cash_invoice(&mut ledger, OUT, "1", to);
    ledger
        .pay(&user(), sale, &payment("2026-02-10", "5121", "121"))
        .unwrap();
    post(&mut ledger, "2026-02-10", "X", "628", "5121", "20");
    post(&mut ledger, "2026-02-12", "V", "5311", "5121", "5");
    let register = ledger
        .cash_register(&sym("5121"), day("2026-01-01"), day("2026-02-28"))
        .unwrap();
    let days: Vec<String> = register
        .days
        .iter()
        .map(|d| {
            format!(
                "{} {} +{} -{} {} | {} {} {} {}",
                d.date,
                d.opening,
                d.receipts,
                d.payments,
                d.closing,
                d.base_in,
                d.vat_in,
                d.base_out,
                d.vat_out
            )
        })
        .collect();
    let none = "| 0.00 0.00 0.00 0.00";
    assert_eq!(
        days,
        [
            format!("2025-12-31 0.00 +1500.50 -0.00 1500.50 {none}"),
            "2026-02-10 1500.50 +121.00 -20.00 1601.50 | 121.00 21.00 0.00 0.00".to_owned(),
            format!("2026-02-12 1601.50 +0.00 -5.00 1596.50 {none}"),
        ]
    );
    let lines: Vec<(&str, String, Source)> = register
        .lines
        .iter()
        .map(|l| (l.entry.document.as_str(), l.vat.to_string(), l.source))
        .collect();
    assert_eq!(
        lines,
        [
            ("P1", "21.00".to_owned(), Source::Payment),
            ("X", "0.00".to_owned(), Source::Free),
            ("V", "0.00".to_owned(), Source::Free),
        ]
    );
    // A later period starts from the balance carried over, without the opening day.
    let march = ledger
        .cash_register(&sym("5121"), day("2026-02-11"), day("2026-02-28"))
        .unwrap();
    assert_eq!(march.days[0].opening, lei("1601.50"));
    ledger
        .delete_cash_line(&user(), register.lines[2].entry.id)
        .unwrap();
}

#[test]
fn statements_show_total_unpaid_and_overdue_at_a_date() {
    let mut ledger = books();
    let from = partner(
        &mut ledger,
        libreconta_core::partner::PartnerKind::Supplier,
        "FURNIZOR",
        10,
    );
    let first = invoice(&mut ledger, IN, "F1", from);
    invoice(&mut ledger, IN, "F2", from);
    ledger
        .pay(&user(), first, &payment("2026-02-06", "5121", "100"))
        .unwrap();
    ledger
        .pay(&user(), first, &payment("2026-03-01", "5121", "21"))
        .unwrap();
    let at = |date: &str| {
        let statement = ledger.partner_statement(IN, day(date)).unwrap();
        let s = &statement[0];
        let documents: Vec<&str> = s.documents.iter().map(|d| d.number.as_str()).collect();
        format!(
            "{} {} {} {}",
            s.total,
            s.unpaid,
            s.overdue,
            documents.join(",")
        )
    };
    assert_eq!(at("2026-02-15"), "242.00 142.00 0.00 F1,F2");
    assert_eq!(at("2026-02-16"), "242.00 142.00 142.00 F1,F2");
    assert_eq!(at("2026-03-05"), "242.00 121.00 121.00 F2");
    assert!(
        ledger
            .partner_statement(IN, day("2026-02-04"))
            .unwrap()
            .is_empty()
    );
    let open = ledger.open_documents(IN, from).unwrap();
    assert_eq!(open.len(), 1);
}

#[test]
fn a_refund_does_not_settle_an_invoice() {
    let mut ledger = books();
    let (from, to) = (supplier(&mut ledger), customer(&mut ledger));
    let bought = invoice(&mut ledger, IN, "F1", from);
    let sold = invoice(&mut ledger, OUT, "1", to);
    for line in [
        // Money received from a supplier, and money given back to a customer.
        settling(
            from,
            &[(bought, "121")],
            cash_line("5311", "5311", "401", "121"),
        ),
        settling(
            to,
            &[(sold, "121")],
            cash_line("5311", "4111", "5311", "121"),
        ),
    ] {
        assert!(matches!(
            ledger.add_cash_line(&user(), &line),
            Err(Error::Refused(_))
        ));
    }
    assert_eq!(unpaid(&ledger, bought), "121.00");
    assert_eq!(unpaid(&ledger, sold), "121.00");
}

#[test]
fn a_devalidated_storno_settles_nothing() {
    let mut ledger = books();
    let to = customer(&mut ledger);
    let sale = cash_invoice(&mut ledger, OUT, "1", to);
    let back = ledger
        .storno_document(&user(), sale, day("2026-02-20"))
        .unwrap();
    ledger.validate_documents(&user(), &[back.id]).unwrap();
    let line = Allocation {
        document: sale,
        amount: lei("121"),
    };
    ledger.settle_storno(&user(), back.id, &[line]).unwrap();
    ledger.devalidate_document(&user(), back.id, false).unwrap();
    assert_eq!(unpaid(&ledger, sale), "121.00");
    assert_eq!(balance(&ledger, "4427"), "0.00");
    ledger.delete_document(&user(), back.id).unwrap();
}

#[test]
fn a_date_with_five_digits_for_the_year_is_refused() {
    let mut ledger = books();
    let to = customer(&mut ledger);
    let sale = invoice(&mut ledger, OUT, "1", to);
    let mut money = payment("2026-02-10", "5311", "121");
    money.date = chrono::NaiveDate::from_ymd_opt(12026, 2, 10).unwrap();
    assert!(ledger.pay(&user(), sale, &money).is_err());
    assert_eq!(unpaid(&ledger, sale), "121.00");
}

fn rate(text: &str) -> Rate {
    text.parse().unwrap()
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

// Invoice TI1 with cash VAT, 100 + 21 (4428.TP 21.00). A bank line 401.00001 = 5121 121.00
// typed WITH the supplier is refused: "Terțul are facturi cu TVA la încasare. Repartizați
// toată suma pe facturi" (treasury.rs:739; the reference program refuses the same for cheques, trade.md "Suma
// ramasa nu este nula..."). The same line WITHOUT the partner id (treasury.rs:658, `None if
// line.settle.is_empty() => None`) is booked. This is the path of the XML/DBF payment import
// when the invoice is not matched (import.rs:1301-1312, partner: None).
// Program: 401.00001 = 0.00, the invoice still unpaid 121.00, 4428.TP still 21.00, no
// 4426 = 4428.TP. Right: refused like the line with the partner.
#[test]
fn a_line_on_the_account_of_a_cash_vat_supplier_needs_its_invoices() {
    let mut ledger = books();
    let supplier = supplier(&mut ledger);
    let mut invoice = header(Direction::In, "TI1", supplier, "2026-02-16");
    invoice.cash_vat = true;
    let invoice = validated(&mut ledger, &invoice, &[line("1", "100", "628")]);
    let typed = |partner: Option<i64>| CashLine {
        account: sym("5121"),
        date: day("2026-02-20"),
        number: "OP1".into(),
        debit: sym("401.00001"),
        credit: sym("5121"),
        amount: lei("121"),
        explanation: String::new(),
        partner,
        settle: Vec::new(),
        project: None,
    };
    assert!(
        ledger
            .add_cash_line(&user(), &typed(Some(supplier)))
            .is_err()
    );
    let plain = ledger.add_cash_line(&user(), &typed(None));
    println!(
        "{plain:?} unpaid {} {:?}",
        unpaid(&ledger, invoice),
        bal(&ledger, &["401.00001", "4428.TP", "4426"])
    );
    assert!(plain.is_err(), "the line without the partner id is booked");
}

// Cash-VAT purchase TI1 100 + 21, half paid from an account in EUR (12.10 EUR at 5.00), the
// other half taken back by a linked storno: 4428.TP closes, 4426 keeps the 10.50 of the paid
// half, both documents are settled, and undoing everything leaves no entry behind.
#[test]
fn cash_vat_paid_half_in_currency_and_half_taken_back_by_a_storno() {
    let mut ledger = books();
    ledger
        .save_exchange_rate(&user(), "EUR", day("2026-02-19"), rate("5.0000"))
        .unwrap();
    let supplier = supplier(&mut ledger);
    let mut invoice = header(Direction::In, "TI1", supplier, "2026-02-16");
    invoice.cash_vat = true;
    let invoice = validated(&mut ledger, &invoice, &[line("1", "100", "628")]);
    let payment = FxPayment {
        date: day("2026-02-20"),
        account: sym("5124"),
        amount: lei("12.10"),
        currency: Some("EUR".into()),
        rate: Some(rate("5.0000")),
        settled: None,
        number: "OPV1".into(),
        differences: true,
        difference_account: None,
    };
    ledger
        .pay_from_currency(&user(), invoice, &payment)
        .unwrap();
    assert_eq!(
        bal(&ledger, &["401.00001", "4428.TP", "4426"]),
        ["401.00001 -60.50", "4428.TP 10.50", "4426 10.50"]
    );
    let storno = ledger
        .storno_document(&user(), invoice, day("2026-02-25"))
        .unwrap();
    let lines = ledger.lines(storno.id).unwrap();
    ledger
        .save_line(
            &user(),
            storno.id,
            Some(lines[0].id),
            &line("-0.5", "100", "628"),
        )
        .unwrap();
    let link = [Allocation {
        document: invoice,
        amount: lei("60.50"),
    }];
    ledger.link_storno(&user(), storno.id, &link).unwrap();
    ledger.validate_documents(&user(), &[storno.id]).unwrap();
    assert_eq!(
        (unpaid(&ledger, invoice), unpaid(&ledger, storno.id)),
        ("0.00".into(), "0.00".into())
    );
    assert_eq!(
        bal(&ledger, &["401.00001", "4428.TP", "4426", "628"]),
        ["401.00001 0.00", "4428.TP 0.00", "4426 10.50", "628 50.00"]
    );
    ledger
        .devalidate_document(&user(), storno.id, true)
        .unwrap();
    ledger.delete_document(&user(), storno.id).unwrap();
    assert_eq!(unpaid(&ledger, invoice), "60.50");
    ledger.devalidate_document(&user(), invoice, true).unwrap();
    assert!(entries(&ledger).is_empty());
}

#[test]
fn a_register_of_an_interval_without_end_shows_every_day_after_its_start() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let id = invoice(&mut ledger, IN, "F1", from);
    for (date, amount) in [("2026-02-06", "50"), ("2027-01-11", "20")] {
        let paid = payment(date, "5121", amount);
        ledger.pay(&user(), id, &paid).unwrap();
    }
    let shown = |from: &str| {
        let register = ledger
            .cash_register(&sym("5121"), day(from), day("9999-12-31"))
            .unwrap();
        let days = register.days.iter().map(|d| (d.date, d.closing));
        days.collect::<Vec<_>>()
    };
    let both = [
        (day("2026-02-06"), lei("-50")),
        (day("2027-01-11"), lei("-70")),
    ];
    assert_eq!(shown("2026-02-01"), both);
    // From the next year on, what was paid before stands as the balance brought into it.
    let later = [(day("2026-12-31"), lei("-50")), both[1]];
    assert_eq!(shown("2027-01-01"), later);
}

#[test]
fn a_day_of_a_register_moves_or_goes_with_all_its_lines() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let bill = invoice(&mut ledger, IN, "F1", from);
    let out = |amount| cash_line("5311", "628", "5311", amount);
    ledger.add_cash_line(&user(), &out("10")).unwrap();
    ledger.add_cash_line(&user(), &out("20")).unwrap();
    let (first, later) = (day("2026-02-10"), day("2026-02-12"));
    let cash = sym("5311");
    ledger.move_cash_day(&user(), &cash, first, later).unwrap();
    let on = |ledger: &Ledger, date| ledger.entries(date, date).unwrap().len();
    assert_eq!((on(&ledger, first), on(&ledger, later)), (0, 2));
    assert!(ledger.move_cash_day(&user(), &cash, first, later).is_err());

    // A line that settles an invoice holds its day where it is.
    let mut paid = settling(
        from,
        &[(bill, "121")],
        cash_line("5311", "401", "5311", "121"),
    );
    paid.date = later;
    ledger.add_cash_line(&user(), &paid).unwrap();
    assert!(ledger.move_cash_day(&user(), &cash, later, first).is_err());
    ledger.delete_cash_day(&user(), &cash, later).unwrap();
    assert_eq!(on(&ledger, later), 0);
    assert_eq!(unpaid(&ledger, bill), "121.00");
}
