//! Serial numbers in stock after sales, returns and removed documents.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;

use common::shop::*;
use common::{balance, books, customer, day, header, lei, supplier, sym, user};
use libreconta_core::document::Direction;
use libreconta_core::serial::Serial;
use libreconta_core::treasury::NewPayment;

/// A phone with serial S1 is bought, sold and given back by the customer. A tablet T1 is
/// bought and sent back to the supplier.
#[test]
fn a_serial_number_follows_the_returns() {
    let mut ledger = books();
    let depot = warehouse(&mut ledger, "DEPOZIT", false);
    let phone = item(&mut ledger, "TELEFON", "01", "0");
    let tablet = item(&mut ledger, "TABLETA", "01", "0");
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    let document = |ledger: &mut libreconta_core::ledger::Ledger,
                    direction,
                    number: &str,
                    goods,
                    quantity,
                    serial: &str| {
        let partner = if direction == Direction::In { from } else { to };
        let head = header(direction, number, partner, "2026-01-05");
        let id = ledger.save_document(&user(), None, &head).unwrap().id;
        let new = line(goods, "01", depot, quantity, "100");
        let new = ledger.save_line(&user(), id, None, &new).unwrap().id;
        ledger
            .save_serials(&user(), id, new, &[serial.into()])
            .map_err(|e| e.to_string())?;
        ledger.validate_documents(&user(), &[id]).unwrap();
        Ok::<(), String>(())
    };
    let (bought, sold) = (Direction::In, Direction::Out);
    document(&mut ledger, bought, "F1", phone, "1", "S1").unwrap();
    document(&mut ledger, sold, "", phone, "1", "S1").unwrap();
    assert!(ledger.available_serials(phone).unwrap().is_empty());
    document(&mut ledger, sold, "", phone, "-1", "S1").unwrap();
    document(&mut ledger, bought, "F2", tablet, "1", "T1").unwrap();
    document(&mut ledger, bought, "F2s", tablet, "-1", "T1").unwrap();
    assert_eq!(stock(&ledger, "2026-01-31"), ["1.000 100.00"]);
    assert_eq!(
        ledger.available_serials(phone).unwrap(),
        [Serial::from("S1")]
    );
    assert!(ledger.available_serials(tablet).unwrap().is_empty());
    // The returned phone can be sold again, once.
    document(&mut ledger, sold, "", phone, "1", "S1").unwrap();
    let again = document(&mut ledger, sold, "", phone, "1", "S1");
    assert!(again.unwrap_err().contains("a fost deja descărcată"));
    // What went back to the supplier cannot be sold.
    let gone = document(&mut ledger, sold, "", tablet, "1", "T1");
    assert!(gone.unwrap_err().contains("a fost deja descărcată"));
}

/// A purchase with serial numbers, a payment and an attachment, then devalidated and
/// deleted, leaves the stock, the unpaid amounts, the journal and the serials as before.
#[test]
fn a_removed_purchase_leaves_nothing_behind() {
    let mut ledger = books();
    let depot = warehouse(&mut ledger, "DEPOZIT", false);
    let goods = item(&mut ledger, "MARFA", "01", "0");
    let from = supplier(&mut ledger);
    let new = line(goods, "01", depot, "100", "10");
    buy(&mut ledger, from, "F0", "2026-01-02", new);
    let balances = |ledger: &libreconta_core::ledger::Ledger| -> BTreeMap<&str, String> {
        ["371", "401", "4426", "5121"]
            .into_iter()
            .map(|a| (a, balance(ledger, a)))
            .collect()
    };
    let before = balances(&ledger);
    let entries = common::entries(&ledger);
    let head = header(Direction::In, "F1", from, "2026-01-05");
    let id = ledger.save_document(&user(), None, &head).unwrap().id;
    let new = line(goods, "01", depot, "2", "10");
    let new = ledger.save_line(&user(), id, None, &new).unwrap().id;
    ledger
        .save_serials(&user(), id, new, &["S1".into(), "S2".into()])
        .unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    let part = NewPayment {
        date: day("2026-01-06"),
        account: sym("5121"),
        amount: lei("10"),
        number: "OP1".into(),
    };
    ledger.pay(&user(), id, &part).unwrap();
    ledger.devalidate_document(&user(), id, true).unwrap();
    ledger.delete_document(&user(), id).unwrap();
    assert_eq!(before, balances(&ledger));
    assert_eq!(entries, common::entries(&ledger));
    assert_eq!(stock(&ledger, "2026-01-31"), ["100.000 1000.00"]);
    assert!(ledger.available_serials(goods).unwrap().is_empty());
}

/// A file with named columns, and one that starts with the first serial number.
#[test]
fn serial_numbers_come_from_a_file_with_or_without_names_of_columns() {
    let read = |text: &str| {
        let data = libreconta_core::import_file::read("serii.csv", text.as_bytes()).unwrap();
        let list = libreconta_core::serial::read_serials(&data);
        list.map(|l| {
            l.iter()
                .map(|s| format!("{}|{}", s.serial, s.explanation))
                .collect::<Vec<_>>()
        })
    };
    let named = "Explicație;Serie\nnegru;S2\n;S1\nalb;S1\n;";
    assert_eq!(read(named).unwrap(), ["S1|alb", "S2|negru"]);
    assert_eq!(read("S1;alb\nS2;\n").unwrap(), ["S1|alb", "S2|"]);
    assert!(read("serie;explicatie\n;negru\n").is_err());
}

/// The explanation typed at the purchase goes along with the sale of the piece.
#[test]
fn a_sold_serial_number_keeps_the_explanation_it_came_in_with() {
    let mut ledger = books();
    let depot = warehouse(&mut ledger, "DEPOZIT", false);
    let phone = item(&mut ledger, "TELEFON", "01", "0");
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    let known = Serial {
        serial: "S1".into(),
        explanation: "negru".into(),
    };
    let mut line_of = |direction, number: &str, partner, serial: &Serial| {
        let head = header(direction, number, partner, "2026-01-05");
        let id = ledger.save_document(&user(), None, &head).unwrap().id;
        let new = line(phone, "01", depot, "1", "100");
        let new = ledger.save_line(&user(), id, None, &new).unwrap().id;
        ledger
            .save_serials(&user(), id, new, std::slice::from_ref(serial))
            .unwrap();
        ledger.validate_documents(&user(), &[id]).unwrap();
        ledger.serials(id).unwrap().remove(&new).unwrap()
    };
    line_of(Direction::In, "F1", from, &known);
    let sold = line_of(Direction::Out, "", to, &"S1".into());
    assert_eq!(sold, [known]);
    assert_eq!(ledger.find_serial("S1").unwrap()[0].explanation, "negru");
}
