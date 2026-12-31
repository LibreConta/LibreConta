//! SGR packaging: the deposit line that follows an item line, what the return takes of
//! it, and the report.
#![allow(clippy::unwrap_used)]

mod common;

use common::{books, customer, day, header, supplier, user};
use libreconta_core::catalog::{Item, ItemType};
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::ledger::Ledger;
use libreconta_core::sgr::SgrItem;

struct Shop {
    ledger: Ledger,
    water: i64,
    bottle: i64,
}

fn shop() -> Shop {
    let mut ledger = books();
    let kind = ItemType {
        name: "Fără stoc".into(),
        account: Some("371".parse().unwrap()),
        income_account: Some("707".parse().unwrap()),
        purchasable: true,
        sellable: true,
        unstocked: true,
        ..ItemType::default()
    };
    let kind = ledger.save_item_type(&user(), None, &kind).unwrap().code;
    let mut item = |name: &str, item_type: &str| {
        let item = Item {
            name: name.into(),
            unit: "BUC".into(),
            item_type: item_type.into(),
            ..Item::default()
        };
        ledger.save_item(&user(), None, &item).unwrap().id
    };
    let water = item("APĂ 0,5 L", &kind);
    let bottle = item("PET 0,5 L", "GR");
    let packaging = SgrItem {
        item: bottle,
        volume: Some(500),
        material: "plastic".into(),
        ..SgrItem::default()
    };
    ledger.save_sgr_item(&user(), &packaging).unwrap();
    let linked = SgrItem {
        item: water,
        packaging: Some(bottle),
        ..SgrItem::default()
    };
    ledger.save_sgr_item(&user(), &linked).unwrap();
    Shop {
        ledger,
        water,
        bottle,
    }
}

fn water(shop: &Shop, quantity: &str) -> NewLine {
    let kind = shop
        .ledger
        .items()
        .unwrap()
        .into_iter()
        .find(|i| i.id == shop.water)
        .unwrap()
        .item_type;
    NewLine {
        item_type: Some(kind),
        item: Some(shop.water),
        quantity: quantity.parse().unwrap(),
        price: "2".parse().unwrap(),
        rate: Some("11".parse().unwrap()),
        ..NewLine::default()
    }
}

fn lines(ledger: &Ledger, id: i64) -> Vec<(String, String, String, String)> {
    ledger
        .lines(id)
        .unwrap()
        .into_iter()
        .map(|l| {
            (
                l.name,
                l.quantity.to_string(),
                l.total.to_string(),
                l.account.to_string(),
            )
        })
        .collect()
}

#[test]
fn the_deposit_follows_the_item_line() {
    let mut shop = shop();
    let to = customer(&mut shop.ledger);
    let head = header(Direction::Out, "", to, "2026-03-05");
    let id = shop.ledger.save_document(&user(), None, &head).unwrap().id;
    let new = water(&shop, "6");
    let line = shop.ledger.save_line(&user(), id, None, &new).unwrap();
    let row = |name: &str, q: &str, total: &str, account: &str| {
        (name.into(), q.into(), total.into(), account.into())
    };
    assert_eq!(
        lines(&shop.ledger, id),
        [
            row("APĂ 0,5 L", "6.000", "13.32", "707"),
            row("PET 0,5 L", "6.000", "3.00", "461.SGR"),
        ]
    );
    let new = water(&shop, "4");
    shop.ledger
        .save_line(&user(), id, Some(line.id), &new)
        .unwrap();
    assert_eq!(lines(&shop.ledger, id)[1].2, "2.00");
    shop.ledger.validate_documents(&user(), &[id]).unwrap();
    // The deposit is outside VAT: it is not in the rows of the sales.
    let rows = shop
        .ledger
        .vat_return(day("2026-03-01"), day("2026-03-31"))
        .unwrap()
        .rows;
    assert!(rows.iter().all(|r| r.row != "15"), "{rows:?}");
    shop.ledger.devalidate_document(&user(), id, false).unwrap();
    shop.ledger.delete_line(&user(), id, line.id).unwrap();
    assert!(lines(&shop.ledger, id).is_empty());
}

