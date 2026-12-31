//! A transport invoice typed inside a purchase, as observed in the reference program (27 Dec 2026):
//! TR1 of 12.03.2026 with 10 x 10 and 5 x 30 of an article into MAGAZIN, and T1 of 30.00 and
//! VAT 6.30 typed in its window "Facturi asociate (transport)".
#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use libreconta_core::associated::AssociatedInput;
use libreconta_core::catalog::{Item, Warehouse};
use libreconta_core::document::{Direction, DocumentFilter, NewLine};
use libreconta_core::ledger::Ledger;
use libreconta_core::partner::PartnerKind;

struct Shop {
    ledger: Ledger,
    purchase: i64,
    supplier: i64,
}

fn shop() -> Shop {
    let mut ledger = books();
    let supplier = partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR UNU", 0);
    let warehouse = Warehouse {
        name: "MAGAZIN".into(),
        ..Warehouse::default()
    };
    let warehouse = ledger.save_warehouse(&user(), None, &warehouse).unwrap().id;
    let item = Item {
        name: "PRODUS STOC".into(),
        unit: "BUC".into(),
        item_type: "01".into(),
        ..Item::default()
    };
    let item = ledger.save_item(&user(), None, &item).unwrap().id;
    let goods = |quantity: &str, price: &str| NewLine {
        item_type: Some("01".into()),
        warehouse: Some(warehouse),
        item: Some(item),
        quantity: quantity.parse().unwrap(),
        price: price.parse().unwrap(),
        ..NewLine::default()
    };
    let head = header(Direction::In, "TR1", supplier, "2026-03-12");
    let purchase = draft(&mut ledger, &head, &[goods("10", "10"), goods("5", "30")]);
    Shop {
        ledger,
        purchase,
        supplier,
    }
}

fn transport(supplier: i64, date: &str) -> AssociatedInput {
    AssociatedInput {
        number: "T1".into(),
        partner: supplier,
        kind: String::new(),
        cash_vat: false,
        date: day(date),
        due: None,
        value: lei("30"),
        rate: None,
        vat: None,
        currency: String::new(),
        exchange: None,
    }
}

/// `date debit=credit amount number explanation`, sorted.
fn booked(ledger: &Ledger) -> Vec<String> {
    let mut found: Vec<String> = ledger
        .entries(day("2026-01-01"), day("2026-12-31"))
        .unwrap()
        .iter()
        .map(|e| {
            format!(
                "{} {}={} {} {} {}",
                e.date, e.debit, e.credit, e.amount, e.document, e.explanation
            )
        })
        .collect();
    found.sort();
    found
}

