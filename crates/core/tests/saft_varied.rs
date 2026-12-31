//! D406 of a month with every kind of partner, documents in currency, cash VAT, storno,
//! payments, stock and revalued assets. With `FISCAL_XML_DIR` the files are kept, so that
//! the validator of the tax office can check them.
#![allow(clippy::unwrap_used)]

mod common;

use common::record_event;
use common::{day, dump, header, lei, sym, user, validated};
use libreconta_core::asset::{Asset, AssetEvent, EventKind, Method};
use libreconta_core::catalog::{Item, Warehouse, WarehouseKind};
use libreconta_core::currency::Rate;
use libreconta_core::document::{Direction, DocumentHeader, NewLine};
use libreconta_core::fx::{FxHeader, NewFxLine};
use libreconta_core::ledger::Ledger;
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::saft::{Declaration, SaftCompany, SaftRequest};
use libreconta_core::statements::GeneralData;
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::{NewStockLine, StockHeader};

const IN: Direction = Direction::In;
const OUT: Direction = Direction::Out;

fn partner(
    ledger: &mut Ledger,
    kind: PartnerKind,
    name: &str,
    tax_code: &str,
    country: &str,
) -> i64 {
    let partner = Partner {
        name: name.into(),
        tax_code: tax_code.into(),
        country: country.into(),
        county: if country == "RO" {
            "CJ".into()
        } else {
            String::new()
        },
        city: "Cluj-Napoca".into(),
        ..Partner::default()
    };
    ledger
        .save_partner(&user(), kind, None, &partner)
        .unwrap()
        .id
}

fn line(account: &str, quantity: &str, price: &str, rate: &str) -> NewLine {
    NewLine {
        name: "SERVICIU".into(),
        rate: Some(rate.parse().unwrap()),
        ..common::line(quantity, price, account)
    }
}

fn stocked(warehouse: i64, item: i64, quantity: &str, price: &str, account: &str) -> NewLine {
    NewLine {
        item_type: Some("01".into()),
        warehouse: Some(warehouse),
        item: Some(item),
        ..line(account, quantity, price, "21")
    }
}

/// A validated document in currency. `codes` are the SAF-T codes chosen for its rates.
fn foreign(
    ledger: &mut Ledger,
    header: DocumentHeader,
    currency: &str,
    line: NewLine,
    codes: &[(&str, &str)],
) -> i64 {
    let new = FxHeader {
        header,
        currency: currency.into(),
        rate: None,
        reception_rate: None,
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    };
    let id = ledger.save_fx_document(&user(), None, &new).unwrap().id;
    let line = NewFxLine {
        line,
        ..NewFxLine::default()
    };
    ledger.save_fx_line(&user(), id, None, &line).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    for (rate, code) in codes {
        ledger
            .save_saft_document_code(&user(), id, rate.parse().unwrap(), code)
            .unwrap();
    }
    id
}

fn pay(ledger: &mut Ledger, document: i64, date: &str, account: &str, amount: &str) {
    ledger
        .pay(&user(), document, &common::payment(date, account, amount))
        .unwrap();
}

fn general_data(ledger: &mut Ledger) {
    let data = GeneralData {
        contact_first_name: "Ion".into(),
        contact_last_name: "Popescu".into(),
        phone: "0264000000".into(),
        ..GeneralData::default()
    };
    ledger.save_general_data(&user(), &data).unwrap();
}

fn company() -> SaftCompany {
    SaftCompany {
        name: "FIRMA & FIII SRL".into(),
        tax_code: "RO1235".into(),
        county: "CJ".into(),
        city: "Cluj-Napoca".into(),
        address: "Str. Memorandumului 1".into(),
        iban: "RO49AAAA1B31007593840000".into(),
    }
}

fn request(declaration: Declaration) -> SaftRequest {
    SaftRequest {
        declaration,
        month: "2026-02".parse().unwrap(),
        test: true,
        vat_status: String::new(),
    }
}

fn written(ledger: &Ledger, declaration: Declaration, name: &str) -> String {
    let mut bytes = Vec::new();
    ledger
        .saft_file(&company(), &request(declaration))
        .unwrap()
        .write(&mut bytes)
        .unwrap();
    dump(name, &bytes);
    String::from_utf8(bytes).unwrap()
}