#[test]
fn a_packaging_bears_no_vat_whatever_is_typed() {
    let mut shop = shop();
    let items = shop.ledger.items().unwrap();
    let bottle = items.iter().find(|i| i.id == shop.bottle).unwrap();
    assert_eq!(bottle.vat.unwrap().to_string(), "0.00");
    // A return typed by hand, with the usual rate still in its form.
    let to = customer(&mut shop.ledger);
    let head = header(Direction::Out, "", to, "2026-03-05");
    let id = shop.ledger.save_document(&user(), None, &head).unwrap().id;
    let new = NewLine {
        item_type: Some("GR".into()),
        item: Some(shop.bottle),
        quantity: "10".parse().unwrap(),
        price: "0.50".parse().unwrap(),
        rate: Some("21".parse().unwrap()),
        ..NewLine::default()
    };
    let line = shop.ledger.save_line(&user(), id, None, &new).unwrap();
    assert_eq!(
        (line.vat.to_string(), line.total.to_string()),
        ("0.00".to_owned(), "5.00".to_owned())
    );
}

#[test]
fn the_report_counts_what_came_in_and_went_out() {
    let mut shop = shop();
    let from = supplier(&mut shop.ledger);
    let to = customer(&mut shop.ledger);
    let buy = |shop: &mut Shop, head: &DocumentHeader, quantity: &str| {
        let id = shop.ledger.save_document(&user(), None, head).unwrap().id;
        let new = water(shop, quantity);
        shop.ledger.save_line(&user(), id, None, &new).unwrap();
        shop.ledger.validate_documents(&user(), &[id]).unwrap();
    };
    buy(
        &mut shop,
        &header(Direction::In, "A", from, "2026-02-10"),
        "24",
    );
    buy(
        &mut shop,
        &header(Direction::In, "B", from, "2026-03-02"),
        "12",
    );
    buy(
        &mut shop,
        &header(Direction::Out, "", to, "2026-03-05"),
        "6",
    );
    buy(
        &mut shop,
        &header(Direction::Out, "", to, "2026-03-05"),
        "2",
    );
    let report = shop
        .ledger
        .sgr_report(day("2026-03-01"), day("2026-03-31"), None, None)
        .unwrap();
    let row = &report.packaging[0];
    assert_eq!(row.item, shop.bottle);
    assert_eq!(
        [row.opening, row.received, row.issued, row.closing].map(|q| q.to_string()),
        ["24.000", "12.000", "8.000", "28.000"]
    );
    // The deposit of each piece, and what it makes of the quantities.
    assert_eq!(
        (row.unit.as_str(), row.price.to_string()),
        ("BUC", "0.5000".to_owned())
    );
    assert_eq!(
        [
            row.opening_value,
            row.received_value,
            row.issued_value,
            row.closing_value
        ]
        .map(|v| v.to_string()),
        ["12.00", "6.00", "4.00", "14.00"]
    );
    assert_eq!(report.movements.len(), 3);
    assert_eq!(report.days.len(), 2);
    assert_eq!(report.days[1].issued.to_string(), "8.000");
    // Of one partner only what went through its documents.
    let report = shop
        .ledger
        .sgr_report(day("2026-03-01"), day("2026-03-31"), None, Some(to))
        .unwrap();
    let row = &report.packaging[0];
    assert_eq!(
        [row.opening, row.received, row.issued].map(|q| q.to_string()),
        ["0.000", "0.000", "8.000"]
    );
}

#[test]
fn packaging_data_is_checked() {
    let mut shop = shop();
    let wrong = SgrItem {
        item: shop.bottle,
        volume: Some(5_000),
        material: "plastic".into(),
        ..SgrItem::default()
    };
    assert!(shop.ledger.save_sgr_item(&user(), &wrong).is_err());
    let wrong = SgrItem {
        item: shop.water,
        packaging: Some(shop.water),
        ..SgrItem::default()
    };
    assert!(shop.ledger.save_sgr_item(&user(), &wrong).is_err());
    let items = shop.ledger.sgr_items().unwrap();
    assert_eq!(items[0].packaging, Some(shop.bottle));
}
