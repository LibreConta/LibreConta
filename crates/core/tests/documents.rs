//! Rules of purchase and sales documents that the recorded session does not cover.
#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use libreconta_core::Error;
use libreconta_core::catalog::{Item, ItemType, Warehouse};
use libreconta_core::closing::Step;
use libreconta_core::decimal::Percent;
use libreconta_core::document::{
    Deductibility, Direction, DocumentFilter, DocumentHeader, NewLine, line_amounts,
};
use libreconta_core::ledger::{Actor, Ledger, NewEntry, Settings, VatMode};
use libreconta_core::money::Money;
use libreconta_core::partner::{Partner, PartnerKind};

const IN: Direction = Direction::In;
const OUT: Direction = Direction::Out;

fn typed(
    quantity: &str,
    price: &str,
    rate: &str,
    value: &str,
    vat: &str,
    total: &str,
) -> Result<(String, String, String), Error> {
    let amount = |text: &str| (!text.is_empty()).then(|| lei(text));
    line_amounts(
        quantity.parse().unwrap(),
        price.parse().unwrap(),
        rate.parse().unwrap(),
        [amount(value), amount(vat), amount(total)],
        true,
    )
    .map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()))
}

fn three(a: &str, b: &str, c: &str) -> (String, String, String) {
    (a.into(), b.into(), c.into())
}

#[test]
fn line_amounts_round_half_away_from_zero_and_follow_what_is_typed() {
    for (quantity, price, value, vat, total, expected) in [
        ("3", "33.3333", "", "", "", ["100.00", "21.00", "121.00"]),
        ("10", "25.55", "", "", "", ["255.50", "53.66", "309.16"]),
        ("-10", "25.55", "", "", "", ["-255.50", "-53.66", "-309.16"]),
        ("1", "100", "90", "", "", ["90.00", "18.90", "108.90"]),
        ("1", "100", "", "20", "", ["100.00", "20.00", "120.00"]),
        ("1", "100", "", "", "121", ["100.00", "21.00", "121.00"]),
        ("1", "1", "", "", "100", ["82.64", "17.36", "100.00"]),
        ("1", "1", "", "17", "100", ["83.00", "17.00", "100.00"]),
        ("1", "1", "80", "", "100", ["80.00", "20.00", "100.00"]),
    ] {
        let [a, b, c] = expected;
        let actual = typed(quantity, price, "21", value, vat, total).unwrap();
        assert_eq!(
            actual,
            three(a, b, c),
            "{quantity} x {price} {value}/{vat}/{total}"
        );
    }
    assert!(matches!(
        typed("1", "1", "21", "80", "10", "100"),
        Err(Error::LineAmounts)
    ));
    assert!(matches!(
        typed("1000000", "99999999999", "21", "", "", ""),
        Err(Error::TooLarge)
    ));
    // An amount that large cannot even be typed.
    assert!(matches!(
        "90000000000000000".parse::<Money>(),
        Err(Error::TooLarge)
    ));
}

#[test]
fn a_free_line_needs_a_name_an_account_and_a_quantity() {
    let mut ledger = books();
    let partner = supplier(&mut ledger);
    let id = draft(&mut ledger, &header(IN, "F1", partner, "2026-02-01"), &[]);
    let mut save = |new: NewLine| ledger.save_line(&user(), id, None, &new);
    let good = line("1", "10", "628");
    assert!(matches!(
        save(line("0", "10", "628")),
        Err(Error::ZeroQuantity)
    ));
    assert!(matches!(
        save(NewLine {
            name: "  ".into(),
            ..good.clone()
        }),
        Err(Error::MissingField(_))
    ));
    assert!(matches!(
        save(NewLine {
            account: None,
            ..good.clone()
        }),
        Err(Error::MissingField("Cont"))
    ));
    assert!(matches!(
        save(line("1", "10", "999.9")),
        Err(Error::UnknownAccount(_))
    ));
    let wrong = NewLine {
        rate: Some(Percent::from_units(10_001)),
        ..good.clone()
    };
    assert!(matches!(save(wrong), Err(Error::OutOfRange("TVA"))));
    let kept = save(NewLine {
        unit: " kg ".into(),
        warehouse: Some(99),
        item: Some(99),
        rate: None,
        ..good
    })
    .unwrap();
    assert_eq!((kept.warehouse, kept.item), (None, None));
    assert_eq!((kept.unit.as_str(), kept.vat), ("KG", lei("2.10")));
    let units = ledger.units().unwrap();
    for unit in ["BUC", "KG", "LITRI", "ORE"] {
        assert_eq!(units.iter().filter(|u| u.unit == unit).count(), 1, "{unit}");
    }
}