fn distributed(ledger: &Ledger, document: i64) -> Vec<String> {
    let lines = ledger.lines(document).unwrap();
    ledger
        .allocations(document, &lines)
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn a_typed_transport_invoice_is_booked_with_its_purchase() {
    let Shop {
        mut ledger,
        purchase,
        supplier,
    } = shop();
    let transport_id = ledger
        .save_associated(&user(), purchase, None, &transport(supplier, "2026-03-12"))
        .unwrap();
    // The VAT is proposed at the standard rate, and the value is shared by value.
    let typed = &ledger.associated_invoices(purchase).unwrap()[0].document;
    assert_eq!(
        (typed.value, typed.vat, typed.total),
        (lei("30"), lei("6.30"), lei("36.30"))
    );
    assert_eq!(typed.internal, None);
    assert_eq!(distributed(&ledger, purchase), ["12.00", "18.00"]);
    assert_eq!(ledger.distributed_costs().unwrap()[&purchase], lei("30"));
    assert!(ledger.validate_documents(&user(), &[transport_id]).is_err());

    ledger.validate_documents(&user(), &[purchase]).unwrap();
    let expected = [
        "2026-03-12 371=401.00001 250.00 TR1 Intrare FURNIZOR UNU",
        "2026-03-12 371=401.00001 30.00 T1 Intrare asoc. FURNIZOR UNU",
        "2026-03-12 4426=401.00001 52.50 TR1 TVA 21 FURNIZOR UNU",
        "2026-03-12 4426=401.00001 6.30 T1 TVA FURNIZOR UNU",
    ];
    assert_eq!(booked(&ledger), expected);
    // The N.C. of the purchase shows all four.
    let note: Vec<String> = ledger
        .document_note(purchase)
        .unwrap()
        .iter()
        .map(|e| format!("{} {}", e.debit, e.amount))
        .collect();
    assert_eq!(note, ["371 250.00", "371 30.00", "4426 52.50", "4426 6.30"]);
    // A piece costs 112 / 10 and 168 / 5: 280 for the fifteen in stock.
    let stock = ledger.current_stock().unwrap();
    assert_eq!(stock[0].quantity.to_string(), "15.000");
    assert_eq!(stock[0].value, lei("280"));

    // It is an invoice like the others: unpaid, in the journal and payable.
    assert_eq!(unpaid(&ledger, transport_id), "36.30");
    let journal = ledger
        .vat_journal(Direction::In, day("2026-03-01"), day("2026-03-31"))
        .unwrap();
    let numbers: Vec<&str> = journal.rows.iter().map(|r| r.number.as_str()).collect();
    assert_eq!(numbers, ["TR1", "T1"]);
    ledger
        .pay(
            &user(),
            transport_id,
            &payment("2026-03-15", "5311", "36.30"),
        )
        .unwrap();
    assert_eq!(unpaid(&ledger, transport_id), "0.00");

    // It cannot be undone or removed by itself; the purchase takes it along both ways.
    assert!(
        ledger
            .devalidate_document(&user(), transport_id, false)
            .is_err()
    );
    ledger
        .devalidate_document(&user(), purchase, false)
        .unwrap();
    assert!(booked(&ledger).iter().all(|e| e.contains("5311")));
    ledger.validate_documents(&user(), &[purchase]).unwrap();
    assert_eq!(unpaid(&ledger, transport_id), "0.00");
    assert_eq!(booked(&ledger).len(), 5);
    ledger
        .devalidate_document(&user(), purchase, false)
        .unwrap();
    // With its payment it stays; without, it goes with the purchase.
    assert!(ledger.delete_document(&user(), purchase).is_err());
    let paid = ledger
        .entries(day("2026-03-15"), day("2026-03-15"))
        .unwrap()[0]
        .id;
    ledger.delete_cash_line(&user(), paid).unwrap();
    assert!(booked(&ledger).is_empty());
    ledger.delete_document(&user(), purchase).unwrap();
    let left = ledger
        .documents(Direction::In, &DocumentFilter::default())
        .unwrap();
    assert!(left.is_empty());
}

#[test]
fn a_typed_transport_invoice_needs_goods_and_the_month_of_the_purchase() {
    let Shop {
        mut ledger,
        purchase,
        supplier,
    } = shop();
    let late = transport(supplier, "2026-04-01");
    assert!(
        ledger
            .save_associated(&user(), purchase, None, &late)
            .is_err()
    );
    let head = header(Direction::In, "S1", supplier, "2026-03-12");
    let services = draft(&mut ledger, &head, &[line("1", "100", "628")]);
    let input = transport(supplier, "2026-03-12");
    assert!(
        ledger
            .save_associated(&user(), services, None, &input)
            .is_err()
    );
    // Changed, then deleted, it leaves nothing behind.
    let id = ledger
        .save_associated(&user(), purchase, None, &input)
        .unwrap();
    let changed = AssociatedInput {
        value: lei("31"),
        ..input
    };
    ledger
        .save_associated(&user(), purchase, Some(id), &changed)
        .unwrap();
    assert_eq!(distributed(&ledger, purchase), ["12.40", "18.60"]);
    ledger.delete_associated(&user(), purchase, id).unwrap();
    assert_eq!(distributed(&ledger, purchase), ["0.00", "0.00"]);
    assert!(ledger.document(id).is_err());
}