/// February 2026 of a company that trades at home and abroad.
fn month() -> Ledger {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2026-02".parse().unwrap())
        .unwrap();
    general_data(&mut ledger);
    for on in 1..=28 {
        let date = day(&format!("2026-02-{on:02}"));
        let euro = if on < 20 { "5.0900" } else { "5.1100" };
        for (currency, rate) in [("EUR", euro), ("USD", "4.3000")] {
            let rate: Rate = rate.parse().unwrap();
            ledger
                .save_exchange_rate(&user(), currency, date, rate)
                .unwrap();
        }
    }
    let store = |name: &str| Warehouse {
        name: name.into(),
        kind: WarehouseKind::QuantityValue,
        ..Warehouse::default()
    };
    let depot = ledger
        .save_warehouse(&user(), None, &store("DEPOZIT"))
        .unwrap()
        .id;
    let shop = ledger
        .save_warehouse(&user(), None, &store("MAGAZIN"))
        .unwrap()
        .id;
    let item = Item {
        name: "LAPTOP".into(),
        unit: "buc".into(),
        item_type: "01".into(),
        nc_code: "84713000".into(),
        ..Item::default()
    };
    let item = ledger.save_item(&user(), None, &item).unwrap().id;
    let material = Item {
        name: "HÂRTIE".into(),
        unit: "buc".into(),
        item_type: "02".into(),
        ..Item::default()
    };
    let material = ledger.save_item(&user(), None, &material).unwrap().id;

    let s = PartnerKind::Supplier;
    let c = PartnerKind::Customer;
    let company = partner(&mut ledger, s, "FURNIZOR SRL", "RO1243", "RO");
    let unregistered = partner(&mut ledger, s, "FURNIZOR NEPLATITOR", "1251", "RO");
    let person = partner(&mut ledger, s, "POPA ION", "1800101221144", "RO");
    let german = partner(&mut ledger, s, "LIEFERANT GMBH", "DE123456789", "DE");
    let american = partner(&mut ledger, s, "SUPPLIER INC", "US99999", "US");
    let client = partner(&mut ledger, c, "CLIENT SRL", "RO1260", "RO");
    let small = partner(&mut ledger, c, "CLIENT NEPLATITOR", "15869", "RO");
    let woman = partner(&mut ledger, c, "POPA MARIA", "2850215221155", "RO");
    let unknown = partner(&mut ledger, c, "PERSOANA FIZICA", "", "RO");
    let hungarian = partner(&mut ledger, c, "VEVO KFT", "HU12345678", "HU");
    let french = partner(&mut ledger, c, "DUPONT", "", "FR");
    let swiss = partner(&mut ledger, c, "KUNDE AG", "CHE123456", "CH");
    let greek = partner(&mut ledger, c, "PELATIS", "EL123456789", "GR");

    // Purchases: goods, a service, cash VAT, a seller outside VAT and a private person.
    let goods = validated(
        &mut ledger,
        &header(IN, "A1", company, "2026-02-03"),
        &[
            stocked(depot, item, "10", "1000", "371"),
            line("628", "1", "100", "11"),
            NewLine {
                item_type: Some("02".into()),
                ..stocked(depot, material, "5", "20", "301")
            },
        ],
    );
    pay(&mut ledger, goods, "2026-02-10", "5121", "5000");
    let cash_vat = DocumentHeader {
        cash_vat: true,
        ..header(IN, "TI1", company, "2026-02-04")
    };
    let cash_vat = validated(&mut ledger, &cash_vat, &[line("628", "1", "200", "21")]);
    pay(&mut ledger, cash_vat, "2026-02-18", "5121", "121");
    let small_supplier = validated(
        &mut ledger,
        &header(IN, "N1", unregistered, "2026-02-05"),
        &[line("628", "1", "300", "0")],
    );
    pay(&mut ledger, small_supplier, "2026-02-05", "5311", "300");
    validated(
        &mut ledger,
        &header(IN, "PF1", person, "2026-02-06"),
        &[line("6123", "1", "400", "0")],
    );
    let eu = foreign(
        &mut ledger,
        header(IN, "EU1", german, "2026-02-09"),
        "EUR",
        stocked(depot, item, "4", "150", "371"),
        &[("21", "300204")],
    );
    let services = DocumentHeader {
        kind: "T".into(),
        ..header(IN, "US1", american, "2026-02-11")
    };
    foreign(
        &mut ledger,
        services,
        "USD",
        line("628", "1", "500", "21"),
        &[("21", "300704")],
    );

    // Sales to every kind of customer.
    let sale = validated(
        &mut ledger,
        &header(OUT, "", client, "2026-02-12"),
        &[
            stocked(depot, item, "3", "1500", "707"),
            line("704", "2", "100", "11"),
        ],
    );
    pay(&mut ledger, sale, "2026-02-16", "5121", "3000");
    let returned = validated(
        &mut ledger,
        &header(OUT, "", small, "2026-02-12"),
        &[line("704", "1", "250", "21")],
    );
    let retail = validated(
        &mut ledger,
        &header(OUT, "", woman, "2026-02-13"),
        &[line("704", "1", "120", "21")],
    );
    pay(&mut ledger, retail, "2026-02-13", "5311", "145.20");
    validated(
        &mut ledger,
        &header(OUT, "", unknown, "2026-02-13"),
        &[line("704", "1", "80", "21")],
    );
    let delivery = foreign(
        &mut ledger,
        header(OUT, "", hungarian, "2026-02-17"),
        "EUR",
        stocked(depot, item, "1", "400", "707"),
        &[("0", "310301")],
    );
    for (customer, date) in [(french, "2026-02-17"), (greek, "2026-02-19")] {
        foreign(
            &mut ledger,
            header(OUT, "", customer, date),
            "EUR",
            line("704", "1", "90", "0"),
            &[("0", "310306")],
        );
    }
    let export = DocumentHeader {
        kind: "S".into(),
        ..header(OUT, "", swiss, "2026-02-18")
    };
    foreign(
        &mut ledger,
        export,
        "EUR",
        line("704", "1", "700", "0"),
        &[],
    );
    for (document, account) in [(eu, "5124"), (delivery, "5124")] {
        let mut payment = ledger.fx_payment_defaults(document).unwrap();
        payment.date = day("2026-02-23");
        payment.account = sym(account);
        payment.rate = None;
        ledger.pay_fx(&user(), document, &payment).unwrap();
    }

    // Storno of a sale.
    let storno = ledger
        .storno_document(&user(), returned, day("2026-02-20"))
        .unwrap();
    ledger.validate_documents(&user(), &[storno.id]).unwrap();

    // Stock operations inside the company.
    let header = |kind, date: &str, target| StockHeader {
        kind,
        number: String::new(),
        date: day(date),
        warehouse: Some(depot),
        target,
        item: None,
        quantity: Default::default(),
        price: Default::default(),
        notes: String::new(),
    };
    for (kind, date, target, moved, quantity) in [
        (StockKind::Transfer, "2026-02-24", Some(shop), item, "2"),
        (StockKind::Consumption, "2026-02-25", None, material, "1"),
    ] {
        let document = ledger
            .save_stock_document(&user(), None, &header(kind, date, target))
            .unwrap()
            .id;
        let line = NewStockLine {
            item: moved,
            quantity: quantity.parse().unwrap(),
            ..NewStockLine::default()
        };
        ledger
            .save_stock_line(&user(), document, None, &line)
            .unwrap();
        ledger.validate_stock_document(&user(), document).unwrap();
    }
    // Money that names no partner.
    common::post(&mut ledger, "2026-02-27", "EXT", "627", "5121", "12.50");
    ledger.close_stock(&user()).unwrap();
    ledger.close_vat(&user(), true).unwrap();
    ledger
}