fn article(ledger: &mut Ledger, item_type: &str) -> i64 {
    let item = Item {
        name: format!("Articol {item_type}"),
        unit: "buc".into(),
        vat: Some("11".parse().unwrap()),
        item_type: item_type.into(),
        price: Some("5".parse().unwrap()),
        ..Item::default()
    };
    ledger.save_item(&user(), None, &item).unwrap().id
}

#[test]
fn an_item_line_takes_name_unit_rate_and_account_from_the_item() {
    let mut ledger = books();
    let (from, to) = (supplier(&mut ledger), customer(&mut ledger));
    let goods = article(&mut ledger, "01");
    let services = article(&mut ledger, "17");
    let purchase = draft(&mut ledger, &header(IN, "F1", from, "2026-02-01"), &[]);
    let sale = draft(&mut ledger, &header(OUT, "", to, "2026-02-01"), &[]);
    let new = |item_type: &str, item: Option<i64>| NewLine {
        item_type: Some(item_type.into()),
        item,
        quantity: "2".parse().unwrap(),
        price: "5".parse().unwrap(),
        ..NewLine::default()
    };
    let bought = ledger
        .save_line(&user(), purchase, None, &new("01", Some(goods)))
        .unwrap();
    assert_eq!(
        (bought.name.as_str(), bought.unit.as_str(), bought.vat),
        ("Articol 01", "BUC", lei("1.10"))
    );
    assert_eq!(bought.account, sym("371"));
    let sold = ledger
        .save_line(&user(), sale, None, &new("01", Some(goods)))
        .unwrap();
    assert_eq!(sold.account, sym("707"));

    assert!(matches!(
        ledger.save_line(&user(), purchase, None, &new("01", None)),
        Err(Error::MissingField("Articol"))
    ));
    for (document, item_type, item) in [
        (purchase, "17", services),
        (sale, "17", goods),
        (purchase, "14", goods),
    ] {
        let refused = ledger.save_line(&user(), document, None, &new(item_type, Some(item)));
        assert!(matches!(refused, Err(Error::Refused(_))), "{item_type}");
    }
    let deducted = NewLine {
        deductibility: Deductibility::Half,
        ..line("1", "10", "707")
    };
    assert!(matches!(
        ledger.save_line(&user(), sale, None, &deducted),
        Err(Error::OutOfRange("Nedeductibil"))
    ));
}

#[test]
fn validation_lists_every_line_without_a_warehouse() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let goods = article(&mut ledger, "01");
    let parts = article(&mut ledger, "15");
    let item_line = |item_type: &str, item| NewLine {
        item_type: Some(item_type.into()),
        item: Some(item),
        quantity: "1".parse().unwrap(),
        price: "10".parse().unwrap(),
        ..NewLine::default()
    };
    let service = article(&mut ledger, "17");
    let sale_to = customer(&mut ledger);
    let unstocked = draft(
        &mut ledger,
        &header(OUT, "", sale_to, "2026-02-01"),
        &[item_line("17", service)],
    );
    ledger.validate_documents(&user(), &[unstocked]).unwrap();
    ledger
        .devalidate_document(&user(), unstocked, false)
        .unwrap();
    let lines = [item_line("01", goods), item_line("15", parts)];
    let id = draft(&mut ledger, &header(IN, "F1", from, "2026-02-01"), &lines);
    let empty = draft(&mut ledger, &header(IN, "F2", from, "2026-02-01"), &[]);
    let free = draft(
        &mut ledger,
        &header(IN, "F3", from, "2026-02-01"),
        &[line("1", "10", "628")],
    );
    let Err(Error::Report(messages)) = ledger.validate_documents(&user(), &[free, id, empty])
    else {
        panic!("validation must be refused");
    };
    assert_eq!(
        messages,
        [
            "F1: Articol 01: alegeți gestiunea",
            "F1: Articol 15: alegeți gestiunea",
        ]
    );
    assert!(entries(&ledger).is_empty(), "all or none");
    assert!(!ledger.document(free).unwrap().validated);

    let shop = Warehouse {
        name: "Magazin".into(),
        ..Warehouse::default()
    };
    let shop = ledger.save_warehouse(&user(), None, &shop).unwrap().id;
    for line in ledger.lines(id).unwrap() {
        let new = NewLine {
            warehouse: Some(shop),
            ..item_line(line.item_type.as_deref().unwrap(), line.item.unwrap())
        };
        ledger.save_line(&user(), id, Some(line.id), &new).unwrap();
    }
    let report = ledger.validate_documents(&user(), &[id, free]).unwrap();
    assert!(report.warnings.is_empty());
    assert!(matches!(
        ledger.delete_warehouse(&user(), shop),
        Err(Error::InUse(_))
    ));
    assert!(matches!(
        ledger.delete_item(&user(), goods),
        Err(Error::InUse(_))
    ));
}

