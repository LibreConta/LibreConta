//! The online services against stand-ins that answer as their public documents describe.
//! Nothing here leaves this computer.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Mutex;

use chrono::NaiveDateTime;
use common::shop::{buy, line as stocked, warehouse};
use common::{books, day, header, lei, user, validated};
use libreconta_core::anaf_register::register_code;
use libreconta_core::catalog::Item;
use libreconta_core::company::Company;
use libreconta_core::currency::Rate;
use libreconta_core::document::{Direction, NewLine};
use libreconta_core::fx::{FxHeader, NewFxLine};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::online_store::{Connection, OnlineStore, Service};
use libreconta_core::options::CompanyOptions;
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::payment_link::{EuPlatescOrder, euplatesc_url};
use libreconta_core::rate_source::{RateSettings, RateSource, parse_ecb};
use libreconta_core::shop::{ShopImport, fetch_orders, send_stock, stock_xml, upload_stock_xml};
use libreconta_core::spv::{Http, Method, Request, Response, register_many};
use libreconta_core::{Error, Result};
use serde_json::{Value, json};

struct Call {
    method: Method,
    url: String,
    headers: Vec<(&'static str, String)>,
    body: String,
}

impl Call {
    fn header(&self, name: &str) -> &str {
        self.headers
            .iter()
            .find(|(k, _)| *k == name)
            .map_or("", |(_, v)| v.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap()
    }
}

type Answers = Box<dyn Fn(&Call) -> (u16, String) + Send + Sync>;

/// A service that answers what the test says and keeps what it was asked.
struct Web {
    answers: Answers,
    calls: Mutex<Vec<Call>>,
}

impl Web {
    fn new(answers: impl Fn(&Call) -> (u16, String) + Send + Sync + 'static) -> Self {
        Web {
            answers: Box::new(answers),
            calls: Mutex::new(Vec::new()),
        }
    }