#[test]
fn the_monthly_and_stock_declarations_name_every_partner_in_its_way() {
    let ledger = month();
    let preview = ledger
        .saft_preview(&company(), &request(Declaration::Monthly))
        .unwrap();
    let blocking: Vec<_> = preview
        .problems
        .iter()
        .filter(|p| p.blocking)
        .map(|p| &p.message)
        .collect();
    assert!(blocking.is_empty(), "{blocking:#?}");
    let codes: Vec<&str> = preview
        .partners
        .iter()
        .map(|p| p.registration.as_str())
        .collect();
    for expected in [
        "001243",
        "001251",
        "031800101221144",
        "01DE123456789",
        "02US99999",
        "001260",
        "0015869",
        "032850215221155",
        "0400004",
        "01HU12345678",
        "05FR00006",
        "02CHE123456",
        "01EL123456789",
    ] {
        assert!(codes.contains(&expected), "{expected} {codes:?}");
    }

    let xml = written(&ledger, Declaration::Monthly, "d406-varied-monthly.xml");
    // What is no debt of a partner names the company itself.
    assert!(xml.contains("<CustomerID>001235</CustomerID>"));
    assert!(!xml.contains("<CustomerID>0</CustomerID>\n    <SupplierID>0</SupplierID>"));
    let stock = written(&ledger, Declaration::Stock, "d406-varied-stock.xml");
    for expected in [
        "<MovementType>10</MovementType>",
        "<MovementType>30</MovementType>",
        "<MovementType>70</MovementType>",
        "<MovementType>80</MovementType>",
        "<OwnerID>001235</OwnerID>",
    ] {
        assert!(stock.contains(expected), "{expected}");
    }
}