#[test]
fn due_dates_and_numbers() {
    let mut ledger = books();
    let month = partner(&mut ledger, PartnerKind::Supplier, "A", 30);
    let week = partner(&mut ledger, PartnerKind::Supplier, "B", 7);
    let to = customer(&mut ledger);
    let first = ledger
        .save_document(&user(), None, &header(IN, "F1", month, "2026-02-05"))
        .unwrap();
    assert_eq!(first.header.due, Some(day("2026-03-07")));
    assert_eq!(first.internal, Some(1));

    let update = |ledger: &mut Ledger, header: DocumentHeader| {
        ledger
            .save_document(&user(), Some(first.id), &header)
            .unwrap()
            .header
            .due
    };
    // A purchase: the date changes and the due date is the old one, so it is computed again.
    let moved = DocumentHeader {
        date: day("2026-02-10"),
        ..first.header.clone()
    };
    assert_eq!(update(&mut ledger, moved.clone()), Some(day("2026-03-12")));
    let other = DocumentHeader {
        partner: week,
        due: Some(day("2026-03-12")),
        ..moved.clone()
    };
    assert_eq!(update(&mut ledger, other.clone()), Some(day("2026-02-17")));
    let edited = DocumentHeader {
        due: Some(day("2026-04-01")),
        ..other
    };
    assert_eq!(update(&mut ledger, edited), Some(day("2026-04-01")));

    let second = ledger
        .save_document(&user(), None, &header(IN, "F2", month, "2026-02-06"))
        .unwrap();
    assert_eq!(second.internal, Some(2));
    let mut sale = |number: &str| {
        let header = header(OUT, number, to, "2026-02-06");
        ledger.save_document(&user(), None, &header).unwrap()
    };
    assert_eq!(sale("").header.number, "1");
    assert_eq!(sale("100").header.number, "100");
    assert_eq!(sale("A-7").header.number, "A-7");
    // The last number gives the form of the next one.
    assert_eq!(sale("").header.number, "A-8");
    assert_eq!(sale("100").header.number, "100");
    let next = sale("");
    assert_eq!((next.header.number.as_str(), next.internal), ("101", None));
    assert_eq!(next.header.due, Some(day("2026-02-06")), "no term");

    assert!(matches!(
        ledger.save_document(&user(), None, &header(IN, " ", month, "2026-02-06")),
        Err(Error::MissingField("Nr. doc."))
    ));
    assert!(matches!(
        ledger.save_document(&user(), None, &header(IN, "F3", to, "2026-02-06")),
        Err(Error::UnknownRecord("Furnizorul"))
    ));
    let unknown = DocumentHeader {
        kind: "f".into(),
        ..header(IN, "F3", month, "2026-02-06")
    };
    assert!(matches!(
        ledger.save_document(&user(), None, &unknown),
        Err(Error::OutOfRange("Tip"))
    ));
    let both = DocumentHeader {
        kind: "T".into(),
        cash_vat: true,
        ..header(IN, "F3", month, "2026-02-06")
    };
    assert!(matches!(
        ledger.save_document(&user(), None, &both),
        Err(Error::Refused(_))
    ));
}

