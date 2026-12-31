//! Parity rows that were still open: each test names the behaviour it proves.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Mutex;

use common::{books, day, entries, header, lei, line, post, sym, user};
use libreconta_core::Error;
use libreconta_core::account::Account;
use libreconta_core::document::{Direction, DocumentFilter};
use libreconta_core::fx::{FxHeader, NewFxLine};
use libreconta_core::import::{ImportKind, ImportOptions, ImportReport, Outcome};
use libreconta_core::import_file::read;
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::options::AutoAccounts;
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::spv::{Http, Request, Response};
use libreconta_core::vies;

fn analytic(ledger: &mut Ledger, symbol: &str) {
    let parent = symbol.rsplit_once('.').unwrap().0;
    let parent = ledger.account(&sym(parent)).unwrap();
    let account = Account {
        symbol: sym(symbol),
        ..parent
    };
    ledger.add_account(&user(), &account).unwrap();
}

/// Ends the current month with its VAT and result steps.
fn close(ledger: &mut Ledger) {
    ledger.close_vat(&user(), false).unwrap();
    ledger.close_result(&user()).unwrap();
    ledger.close_month(&user()).unwrap();
}

#[test]
fn the_profit_tax_takes_the_accounts_of_conturi_automate() {
    let mut ledger = books();
    for symbol in ["628.1", "6582.1", "691.1", "4411.1"] {
        analytic(&mut ledger, symbol);
    }
    let chosen = AutoAccounts {
        protocol: "628.1".into(),
        donations: "6582.1".into(),
        profit_tax: "691.1".into(),
        profit_tax_payable: "4411.1".into(),
        ..AutoAccounts::default()
    };
    ledger.save_auto_accounts(&user(), &chosen).unwrap();
    post(&mut ledger, "2026-01-10", "1", "4111", "707", "100000");
    post(&mut ledger, "2026-01-11", "2", "628.1", "401", "5000");
    post(&mut ledger, "2026-01-12", "3", "6582.1", "5121", "1000");
    // The usual accounts count as ordinary expenses now.
    post(&mut ledger, "2026-01-13", "4", "6231", "401", "700");
    close(&mut ledger);
    close(&mut ledger);

    let statement = ledger.tax_statement().unwrap();
    let excluded = |account: &str| {
        let row = statement.rows.iter().find(|r| r.account == account);
        row.unwrap().excluded
    };
    // 2% of 100 000 - 6 700 + 5 000 = 1 966, so the rest of 5 000 is not deductible.
    assert_eq!(statement.protocol_limit, lei("1966"));
    assert_eq!(excluded("628.1"), lei("3034"));
    assert_eq!(excluded("6231"), lei("0"));
    assert!(statement.sponsorship > lei("0"));

    let made = ledger.close_tax(&user()).unwrap();
    assert_eq!(made[0].debit, sym("691.1"));
    assert_eq!(made[0].credit, sym("4411.1"));
    assert!(
        entries(&ledger)
            .iter()
            .any(|e| e.starts_with("691.1=4411.1 "))
    );
    // Declaration 100 of the quarter reads the same account.
    let declared = ledger.declaration_100("2026-03".parse().unwrap()).unwrap();
    let profit = declared.rows.iter().find(|r| r.code == 103).unwrap();
    assert_eq!(profit.due_amount, made[0].amount);
    assert!(statement.to == day("2026-03-31"));
}

fn import_sales(ledger: &mut Ledger, csv: &str, mapping: &[(&str, &str)]) -> ImportReport {
    let options = ImportOptions {
        company_tax_code: "1235".into(),
        mapping: mapping
            .iter()
            .map(|(column, tag)| ((*column).to_owned(), (*tag).to_owned()))
            .collect(),
        ..ImportOptions::default()
    };
    let data = read("export.csv", csv.as_bytes()).unwrap();
    ledger
        .import(&user(), ImportKind::Invoices, "export.csv", &data, &options)
        .unwrap()
}

/// Number, client, value, VAT and total of each sale.
fn sales(ledger: &Ledger) -> Vec<(String, String, String, String, String)> {
    let mut found: Vec<_> = ledger
        .documents(Direction::Out, &DocumentFilter::default())
        .unwrap()
        .into_iter()
        .map(|d| {
            (
                d.header.number.clone(),
                d.partner_name.clone(),
                d.value.to_string(),
                d.vat.to_string(),
                d.total.to_string(),
            )
        })
        .collect();
    found.sort();
    found
}

fn row(number: &str, client: &str, amounts: [&str; 3]) -> (String, String, String, String, String) {
    let [value, vat, total] = amounts.map(str::to_owned);
    (number.to_owned(), client.to_owned(), value, vat, total)
}

