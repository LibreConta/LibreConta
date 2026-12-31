//! A line that takes its pieces from more than one lot or receipt: the table that the user
//! fills, the cost, the stock of each lot, the reports, the storno and the way back.
#![allow(clippy::unwrap_used)]

mod common;

use common::shop::{
    buy, buy_lot, follow_lots, item, line, method, sell, stock, stock_header, warehouse,
};
use common::{books, customer, day, header, lei, supplier, sym, user};
use libreconta_core::discharge::Discharge;
use libreconta_core::document::Direction;
use libreconta_core::ledger::{Actor, Ledger, StockMethod};
use libreconta_core::lots::{Chosen, ChosenPart, Lot, LotDetails};
use libreconta_core::recode::Recoded;
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::NewStockLine;
use libreconta_core::stock_report::{CardFilter, Report, StockFilter};
use libreconta_core::{Error, Result};

struct Shop {
    ledger: Ledger,
    place: i64,
    goods: i64,
    from: i64,
    to: i64,
}

/// The books seen in the reference program: 2 pieces at 10 and 10 at 14 from before the article
/// was followed by lot, then lot A with 5 pieces at 10 and lot B with 8 at 12.
fn shop() -> Shop {
    shop_of("01")
}

fn shop_of(kind: &str) -> Shop {
    let mut ledger = books();
    let place = warehouse(&mut ledger, "DEPOZIT", false);
    let goods = item(&mut ledger, "PRODUS STOC", kind, "24.20");
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    let mut old = |number, date, quantity, price| {
        let new = line(goods, kind, place, quantity, price);
        buy(&mut ledger, from, number, date, new);
    };
    old("M1", "2026-01-02", "2", "10");
    old("M2", "2026-01-03", "10", "14");
    follow_lots(&mut ledger, goods);
    let at = (goods, place);
    buy_lot(&mut ledger, from, "2026-01-05", at, "A", "5", "10");
    buy_lot(&mut ledger, from, "2026-01-06", at, "B", "8", "12");
    Shop {
        ledger,
        place,
        goods,
        from,
        to,
    }
}

fn draft(shop: &mut Shop, date: &str, quantity: &str) -> (i64, i64) {
    let head = header(Direction::Out, "", shop.to, date);
    let id = shop.ledger.save_document(&user(), None, &head).unwrap().id;
    let new = line(shop.goods, "01", shop.place, quantity, "20");
    let new = shop.ledger.save_line(&user(), id, None, &new).unwrap().id;
    (id, new)
}

/// What the table takes from the entries with these numbers.
fn split(table: &Discharge, wanted: &[(&str, &str)]) -> Chosen {
    let parts = wanted.iter().map(|(number, quantity)| {
        let row = table.rows.iter().find(|r| r.number == *number).unwrap();
        ChosenPart {
            lot: row.lot.clone(),
            expiry: None,
            receipt: row.receipt.clone(),
            quantity: quantity.parse().unwrap(),
        }
    });
    Chosen {
        parts: parts.collect(),
        ..Chosen::default()
    }
}

/// `number lot received left proposed` of every row.
fn rows(table: &Discharge) -> Vec<String> {
    let text = |r: &libreconta_core::discharge::DischargeRow| {
        format!(
            "{} {} {} {} {}",
            r.number, r.lot, r.received, r.left, r.proposed
        )
    };
    table.rows.iter().map(text).collect()
}

/// `lot quantity value` of the stock by lot, without the lots that are gone.
fn by_lot(ledger: &Ledger, warehouse: Option<i64>) -> Vec<String> {
    let filter = StockFilter {
        from: day("2026-01-01"),
        to: day("2026-12-31"),
        warehouse,
        by_lot: true,
        ..StockFilter::default()
    };
    ledger
        .stock_report(&filter)
        .unwrap()
        .into_iter()
        .filter(|r| r.left.units() != 0)
        .map(|r| format!("{} {} {}", r.lot, r.left, r.left_value))
        .collect()
}