#[test]
fn an_unvalidated_document_shows_nowhere_and_a_validated_one_is_locked() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let head = header(IN, "F1", from, "2026-02-05");
    let id = draft(&mut ledger, &head, &[line("1", "100", "628")]);
    let (first, last) = (day("2026-02-01"), day("2026-02-28"));
    assert!(entries(&ledger).is_empty());
    assert_eq!(unpaid(&ledger, id), "0.00");
    assert!(ledger.vat_journal(IN, first, last).unwrap().rows.is_empty());
    assert!(ledger.partner_statement(IN, last).unwrap().is_empty());
    assert!(matches!(
        ledger.pay(&user(), id, &payment("2026-02-06", "5311", "1")),
        Err(Error::NotValidated(_))
    ));
    assert!(matches!(
        ledger.devalidate_document(&user(), id, false),
        Err(Error::NotValidated(_))
    ));

    ledger.validate_documents(&user(), &[id]).unwrap();
    assert_eq!(unpaid(&ledger, id), "121.00");
    let note = ledger.document_entries(id).unwrap();
    assert_eq!(note.len(), 2);
    let one = ledger.lines(id).unwrap()[0].id;
    for refused in [
        ledger.save_document(&user(), Some(id), &head).map(drop),
        ledger.delete_document(&user(), id),
        ledger
            .save_line(&user(), id, None, &line("1", "1", "628"))
            .map(drop),
        ledger.delete_line(&user(), id, one),
    ] {
        assert!(matches!(refused, Err(Error::Validated(_))), "{refused:?}");
    }
    assert!(matches!(
        ledger.validate_documents(&user(), &[id]),
        Err(Error::Report(_))
    ));

    // Its entries change only through the document.
    let entry = &note[0];
    let change = NewEntry {
        date: entry.date,
        document: entry.document.clone(),
        debit: entry.debit.clone(),
        credit: entry.credit.clone(),
        amount: lei("1"),
        explanation: String::new(),
        kind: String::new(),
    };
    for refused in [
        ledger.update_entry(&user(), entry.id, &change),
        ledger.delete_entry(&user(), entry.id),
    ] {
        assert!(matches!(refused, Err(Error::DocumentEntry(n)) if n == "F1"));
    }
    assert!(matches!(
        ledger.delete_account(&user(), &sym("628")),
        Err(Error::AccountInUse(_))
    ));
    assert!(matches!(
        ledger.delete_partner(&user(), PartnerKind::Supplier, from),
        Err(Error::InUse(_))
    ));

    ledger.devalidate_document(&user(), id, false).unwrap();
    assert!(entries(&ledger).is_empty());
    assert_eq!(unpaid(&ledger, id), "0.00");
    ledger.delete_line(&user(), id, one).unwrap();
    assert!(matches!(
        ledger.delete_line(&user(), id, one),
        Err(Error::UnknownRecord("Linia"))
    ));
    ledger.delete_document(&user(), id).unwrap();
    assert!(
        ledger
            .documents(IN, &DocumentFilter::default())
            .unwrap()
            .is_empty()
    );
    let actions: Vec<String> = ledger
        .operation_log(20)
        .unwrap()
        .into_iter()
        .map(|l| l.action)
        .collect();
    for action in [
        "salvare intrare",
        "salvare linie",
        "validare document",
        "devalidare document",
        "ștergere linie",
        "ștergere document",
    ] {
        assert!(actions.iter().any(|a| a == action), "{action}");
    }
}

#[test]
fn a_validated_sale_keeps_only_its_due_date_open() {
    let mut ledger = books();
    let (from, to) = (supplier(&mut ledger), customer(&mut ledger));
    for (direction, partner) in [(OUT, to), (IN, from)] {
        let head = header(direction, "1", partner, "2026-02-05");
        let account = if direction == OUT { "707" } else { "628" };
        let id = validated(&mut ledger, &head, &[line("1", "100", account)]);
        let saved = ledger.document(id).unwrap().header;
        let later = DocumentHeader {
            due: Some(day("2026-03-01")),
            ..saved.clone()
        };
        let result = ledger.save_document(&user(), Some(id), &later);
        if direction == OUT {
            assert_eq!(result.unwrap().header.due, Some(day("2026-03-01")));
            let renumbered = DocumentHeader {
                number: "2".into(),
                ..later
            };
            assert!(matches!(
                ledger.save_document(&user(), Some(id), &renumbered),
                Err(Error::Validated(_))
            ));
        } else {
            assert!(matches!(result, Err(Error::Validated(_))));
        }
        assert_eq!(unpaid(&ledger, id), "121.00");
    }
}