/// The columns of an order export as Shopify describes them; the values are made up.
const SHOPIFY: &str = "Name,Email,Financial Status,Currency,Subtotal,Shipping,Taxes,Total,\
Discount Amount,Created at,Lineitem quantity,Lineitem name,Lineitem price,Lineitem sku,\
Lineitem taxable,Lineitem discount,Billing Name,Billing Company,Billing City,Billing Province,\
Billing Country,Cancelled at,Tax 1 Name,Tax 1 Value,Tax 2 Name,Tax 2 Value
#1001,a@example.ro,paid,RON,180.00,20.00,42.00,242.00,20.00,2026-03-05 14:12:33 +0200,2,Cana,75.00,CAN,true,0.00,Ana Pop,,Cluj-Napoca,CJ,RO,,RO TVA 21%,42.00,,
#1001,,,,,,,,,,1,Lingura,50.00,LIN,true,0.00,,,,,,,,,,
#1002,b@example.ro,paid,RON,121.00,0.00,21.00,121.00,0.00,2026-03-06 09:00:00 +0200,1,Vaza,121.00,VAZ,true,0.00,Ion Rus,Rus SRL,Iasi,IS,RO,,TVA 21%,21.00,,
#1003,c@example.ro,paid,RON,10.00,0.00,2.10,12.10,0.00,2026-03-07 09:00:00 +0200,1,Anulat,10.00,X,true,0.00,Dan Ion,,Arad,AR,RO,2026-03-07 10:00:00 +0200,TVA 21%,2.10,,
#1004,d@example.ro,paid,RON,200.00,0.00,32.00,232.00,0.00,2026-03-08 09:00:00 +0200,1,Carte,100.00,C,true,0.00,Ema Dan,,Arad,AR,RO,,TVA 21%,21.00,TVA 11%,11.00
#1004,,,,,,,,,,1,Paine,100.00,P,true,0.00,,,,,,,,,,
";

#[test]
fn a_shopify_order_export_becomes_draft_sales() {
    let mut ledger = books();
    let report = import_sales(&mut ledger, SHOPIFY, &[]);
    let outcomes: Vec<_> = report.rows.iter().map(|r| r.outcome).collect();
    assert_eq!(
        outcomes,
        [
            Outcome::Added,
            Outcome::Added,
            Outcome::Skipped,
            Outcome::Failed
        ],
        "{:?}",
        report.rows
    );
    assert!(report.rows[3].message.contains("mai multe taxe"));
    // 1001: prices without VAT, a discount of 20 shared by the lines, shipping taxed.
    // 1002: the price includes the VAT.
    assert_eq!(
        sales(&ledger),
        [
            row("SH1001", "Ana Pop", ["200.00", "42.00", "242.00"]),
            row("SH1002", "Rus SRL", ["100.00", "21.00", "121.00"]),
        ]
    );
    // Nothing is booked, and a second import of the same file takes nothing.
    assert!(entries(&ledger).is_empty());
    let again = import_sales(&mut ledger, SHOPIFY, &[]);
    assert_eq!(again.rows[0].outcome, Outcome::Skipped, "{:?}", again.rows);
    assert_eq!(sales(&ledger).len(), 2);
}

#[test]
fn the_columns_of_a_sales_table_are_matched_by_hand() {
    let mut ledger = books();
    let csv = "Ride;When;Passenger;Fare;Note\n\
        R-7;05.03.2026 14:30;Maria Ionescu;60,50;x\n\
        R-8;2026-03-06 08:00:00;Vlad Matei;121;y\n";
    // What the screen proposes for a file that names nothing as the program does.
    let unmatched = [("Ride", ""), ("When", ""), ("Passenger", ""), ("Fare", "")];
    let report = import_sales(&mut ledger, csv, &unmatched);
    assert_eq!(report.rows[0].outcome, Outcome::Failed);
    let mapping = [
        ("Ride", "facturanumar"),
        ("When", "facturadata"),
        ("Passenger", "clientnume"),
        ("Fare", "total"),
        ("Note", "descriere"),
    ];
    let report = import_sales(&mut ledger, csv, &mapping);
    assert!(
        report.rows.iter().all(|r| r.outcome == Outcome::Added),
        "{:?}",
        report.rows
    );
    assert_eq!(
        sales(&ledger),
        [
            row("R-7", "Maria Ionescu", ["50.00", "10.50", "60.50"]),
            row("R-8", "Vlad Matei", ["100.00", "21.00", "121.00"]),
        ]
    );
}

