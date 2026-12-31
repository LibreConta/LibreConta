//! Invoices from delivery notes and discounts, with the figures recorded in the reference program.
#![allow(clippy::unwrap_used)]

mod common;

use common::{
    balance, books, day, draft, header, lei, line, partner, sym, unpaid, user, validated,
};
use libreconta_core::Error;
use libreconta_core::catalog::{Warehouse, WarehouseKind};
use libreconta_core::delivery::Taken;
use libreconta_core::discount::{Discount, DiscountKind};
use libreconta_core::document::{Direction, NewLine};
use libreconta_core::ledger::Ledger;
use libreconta_core::partner::PartnerKind;

fn rows(ledger: &Ledger, document: i64) -> Vec<String> {
    ledger
        .document_entries(document)
        .unwrap()
        .iter()
        .map(|e| format!("{}={} {} {}", e.debit, e.credit, e.amount, e.explanation))
        .collect()
}

fn taken(ledger: &Ledger, invoice: i64, quantity: &str) -> Vec<Taken> {
    ledger
        .open_note_lines(invoice, false)
        .unwrap()
        .iter()
        .map(|o| Taken {
            note_line: o.line.id,
            quantity: quantity.parse().unwrap(),
        })
        .collect()
}

#[test]
fn a_purchase_invoice_from_a_note_reverses_it() {
    let mut ledger = books();
    let supplier = partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR UNU", 0);
    let mut note = header(Direction::In, "AV1", supplier, "2026-02-12");
    note.kind = "A".into();
    validated(&mut ledger, &note, &[line("1", "100", "371")]);
    let invoice = header(Direction::In, "FA1", supplier, "2026-03-10");
    let invoice = draft(&mut ledger, &invoice, &[]);
    let lines = taken(&ledger, invoice, "1");
    assert_eq!(ledger.take_from_notes(&user(), invoice, &lines).unwrap(), 1);
    ledger.validate_documents(&user(), &[invoice]).unwrap();
    assert_eq!(
        rows(&ledger, invoice),
        [
            "371=408.00001 -100.00 Aviz FURNIZOR UNU",
            "4428=408.00001 -21.00 TVA aviz 21 FURNIZOR UNU",
            "371=401.00001 100.00 Intrare FURNIZOR UNU",
            "4426=401.00001 21.00 TVA 21 FURNIZOR UNU",
        ]
    );
    assert_eq!(unpaid(&ledger, invoice), "121.00");
    assert_eq!(balance(&ledger, "408.00001"), "0.00");
    assert_eq!(balance(&ledger, "4428"), "0.00");
    assert_eq!(balance(&ledger, "371"), "100.00");
    assert!(ledger.open_note_lines(invoice, false).unwrap().is_empty());
}

#[test]
fn a_sales_invoice_from_a_note_reverses_it() {
    let mut ledger = books();
    let customer = partner(&mut ledger, PartnerKind::Customer, "CLIENT UNU", 0);
    let mut note = header(Direction::Out, "AV1", customer, "2026-02-12");
    note.kind = "A".into();
    let note = validated(&mut ledger, &note, &[line("3", "33.3333", "707")]);
    let first = draft(
        &mut ledger,
        &header(Direction::Out, "", customer, "2026-02-13"),
        &[],
    );
    let one = taken(&ledger, first, "1");
    ledger.take_from_notes(&user(), first, &one).unwrap();
    ledger.validate_documents(&user(), &[first]).unwrap();
    // The statement says how much of each line of the note is invoiced.
    let range = (day("2026-02-01"), day("2026-02-28"));
    let notes = ledger
        .delivery_notes(Direction::Out, Some(customer), range.0, range.1)
        .unwrap();
    let listed = &notes[0];
    assert_eq!(
        (listed.value, listed.vat, listed.total),
        (lei("100"), lei("21"), lei("121"))
    );
    assert_eq!(
        (listed.invoiced, listed.to_invoice),
        (lei("40.33"), lei("80.67"))
    );
    assert_eq!(listed.invoices.len(), 1);
    let progress = &listed.lines[0];
    assert_eq!(
        (
            progress.invoiced.to_string(),
            progress.to_invoice.to_string()
        ),
        ("1.000".to_owned(), "2.000".to_owned())
    );
    // A note with invoiced lines stays validated.
    let refused = ledger.devalidate_document(&user(), note, false);
    assert!(matches!(refused, Err(Error::Refused(_))));
    let second = draft(
        &mut ledger,
        &header(Direction::Out, "", customer, "2026-02-14"),
        &[],
    );
    assert!(
        ledger
            .take_from_notes(
                &user(),
                second,
                &one.iter()
                    .map(|t| Taken {
                        note_line: t.note_line,
                        quantity: "3".parse().unwrap(),
                    })
                    .collect::<Vec<_>>()
            )
            .is_err()
    );
    let rest = taken(&ledger, second, "2");
    ledger.take_from_notes(&user(), second, &rest).unwrap();
    ledger.validate_documents(&user(), &[second]).unwrap();
    assert_eq!(
        rows(&ledger, first),
        [
            "418.00001=707 -33.33 Aviz CLIENT UNU",
            "418.00001=4428 -7.00 TVA aviz 21 CLIENT UNU",
            "4111.00001=707 33.33 Ieșire CLIENT UNU",
            "4111.00001=4427 7.00 TVA 21 CLIENT UNU",
        ]
    );
    // The two invoices close the note exactly.
    assert_eq!(balance(&ledger, "418.00001"), "0.00");
    assert_eq!(balance(&ledger, "4428"), "0.00");
}