    fn calls(&self) -> std::sync::MutexGuard<'_, Vec<Call>> {
        self.calls.lock().unwrap()
    }
}

impl Http for Web {
    fn send(&self, request: Request) -> Result<Response> {
        let call = Call {
            method: request.method,
            url: request.url,
            headers: request.headers,
            body: String::from_utf8(request.body).unwrap(),
        };
        let (status, body) = (self.answers)(&call);
        self.calls().push(call);
        Ok(Response {
            status,
            body: body.into_bytes(),
        })
    }
}

fn ok(body: Value) -> (u16, String) {
    (200, body.to_string())
}

fn company() -> Company {
    Company {
        code: "0001".into(),
        name: "EXEMPLU SRL".into(),
        tax_code: "98765438".into(),
        ..Company::default()
    }
}

fn partner(ledger: &mut Ledger, kind: PartnerKind, name: &str, tax_code: &str) -> i64 {
    let new = Partner {
        name: name.into(),
        tax_code: tax_code.into(),
        ..Partner::default()
    };
    ledger.save_partner(&user(), kind, None, &new).unwrap().id
}

fn found(cui: u64, vat: bool, cash_vat: bool) -> Value {
    json!({
        "date_generale": { "cui": cui, "denumire": "DENUMIRE ANAF SRL", "nrRegCom": "J12/5/2020",
            "statusRO_e_Factura": true },
        "inregistrare_scop_Tva": { "scpTVA": vat },
        "inregistrare_RTVAI": { "statusTvaIncasare": cash_vat },
        "stare_inactiv": { "statusInactivi": false },
        "adresa_sediu_social": { "sdenumire_Strada": "Str. Lungă", "snumar_Strada": "7",
            "sdenumire_Localitate": "Cluj-Napoca", "scod_JudetAuto": "CJ" }
    })
}

#[test]
fn a_fiscal_code_is_all_that_goes_to_the_register_and_it_fills_only_empty_fields() {
    let mut ledger = books();
    let filled = Partner {
        name: "Furnizorul meu".into(),
        tax_code: "1243".into(),
        address: "Adresa scrisă de mână".into(),
        ..Partner::default()
    };
    let kind = PartnerKind::Supplier;
    let first = ledger
        .save_partner(&user(), kind, None, &filled)
        .unwrap()
        .id;
    let person = partner(&mut ledger, kind, "Persoană", "1800101223344");
    let unknown = partner(&mut ledger, kind, "Necunoscut", "19");
    assert_eq!(register_code("RO", " ro 1243 "), Some(1243));
    for (country, code) in [
        ("DE", "1243"),
        ("RO", "1800101223344"),
        ("RO", ""),
        ("RO", "J12/1"),
    ] {
        assert_eq!(register_code(country, code), None, "{country} {code}");
    }

    let (partners, left) = ledger.partners_to_check(kind, 0, 100).unwrap();
    assert_eq!((partners.len(), left), (3, 3));
    let codes: Vec<u64> = partners.iter().filter_map(|p| p.register_code).collect();
    let web = Web::new(|_| {
        ok(
            json!({ "cod": 200, "message": "SUCCESS", "found": [found(1243, true, true)],
            "notFound": [19] }),
        )
    });
    let answers = register_many(&web, &codes, day("2026-03-10")).unwrap();
    {
        let calls = web.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].url, libreconta_core::spv::REGISTER);
        // Nothing but the codes and the date.
        assert_eq!(
            calls[0].json(),
            json!([{ "cui": 1243, "data": "2026-03-10" }, { "cui": 19, "data": "2026-03-10" }])
        );
    }
    assert!(register_many(&web, &vec![1243; 101], day("2026-03-10")).is_err());

    // Never checked: a company without cash VAT is warned.
    assert!(ledger.unchecked_supplier(first).unwrap().is_some());
    assert!(ledger.unchecked_supplier(person).unwrap().is_none());
    let checked = ledger
        .apply_check(
            &user(),
            kind,
            first,
            1243,
            day("2026-03-10"),
            answers.get(&1243),
        )
        .unwrap();
    assert_eq!(checked.outcome, "verified");
    let saved = ledger.partners(kind).unwrap().remove(0);
    assert_eq!(
        (
            saved.name.as_str(),
            saved.tax_code.as_str(),
            saved.address.as_str()
        ),
        ("Furnizorul meu", "RO1243", "Adresa scrisă de mână")
    );
    assert_eq!(
        (
            saved.county.as_str(),
            saved.city.as_str(),
            saved.trade_register.as_str()
        ),
        ("CJ", "Cluj-Napoca", "J12/5/2020")
    );
    assert!(ledger.unchecked_supplier(first).unwrap().is_none());
    assert_eq!(ledger.trade_options().unwrap().cash_vat_suppliers, [first]);
    let kept = &ledger.partner_checks(kind).unwrap()[0];
    assert_eq!(
        (kept.date, kept.vat, kept.cash_vat),
        (day("2026-03-10"), true, true)
    );
    // Purchases of a supplier with cash VAT start with TVA I.
    assert!(
        ledger
            .partner_defaults(first, day("2026-03-10"))
            .unwrap()
            .cash_vat
    );

    // No longer a VAT payer, and no VAT on collection.
    let changed = register_many(
        &Web::new(|_| ok(json!({ "found": [found(1243, false, false)] }))),
        &[1243],
        day("2026-04-01"),
    )
    .unwrap();
    ledger
        .apply_check(
            &user(),
            kind,
            first,
            1243,
            day("2026-04-01"),
            changed.get(&1243),
        )
        .unwrap();
    assert_eq!(ledger.partners(kind).unwrap()[0].tax_code, "1243");
    assert!(
        ledger
            .trade_options()
            .unwrap()
            .cash_vat_suppliers
            .is_empty()
    );

    let nobody = ledger
        .apply_check(&user(), kind, unknown, 19, day("2026-04-01"), None)
        .unwrap();
    assert_eq!(
        (nobody.outcome, nobody.name.as_str()),
        ("unknown", "Necunoscut")
    );
    // An answer about another code than the partner now has is refused.
    let stale = ledger.apply_check(&user(), kind, first, 19, day("2026-04-01"), None);
    assert!(matches!(stale, Err(Error::Refused(_))));
    // An answer that was not asked for is refused whole.
    let other = Web::new(|_| ok(json!({ "found": [found(27, true, false)] })));
    assert!(register_many(&other, &[1243], day("2026-04-01")).is_err());

    // A company with cash VAT waits for its own payment anyway.
    let fresh = partner(&mut ledger, kind, "Alt furnizor", "27");
    assert!(ledger.unchecked_supplier(fresh).unwrap().is_some());
    let mut options: CompanyOptions = ledger.options().unwrap();
    options.cash_vat = true;
    ledger.save_options(&user(), &options).unwrap();
    assert!(ledger.unchecked_supplier(fresh).unwrap().is_none());
}

const ECB_FILE: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<gesmes:Envelope xmlns:gesmes=\"http://www.gesmes.org/xml/2002-08-01\" \
xmlns=\"http://www.ecb.int/vocabulary/2002-08-01/eurofxref\"><gesmes:subject>Reference rates\
</gesmes:subject><Cube><Cube time=\"2026-01-08\"><Cube currency=\"USD\" rate=\"1.2500\"/>\
<Cube currency=\"JPY\" rate=\"160.00\"/><Cube currency=\"RON\" rate=\"5.0000\"/></Cube>\
<Cube time='2026-01-07'><Cube currency='USD' rate='1.2000'/><Cube currency='RON' rate='5.1000'/>\
</Cube></Cube></gesmes:Envelope>";