#[test]
fn closed_months_follow_the_rule_of_entries() {
    let mut ledger = closed_january();
    let from = supplier(&mut ledger);
    let clerk = Actor {
        admin: false,
        ..user()
    };
    let old = header(IN, "F1", from, "2026-01-10");
    assert!(matches!(
        ledger.save_document(&clerk, None, &old),
        Err(Error::MonthClosed(_))
    ));
    let id = draft(&mut ledger, &old, &[line("1", "100", "628")]);
    assert!(matches!(
        ledger.validate_documents(&clerk, &[id]),
        Err(Error::Report(_))
    ));
    ledger.validate_documents(&user(), &[id]).unwrap();
    for refused in [
        ledger.devalidate_document(&clerk, id, false),
        ledger.pay(&clerk, id, &payment("2026-01-11", "5311", "1")),
    ] {
        assert!(matches!(refused, Err(Error::MonthClosed(_))));
    }
    assert!(matches!(
        ledger.save_document(&user(), None, &header(IN, "F0", from, "2025-12-31")),
        Err(Error::BeforeStart(_))
    ));
}

#[test]
fn non_deductible_vat_becomes_an_expense() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let kept = |deductibility, value: &str, account| NewLine {
        deductibility,
        ..line("1", value, account)
    };
    let lines = [
        kept(Deductibility::Full, "100", "628"),
        kept(Deductibility::Half, "1", "6022"),
        kept(Deductibility::Half, "1", "6022"),
        kept(Deductibility::NonDeductible, "200", "628"),
    ];
    validated(&mut ledger, &header(IN, "F1", from, "2026-02-05"), &lines);
    let explained: Vec<(String, String)> = ledger
        .entries(day("2026-02-01"), day("2026-02-28"))
        .unwrap()
        .into_iter()
        .map(|e| {
            (
                format!("{}={} {}", e.debit, e.credit, e.amount),
                e.explanation,
            )
        })
        .collect();
    let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    assert_eq!(
        explained,
        [
            pair("628=401.00001 200.00", "Intrare FURNIZOR"),
            pair("6022=401.00001 2.00", "Intrare FURNIZOR"),
            pair("628=401.00001 100.00", "Intrare FURNIZOR"),
            pair("4426=401.00001 42.00", "TVA 21 FURNIZOR"),
            pair("4426=401.00001 0.42", "TVA 21 FURNIZOR"),
            pair("4426=401.00001 21.00", "TVA 21 FURNIZOR"),
            pair("628=4426 42.00", "TVA nedeductibil FURNIZOR"),
            pair("6022=4426 0.21", "TVA nedeductibil 50% FURNIZOR"),
        ]
    );
    let rows = ledger
        .vat_return(day("2026-02-01"), day("2026-02-28"))
        .unwrap()
        .rows;
    let vat = |row: &str| rows.iter().find(|r| r.row == row).unwrap().vat;
    assert_eq!((vat("30"), vat("31")), (Some(63), Some(21)));
}

#[test]
fn delivery_notes_use_their_own_accounts_and_owe_nothing() {
    let mut ledger = books();
    let (from, to) = (supplier(&mut ledger), customer(&mut ledger));
    let note = |direction, partner, account| {
        let head = DocumentHeader {
            kind: "A".into(),
            ..header(direction, "A1", partner, "2026-02-05")
        };
        (head, [line("1", "100", account)])
    };
    let (head, lines) = note(OUT, to, "707");
    let sale = validated(&mut ledger, &head, &lines);
    let (head, lines) = note(IN, from, "371");
    let purchase = validated(&mut ledger, &head, &lines);
    assert_eq!(
        entries(&ledger),
        [
            "418.00001=707 100.00",
            "418.00001=4428 21.00",
            "371=408.00001 100.00",
            "4428=408.00001 21.00",
        ]
    );
    assert_eq!(ledger.account(&sym("418.00001")).unwrap().name, "CLIENT");
    assert_eq!(ledger.account(&sym("408.00001")).unwrap().name, "FURNIZOR");
    for (direction, id) in [(OUT, sale), (IN, purchase)] {
        assert_eq!(unpaid(&ledger, id), "0.00");
        let journal = ledger
            .vat_journal(direction, day("2026-02-01"), day("2026-02-28"))
            .unwrap();
        assert!(journal.rows.is_empty());
    }
}