/// A service that keeps what it was sent and gives one answer.
struct Service {
    sent: Mutex<Vec<(String, String)>>,
    answer: (u16, &'static str),
}

impl Service {
    fn answering(status: u16, body: &'static str) -> Self {
        Service {
            sent: Mutex::default(),
            answer: (status, body),
        }
    }
}

impl Http for Service {
    fn send(&self, request: Request) -> libreconta_core::Result<Response> {
        let body = String::from_utf8(request.body).unwrap();
        self.sent.lock().unwrap().push((request.url, body));
        Ok(Response {
            status: self.answer.0,
            body: self.answer.1.as_bytes().to_vec(),
        })
    }
}

#[test]
fn vies_is_asked_by_country_and_number_and_only_when_an_admin_turned_it_on() {
    let valid = Service::answering(
        200,
        r#"{"countryCode":"EL","vatNumber":"123456789","requestDate":"2026-12-27T10:00:00Z",
            "valid":true,"requestIdentifier":"WAPIAAAA","name":"EXEMPLU AE","address":"---"}"#,
    );
    let answer = vies::check(&valid, "gr", "EL 123.456.789", Some("1235")).unwrap();
    assert!(answer.valid);
    assert_eq!(
        (answer.name.as_str(), answer.address.as_str()),
        ("EXEMPLU AE", "")
    );
    assert_eq!(answer.consultation, "WAPIAAAA");
    let sent = valid.sent.lock().unwrap();
    assert!(sent[0].0.ends_with("/vies/rest-api/check-vat-number"));
    let asked: serde_json::Value = serde_json::from_str(&sent[0].1).unwrap();
    assert_eq!(asked["countryCode"], "EL");
    assert_eq!(asked["vatNumber"], "123456789");
    assert_eq!(asked["requesterNumber"], "1235");
    drop(sent);

    // A member state that does not answer is not a number that is wrong.
    let busy = Service::answering(
        200,
        r#"{"actionSucceed":false,"errorWrappers":[{"error":"MS_UNAVAILABLE"}]}"#,
    );
    let refused = vies::check(&busy, "DE", "123456789", None).unwrap_err();
    assert!(refused.to_string().contains("MS_UNAVAILABLE"), "{refused}");
    assert!(!busy.sent.lock().unwrap()[0].1.contains("requester"));
    // Nothing leaves for a country outside VIES or an empty number.
    let unused = Service::answering(200, "{}");
    assert!(vies::check(&unused, "US", "1", None).is_err());
    assert!(vies::check(&unused, "DE", "DE", None).is_err());
    assert!(vies::check(&unused, "RO", "1960101410019", None).is_err());
    assert!(unused.sent.lock().unwrap().is_empty());

    let mut ledger = books();
    assert!(!ledger.vies_enabled().unwrap());
    let other = Actor {
        admin: false,
        ..user()
    };
    assert!(matches!(
        ledger.set_vies(&other, true),
        Err(Error::AdminOnly)
    ));
    let unsure = Actor {
        confirmed: false,
        ..user()
    };
    assert!(matches!(
        ledger.set_vies(&unsure, true),
        Err(Error::Confirm(_))
    ));
    assert!(!ledger.vies_enabled().unwrap());
    ledger.set_vies(&user(), true).unwrap();
    assert!(ledger.vies_enabled().unwrap());
}

#[test]
fn vat_paid_at_customs_is_owed_to_the_creditors_of_conturi_automate() {
    let mut ledger = books();
    analytic(&mut ledger, "462.1");
    let chosen = AutoAccounts {
        other_creditors: "462.1".into(),
        ..AutoAccounts::default()
    };
    ledger.save_auto_accounts(&user(), &chosen).unwrap();
    let abroad = Partner {
        name: "SWISS AG".into(),
        country: "CH".into(),
        ..Partner::default()
    };
    let supplier = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &abroad)
        .unwrap()
        .id;
    let head = FxHeader {
        header: header(Direction::In, "IMP1", supplier, "2026-01-13"),
        currency: "EUR".into(),
        rate: Some("5".parse().unwrap()),
        reception_rate: None,
        duty_account: None,
        commission_account: None,
        excise_account: None,
        vat_account: None,
    };
    let id = ledger.save_fx_document(&user(), None, &head).unwrap().id;
    let goods = NewFxLine {
        line: line("10", "20", "371"),
        ..NewFxLine::default()
    };
    ledger.save_fx_line(&user(), id, None, &goods).unwrap();
    ledger.validate_documents(&user(), &[id]).unwrap();
    let booked = entries(&ledger);
    assert!(
        booked.contains(&"4426=462.1 210.00".to_owned()),
        "{booked:?}"
    );
}
