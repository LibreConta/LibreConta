//! Which entries purchases and transfers make under the intermittent inventory and with the
//! transfer entries switched off.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::partner as fiscal_partner;
use common::shop::*;
use common::{balance, books, header, lei, supplier, user, validated};
use libreconta_core::account::{Account, Function};
use libreconta_core::catalog::{Warehouse, WarehouseKind};
use libreconta_core::document::{Deductibility, Direction, DocumentHeader, NewLine};
use libreconta_core::import::{ImportKind, ImportOptions};
use libreconta_core::import_file::read;
use libreconta_core::ledger::{Ledger, StockMethod};
use libreconta_core::partner::PartnerKind;
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::{NewStockLine, StockHeader};

#[test]
fn the_intermittent_inventory_expenses_the_cost_and_nothing_else() {
    let mut ledger = books();
    method(&mut ledger, StockMethod::Intermittent);
    let shop = warehouse(&mut ledger, "RAFT", true);
    let goods = item(&mut ledger, "MARFA", "01", "24.20");
    let from = supplier(&mut ledger);
    let new = line(goods, "01", shop, "10", "10");
    buy(&mut ledger, from, "F1", "2026-01-05", new);
    assert_eq!(
        (
            balance(&ledger, "607"),
            balance(&ledger, "378"),
            balance(&ledger, "4428")
        ),
        ("100.00".to_owned(), "0.00".to_owned(), "0.00".to_owned())
    );
    assert_eq!(stock(&ledger, "2026-01-31"), ["10.000 100.00"]);
}

/// A transfer of 10 pieces that cost 100.00, with the transfer entries switched off.
fn transfer(ledger: &mut Ledger, target: Warehouse, into: Option<&str>) {
    let mut options = ledger.options().unwrap();
    options.transfer_entries = false;
    ledger.save_options(&user(), &options).unwrap();
    let depot = warehouse(ledger, "DEPOZIT", false);
    let target = ledger.save_warehouse(&user(), None, &target).unwrap().id;
    let goods = item(ledger, "MARFA", "01", "24.20");
    let other = into.map(|kind| item(ledger, "MATERIAL", kind, "24.20"));
    let from = supplier(ledger);
    buy(
        ledger,
        from,
        "F1",
        "2026-01-05",
        line(goods, "01", depot, "10", "10"),
    );
    let head = StockHeader {
        target: Some(target),
        ..stock_header(StockKind::Transfer, "2026-01-10", depot)
    };
    let id = ledger.save_stock_document(&user(), None, &head).unwrap().id;
    let moved = NewStockLine {
        item: goods,
        target: other,
        quantity: "10".parse().unwrap(),
        ..NewStockLine::default()
    };
    ledger.save_stock_line(&user(), id, None, &moved).unwrap();
    ledger.validate_stock_document(&user(), id).unwrap();
    ledger.close_stock(&user()).unwrap();
}

fn analytic(ledger: &mut Ledger) {
    let account = Account {
        symbol: common::sym("371.02"),
        name: "Marfuri magazin".into(),
        function: Function::Asset,
        blocked: false,
        closing_account: None,
    };
    ledger.add_account(&user(), &account).unwrap();
}

fn named(name: &str) -> Warehouse {
    Warehouse {
        name: name.into(),
        ..Warehouse::default()
    }
}

#[test]
fn a_transfer_to_a_shop_books_its_markup_without_the_transfer_entries() {
    let mut ledger = books();
    let shop = Warehouse {
        at_sale_price: true,
        ..named("RAFT")
    };
    transfer(&mut ledger, shop, None);
    assert_eq!(stock(&ledger, "2026-01-31"), ["10.000 242.00"]);
    assert_eq!(
        (
            balance(&ledger, "371"),
            balance(&ledger, "378"),
            balance(&ledger, "4428")
        ),
        (
            "242.00".to_owned(),
            "-100.00".to_owned(),
            "-42.00".to_owned()
        )
    );
}

/// The entry of the transfer itself, as `debit=credit amount`.
fn moved(ledger: &Ledger) -> Vec<String> {
    ledger
        .entries(common::day("2026-01-01"), common::day("2026-01-31"))
        .unwrap()
        .iter()
        .filter(|e| e.explanation.starts_with("Transfer"))
        .map(|e| format!("{}={} {}", e.debit, e.credit, e.amount))
        .collect()
}

#[test]
fn a_transfer_between_equal_stock_accounts_can_stay_out_of_the_books() {
    let mut ledger = books();
    transfer(&mut ledger, named("SECUND"), None);
    assert!(moved(&ledger).is_empty());
}

#[test]
fn a_change_of_item_type_is_booked_without_the_transfer_entries() {
    let mut ledger = books();
    // Goods that become raw material: 301=371.
    transfer(&mut ledger, named("SECUND"), Some("02"));
    assert_eq!(moved(&ledger), ["301=371 100.00"]);
}

#[test]
fn a_global_value_warehouse_keeps_its_entry_without_the_transfer_entries() {
    let mut ledger = books();
    let global = Warehouse {
        kind: WarehouseKind::GlobalValue,
        analytic_371: Some(common::sym("371.02")),
        ..named("MAGAZIN")
    };
    analytic(&mut ledger);
    transfer(&mut ledger, global, None);
    assert_eq!(balance(&ledger, "371.02"), "242.00");
}