#[test]
fn a_partner_on_a_cash_account_is_paid_directly() {
    let mut ledger = books();
    let partner = Partner {
        name: "Magazin".into(),
        account: Some(sym("5311")),
        ..Partner::default()
    };
    let from = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &partner)
        .unwrap()
        .id;
    let head = DocumentHeader {
        cash_vat: true,
        ..header(IN, "B1", from, "2026-02-05")
    };
    let id = validated(&mut ledger, &head, &[line("1", "100", "628")]);
    assert_eq!(entries(&ledger), ["628=5311 100.00", "4426=5311 21.00"]);
    assert_eq!(unpaid(&ledger, id), "0.00");
    assert!(matches!(
        ledger.pay(&user(), id, &payment("2026-02-05", "5311", "1")),
        Err(Error::PaymentAmount(_))
    ));
}

#[test]
fn sales_types_and_rates_reach_their_journal_columns_and_return_rows() {
    let mut ledger = books();
    let to = customer(&mut ledger);
    let sell = |ledger: &mut Ledger, kind: &str, rate: &str, value: &str| {
        let head = DocumentHeader {
            kind: kind.into(),
            ..header(OUT, "", to, "2026-02-05")
        };
        let new = NewLine {
            rate: Some(rate.parse().unwrap()),
            ..line("1", value, "704")
        };
        validated(ledger, &head, &[new])
    };
    for (kind, rate, value) in [
        ("", "21", "1000"),
        ("", "11", "100"),
        ("", "9", "200"),
        ("", "5", "300"),
        ("S", "0", "10"),
        ("d", "0", "20"),
        ("e", "0", "30"),
        ("", "0", "40"),
        ("e", "21", "50"),
        ("n", "0", "999"),
    ] {
        sell(&mut ledger, kind, rate, value);
    }
    let reverse = sell(&mut ledger, "T", "21", "500");
    let line = &ledger.lines(reverse).unwrap()[0];
    assert_eq!((line.vat, line.total), (lei("0"), lei("500")));
    assert_eq!(unpaid(&ledger, reverse), "500.00");

    let (first, last) = (day("2026-02-01"), day("2026-02-28"));
    let journal = ledger.vat_journal(OUT, first, last).unwrap();
    let totals: Vec<(&str, String)> = journal
        .totals
        .iter()
        .map(|t| (t.reference, t.amounts.base.to_string()))
        .collect();
    let expected = [
        ("2-3", "1050.00"),
        ("4-5", "100.00"),
        ("6-7", "200.00"),
        ("8-9", "300.00"),
        ("12", "70.00"),
        ("16", "530.00"),
    ];
    assert_eq!(totals, expected.map(|(r, v)| (r, v.to_owned())));
    let rows: Vec<(&str, Option<i64>, Option<i64>)> = ledger
        .vat_return(first, last)
        .unwrap()
        .rows
        .into_iter()
        .map(|r| (r.row, r.base, r.vat))
        .collect();
    assert_eq!(
        rows,
        [
            ("9", Some(1050), Some(221)),
            ("10", Some(100), Some(11)),
            ("11", Some(200), Some(18)),
            ("13", Some(500), None),
            ("14", Some(30), None),
            ("15", Some(70), None),
            ("16", Some(300), Some(15)),
            ("19", Some(2250), Some(265)),
            ("37", None, Some(265)),
            ("40", None, Some(265)),
            ("44", None, Some(265)),
        ]
    );
}

#[test]
fn purchase_rates_reach_their_return_rows() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    for (number, kind, rate) in [
        ("1", "", "11"),
        ("2", "", "9"),
        ("3", "", "0"),
        ("4", "T", "11"),
        ("5", "n", "21"),
    ] {
        let head = DocumentHeader {
            kind: kind.into(),
            ..header(IN, number, from, "2026-02-05")
        };
        let new = NewLine {
            rate: Some(rate.parse().unwrap()),
            ..line("1", "100", "628")
        };
        validated(&mut ledger, &head, &[new]);
    }
    let (first, last) = (day("2026-02-01"), day("2026-02-28"));
    let journal = ledger.vat_journal(IN, first, last).unwrap();
    let references: Vec<&str> = journal.rows.iter().map(|r| r.reference).collect();
    assert_eq!(references, ["4-5", "6-7", "10", "39-40"]);
    let rows: Vec<(&str, Option<i64>, Option<i64>)> = ledger
        .vat_return(first, last)
        .unwrap()
        .rows
        .into_iter()
        .map(|r| (r.row, r.base, r.vat))
        .collect();
    assert_eq!(
        rows,
        [
            ("12", Some(100), Some(11)),
            ("12.2", Some(100), Some(11)),
            ("19", Some(100), Some(11)),
            ("25", Some(100), Some(11)),
            ("26", Some(100), Some(11)),
            ("26.2", Some(100), Some(11)),
            ("29", Some(100), None),
            ("30", Some(200), Some(22)),
            ("31", None, Some(22)),
            ("33", Some(100), Some(9)),
            ("35", None, Some(31)),
            ("36", None, Some(20)),
            ("43", None, Some(20)),
            ("45", None, Some(20)),
        ]
    );
    let notice = ledger.vat_return(first, last).unwrap().notice;
    assert!(notice.is_some());
    ledger.close_vat(&user(), false).unwrap();
    assert!(
        ledger
            .vat_return(day("2026-01-01"), day("2026-01-31"))
            .unwrap()
            .notice
            .is_none()
    );
}