#[test]
fn the_second_source_of_rates_is_the_european_central_bank() {
    let rates = parse_ecb(ECB_FILE.as_bytes()).unwrap();
    let said: Vec<String> = rates
        .iter()
        .map(|(c, d, r)| format!("{c} {d} {r}"))
        .collect();
    // Lei for one unit: the euro is the leu rate, another currency is divided into it.
    assert_eq!(
        said,
        [
            "EUR 2026-01-08 5.000000",
            "USD 2026-01-08 4.000000",
            "JPY 2026-01-08 0.031250",
            "EUR 2026-01-07 5.100000",
            "USD 2026-01-07 4.250000",
        ]
    );
    assert!(parse_ecb(b"<html/>").is_err());

    let mut ledger = books();
    let typed: Rate = "5.0500".parse().unwrap();
    ledger
        .save_exchange_rate(&user(), "EUR", day("2026-01-07"), typed)
        .unwrap();
    let plain = Actor {
        admin: false,
        ..user()
    };
    let chosen = RateSettings {
        source: RateSource::Ecb,
        automatic: true,
    };
    assert_eq!(ledger.rate_settings().unwrap(), RateSettings::default());
    assert!(matches!(
        ledger.save_rate_settings(&plain, &chosen),
        Err(Error::AdminOnly)
    ));
    ledger.save_rate_settings(&user(), &chosen).unwrap();
    assert_eq!(ledger.rate_settings().unwrap(), chosen);
    let web = Web::new(|call| {
        assert_eq!(
            call.url,
            "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-hist-90d.xml"
        );
        assert!(call.headers.is_empty() && call.body.is_empty());
        (200, ECB_FILE.to_owned())
    });
    assert_eq!(ledger.fetch_rates(&user(), &web).unwrap(), 4);
    let stored = ledger.exchange_rates(Some("EUR")).unwrap();
    let said: Vec<String> = stored
        .iter()
        .map(|r| format!("{} {} {}", r.date, r.rate, r.source))
        .collect();
    assert_eq!(
        said,
        ["2026-01-08 5.000000 ecb", "2026-01-07 5.050000 typed"]
    );
}