#[test]
fn goods_of_a_note_do_not_enter_the_stock_twice() {
    let mut ledger = books();
    let supplier = partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR", 0);
    let customer = partner(&mut ledger, PartnerKind::Customer, "CLIENT", 0);
    let warehouse = Warehouse {
        name: "DEPOZIT".into(),
        kind: WarehouseKind::QuantityValue,
        ..Warehouse::default()
    };
    let warehouse = ledger.save_warehouse(&user(), None, &warehouse).unwrap().id;
    let goods = ledger
        .item_types()
        .unwrap()
        .into_iter()
        .find(|t| t.name == "Mărfuri")
        .unwrap();
    let item = libreconta_core::catalog::Item {
        name: "PRODUS".into(),
        unit: "BUC".into(),
        item_type: goods.code.clone(),
        ..Default::default()
    };
    let item = ledger.save_item(&user(), None, &item).unwrap().id;
    let pieces = |quantity: &str, price: &str| NewLine {
        item_type: Some(goods.code.clone()),
        warehouse: Some(warehouse),
        item: Some(item),
        quantity: quantity.parse().unwrap(),
        price: price.parse().unwrap(),
        ..NewLine::default()
    };
    let mut note = header(Direction::In, "AV", supplier, "2026-01-05");
    note.kind = "A".into();
    validated(&mut ledger, &note, &[pieces("10", "10")]);
    let invoice = draft(
        &mut ledger,
        &header(Direction::In, "F", supplier, "2026-01-07"),
        &[],
    );
    let all = taken(&ledger, invoice, "10");
    ledger.take_from_notes(&user(), invoice, &all).unwrap();
    // The invoice comes 1 leu dearer for each piece: only the value of the stock changes.
    let copied = ledger.lines(invoice).unwrap().remove(0);
    ledger
        .save_line(&user(), invoice, Some(copied.id), &pieces("10", "11"))
        .unwrap();
    assert!(
        ledger
            .save_line(&user(), invoice, Some(copied.id), &pieces("11", "11"))
            .is_err()
    );
    ledger.validate_documents(&user(), &[invoice]).unwrap();
    let stock = ledger.current_stock().unwrap();
    assert_eq!(stock[0].quantity.to_string(), "10.000");
    assert_eq!(stock[0].value, lei("110"));
    assert_eq!(balance(&ledger, "371"), "110.00");
    let sale = header(Direction::Out, "", customer, "2026-01-09");
    validated(&mut ledger, &sale, &[pieces("10", "20")]);
    ledger.close_stock(&user()).unwrap();
    assert_eq!(balance(&ledger, "371"), "0.00");
    assert_eq!(balance(&ledger, "607"), "110.00");
}