/// The reference program proposes 0% to a company outside VAT, and books a typed rate as for a payer.
#[test]
fn a_company_outside_vat_gets_no_rate_by_default() {
    let mut ledger = books();
    let settings = Settings {
        vat: VatMode::None,
        ..Settings::default()
    };
    ledger.save_settings(&user(), &settings).unwrap();
    let from = supplier(&mut ledger);
    let gross = NewLine {
        rate: None,
        ..line("1", "121", "628")
    };
    validated(&mut ledger, &header(IN, "1", from, "2026-02-05"), &[gross]);
    assert_eq!(entries(&ledger), ["628=401.00001 121.00"]);

    let id = draft(
        &mut ledger,
        &header(IN, "2", from, "2026-02-05"),
        &[line("1", "100", "628")],
    );
    let report = ledger.validate_documents(&user(), &[id]).unwrap();
    assert_eq!(report.warnings.len(), 1);
    assert!(entries(&ledger).contains(&"4426=401.00001 21.00".to_owned()));
}

#[test]
fn a_used_sale_number_raises_a_question() {
    let mut ledger = books();
    let to = customer(&mut ledger);
    draft(&mut ledger, &header(OUT, "7", to, "2026-02-05"), &[]);
    let asked = Actor {
        confirmed: false,
        ..user()
    };
    let twin = header(OUT, "7", to, "2026-03-01");
    assert!(matches!(
        ledger.save_document(&asked, None, &twin),
        Err(Error::Confirm(q)) if q.contains("05.02.2026")
    ));
    let saved = ledger.save_document(&user(), None, &twin).unwrap();
    // Saving it again under the same number is not a new question.
    ledger.save_document(&asked, Some(saved.id), &twin).unwrap();
    let next = header(OUT, "", to, "2026-03-02");
    let next = ledger.save_document(&asked, None, &next).unwrap();
    assert_eq!(next.header.number, "8");
}

/// The reference program locks an empty document without a word.
#[test]
fn an_empty_document_can_be_validated_with_a_warning() {
    let mut ledger = books();
    let to = customer(&mut ledger);
    let id = draft(&mut ledger, &header(OUT, "", to, "2026-02-05"), &[]);
    let report = ledger.validate_documents(&user(), &[id]).unwrap();
    assert_eq!(report.warnings.len(), 1);
    assert!(ledger.document(id).unwrap().validated);
    assert!(entries(&ledger).is_empty());
}

/// The tax office adds the rows in whole lei: 100.40 and 100.40 give 200, not 201.
#[test]
fn return_totals_add_the_rounded_rows() {
    let mut ledger = books();
    let to = customer(&mut ledger);
    for rate in ["21", "11"] {
        let new = NewLine {
            rate: Some(rate.parse().unwrap()),
            ..line("1", "100.40", "704")
        };
        validated(&mut ledger, &header(OUT, "", to, "2026-02-05"), &[new]);
    }
    let rows = ledger
        .vat_return(day("2026-02-01"), day("2026-02-28"))
        .unwrap()
        .rows;
    let cells = |wanted: &str| {
        let row = rows.iter().find(|r| r.row == wanted).unwrap();
        (row.base, row.vat)
    };
    assert_eq!(cells("9"), (Some(100), Some(21)));
    assert_eq!(cells("10"), (Some(100), Some(11)));
    assert_eq!(cells("19"), (Some(200), Some(32)));
    assert_eq!(cells("37"), (None, Some(32)));
}