/// An invoice read from a file in the format of the reference program gives the entries, the stock and the
/// unpaid amount of the same invoice typed by hand: goods into a warehouse by the code of
/// the item, a service that is half deductible, a reverse charge and a negative line.
#[test]
fn an_imported_invoice_books_like_a_typed_one() {
    let file = r#"<?xml version="1.0" encoding="UTF-8"?>
<Facturi>
 <Factura>
  <Antet>
   <FurnizorNume>FURNIZOR</FurnizorNume><FurnizorCIF>RO1243</FurnizorCIF>
   <ClientCIF>1235</ClientCIF><FacturaNumar>F7</FacturaNumar>
   <FacturaData>05.02.2026</FacturaData>
  </Antet>
  <Detalii><Continut>
   <Linie><LinieNrCrt>1</LinieNrCrt><Descriere>MARFA</Descriere><CodArticolFurnizor>00000001</CodArticolFurnizor>
    <UM>BUC</UM><Cantitate>3</Cantitate><Pret>33.3333</Pret><Valoare>100.00</Valoare>
    <ProcTVA>21</ProcTVA><TVA>21.00</TVA></Linie>
   <Linie><LinieNrCrt>2</LinieNrCrt><Descriere>Benzina</Descriere><UM>L</UM><Cantitate>10</Cantitate>
    <Pret>7.77</Pret><Valoare>77.70</Valoare><ProcTVA>21</ProcTVA><TVA>16.32</TVA>
    <Cont>6022</Cont><TipDeducere>N50</TipDeducere></Linie>
   <Linie><LinieNrCrt>3</LinieNrCrt><Descriere>Reducere</Descriere><UM>BUC</UM><Cantitate>-1</Cantitate>
    <Pret>10</Pret><Valoare>-10.00</Valoare><ProcTVA>21</ProcTVA><TVA>-2.10</TVA><Cont>628</Cont></Linie>
  </Continut></Detalii>
 </Factura>
 <Factura>
  <Antet>
   <FurnizorNume>FURNIZOR</FurnizorNume><FurnizorCIF>RO1243</FurnizorCIF>
   <ClientCIF>1235</ClientCIF><FacturaNumar>T8</FacturaNumar>
   <FacturaData>06.02.2026</FacturaData><FacturaTaxareInversa>Da</FacturaTaxareInversa>
  </Antet>
  <Detalii><Continut>
   <Linie><LinieNrCrt>1</LinieNrCrt><Descriere>Cereale</Descriere><UM>KG</UM><Cantitate>100</Cantitate>
    <Pret>2.5</Pret><Valoare>250.00</Valoare><ProcTVA>21</ProcTVA><TVA>52.50</TVA><Cont>371</Cont></Linie>
  </Continut></Detalii>
 </Factura>
</Facturi>"#;
    let setup = |ledger: &mut Ledger| {
        let depot = warehouse(ledger, "DEPOZIT", false);
        let goods = item(ledger, "MARFA", "01", "0");
        let from = fiscal_partner(ledger, PartnerKind::Supplier, "FURNIZOR", "RO1243", "RO");
        (depot, goods, from)
    };
    let mut imported = books();
    let (depot, ..) = setup(&mut imported);
    let data = read("F_1235.xml", file.as_bytes()).unwrap();
    let options = ImportOptions {
        company_tax_code: "1235".into(),
        warehouse: Some(depot),
        ..ImportOptions::default()
    };
    let report = imported
        .import(&user(), ImportKind::Invoices, "F_1235.xml", &data, &options)
        .unwrap();
    let messages: Vec<&str> = report.rows.iter().map(|r| r.message.as_str()).collect();
    let validated_now = imported
        .validate_import(&user(), report.batch.unwrap())
        .unwrap();
    assert_eq!(validated_now, 2, "{messages:?}");

    let mut typed = books();
    let (depot, goods, from) = setup(&mut typed);
    let free = |name: &str, quantity: &str, price: &str, account: &str| NewLine {
        name: name.into(),
        ..common::line(quantity, price, account)
    };
    let lines = [
        NewLine {
            value: Some(lei("100")),
            vat: Some(lei("21")),
            ..line(goods, "01", depot, "3", "33.3333")
        },
        NewLine {
            deductibility: Deductibility::Half,
            ..free("Benzina", "10", "7.77", "6022")
        },
        free("Reducere", "-1", "10", "628"),
    ];
    validated(
        &mut typed,
        &header(Direction::In, "F7", from, "2026-02-05"),
        &lines,
    );
    let reverse = DocumentHeader {
        kind: "T".into(),
        ..header(Direction::In, "T8", from, "2026-02-06")
    };
    validated(
        &mut typed,
        &reverse,
        &[free("Cereale", "100", "2.5", "371")],
    );

    assert_eq!(common::entries(&imported), common::entries(&typed));
    assert_eq!(stock(&imported, "2026-02-28"), stock(&typed, "2026-02-28"));
    assert_eq!(balance(&imported, "401"), balance(&typed, "401"));
}