#[test]
fn a_financial_discount_has_its_own_line_and_swapped_sides() {
    let mut ledger = books();
    let supplier = partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR UNU", 0);
    let head = header(Direction::In, "DS1", supplier, "2026-03-11");
    let id = draft(&mut ledger, &head, &[line("1", "100", "628")]);
    let discount = Discount {
        percent: Some("10".parse().unwrap()),
        ..Discount::default()
    };
    ledger.apply_discount(&user(), id, &discount).unwrap();
    let added = ledger.lines(id).unwrap().remove(1);
    assert_eq!(added.name, "DISCOUNT 10.00%");
    assert_eq!(added.unit, "");
    assert_eq!(added.rate.to_string(), "21.00");
    assert_eq!(added.quantity.to_string(), "-1.000");
    assert_eq!(added.price.to_string(), "10.0000");
    assert_eq!(
        (added.value, added.vat, added.total),
        (lei("-10"), lei("-2.10"), lei("-12.10"))
    );
    assert_eq!(added.account, sym("767"));
    ledger.validate_documents(&user(), &[id]).unwrap();
    assert_eq!(
        rows(&ledger, id),
        [
            "628=401.00001 100.00 Intrare FURNIZOR UNU",
            "401.00001=767 10.00 Discount FURNIZOR UNU",
            "4426=401.00001 21.00 TVA 21 FURNIZOR UNU",
            "4426=401.00001 -2.10 TVA 21 FURNIZOR UNU",
        ]
    );
    assert_eq!(unpaid(&ledger, id), "108.90");
}

#[test]
fn discounts_on_sales_are_mirrored_and_spread_without_rounding_loss() {
    let mut ledger = books();
    let customer = partner(&mut ledger, PartnerKind::Customer, "CLIENT", 0);
    let head = header(Direction::Out, "", customer, "2026-03-11");
    let id = draft(&mut ledger, &head, &[line("1", "100", "707")]);
    let commercial = Discount {
        kind: DiscountKind::Commercial,
        value: Some(lei("10")),
        ..Discount::default()
    };
    ledger.apply_discount(&user(), id, &commercial).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    assert_eq!(rows(&ledger, id)[1], "709=4111.00001 10.00 Discount CLIENT");

    let supplier = partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR", 0);
    let thirds = [
        line("1", "10", "371"),
        line("1", "10", "371"),
        line("1", "10", "371"),
    ];
    let head = header(Direction::In, "R1", supplier, "2026-03-12");
    let id = draft(&mut ledger, &head, &thirds);
    let lowered = Discount {
        kind: DiscountKind::Lines,
        value: Some(lei("10")),
        ..Discount::default()
    };
    ledger.apply_discount(&user(), id, &lowered).unwrap();
    let document = ledger.document(id).unwrap();
    assert_eq!(document.value, lei("20"));
    assert_eq!(document.vat, lei("4.20"));
    let values: Vec<String> = ledger
        .lines(id)
        .unwrap()
        .iter()
        .map(|l| l.value.to_string())
        .collect();
    assert_eq!(values, ["6.67", "6.66", "6.67"]);
}

#[test]
fn a_sale_invoice_from_a_note_is_accepted_after_the_stock_step() {
    let mut ledger = books();
    let customer = partner(&mut ledger, PartnerKind::Customer, "CLIENT", 0);
    let warehouse = Warehouse {
        name: "DEPOZIT".into(),
        kind: WarehouseKind::QuantityValue,
        ..Warehouse::default()
    };
    let warehouse = ledger.save_warehouse(&user(), None, &warehouse).unwrap().id;
    let goods = ledger
        .item_types()
        .unwrap()
        .into_iter()
        .find(|t| t.name == "Mărfuri")
        .unwrap();
    let item = libreconta_core::catalog::Item {
        name: "PRODUS".into(),
        unit: "BUC".into(),
        item_type: goods.code.clone(),
        ..Default::default()
    };
    let item = ledger.save_item(&user(), None, &item).unwrap().id;
    let sold = NewLine {
        item_type: Some(goods.code.clone()),
        warehouse: Some(warehouse),
        item: Some(item),
        quantity: "1".parse().unwrap(),
        price: "20".parse().unwrap(),
        ..NewLine::default()
    };
    let mut note = header(Direction::Out, "AV1", customer, "2026-01-05");
    note.kind = "A".into();
    validated(&mut ledger, &note, &[sold]);
    ledger.close_stock(&user()).unwrap();
    let invoice = draft(
        &mut ledger,
        &header(Direction::Out, "", customer, "2026-01-20"),
        &[],
    );
    let lines = taken(&ledger, invoice, "1");
    ledger.take_from_notes(&user(), invoice, &lines).unwrap();
    ledger.validate_documents(&user(), &[invoice]).unwrap();
    ledger.devalidate_document(&user(), invoice, false).unwrap();
}