fn problems<T: std::fmt::Debug>(result: Result<T>) -> String {
    match result {
        Err(Error::Report(lines)) => lines.join("\n"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_sale_takes_from_two_lots_and_from_older_stock_as_in_saga() {
    let mut shop = shop();
    let (sale, sold) = draft(&mut shop, "2026-01-10", "10");
    let open = shop.ledger.open_discharges(sale, false).unwrap();
    assert_eq!(
        (open.len(), open[0].line, open[0].incoming),
        (1, sold, false)
    );
    let refused = problems(shop.ledger.validate_documents(&user(), &[sale]));
    assert!(refused.contains("alegeți lotul"), "{refused}");

    // The lots go first, the one that expires first at the top, then what has no lot.
    let table = shop.ledger.discharge(sale, sold, false).unwrap();
    assert!(!table.chosen);
    assert_eq!(
        rows(&table),
        [
            "M1  2.000 2.000 0.000",
            "M2  10.000 10.000 0.000",
            "2026-01-05 A 5.000 5.000 5.000",
            "2026-01-06 B 8.000 8.000 5.000",
        ]
    );
    assert_eq!(table.rows[0].explanation, "NIR - FURNIZOR");

    let short = split(&table, &[("M1", "2"), ("2026-01-05", "5")]);
    let refused = shop.ledger.choose_line(&user(), sale, sold, &short);
    assert!(
        refused
            .unwrap_err()
            .to_string()
            .contains("nu este acoperită")
    );
    let more = split(&table, &[("M1", "6"), ("2026-01-05", "5")]);
    let refused = shop.ledger.choose_line(&user(), sale, sold, &more);
    assert!(refused.unwrap_err().to_string().contains("este depășită"));

    let chosen = split(
        &table,
        &[("M1", "2"), ("2026-01-05", "5"), ("2026-01-06", "3")],
    );
    shop.ledger
        .choose_line(&user(), sale, sold, &chosen)
        .unwrap();
    assert!(shop.ledger.open_discharges(sale, false).unwrap().is_empty());
    shop.ledger.validate_documents(&user(), &[sale]).unwrap();
    // The reference program: 2 x 10 + 5 x 10 + 3 x 12 = 106.00, markup 94.00.
    let markups = shop.ledger.sale_markups().unwrap();
    assert_eq!(markups.lines[&sold], lei("94.00"));
    assert_eq!(stock(&shop.ledger, "2026-01-31"), ["15.000 200.00"]);
    assert_eq!(
        by_lot(&shop.ledger, None),
        [" 10.000 140.00", "B 5.000 60.00"]
    );

    // Every lot with what it had on 4 January, and what came and went since, as in the reference program.
    let filter = StockFilter {
        from: day("2026-01-05"),
        to: day("2026-01-31"),
        by_lot: true,
        ..StockFilter::default()
    };
    let period: Vec<String> = shop
        .ledger
        .stock_report(&filter)
        .unwrap()
        .iter()
        .map(|r| {
            format!(
                "{} {} {} {} {} {}",
                r.lot, r.initial, r.received, r.issued, r.left, r.price
            )
        })
        .collect();
    assert_eq!(
        period,
        [
            " 12.000 0.000 2.000 10.000 14.0000",
            "A 0.000 5.000 5.000 0.000 0.0000",
            "B 0.000 8.000 3.000 5.000 12.0000",
        ]
    );

    // The ledger of the article has a row for each lot, and one lot alone adds up.
    let card = |lot: Option<&str>| {
        let filter = CardFilter {
            item: shop.goods,
            from: day("2026-01-01"),
            to: day("2026-01-31"),
            lot: lot.map(str::to_owned),
            ..CardFilter::default()
        };
        shop.ledger.item_ledger(&filter).unwrap()
    };
    let whole = card(None);
    let issued: Vec<String> = whole
        .lines
        .iter()
        .filter(|l| l.date == day("2026-01-10"))
        .map(|l| format!("{} {} {}", l.lot, l.issued, l.issued_value))
        .collect();
    assert_eq!(issued, [" 2.000 20.00", "A 5.000 50.00", "B 3.000 36.00"]);
    assert_eq!(whole.left_value, lei("200.00"));
    let one = card(Some("B"));
    assert_eq!(
        (one.left.to_string().as_str(), one.left_value),
        ("5.000", lei("60.00"))
    );

    // One entry for the line, as before: 607=371 106.00.
    let postings = shop.ledger.stock_book(None).unwrap().postings;
    let costs: Vec<String> = postings
        .iter()
        .filter(|p| p.date == day("2026-01-10"))
        .map(|p| format!("{}={} {}", p.debit, p.credit, p.amount))
        .collect();
    assert_eq!(costs, ["607=371 106.00"]);

    // The way back: the lots are whole again, and the choice waits in the table.
    shop.ledger
        .devalidate_document(&user(), sale, true)
        .unwrap();
    assert_eq!(stock(&shop.ledger, "2026-01-31"), ["25.000 306.00"]);
    let table = shop.ledger.discharge(sale, sold, false).unwrap();
    let taken: Vec<String> = table.rows.iter().map(|r| r.taken.to_string()).collect();
    assert!(table.chosen);
    assert_eq!(taken, ["2.000", "0.000", "5.000", "3.000"]);
}

#[test]
fn another_quantity_or_article_needs_the_table_again() {
    let mut shop = shop();
    let (sale, sold) = draft(&mut shop, "2026-01-10", "7");
    let table = shop.ledger.discharge(sale, sold, false).unwrap();
    let chosen = split(&table, &[("2026-01-05", "5"), ("2026-01-06", "2")]);
    shop.ledger
        .choose_line(&user(), sale, sold, &chosen)
        .unwrap();
    for quantity in ["6", "9"] {
        let new = line(shop.goods, "01", shop.place, quantity, "20");
        shop.ledger
            .save_line(&user(), sale, Some(sold), &new)
            .unwrap();
        assert_eq!(shop.ledger.open_discharges(sale, false).unwrap().len(), 1);
        let refused = problems(shop.ledger.validate_documents(&user(), &[sale]));
        assert!(refused.contains("împărțiți din nou"), "{refused}");
    }
    let other = item(&mut shop.ledger, "ALTUL", "01", "12");
    let new = line(other, "01", shop.place, "7", "20");
    shop.ledger
        .save_line(&user(), sale, Some(sold), &new)
        .unwrap();
    assert!(shop.ledger.line_choices(sale, false).unwrap().is_empty());
}

#[test]
fn two_lines_of_a_document_do_not_get_the_same_pieces() {
    let mut shop = shop();
    let (sale, first) = draft(&mut shop, "2026-01-10", "5");
    let new = line(shop.goods, "01", shop.place, "6", "20");
    let second = shop.ledger.save_line(&user(), sale, None, &new).unwrap().id;
    let table = shop.ledger.discharge(sale, first, false).unwrap();
    let chosen = split(&table, &[("2026-01-05", "5")]);
    shop.ledger
        .choose_line(&user(), sale, first, &chosen)
        .unwrap();
    let table = shop.ledger.discharge(sale, second, false).unwrap();
    assert_eq!(
        rows(&table),
        [
            "M1  2.000 2.000 0.000",
            "M2  10.000 10.000 0.000",
            "2026-01-06 B 8.000 8.000 6.000",
        ]
    );
    // A single part says the same as the lot alone did before.
    let choices = shop.ledger.line_choices(sale, false).unwrap();
    assert_eq!(
        (choices[&first].lot.as_str(), choices[&first].parts.len()),
        ("A", 0)
    );
}

#[test]
fn manual_discharge_shares_a_line_among_receipts() {
    let mut ledger = books();
    method(&mut ledger, StockMethod::Manual);
    let place = warehouse(&mut ledger, "DEPOZIT", false);
    let goods = item(&mut ledger, "MARFA", "01", "24.20");
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    for (number, date, price) in [("F1", "2026-01-05", "10"), ("F2", "2026-01-06", "12")] {
        let new = line(goods, "01", place, "5", price);
        buy(&mut ledger, from, number, date, new);
    }
    let mut shop = Shop {
        ledger,
        place,
        goods,
        from,
        to,
    };
    let (sale, sold) = draft(&mut shop, "2026-01-10", "4");
    let table = shop.ledger.discharge(sale, sold, false).unwrap();
    assert_eq!(
        rows(&table),
        ["F1  5.000 5.000 4.000", "F2  5.000 5.000 0.000"]
    );
    let chosen = split(&table, &[("F1", "1"), ("F2", "3")]);
    shop.ledger
        .choose_line(&user(), sale, sold, &chosen)
        .unwrap();
    shop.ledger.validate_documents(&user(), &[sale]).unwrap();
    assert_eq!(stock(&shop.ledger, "2026-01-31"), ["6.000 64.00"]);

    // Another sale took from F2, so a receipt that has less now is refused.
    let (late, line_) = draft(&mut shop, "2026-01-11", "4");
    let part = |receipt: &str, quantity: &str| ChosenPart {
        receipt: receipt.into(),
        quantity: quantity.parse().unwrap(),
        ..ChosenPart::default()
    };
    let wrong = Chosen {
        parts: vec![
            part(&table.rows[0].receipt, "1"),
            part(&table.rows[1].receipt, "3"),
        ],
        ..Chosen::default()
    };
    shop.ledger
        .choose_line(&user(), late, line_, &wrong)
        .unwrap();
    assert_eq!(shop.ledger.open_discharges(late, false).unwrap().len(), 1);
    let refused = problems(shop.ledger.validate_documents(&user(), &[late]));
    assert!(refused.contains("nu are destule bucăți"), "{refused}");
}

/// Quantity of each stock document of a kind that takes 9 pieces from lots A and B.
fn stock_line(shop: &mut Shop, kind: StockKind, quantity: &str) -> (i64, i64) {
    let head = libreconta_core::stock_doc::StockHeader {
        target: (kind == StockKind::Transfer)
            .then(|| warehouse(&mut shop.ledger, "MAGAZIN", false)),
        ..stock_header(kind, "2026-01-10", shop.place)
    };
    let id = shop
        .ledger
        .save_stock_document(&user(), None, &head)
        .unwrap()
        .id;
    let new = NewStockLine {
        item: shop.goods,
        quantity: quantity.parse().unwrap(),
        account: (kind == StockKind::Special).then(|| sym("6588")),
        ..NewStockLine::default()
    };
    let new = shop
        .ledger
        .save_stock_line(&user(), id, None, &new)
        .unwrap();
    (id, new)
}

#[test]
fn a_transfer_moves_each_lot_with_its_own_cost_and_receipt() {
    let mut shop = shop();
    let (id, moved) = stock_line(&mut shop, StockKind::Transfer, "9");
    let table = shop.ledger.discharge(id, moved, true).unwrap();
    let chosen = split(&table, &[("2026-01-05", "5"), ("2026-01-06", "4")]);
    shop.ledger
        .choose_stock_line(&user(), id, moved, &chosen)
        .unwrap();
    shop.ledger.validate_stock_document(&user(), id).unwrap();
    let target = shop.ledger.stock_document(id).unwrap().0.header.target;
    // 5 x 10 and 4 x 12.
    assert_eq!(
        by_lot(&shop.ledger, target),
        ["A 5.000 50.00", "B 4.000 48.00"]
    );
    let lines = shop.ledger.stock_document(id).unwrap().1;
    assert_eq!(lines[0].value, lei("98.00"));

    // What a sale takes there is still known by the purchase that brought it.
    shop.place = target.unwrap();
    let (sale, sold) = draft(&mut shop, "2026-01-12", "6");
    let table = shop.ledger.discharge(sale, sold, false).unwrap();
    assert_eq!(
        rows(&table),
        [
            "2026-01-05 A 5.000 5.000 5.000",
            "2026-01-06 B 4.000 4.000 1.000"
        ]
    );
}

#[test]
fn consumption_and_special_operations_take_from_two_lots() {
    for (kind, quantity) in [(StockKind::Consumption, "9"), (StockKind::Special, "-9")] {
        let mut shop = shop_of("02");
        let (id, taken) = stock_line(&mut shop, kind, quantity);
        let open = shop.ledger.open_discharges(id, true).unwrap();
        assert_eq!((open.len(), open[0].line), (1, taken), "{kind:?}");
        let table = shop.ledger.discharge(id, taken, true).unwrap();
        let chosen = split(&table, &[("2026-01-05", "5"), ("2026-01-06", "4")]);
        shop.ledger
            .choose_stock_line(&user(), id, taken, &chosen)
            .unwrap();
        shop.ledger.validate_stock_document(&user(), id).unwrap();
        assert_eq!(
            by_lot(&shop.ledger, None),
            [" 12.000 160.00", "B 4.000 48.00"],
            "{kind:?}"
        );
        if kind == StockKind::Consumption {
            let report = shop
                .ledger
                .commercial_report(Report::Consumption, day("2026-01-01"), day("2026-01-31"))
                .unwrap();
            let used: Vec<String> = report
                .iter()
                .map(|r| format!("{} {} {}", r.lot, r.quantity, r.value))
                .collect();
            assert_eq!(used, ["A 5.000 50.00", "B 4.000 48.00"]);
        }
        shop.ledger.devalidate_stock_document(&user(), id).unwrap();
        assert_eq!(stock(&shop.ledger, "2026-01-31"), ["25.000 306.00"]);
    }
}

#[test]
fn a_production_consumes_and_a_disassembly_takes_apart_two_lots() {
    let mut shop = shop_of("02");
    let product = item(&mut shop.ledger, "PRODUS", "04", "50");
    let head = libreconta_core::stock_doc::StockHeader {
        item: Some(product),
        quantity: "1".parse().unwrap(),
        price: "90".parse().unwrap(),
        ..stock_header(StockKind::Production, "2026-01-10", shop.place)
    };
    let id = shop
        .ledger
        .save_stock_document(&user(), None, &head)
        .unwrap()
        .id;
    let new = NewStockLine {
        item: shop.goods,
        quantity: "9".parse().unwrap(),
        ..NewStockLine::default()
    };
    let used = shop
        .ledger
        .save_stock_line(&user(), id, None, &new)
        .unwrap();
    let table = shop.ledger.discharge(id, used, true).unwrap();
    let chosen = split(&table, &[("2026-01-05", "5"), ("2026-01-06", "4")]);
    shop.ledger
        .choose_stock_line(&user(), id, used, &chosen)
        .unwrap();
    shop.ledger.validate_stock_document(&user(), id).unwrap();
    assert_eq!(
        shop.ledger.stock_document(id).unwrap().1[0].value,
        lei("98.00")
    );

    // The product of a disassembly has no line: it is line 0 of the table.
    let head = libreconta_core::stock_doc::StockHeader {
        item: Some(shop.goods),
        quantity: "6".parse().unwrap(),
        ..stock_header(StockKind::Disassembly, "2026-01-11", shop.place)
    };
    let id = shop
        .ledger
        .save_stock_document(&user(), None, &head)
        .unwrap()
        .id;
    let new = NewStockLine {
        item: product,
        quantity: "1".parse().unwrap(),
        price: "68".parse().unwrap(),
        ..NewStockLine::default()
    };
    shop.ledger
        .save_stock_line(&user(), id, None, &new)
        .unwrap();
    let table = shop.ledger.discharge(id, 0, true).unwrap();
    let chosen = split(&table, &[("M1", "2"), ("2026-01-06", "4")]);
    shop.ledger
        .choose_product_lot(&user(), id, &chosen)
        .unwrap();
    shop.ledger.validate_stock_document(&user(), id).unwrap();
    // All of lot B and the two pieces of M1 are gone.
    let filter = StockFilter {
        from: day("2026-01-01"),
        to: day("2026-01-31"),
        by_lot: true,
        ..StockFilter::default()
    };
    let left: Vec<String> = shop
        .ledger
        .stock_report(&filter)
        .unwrap()
        .into_iter()
        .filter(|r| r.item == shop.goods && r.left.units() != 0)
        .map(|r| format!("{} {} {}", r.lot, r.left, r.left_value))
        .collect();
    assert_eq!(left, [" 10.000 140.00"]);
}

#[test]
fn a_storno_gives_every_lot_its_pieces_back() {
    let mut shop = shop();
    let (sale, sold) = draft(&mut shop, "2026-01-10", "7");
    let table = shop.ledger.discharge(sale, sold, false).unwrap();
    let chosen = split(&table, &[("2026-01-05", "5"), ("2026-01-06", "2")]);
    shop.ledger
        .choose_line(&user(), sale, sold, &chosen)
        .unwrap();
    shop.ledger.validate_documents(&user(), &[sale]).unwrap();
    let back = shop
        .ledger
        .storno_document(&user(), sale, day("2026-01-20"))
        .unwrap()
        .id;
    assert!(shop.ledger.open_discharges(back, false).unwrap().is_empty());
    shop.ledger.validate_documents(&user(), &[back]).unwrap();
    let pieces: Vec<String> = shop
        .ledger
        .available(shop.goods, shop.place)
        .unwrap()
        .into_iter()
        .map(|a| format!("{} {}", a.lot, a.quantity))
        .collect();
    assert_eq!(pieces, ["B 8.000", "A 5.000"]);
}

#[test]
fn a_purchase_line_without_a_lot_is_asked_for_and_a_new_lot_is_a_question() {
    let mut shop = shop();
    let head = header(Direction::In, "F9", shop.from, "2026-01-08");
    let id = shop.ledger.save_document(&user(), None, &head).unwrap().id;
    let new = line(shop.goods, "01", shop.place, "3", "11");
    let new = shop.ledger.save_line(&user(), id, None, &new).unwrap().id;
    let open = shop.ledger.open_discharges(id, false).unwrap();
    assert_eq!((open.len(), open[0].line, open[0].incoming), (1, new, true));

    let details = LotDetails {
        alert_days: 10,
        notes: "Se păstrează la rece".into(),
        made: Some(day("2025-12-01")),
    };
    let chosen = Chosen {
        lot: "C".into(),
        expiry: Some(day("2026-02-02")),
        details: Some(details.clone()),
        ..Chosen::default()
    };
    let asking = Actor {
        confirmed: false,
        ..user()
    };
    match shop.ledger.choose_line(&asking, id, new, &chosen) {
        Err(Error::Confirm(question)) => assert!(question.contains("Lotul „C”"), "{question}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(shop.ledger.lots(shop.goods).unwrap().len(), 2);
    shop.ledger.choose_line(&user(), id, new, &chosen).unwrap();
    let lots = shop.ledger.lots(shop.goods).unwrap();
    assert_eq!((lots[0].code.as_str(), &lots[0].details), ("C", &details));
    // A lot that the article has already is no question.
    shop.ledger.choose_line(&asking, id, new, &chosen).unwrap();

    // The alert begins ten days before, and only for pieces that are there.
    let alerts = |shop: &Shop, date: &str| -> Vec<String> {
        let all = shop.ledger.alerts(day(date)).unwrap();
        let own = all.into_iter().filter(|a| a.kind == "lot");
        own.map(|a| format!("{} {}", a.text, a.days_left)).collect()
    };
    assert!(alerts(&shop, "2026-01-23").is_empty());
    shop.ledger.validate_documents(&user(), &[id]).unwrap();
    assert!(alerts(&shop, "2026-01-22").is_empty());
    assert_eq!(
        alerts(&shop, "2026-01-23"),
        ["Lotul C (PRODUS STOC) expiră la 02.02.2026. Stoc curent 3.000. Se păstrează la rece 10"]
    );
    assert_eq!(
        alerts(&shop, "2026-02-03"),
        [
            "Lotul C (PRODUS STOC) a expirat la 02.02.2026. Stoc curent 3.000. Se păstrează la rece -1"
        ]
    );
}

#[test]
fn the_lots_of_an_article_are_changed_and_deleted_in_their_window() {
    let mut shop = shop();
    let lot = shop.ledger.lots(shop.goods).unwrap().remove(0);
    let twin = Lot {
        code: "B".into(),
        ..lot.clone()
    };
    assert!(shop.ledger.save_lot(&user(), &twin).is_err());
    let renamed = Lot {
        code: "A1".into(),
        expiry: Some(day("2026-06-30")),
        ..lot.clone()
    };
    assert_eq!(shop.ledger.save_lot(&user(), &renamed).unwrap(), lot.id);
    assert!(by_lot(&shop.ledger, None).contains(&"A1 5.000 50.00".to_owned()));
    // A lot that documents name stays.
    assert!(shop.ledger.delete_lot(&user(), lot.id).is_err());
    let unused = Lot {
        id: 0,
        code: "Z".into(),
        ..renamed
    };
    let id = shop.ledger.save_lot(&user(), &unused).unwrap();
    shop.ledger.delete_lot(&user(), id).unwrap();
    assert_eq!(shop.ledger.lots(shop.goods).unwrap().len(), 2);
}

#[test]
fn merged_articles_keep_the_parts_of_their_lines() {
    let mut shop = shop();
    let twin = item(&mut shop.ledger, "PRODUS STOC BIS", "01", "24.20");
    follow_lots(&mut shop.ledger, twin);
    let at = (twin, shop.place);
    buy_lot(
        &mut shop.ledger,
        shop.from,
        "2026-01-07",
        at,
        "A",
        "1",
        "10",
    );
    buy_lot(
        &mut shop.ledger,
        shop.from,
        "2026-01-08",
        at,
        "D",
        "4",
        "12",
    );
    shop.goods = twin;
    let (sale, sold) = draft(&mut shop, "2026-01-10", "3");
    let table = shop.ledger.discharge(sale, sold, false).unwrap();
    let chosen = split(&table, &[("2026-01-07", "1"), ("2026-01-08", "2")]);
    shop.ledger
        .choose_line(&user(), sale, sold, &chosen)
        .unwrap();
    shop.ledger.validate_documents(&user(), &[sale]).unwrap();
    shop.ledger
        .recode(&user(), Recoded::Item, "00000002", "00000001")
        .unwrap();
    assert_eq!(
        by_lot(&shop.ledger, None),
        [
            " 12.000 160.00",
            "A 5.000 50.00",
            "B 8.000 96.00",
            "D 2.000 24.00"
        ]
    );
}

#[test]
fn the_average_cost_shares_a_line_among_lots() {
    let mut ledger = books();
    method(&mut ledger, StockMethod::Average);
    let place = warehouse(&mut ledger, "DEPOZIT", false);
    let goods = item(&mut ledger, "MARFA", "01", "24.20");
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    buy(
        &mut ledger,
        from,
        "F0",
        "2026-01-02",
        line(goods, "01", place, "3", "9"),
    );
    follow_lots(&mut ledger, goods);
    for (date, lot, price) in [
        ("2026-01-05", "A", "10"),
        ("2026-01-06", "A", "12"),
        ("2026-01-07", "B", "20"),
    ] {
        buy_lot(&mut ledger, from, date, (goods, place), lot, "5", price);
    }
    let mut shop = Shop {
        ledger,
        place,
        goods,
        from,
        to,
    };
    let (sale, sold) = draft(&mut shop, "2026-01-10", "8");
    let table = shop.ledger.discharge(sale, sold, false).unwrap();
    let shown: Vec<String> = table
        .rows
        .iter()
        .map(|r| {
            format!(
                "{} {} {} {} {}",
                r.number, r.lot, r.received, r.left, r.price
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            "F0  3.000 3.000 9.0000",
            " A 10.000 10.000 11.0000",
            "2026-01-07 B 5.000 5.000 20.0000"
        ]
    );
    let part = |at: usize, quantity: &str| ChosenPart {
        lot: table.rows[at].lot.clone(),
        expiry: None,
        receipt: table.rows[at].receipt.clone(),
        quantity: quantity.parse().unwrap(),
    };
    let chosen = Chosen {
        parts: vec![part(0, "1"), part(1, "4"), part(2, "3")],
        ..Chosen::default()
    };
    shop.ledger
        .choose_line(&user(), sale, sold, &chosen)
        .unwrap();
    // A later document of an earlier day mixes one receipt more into lot A.
    buy_lot(
        &mut shop.ledger,
        from,
        "2026-01-08",
        (goods, place),
        "A",
        "10",
        "11",
    );
    shop.ledger.validate_documents(&user(), &[sale]).unwrap();
    // 1 x 9 + 4 x 11 + 3 x 20 = 113.00.
    assert_eq!(
        shop.ledger.sale_markups().unwrap().lines[&sold],
        lei("160") - lei("113")
    );
}

#[test]
fn articles_without_lots_sell_without_the_table() {
    let mut shop = shop();
    let other = item(&mut shop.ledger, "SIMPLU", "01", "12.10");
    for (number, price) in [("S1", "5"), ("S2", "7")] {
        let new = line(other, "01", shop.place, "2", price);
        buy(&mut shop.ledger, shop.from, number, "2026-01-05", new);
    }
    let new = line(other, "01", shop.place, "3", "10");
    let sale = sell(&mut shop.ledger, shop.to, "2026-01-10", new);
    assert!(shop.ledger.open_discharges(sale, false).unwrap().is_empty());
    // First in, first out: 2 x 5 + 1 x 7.
    let markups = shop.ledger.sale_markups().unwrap();
    assert_eq!(markups.documents[&sale], lei("13.00"));
}

/// The reference program lists the receipts of an issue at average cost too, at their own prices.
#[test]
fn an_issue_at_average_cost_names_the_receipts_that_it_emptied() {
    let mut ledger = books();
    method(&mut ledger, StockMethod::Average);
    let place = warehouse(&mut ledger, "DEPOZIT", false);
    let goods = item(&mut ledger, "MARFA", "01", "24.20");
    let from = supplier(&mut ledger);
    let to = customer(&mut ledger);
    for (number, date, price) in [("S1", "2026-01-05", "10"), ("S2", "2026-01-06", "12")] {
        let new = line(goods, "01", place, "10", price);
        buy(&mut ledger, from, number, date, new);
    }
    let new = line(goods, "01", place, "15", "20");
    sell(&mut ledger, to, "2026-01-10", new);
    let card = ledger
        .item_card(goods, None, day("2026-01-01"), day("2026-01-31"))
        .unwrap();
    let issue = &card.lines[2];
    assert_eq!(issue.issued_value, lei("165.00"));
    let sources: Vec<String> = issue
        .sources
        .iter()
        .map(|p| format!("{} {} {}", p.number, p.quantity, p.value))
        .collect();
    assert_eq!(sources, ["S1 10.000 100.00", "S2 5.000 60.00"]);
    // And each receipt names the issue.
    let uses: Vec<String> = card.lines[..2]
        .iter()
        .flat_map(|l| &l.uses)
        .map(|p| format!("{} {}", p.date.unwrap(), p.quantity))
        .collect();
    assert_eq!(uses, ["2026-01-10 10.000", "2026-01-10 5.000"]);
}