#[test]
fn a_connection_is_set_by_an_admin_and_no_answer_shows_it() {
    let folder = tempfile::tempdir().unwrap();
    let store = OnlineStore::new(folder.path());
    let company = company();
    let typed = Connection {
        address: "https://magazin.exemplu.ro/shop".into(),
        user: "ck_utilizator".into(),
        secret: "cs_secretul".into(),
    };
    let plain = Actor {
        admin: false,
        ..user()
    };
    let refused = store.set(&plain, &company, Service::Woocommerce, &typed);
    assert!(matches!(refused, Err(Error::AdminOnly)));
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let asked = store.set(&careful, &company, Service::Woocommerce, &typed);
    let Err(Error::Confirm(question)) = asked else {
        panic!("turning a service on is a question");
    };
    assert!(question.contains("magazin.exemplu.ro") && !question.contains("secretul"));
    assert!(store.connection(&company, Service::Woocommerce).is_err());
    store
        .set(&user(), &company, Service::Woocommerce, &typed)
        .unwrap();

    let status = store.status(&company).unwrap();
    let woo = status
        .iter()
        .find(|s| s.service == Service::Woocommerce)
        .unwrap();
    assert!(woo.configured);
    assert_eq!(woo.host, "magazin.exemplu.ro");
    let shown = serde_json::to_string(&status).unwrap();
    for hidden in ["ck_utilizator", "cs_secretul", "/shop"] {
        assert!(!shown.contains(hidden), "{hidden}: {shown}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::metadata(folder.path().join("online.json")).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    }

    // An empty secret keeps the stored one for the same host, and never for another.
    let same = Connection {
        secret: String::new(),
        ..typed.clone()
    };
    store
        .set(&careful, &company, Service::Woocommerce, &same)
        .unwrap();
    let kept = store.connection(&company, Service::Woocommerce).unwrap();
    assert_eq!(kept.secret, "cs_secretul");
    let elsewhere = Connection {
        address: "https://alt.exemplu.ro".into(),
        ..same
    };
    assert!(
        store
            .set(&user(), &company, Service::Woocommerce, &elsewhere)
            .is_err()
    );

    for address in [
        "http://magazin.exemplu.ro",
        "https://127.0.0.1",
        "https://localhost/x",
        "https://192.168.1.10/shop",
        "https://169.254.169.254/",
        "https://u:p@magazin.exemplu.ro",
        "https://magazin.exemplu.ro/?cheie=1",
    ] {
        let bad = Connection {
            address: address.into(),
            ..typed.clone()
        };
        let refused = store.set(&user(), &company, Service::Woocommerce, &bad);
        assert!(refused.is_err(), "{address}");
    }

    // The settings belong to the company with that tax code.
    let other = Company {
        tax_code: "1243".into(),
        ..company.clone()
    };
    assert!(store.connection(&other, Service::Woocommerce).is_err());
    assert!(matches!(
        store.remove(&plain, &company, Service::Woocommerce),
        Err(Error::AdminOnly)
    ));
    store
        .remove(&user(), &company, Service::Woocommerce)
        .unwrap();
    assert!(store.connection(&company, Service::Woocommerce).is_err());
}

/// An article with a code, and `quantity` of it in the warehouse at 10 lei.
fn article(ledger: &mut Ledger, code: &str, warehouse: i64, supplier: i64, quantity: &str) -> i64 {
    let new = Item {
        code: code.to_owned(),
        name: format!("Articol {code}"),
        unit: "buc".into(),
        item_type: "01".into(),
        vat: Some("21".parse().unwrap()),
        price: Some("10".parse().unwrap()),
        ..Item::default()
    };
    let id = ledger.save_item(&user(), None, &new).unwrap().id;
    if quantity != "0" {
        let new = stocked(id, "01", warehouse, quantity, "10");
        buy(ledger, supplier, &format!("F-{code}"), "2026-01-10", new);
    }
    id
}

/// Books with two articles for sale: `A-1` with 7.5 pieces and `B-2` with none.
fn trading() -> (Ledger, i64, i64) {
    let mut ledger = books();
    let depot = warehouse(&mut ledger, "Depozit", false);
    let supplier = partner(&mut ledger, PartnerKind::Supplier, "FURNIZOR", "1235");
    let first = article(&mut ledger, "A-1", depot, supplier, "7.5");
    article(&mut ledger, "B-2", depot, supplier, "0");
    (ledger, depot, first)
}

fn shop(address: &str) -> Connection {
    Connection {
        address: address.into(),
        user: "cheie".into(),
        secret: "secret-de-magazin".into(),
    }
}

/// `Basic base64("cheie:secret-de-magazin")`.
const BASIC: &str = "Basic Y2hlaWU6c2VjcmV0LWRlLW1hZ2F6aW4=";

#[test]
fn the_stock_goes_to_each_shop_in_its_own_way() {
    let (ledger, depot, _) = trading();
    let lines = ledger.shop_stock(&[depot]).unwrap();
    let said: Vec<String> = lines
        .iter()
        .map(|l| format!("{} {}", l.code, l.quantity))
        .collect();
    assert_eq!(said, ["A-1 7.500", "B-2 0.000"]);
    let none = ledger.shop_stock(&[depot + 1]).unwrap();
    assert!(none.iter().all(|l| l.quantity.to_string() == "0.000"));

    let woo = Web::new(|call| match call.method {
        Method::Get => ok(json!([{ "id": 11, "sku": "A-1" }, { "id": 12, "sku": "ALT" }])),
        _ => ok(json!({ "update": [{ "id": 11 }] })),
    });
    let connection = shop("https://magazin.exemplu.ro/");
    let report = send_stock(Service::Woocommerce, &connection, &woo, &lines).unwrap();
    assert_eq!((report.updated, report.missing), (1, 1));
    assert_eq!(report.missing_codes, ["B-2"]);
    {
        let calls = woo.calls();
        assert_eq!(
            calls[0].url,
            "https://magazin.exemplu.ro/wp-json/wc/v3/products?per_page=100&page=1"
        );
        assert_eq!(calls[0].header("Authorization"), BASIC);
        assert_eq!(
            calls[1].url,
            "https://magazin.exemplu.ro/wp-json/wc/v3/products/batch"
        );
        assert_eq!(
            calls[1].json(),
            json!({ "update": [{ "id": 11, "manage_stock": true, "stock_quantity": 7 }] })
        );
    }

    let presta = Web::new(|call| match () {
        _ if call.url.contains("/api/products?") => ok(
            json!({ "products": [{ "id": 5, "reference": "A-1" }, { "id": "6", "reference": "B-2" }] }),
        ),
        _ if call.url.contains("/api/stock_availables?") => ok(json!({ "stock_availables": [
            { "id": "31", "id_product": "5", "id_product_attribute": "0" },
            { "id": "32", "id_product": "6", "id_product_attribute": "0" }
        ] })),
        _ => (200, "<prestashop/>".to_owned()),
    });
    let report = send_stock(Service::Prestashop, &connection, &presta, &lines).unwrap();
    assert_eq!((report.updated, report.missing), (2, 0));
    {
        let calls = presta.calls();
        assert_eq!(calls[2].method, Method::Patch);
        assert_eq!(
            calls[2].url,
            "https://magazin.exemplu.ro/api/stock_availables/31"
        );
        assert!(
            calls[2].body.contains("<id>31</id>")
                && calls[2].body.contains("<quantity>7</quantity>")
        );
        // The key is the user of the request, with no password.
        assert_eq!(
            calls[0].header("Authorization"),
            "Basic c2VjcmV0LWRlLW1hZ2F6aW46"
        );
    }

    let merchant = Web::new(|_| {
        ok(
            json!({ "data": [{ "sku": "A-1", "success": true }, { "sku": "B-2", "success": false }] }),
        )
    });
    let report = send_stock(Service::Merchantpro, &connection, &merchant, &lines).unwrap();
    assert_eq!((report.updated, report.missing), (1, 1));
    {
        let calls = merchant.calls();
        assert_eq!(calls[0].method, Method::Patch);
        assert_eq!(
            calls[0].url,
            "https://magazin.exemplu.ro/api/v2/inventory/stock/batch"
        );
        assert_eq!(
            calls[0].json(),
            json!({ "data": [{ "sku": "A-1", "stock": 7 }, { "sku": "B-2", "stock": 0 }] })
        );
    }

    let emag = Web::new(|call| match () {
        _ if call.url.ends_with("/product_offer/read") => {
            ok(json!({ "isError": false, "results": [{ "id": 900, "part_number": "A-1" }] }))
        }
        _ => ok(json!({ "isError": false, "results": [] })),
    });
    let report = send_stock(Service::Emag, &connection, &emag, &lines).unwrap();
    assert_eq!((report.updated, report.missing), (1, 1));
    {
        let calls = emag.calls();
        assert_eq!(
            calls[1].url,
            "https://marketplace-api.emag.ro/api-3/offer_stock/900"
        );
        assert_eq!(
            calls[1].json(),
            json!({ "data": { "stock": [{ "warehouse_id": 1, "value": 7 }] } })
        );
    }

    let xml = stock_xml(&company(), day("2026-02-01"), &lines);
    assert!(xml.contains("<Cod>A-1</Cod>") && xml.contains("<Cantitate>7.500</Cantitate>"));
    let address = shop("https://magazin.exemplu.ro/stoc?token=t");
    let taker = Web::new(|_| (200, String::new()));
    upload_stock_xml(&address, &taker, xml.clone()).unwrap();
    assert_eq!(taker.calls()[0].body, xml);
    assert_eq!(taker.calls()[0].header("Content-Type"), "application/xml");

    // A refusal names the status, never the key or the address.
    for status in [301, 401, 500] {
        let refusing = Web::new(move |_| (status, "cs secret-de-magazin".to_owned()));
        for service in [Service::Woocommerce, Service::Emag] {
            let error = send_stock(service, &connection, &refusing, &lines)
                .unwrap_err()
                .to_string();
            assert!(error.contains(&status.to_string()), "{error}");
            assert!(
                !error.contains("secret") && !error.contains("magazin.exemplu"),
                "{error}"
            );
        }
    }
}

fn woo_order(id: u32, company: &str, total: &str) -> Value {
    json!({
        "id": id, "status": "processing", "currency": "RON", "date_created": "2026-02-03T10:00:00",
        "total": total,
        "billing": { "first_name": "Ion", "last_name": "Popescu", "company": company,
            "address_1": "Str. B 2", "city": "Turda", "state": "CJ", "country": "RO",
            "email": "ion@exemplu.ro", "phone": "0700000000" },
        "line_items": [{ "sku": "A-1", "name": "Articol A-1", "quantity": 2, "total": "20.00",
            "total_tax": "4.20" }],
        "shipping_lines": [{ "method_title": "Curier", "total": "10.00", "total_tax": "2.10" }],
        "fee_lines": [], "refunds": []
    })
}

#[test]
fn the_orders_of_a_shop_become_draft_sales_once() {
    let (mut ledger, depot, goods) = trading();
    let web = Web::new(|_| {
        ok(json!([
            woo_order(727, "", "36.30"),
            woo_order(728, "FIRMA SRL", "40.00")
        ]))
    });
    let connection = shop("https://magazin.exemplu.ro");
    let (from, to) = (day("2026-02-01"), day("2026-02-28"));
    let orders = fetch_orders(Service::Woocommerce, &connection, &web, from, to).unwrap();
    assert!(web.calls()[0].url.starts_with(
        "https://magazin.exemplu.ro/wp-json/wc/v3/orders?status=processing%2Ccompleted\
         &after=2026-02-01T00%3A00%3A00&before=2026-02-28T23%3A59%3A59"
    ));
    let wanted = ShopImport {
        warehouse: Some(depot),
        ..ShopImport::default()
    };
    let company = company();
    let report = ledger
        .import_shop_orders(&user(), &company, Service::Woocommerce, &orders, &wanted)
        .unwrap();
    assert!(report.batch.is_some());
    let said: Vec<&str> = report.rows.iter().map(|r| r.message.as_str()).collect();
    assert!(said[0].starts_with("Ieșire WC727, nevalidată."), "{said:?}");
    // The shop says another total than the lines make.
    assert!(
        said[1].contains("Totalul din magazin este 40.00, iar al documentului 36.30"),
        "{said:?}"
    );

    let sales = ledger
        .documents(Direction::Out, &Default::default())
        .unwrap();
    assert_eq!(sales.len(), 2);
    let first = sales.iter().find(|d| d.header.number == "WC727").unwrap();
    assert_eq!(
        (first.partner_name.as_str(), first.total, first.validated),
        ("Ion Popescu", lei("36.30"), false)
    );
    let lines = ledger.lines(first.id).unwrap();
    assert_eq!(
        (
            lines[0].item,
            lines[0].warehouse,
            lines[0].value,
            lines[0].vat
        ),
        (Some(goods), Some(depot), lei("20"), lei("4.20"))
    );
    // Delivery has no article, so it is a free line on 704.
    assert_eq!((lines[1].item, lines[1].account.as_str()), (None, "704"));
    assert!(sales.iter().any(|d| d.partner_name == "FIRMA SRL"));

    // Again: nothing new.
    let again = ledger
        .import_shop_orders(&user(), &company, Service::Woocommerce, &orders, &wanted)
        .unwrap();
    assert!(again.batch.is_none());
    assert!(
        again
            .rows
            .iter()
            .all(|r| r.message == "Comanda a fost preluată deja.")
    );
    // The same numbers of another shop are other orders, numbered here by the program.
    let own = ShopImport {
        warehouse: Some(depot),
        own_numbers: true,
        ..ShopImport::default()
    };
    let other = ledger
        .import_shop_orders(&user(), &company, Service::Merchantpro, &orders[..1], &own)
        .unwrap();
    assert!(
        other.rows[0].message.starts_with("Ieșire "),
        "{:?}",
        other.rows
    );
    assert!(!other.rows[0].message.contains("MP727"));
    // A draft that was deleted can be fetched again.
    let id = first.id;
    ledger.delete_document(&user(), id).unwrap();
    let back = ledger
        .import_shop_orders(&user(), &company, Service::Woocommerce, &orders, &wanted)
        .unwrap();
    assert!(
        back.rows[0].message.starts_with("Ieșire WC727"),
        "{:?}",
        back.rows
    );
    assert_eq!(
        ledger
            .documents(Direction::Out, &Default::default())
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn the_orders_of_the_other_shops_are_read_with_their_own_fields() {
    let connection = shop("https://magazin.exemplu.ro");
    let (from, to) = (day("2026-01-01"), day("2026-03-15"));

    let presta = Web::new(|call| match () {
        _ if call.url.contains("/api/orders?") => ok(json!({ "orders": [{
            "id": 9, "date_add": "2026-02-03 10:00:00", "id_address_invoice": "4",
            "id_currency": "1", "current_state": "2", "total_paid_tax_incl": "36.300000",
            "total_shipping_tax_excl": "10.000000", "total_shipping_tax_incl": "12.100000",
            "total_discounts_tax_excl": "0.000000", "total_discounts_tax_incl": "0.000000",
            "associations": { "order_rows": [{ "product_reference": "A-1", "product_name": "A",
                "product_quantity": "2", "unit_price_tax_excl": "10.000000",
                "unit_price_tax_incl": "12.100000" }] }
        }, { "id": 10, "current_state": "6" }] })),
        _ if call.url.contains("/api/addresses/4?") => ok(json!({ "address": {
            "company": "FIRMA SRL", "vat_number": "RO1243", "address1": "Str. C 3",
            "city": "Cluj-Napoca", "id_country": "36" } })),
        _ if call.url.contains("/api/currencies/1?") => {
            ok(json!({ "currency": { "iso_code": "RON" } }))
        }
        _ => ok(json!({ "country": { "iso_code": "RO" } })),
    });
    let orders = fetch_orders(Service::Prestashop, &connection, &presta, from, to).unwrap();
    assert_eq!(orders.len(), 1);
    let order = &orders[0];
    assert_eq!(
        (
            order.buyer.name.as_str(),
            order.buyer.tax_code.as_str(),
            order.buyer.country.as_str()
        ),
        ("FIRMA SRL", "RO1243", "RO")
    );
    let said: Vec<(String, String, String)> = order
        .lines
        .iter()
        .map(|l| (l.name.clone(), l.value.to_string(), l.vat.to_string()))
        .collect();
    assert_eq!(
        said,
        [
            ("A".into(), "20.00".into(), "4.20".into()),
            ("Transport".into(), "10.00".into(), "2.10".into())
        ]
    );

    let merchant = Web::new(|_| {
        ok(json!({ "data": [{
            "id": "10627142", "date_created": "2026-02-05T08:00:00+02:00", "currency": "RON",
            "shipping_status": "awaiting", "billing_type": "company",
            "billing_company_name": "FIRMA SRL", "billing_company_vat": "RO1243",
            "shipping_amount": 12.1, "shipping_tax_percent": 21, "total_amount": 36.3,
            "line_items": [{ "item_type": "product", "product_sku": "A-1", "product_name": "A",
                "quantity": 2, "line_subtotal_net": 20.0, "line_tax_amount": 4.2,
                "product_tax_percent": "21" }],
            "invoices": [{ "prefix": "MGZ", "number": "0004", "cancelled": false,
                "date": "2026-02-06 09:00:00" }]
        }, { "id": "1", "date_created": "2025-12-01T00:00:00+02:00" }] }))
    });
    let orders = fetch_orders(Service::Merchantpro, &connection, &merchant, from, to).unwrap();
    assert_eq!(orders.len(), 1);
    assert_eq!(
        (
            orders[0].invoice.as_str(),
            orders[0].date,
            orders[0].lines.len()
        ),
        ("MGZ0004", day("2026-02-06"), 2)
    );
    assert_eq!(orders[0].lines[1].value, lei("10"));

    // eMAG takes at most a month at a time.
    let emag = Web::new(|call| {
        let asked = call.json();
        assert_eq!(asked["status"], 4);
        let results = if asked["createdAfter"] == "2026-01-29 00:00:00" {
            json!([{ "id": 939393, "status": 4, "date": "2026-02-03 10:00:00",
                "shipping_tax": "12.10",
                "customer": { "legal_entity": 1, "company": "FIRMA SRL", "code": "1243",
                    "is_vat_payer": 1, "billing_country": "Romania", "billing_suburb": "Cluj",
                    "billing_city": "Turda", "billing_street": "Str. D 4" },
                "products": [
                    { "status": 1, "part_number": "A-1", "name": "A", "quantity": 2,
                      "sale_price": "10.0000", "vat": "0.2100", "currency": "RON" },
                    { "status": 0, "part_number": "B-2", "quantity": 1, "sale_price": "5" }
                ],
                "vouchers": [{ "sale_price": "-5.00", "sale_price_vat": "-1.05", "vat": "0.21",
                    "voucher_name": "cadou" }] }])
        } else {
            json!([])
        };
        ok(json!({ "isError": false, "messages": [], "results": results }))
    });
    let orders = fetch_orders(Service::Emag, &connection, &emag, from, to).unwrap();
    let windows: Vec<String> = emag
        .calls()
        .iter()
        .map(|c| c.json()["createdAfter"].as_str().unwrap()[..10].to_owned())
        .collect();
    assert_eq!(windows, ["2026-01-01", "2026-01-29", "2026-02-26"]);
    assert_eq!(orders.len(), 1);
    assert_eq!(orders[0].buyer.tax_code, "RO1243");
    let said: Vec<(String, String, String, String)> = orders[0]
        .lines
        .iter()
        .map(|l| {
            let quantity = l.quantity.to_string();
            (
                l.name.clone(),
                quantity,
                l.value.to_string(),
                l.vat.to_string(),
            )
        })
        .collect();
    assert_eq!(
        said,
        [
            ("A".into(), "2.000".into(), "20.00".into(), "4.20".into()),
            (
                "Voucher cadou".into(),
                "-1.000".into(),
                "-5.00".into(),
                "-1.05".into()
            ),
            (
                "Transport".into(),
                "1.000".into(),
                "10.00".into(),
                "2.10".into()
            ),
        ]
    );
    let wrong = Web::new(|_| ok(json!({ "isError": true, "messages": ["secret-de-magazin"] })));
    let error = fetch_orders(Service::Emag, &connection, &wrong, from, to)
        .unwrap_err()
        .to_string();
    assert!(error.contains("IP") && !error.contains("secret"), "{error}");
    assert!(fetch_orders(Service::Emag, &connection, &emag, to, from).is_err());
}

/// A validated sale of 121 lei to a customer with contact data.
fn sale(ledger: &mut Ledger, number: &str) -> (i64, i64) {
    let buyer = Partner {
        name: "Client Unu".into(),
        tax_code: "1243".into(),
        email: "client@exemplu.ro".into(),
        phone: "0700000000".into(),
        ..Partner::default()
    };
    let kind = PartnerKind::Customer;
    let to = ledger.save_partner(&user(), kind, None, &buyer).unwrap().id;
    let new = NewLine {
        name: "Serviciu".into(),
        rate: Some("21".parse().unwrap()),
        quantity: "1".parse().unwrap(),
        price: "100".parse().unwrap(),
        account: Some("704".parse().unwrap()),
        ..NewLine::default()
    };
    let id = validated(
        ledger,
        &header(Direction::Out, number, to, "2026-03-10"),
        &[new],
    );
    (id, to)
}

#[test]
fn a_payment_link_is_signed_kept_and_printed_while_it_is_current() {
    let key = Connection {
        user: "testaccount".into(),
        secret: "00112233445566778899AABBCCDDEEFF".into(),
        ..Connection::default()
    };
    let time = |text: &str| NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S").unwrap();
    let order = EuPlatescOrder {
        amount: lei("121"),
        currency: "RON",
        invoice: "F-7",
        description: "Factura F-7 din 10.03.2026 - EXEMPLU SRL",
        time: time("2026-03-10 12:00:00"),
        nonce: "0123456789abcdef0123456789abcdef",
    };
    let url = euplatesc_url(&key, &order).unwrap();
    assert!(url.starts_with(
        "https://secure.euplatesc.ro/tdsprocess/tranzactd.php?amount=121.00&curr=RON&invoice_id=F-7&"
    ));
    // Computed apart, with the PHP algorithm of the documents.
    assert!(
        url.ends_with("&fp_hash=019FA745FF47C82BE8FCCDB429FE7924"),
        "{url}"
    );
    assert!(!url.contains("00112233445566778899"));

    let mut ledger = books();
    let company = company();
    let (id, _) = sale(&mut ledger, "F-7");
    let now = time("2026-03-10 12:00:00");
    let offline = Web::new(|_| panic!("euPlătesc is not called"));
    let link = ledger
        .make_payment_link(
            &user(),
            &company,
            Service::Euplatesc,
            &key,
            &offline,
            id,
            now,
            order.nonce,
        )
        .unwrap();
    assert!(link.current && link.url.contains("amount=121.00"));
    assert_eq!(
        ledger.print_invoice(&company, id).unwrap().payment_link,
        Some(link.url.clone())
    );

    let netopia = Connection {
        address: "https://firma.exemplu.ro/plata".into(),
        user: "XXXX-YYYY".into(),
        secret: "cheie-api".into(),
    };
    let web = Web::new(|_| {
        ok(
            json!({ "payment": { "paymentURL": "https://secure.netopia-payments.com/ui/card?p=1", "status": 1 } }),
        )
    });
    let careful = Actor {
        confirmed: false,
        ..user()
    };
    let asked = ledger.make_payment_link(
        &careful,
        &company,
        Service::Netopia,
        &netopia,
        &web,
        id,
        now,
        order.nonce,
    );
    assert!(matches!(asked, Err(Error::Confirm(q)) if q.contains("e-mailul")));
    assert!(web.calls().is_empty(), "nothing is sent before the answer");
    let link = ledger
        .make_payment_link(
            &user(),
            &company,
            Service::Netopia,
            &netopia,
            &web,
            id,
            now,
            order.nonce,
        )
        .unwrap();
    assert_eq!(link.url, "https://secure.netopia-payments.com/ui/card?p=1");
    {
        let calls = web.calls();
        assert_eq!(
            calls[0].url,
            "https://secure.mobilpay.ro/pay/payment/card/start"
        );
        assert_eq!(calls[0].header("Authorization"), "cheie-api");
        let sent = calls[0].json();
        assert_eq!(sent["order"]["amount"], 121.0);
        assert_eq!(sent["order"]["posSignature"], "XXXX-YYYY");
        assert_eq!(sent["order"]["billing"]["email"], "client@exemplu.ro");
        assert_eq!(
            sent["config"]["notifyUrl"],
            "https://firma.exemplu.ro/plata"
        );
    }
    let refusing = Web::new(|_| ok(json!({ "payment": { "paymentURL": "javascript:alert(1)" } })));
    let refused = ledger.make_payment_link(
        &user(),
        &company,
        Service::Netopia,
        &netopia,
        &refusing,
        id,
        now,
        order.nonce,
    );
    assert!(refused.is_err());

    // A part is paid: the link asks too much, so it is not printed.
    ledger
        .pay(&user(), id, &common::payment("2026-03-11", "5311", "21"))
        .unwrap();
    assert!(!ledger.payment_link(id).unwrap().unwrap().current);
    assert_eq!(
        ledger.print_invoice(&company, id).unwrap().payment_link,
        None
    );
    ledger.delete_payment_link(&user(), id).unwrap();
    assert!(ledger.payment_link(id).unwrap().is_none());
}

#[test]
fn a_payment_link_of_a_currency_sale_asks_its_currency() {
    let key = Connection {
        user: "testaccount".into(),
        secret: "00112233445566778899AABBCCDDEEFF".into(),
        ..Connection::default()
    };
    let mut ledger = books();
    let to = partner(&mut ledger, PartnerKind::Customer, "Kunde AG", "");
    let new = FxHeader {
        header: header(Direction::Out, "V-1", to, "2026-03-10"),
        currency: "EUR".into(),
        rate: Some("5".parse().unwrap()),
        reception_rate: None,
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    };
    let id = ledger.save_fx_document(&user(), None, &new).unwrap().id;
    let goods = NewFxLine {
        line: NewLine {
            name: "Serviciu".into(),
            rate: Some("21".parse().unwrap()),
            quantity: "2".parse().unwrap(),
            price: "10".parse().unwrap(),
            account: Some("704".parse().unwrap()),
            ..NewLine::default()
        },
        ..NewFxLine::default()
    };
    ledger.save_fx_line(&user(), id, None, &goods).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    let offline = Web::new(|_| panic!("euPlătesc is not called"));
    let now = NaiveDateTime::parse_from_str("2026-03-10 12:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
    let link = ledger
        .make_payment_link(
            &user(),
            &company(),
            Service::Euplatesc,
            &key,
            &offline,
            id,
            now,
            "0123456789abcdef0123456789abcdef",
        )
        .unwrap();
    assert!(link.current);
    assert!(link.url.contains("amount=24.20&curr=EUR&"), "{}", link.url);
}

#[test]
fn courier_payouts_and_receipt_files_are_statements() {
    let mut ledger = books();
    let (id, to) = sale(&mut ledger, "115");
    let connection = shop("https://exemplu.ro");
    let web = Web::new(|call| {
        assert_eq!(call.url, "https://api.dpd.ro/v1/payments");
        let asked = call.json();
        assert_eq!(asked["fromDate"], "2026-03-01T00:00:00+0200");
        assert_eq!(
            (&asked["includeDetails"], &asked["password"]),
            (&json!(true), &json!("secret-de-magazin"))
        );
        ok(json!({ "payouts": [
            { "date": "2026-03-12", "docId": 55, "currency": "RON", "amount": 121.0, "details": [
                { "shipmentId": "80001", "recipient": "CLIENT UNU", "ref1": "factura 115", "amount": 121.0 }
            ] },
            { "date": "2026-03-12", "docId": 56, "currency": "EUR", "amount": 5.0 }
        ] }))
    });
    let account = "5121".parse().unwrap();
    let (from, until) = (day("2026-03-01"), day("2026-03-31"));
    let statement = ledger
        .dpd_preview(&account, &connection, &web, from, until)
        .unwrap();
    assert_eq!(statement.file.format, "DPD");
    assert_eq!(statement.proposals.len(), 1);
    let first = &statement.proposals[0];
    assert!(first.transaction.incoming);
    assert_eq!(first.partner.as_ref().map(|p| p.id), Some(to));
    assert_eq!(first.documents[0].document, id);
    for answer in [
        ok(json!({ "error": { "message": "secret-de-magazin" } })),
        (401, "secret-de-magazin".to_owned()),
    ] {
        let web = Web::new(move |_| answer.clone());
        let error = ledger
            .dpd_preview(&account, &connection, &web, from, until)
            .unwrap_err()
            .to_string();
        assert!(!error.contains("secret"), "{error}");
    }

    let xml = "<Incasari><Linie><Data>12.03.2026</Data><Numar>R7</Numar><Suma>121.00</Suma>\
        <Cont>5121</Cont><Explicatie>virament</Explicatie><FacturaNumar>115</FacturaNumar>\
        <CodFiscal>1243</CodFiscal></Linie><Linie><Data>12.03.2026</Data><Numar>R8</Numar>\
        <Suma>5</Suma><Cont>5311</Cont></Linie></Incasari>";
    let statement = ledger
        .preview_statement(&account, "I_1.xml", xml.as_bytes(), &Default::default())
        .unwrap();
    assert_eq!(statement.file.format, "XML încasări");
    // The line of the cash register is not one of this account.
    assert_eq!(statement.proposals.len(), 1);
    let line = &statement.proposals[0];
    assert!(line.transaction.incoming);
    assert_eq!(line.documents[0].document, id);
    assert_eq!(line.transaction.reference, "R7");
}