#[test]
fn item_types_and_accounts_used_by_documents_stay() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let kind = ItemType {
        name: "Proprii".into(),
        account: Some(sym("345")),
        purchasable: true,
        ..ItemType::default()
    };
    let kind = ledger.save_item_type(&user(), None, &kind).unwrap().code;
    let item = article(&mut ledger, &kind);
    let new = NewLine {
        item_type: Some(kind.clone()),
        item: Some(item),
        quantity: "1".parse().unwrap(),
        ..NewLine::default()
    };
    draft(&mut ledger, &header(IN, "F1", from, "2026-02-05"), &[new]);
    assert!(matches!(
        ledger.delete_item_type(&user(), &kind),
        Err(Error::InUse(_))
    ));
}

#[test]
fn closing_entries_change_only_with_their_step() {
    let mut ledger = january();
    ledger.close_vat(&user(), false).unwrap();
    ledger.close_result(&user()).unwrap();
    let mut made = ledger.step_entries(Step::Vat).unwrap();
    made.extend(ledger.step_entries(Step::Result).unwrap());
    assert!(made.len() > 3);
    for entry in made {
        assert!(matches!(
            ledger.delete_entry(&user(), entry.id),
            Err(Error::ClosingEntry(_))
        ));
    }
    ledger.undo_step(&user(), Step::Result).unwrap();
}

#[test]
fn documents_outside_the_scope_of_vat_have_none() {
    let mut ledger = books();
    let (from, to) = (supplier(&mut ledger), customer(&mut ledger));
    for (direction, partner, account) in [(Direction::In, from, "628"), (Direction::Out, to, "704")]
    {
        let head = DocumentHeader {
            kind: "n".into(),
            ..header(direction, "N1", partner, "2026-01-05")
        };
        let id = validated(&mut ledger, &head, &[line("1", "1000", account)]);
        assert_eq!(ledger.document(id).unwrap().vat, lei("0"));
    }
    assert_eq!(balance(&ledger, "4426"), "0.00");
    assert_eq!(balance(&ledger, "4427"), "0.00");
}

#[test]
fn an_admin_is_asked_before_a_closed_month_changes() {
    let mut ledger = common::closed_january();
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let entry = libreconta_core::ledger::NewEntry {
        date: day("2026-01-31"),
        document: "X".into(),
        debit: sym("628"),
        credit: sym("401"),
        amount: lei("10"),
        explanation: String::new(),
        kind: String::new(),
    };
    assert!(matches!(
        ledger.post(&careful, &entry),
        Err(Error::Confirm(_))
    ));
    ledger.post(&user(), &entry).unwrap();
}

#[test]
fn no_way_leads_to_amounts_that_break_the_sums() {
    use libreconta_core::currency::in_lei;
    use libreconta_core::ledger::{CompoundLine, NewCompound, Side};
    let huge = lei("9999999999");
    assert!(matches!(
        in_lei(huge, "90000".parse().unwrap()),
        Err(Error::TooLarge)
    ));
    let mut ledger = books();
    let line = CompoundLine {
        account: sym("628"),
        amount: lei("1"),
        explanation: String::new(),
    };
    let compound = NewCompound {
        date: day("2026-01-05"),
        document: "1".into(),
        side: Side::Credit,
        account: sym("401"),
        total: lei("1001"),
        explanation: String::new(),
        kind: String::new(),
        lines: vec![line; 1001],
    };
    assert!(ledger.post_compound(&user(), &compound).is_err());
}

/// Seen in the reference program: the question comes for the same supplier, number and date only.
#[test]
fn a_purchase_with_a_number_of_the_same_day_is_asked_about() {
    let mut ledger = books();
    let from = supplier(&mut ledger);
    let other = Partner {
        name: "ALT FURNIZOR".into(),
        ..Partner::default()
    };
    let other = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &other)
        .unwrap()
        .id;
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let mut save = |partner: i64, date: &str| {
        ledger.save_document(&careful, None, &header(IN, "FA1", partner, date))
    };
    let first = save(from, "2026-02-10").unwrap();
    assert!(save(from, "2026-02-11").is_ok());
    assert!(save(other, "2026-02-10").is_ok());
    match save(from, "2026-02-10") {
        Err(Error::Confirm(question)) => assert!(question.contains("10.02.2026"), "{question}"),
        other => panic!("{other:?}"),
    }
    ledger
        .save_document(&careful, Some(first.id), &first.header)
        .unwrap();
}