#[test]
fn the_asset_declaration_reports_revaluations_and_disposals() {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2026-02".parse().unwrap())
        .unwrap();
    general_data(&mut ledger);
    let ids: Vec<i64> = [("UTILAJ", "6000"), ("MASINA", "24000"), ("LAPTOP", "3000")]
        .into_iter()
        .map(|(name, value)| {
            // An inventory number is any text of 16 characters.
            let number = if name == "UTILAJ" {
                "UT-2026/14 & BIS"
            } else {
                ""
            };
            let asset = Asset {
                number: number.into(),
                name: name.into(),
                document: "F9".into(),
                class: "2.1.16.3.1.".into(),
                date: Some(day("2026-01-10")),
                value: lei(value),
                months: 36,
                method: Method::Linear,
                account: Some(sym("2131")),
                depreciation_account: Some(sym("2813")),
                expense_account: Some(sym("6811")),
                ..Asset::default()
            };
            ledger.save_asset(&user(), None, &asset).unwrap().id
        })
        .collect();
    ledger.close_depreciation(&user()).unwrap();
    for (id, kind, amount) in [
        (ids[0], EventKind::RevaluationNet, "9000"),
        (ids[1], EventKind::RevaluationNet, "12000"),
        (ids[2], EventKind::Scrapping, "0"),
    ] {
        let event = AssetEvent {
            id: 0,
            asset: id,
            kind,
            date: day("2026-02-27"),
            document: "PV1".into(),
            amount: lei(amount),
            months: 0,
            note: String::new(),
        };
        let event = record_event(&mut ledger, &event).unwrap();
        if kind == EventKind::Scrapping {
            ledger.book_disposal(&user(), id, event).unwrap();
        }
    }
    let xml = written(&ledger, Declaration::Assets, "d406-varied-assets.xml");
    for expected in ["30", "50", "60", "70"] {
        let movement = format!("<AssetTransactionType>{expected}</AssetTransactionType>");
        assert!(xml.contains(&movement), "{expected}");
    }
    // The asset and its movements carry the same number.
    let numbered = xml
        .matches("<AssetID>UT-2026/14 &amp; BIS</AssetID>")
        .count();
    assert!(numbered >= 2, "{numbered}");
}

/// As the reference program: a partner without a locality is reported as `Nedeclarat`, and the typed codes
/// can be taken off.
#[test]
fn a_missing_locality_and_the_typed_codes() {
    let mut ledger = month();
    let customer = ledger
        .partners(PartnerKind::Customer)
        .unwrap()
        .into_iter()
        .find(|p| p.account.is_some())
        .unwrap();
    let nowhere = Partner {
        city: String::new(),
        ..customer.clone()
    };
    ledger
        .save_partner(&user(), PartnerKind::Customer, Some(customer.id), &nowhere)
        .unwrap();
    let request = request(Declaration::Monthly);
    let preview = ledger.saft_preview(&company(), &request).unwrap();
    assert!(
        preview
            .problems
            .iter()
            .any(|p| !p.blocking && p.message.contains("nu are localitate")),
        "{:?}",
        preview.problems
    );
    let xml = written(&ledger, Declaration::Monthly, "d406-varied-nowhere.xml");
    assert!(xml.contains("<City>Nedeclarat</City>"));
    assert_eq!(ledger.saft_vat_status().unwrap(), "100010");

    let entry = preview.entries[0].id;
    ledger
        .save_saft_entry_code(&user(), entry, "301104")
        .unwrap();
    // With the codes that the month itself chose for its documents.
    assert!(ledger.clear_saft_codes(&user()).unwrap() > 1);
    assert_eq!(ledger.clear_saft_codes(&user()).unwrap(), 0);
}
