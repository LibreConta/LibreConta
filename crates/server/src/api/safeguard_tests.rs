//! What keeps a user from sending mail at will, from going on once his right is gone, or
//! from reading what is closed to him, and what keeps the automatic sending alive. It uses
//! the helpers of `limits_tests`. The mail server, ANAF and the shop are stand-ins on this
//! computer.
#![allow(clippy::unwrap_used)]

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{Days, Local};
use libreconta_core::company::{Companies, Company};
use libreconta_core::ledger::Actor;
use libreconta_core::mail::{MailAccount, NotSent, Outgoing, Smtp};
use libreconta_core::online_store::{Connection, OnlineStore, Service};
use libreconta_core::shop::StockLine;
use libreconta_core::spv::{Http, OAUTH, Request, Response, SpvStore};
use serde_json::{Value, json};

use super::{Server, Session, line, passed, with_closed_places};
use crate::mail_stand_in::{Behaviour, PASSWORD, StandIn};

/// The most messages with typed addresses that one user may send in a row.
const IN_A_ROW: usize = 100;

/// The most letters of mass sendings that one user may send in an hour.
const IN_SENDINGS: u64 = 500;

/// A mail server for the first company.
async fn mail_server(server: &Server, admin: &Session, behaviour: Behaviour) -> StandIn {
    let stand_in = StandIn::start(behaviour);
    let form = json!({ "server": "127.0.0.1", "address": "firma@exemplu.ro",
        "password": PASSWORD, "port": stand_in.port, "ssl": true });
    let path = "/api/maintenance/0001/mail/test";
    server.done(admin, "POST", path, form).await;
    stand_in
}

/// The books of `limits_tests` with a mail server for the first company.
async fn with_mail() -> (Server, Session, StandIn) {
    let (server, admin) = Server::started().await;
    let stand_in = mail_server(&server, &admin, Behaviour::default()).await;
    (server, admin, stand_in)
}

fn slowly() -> Behaviour {
    Behaviour {
        slow: Duration::from_millis(300),
        ..Behaviour::default()
    }
}

/// A customer with an address and an unpaid invoice.
async fn owing(server: &Server, admin: &Session, at: usize) -> Value {
    let new = json!({ "name": format!("C{at}"), "email": format!("c{at}@exemplu.ro") });
    let id = server.done(admin, "POST", "/customers", new).await["id"].clone();
    let sale = json!({ "direction": "out", "number": format!("S{at}"), "partner": id,
        "date": "2026-01-06" });
    let sale = server.done(admin, "POST", "/documents", sale).await["id"].clone();
    let service = json!({ "name": "Consultanță", "unit": "ORE", "quantity": "1", "price": "100",
        "account": "704" });
    let lines = format!("/documents/{sale}/lines");
    server.done(admin, "POST", &lines, service).await;
    let ids = json!({ "ids": [sale] });
    server
        .done(admin, "POST", "/documents/validation", ids)
        .await;
    id
}

/// Waits until a mass sending has ended, and gives what it says.
async fn ended(server: &Server, who: &Session, job: &Value) -> Value {
    let path = format!("/mail/jobs/{job}");
    for _ in 0..6_000 {
        let progress = server.done(who, "GET", &path, Value::Null).await;
        if progress["finished"] == true {
            return progress;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the sending did not end");
}

fn letter(at: usize) -> Value {
    json!({ "to": format!("necunoscut{at}@exemplu.ro"), "subject": "Cont bancar nou",
        "text": "Plătiți de azi în contul din fișierul atașat.",
        "files": [{ "name": "cont.html", "html": "<h1>Cont nou</h1>" }] })
}

/// The screens that a user can be kept from, all but those that are named.
async fn all_but(server: &Server, admin: &Session, open: &[&str]) -> Vec<String> {
    let known = server.done(admin, "GET", "/api/users", Value::Null).await;
    known["screens"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_owned())
        .filter(|s| !open.contains(&s.as_str()))
        .collect()
}

/* Mail */

/// One clerk with the right to add writes to any address, with any text and page,
/// from the authenticated address of the company, as often as he likes.
#[tokio::test]
async fn one_user_cannot_send_letters_without_end() {
    let (server, admin, stand_in) = with_mail().await;
    let rights = json!({ "add": true, "mail": true });
    let clerk = json!({ "name": "CLERK", "rights": rights });
    let clerk = server.user(&admin, clerk).await;
    let before = stand_in.messages().len();
    let mut last = 0;
    for at in 0..=IN_A_ROW {
        let (status, _) = server
            .asked(&clerk, "POST", "/mail/report", letter(at), true)
            .await;
        last = status;
        if status != 200 {
            break;
        }
    }
    let sent = stand_in.messages().len() - before;
    assert!(
        sent <= IN_A_ROW && last != 200,
        "{sent} letters went out in a row"
    );
}

/// An agent may not use `/mail/report`. The notification of his own invoice takes any
/// page as "the invoice", goes to the address that he typed for his own customer, and can be
/// repeated without end.
#[tokio::test]
async fn an_agent_cannot_mail_one_invoice_without_end() {
    let (server, admin, stand_in) = with_mail().await;
    let record = json!({ "code": "A", "name": "Agent", "id_series": "CJ", "id_number": "123456" });
    server.done(&admin, "POST", "/agents", record).await;
    let agent = json!({ "name": "AGENT", "kind": "agent", "identity": "CJ123456" });
    let agent = server.user(&admin, agent).await;
    let victim = json!({ "name": "Oricine", "email": "necunoscut@exemplu.ro" });
    let victim = server.done(&agent, "POST", "/customers", victim).await["id"].clone();
    let sale = json!({ "direction": "out", "number": "AG1", "partner": victim,
        "date": "2026-01-06" });
    let id = server.done(&agent, "POST", "/documents", sale).await["id"].clone();
    let goods = json!({ "item_type": "01", "item": 1, "warehouse": 1, "name": "", "unit": "",
        "quantity": "1", "price": "1000" });
    let lines = format!("/documents/{id}/lines");
    server.done(&agent, "POST", &lines, goods).await;
    let ids = json!({ "ids": [id] });
    let (status, answer) = server
        .asked(&agent, "POST", "/documents/validation", ids, true)
        .await;
    assert_eq!(status, 200, "{answer}");
    let before = stand_in.messages().len();
    let path = format!("/documents/{id}/mail");
    let mut last = 0;
    for _ in 0..=IN_A_ROW {
        let page = json!({ "html": "<h1>Nu este factura</h1>" });
        last = server.asked(&agent, "POST", &path, page, true).await.0;
        if last != 200 {
            break;
        }
    }
    let sent = stand_in.messages().len() - before;
    assert!(
        (1..=IN_A_ROW).contains(&sent) && last != 200,
        "{sent} letters went out in a row, the last answer was {last}"
    );
}

/// Who may open no screen has nothing to print and nothing to send.
#[tokio::test]
async fn who_may_open_no_screen_sends_no_letter() {
    let (server, admin, stand_in) = with_mail().await;
    let denied = all_but(&server, &admin, &[]).await;
    let rights = json!({ "add": true, "mail": true });
    let user = json!({ "name": "NIMIC", "rights": rights, "denied_screens": denied });
    let nobody = server.user(&admin, user).await;
    let before = stand_in.messages().len();
    let (status, answer) = server
        .asked(&nobody, "POST", "/mail/report", letter(1), true)
        .await;
    assert_eq!(stand_in.messages().len(), before, "{answer}");
    assert_eq!(status, 403, "{answer}");
}

/// Sending is a right of its own, which a new user does not have.
#[tokio::test]
async fn a_user_without_the_right_sends_no_mail() {
    let (server, admin, stand_in) = with_mail().await;
    let rights = json!({ "add": true, "modify": true });
    let clerk = json!({ "name": "CLERK", "rights": rights });
    let clerk = server.user(&admin, clerk).await;
    let before = stand_in.messages().len();
    let state = server.done(&clerk, "GET", "/mail", Value::Null).await;
    assert_eq!(
        (&state["smtp"], &state["report"]),
        (&json!(false), &json!(false))
    );
    let (status, answer) = server
        .asked(&clerk, "POST", "/mail/report", letter(1), true)
        .await;
    assert_eq!(status, 403, "{answer}");
    assert_eq!(stand_in.messages().len(), before);
}

#[tokio::test]
async fn a_mass_mailing_can_be_stopped() {
    let (server, admin) = Server::started().await;
    let stand_in = mail_server(&server, &admin, slowly()).await;
    let mut messages = Vec::new();
    for n in 0..4 {
        let id = owing(&server, &admin, n).await;
        messages.push(json!({ "partner": id }));
    }
    let body = json!({ "to": "2026-03-31", "messages": messages });
    let (status, started) = server
        .asked(&admin, "POST", "/mail/statements/out", body, true)
        .await;
    assert_eq!(status, 200, "{started}");
    let job = format!("/mail/jobs/{}", started["job"]);
    server.done(&admin, "DELETE", &job, Value::Null).await;
    let mut progress = Value::Null;
    for _ in 0..500 {
        progress = server.done(&admin, "GET", &job, Value::Null).await;
        if progress["finished"] == true {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(progress["stopped"], true, "{progress}");
    // The message on its way goes, the others stay.
    assert!(stand_in.messages().len() <= 2, "{progress}");
}

/// The mass sending is for partners with unpaid invoices: a clerk cannot use it to write to
/// strangers that he has just typed.
#[tokio::test]
async fn the_mass_sending_is_no_way_around_the_letters_of_an_hour() {
    let (server, admin) = Server::started().await;
    let stand_in = mail_server(&server, &admin, Behaviour::default()).await;
    let rights = json!({ "add": true, "mail": true });
    let clerk = json!({ "name": "CLERK", "rights": rights });
    let clerk = server.user(&admin, clerk).await;
    let mut messages = Vec::new();
    for at in 0..=IN_A_ROW {
        let stranger = json!({ "name": format!("Necunoscut {at}"),
            "email": format!("necunoscut{at}@exemplu.ro") });
        let id = server.done(&clerk, "POST", "/customers", stranger).await["id"].clone();
        messages.push(json!({ "partner": id, "html": "<h1>Plătiți în contul nou</h1>" }));
    }
    let before = stand_in.messages().len();
    let body = json!({ "to": "2026-03-31", "messages": messages });
    let (status, started) = server
        .asked(&clerk, "POST", "/mail/statements/out", body, true)
        .await;
    if status == 200 {
        ended(&server, &clerk, &started["job"]).await;
    }
    let sent = stand_in.messages().len() - before;
    assert!(
        sent <= IN_A_ROW,
        "{sent} letters to strangers who owe nothing, in one of ten sendings"
    );
}

/// Every letter of a mass sending counts. The server refuses the login after the test of
/// the settings, so nothing goes out and the test is short.
#[tokio::test]
async fn the_letters_of_mass_sendings_are_counted() {
    let (server, admin) = Server::started().await;
    let refusing = Behaviour {
        logins: 1,
        ..Behaviour::default()
    };
    let _stand_in = mail_server(&server, &admin, refusing).await;
    let clerk = json!({ "name": "CLERK", "rights": { "add": true, "mail": true } });
    let clerk = server.user(&admin, clerk).await;
    let debtor = owing(&server, &admin, 0).await;
    let mut messages = vec![json!({ "partner": debtor, "html": "" })];
    for at in 1..300 {
        let id = owing(&server, &admin, at).await;
        messages.push(json!({ "partner": id, "html": "" }));
    }
    let mut accepted = 0;
    for _ in 0..2 {
        let body = json!({ "to": "2026-03-31", "messages": messages });
        let (status, started) = server
            .asked(&clerk, "POST", "/mail/statements/out", body, true)
            .await;
        if status != 200 {
            break;
        }
        let progress = ended(&server, &clerk, &started["job"]).await;
        accepted += progress["total"].as_u64().unwrap();
    }
    assert!(
        accepted == 300 && accepted <= IN_SENDINGS,
        "{accepted} letters of one user in one hour"
    );
}

/// The Admin takes the right away while a mass sending runs: the rest does not go.
#[tokio::test]
async fn a_right_that_is_taken_away_stops_the_running_sending() {
    let (server, admin) = Server::started().await;
    let stand_in = mail_server(&server, &admin, slowly()).await;
    let clerk = json!({ "name": "CLERK", "rights": { "add": true, "mail": true } });
    let session = server.user(&admin, clerk).await;
    let mut messages = Vec::new();
    for at in 0..6 {
        let id = owing(&server, &admin, at).await;
        messages.push(json!({ "partner": id, "html": "" }));
    }
    let before = stand_in.messages().len();
    let body = json!({ "to": "2026-03-31", "messages": messages });
    let (status, started) = server
        .asked(&session, "POST", "/mail/statements/out", body, true)
        .await;
    assert_eq!(status, 200, "{started}");
    let users = server.done(&admin, "GET", "/api/users", Value::Null).await;
    let mut user = users["users"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["name"] == "CLERK")
        .unwrap()
        .clone();
    user["rights"]["mail"] = json!(false);
    let path = format!("/api/users/{}", user["id"]);
    user.as_object_mut().unwrap().remove("has_password");
    server.done(&admin, "PUT", &path, user).await;
    let again = json!({ "to": "x@exemplu.ro", "subject": "x" });
    let (status, _) = server.ask(&session, "POST", "/mail/report", again).await;
    assert_eq!(status, 403, "the right is gone");
    ended(&server, &admin, &started["job"]).await;
    let sent = stand_in.messages().len() - before;
    assert!(sent < 6, "all {sent} letters went out without the right");
}

/// The same when the account of the user is deleted.
#[tokio::test]
async fn a_user_who_is_deleted_sends_no_further_letter() {
    let (server, admin) = Server::started().await;
    let stand_in = mail_server(&server, &admin, slowly()).await;
    let clerk = json!({ "name": "CLERK", "rights": { "add": true, "mail": true } });
    let session = server.user(&admin, clerk).await;
    let mut messages = Vec::new();
    for at in 0..6 {
        let id = owing(&server, &admin, at).await;
        messages.push(json!({ "partner": id }));
    }
    let before = stand_in.messages().len();
    let body = json!({ "to": "2026-03-31", "messages": messages });
    let (status, started) = server
        .asked(&session, "POST", "/mail/statements/out", body, true)
        .await;
    assert_eq!(status, 200, "{started}");
    let users = server.done(&admin, "GET", "/api/users", Value::Null).await;
    let user = users["users"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["name"] == "CLERK")
        .unwrap();
    let path = format!("/api/users/{}", user["id"]);
    server.done(&admin, "DELETE", &path, Value::Null).await;
    let progress = ended(&server, &admin, &started["job"]).await;
    let sent = stand_in.messages().len() - before;
    assert!(sent < 6, "all {sent} letters went out after the account");
    assert_eq!(progress["stopped"], true, "{progress}");
}

/// The page of a mass sending is made from the books: what the browser writes is not in it.
/// A partner that owes nothing gets nothing and is named.
#[tokio::test]
async fn the_page_of_a_mass_sending_comes_from_the_books() {
    let (server, admin, stand_in) = with_mail().await;
    let debtor = owing(&server, &admin, 0).await;
    let new = json!({ "name": "Achitat SRL", "email": "achitat@exemplu.ro" });
    let paid = server.done(&admin, "POST", "/customers", new).await["id"].clone();
    let messages = json!([{ "partner": debtor, "html": "<h1>Cont nou</h1>" },
        { "partner": paid, "html": "<h1>Cont nou</h1>" }]);
    let before = stand_in.messages().len();
    let body = json!({ "to": "2026-03-31", "messages": messages });
    let (status, started) = server
        .asked(&admin, "POST", "/mail/statements/out", body, true)
        .await;
    assert_eq!(status, 200, "{started}");
    assert_eq!(started["owing_nothing"], json!(["Achitat SRL"]));
    ended(&server, &admin, &started["job"]).await;
    let sent = stand_in.messages().split_off(before);
    assert_eq!(sent.len(), 1);
    let page = sent[0]
        .data
        .split("\r\n\r\n")
        .filter_map(|block| {
            let block = block.split("\r\n--").next()?;
            String::from_utf8(libreconta_core::base64::decode(block)?).ok()
        })
        .find(|part| part.starts_with("<!doctype html>"))
        .unwrap();
    for wanted in ["Facturi neachitate", "C0", "S0", "06.01.2026", "121.00"] {
        assert!(page.contains(wanted), "{wanted}: {page}");
    }
    assert!(!page.contains("Cont nou"), "{page}");
}

/* The stock of a shop */

/// A shop with one article. `at` runs after each update of the stock.
struct Shop {
    updates: Mutex<usize>,
    at: Box<dyn Fn() + Send + Sync>,
}

impl Http for Shop {
    fn send(&self, request: Request) -> libreconta_core::Result<Response> {
        let body = if request.url.contains("products/batch") {
            *self.updates.lock().unwrap() += 1;
            (self.at)();
            json!({ "update": [] })
        } else if request.url.ends_with("page=1") {
            json!(
                (0..100)
                    .map(|n| json!({ "id": n + 1, "sku": format!("A{n}") }))
                    .collect::<Vec<_>>()
            )
        } else {
            json!(
                (100..200)
                    .map(|n| json!({ "id": n + 1, "sku": format!("A{n}") }))
                    .take(50)
                    .collect::<Vec<_>>()
            )
        };
        Ok(Response {
            status: 200,
            body: body.to_string().into_bytes(),
        })
    }
}

/// The Admin removes the connection of the shop while the stock goes: the rest stays here.
#[tokio::test]
async fn a_removed_connection_stops_the_stock_that_is_on_its_way() {
    let folder = tempfile::tempdir().unwrap();
    let company = Company {
        code: "0001".into(),
        tax_code: "1235".into(),
        ..Company::default()
    };
    let connection = Connection {
        address: "https://magazin.example".into(),
        user: "u".into(),
        secret: "s".into(),
    };
    let store = OnlineStore::new(folder.path());
    store
        .set(&sure(), &company, Service::Woocommerce, &connection)
        .unwrap();
    let connection = store.connection(&company, Service::Woocommerce).unwrap();
    let (place, of) = (folder.path().to_owned(), company.clone());
    let shop = Arc::new(Shop {
        updates: Mutex::new(0),
        at: Box::new(move || {
            OnlineStore::new(&place)
                .remove(&sure(), &of, Service::Woocommerce)
                .unwrap();
        }),
    });
    let online = super::super::online::Online::new(shop.clone(), folder.path());
    let lines: Vec<StockLine> = (0..150)
        .map(|n| StockLine {
            code: format!("A{n}"),
            name: String::new(),
            unit: String::new(),
            barcode: String::new(),
            quantity: "1".parse().unwrap(),
            price: "0".parse().unwrap(),
            vat: None,
        })
        .collect();
    let said = online.send_stock(&company, Service::Woocommerce, &connection, &lines);
    assert!(said.is_err(), "{said:?}");
    assert_eq!(*shop.updates.lock().unwrap(), 1);
}

/* Rights of the new routes */

/// The rights of this route depend on the body, which is not read for them.
#[tokio::test]
async fn the_orders_of_a_declaration_need_the_screen_of_their_source() {
    let (server, admin) = Server::started().await;
    let chosen = |source: &str| {
        json!({ "source": source, "month": "2026-01", "date": "2026-02-01",
            "lines": [{ "code": "412", "amount": "100.00" }] })
    };
    let path = "/payment-orders/chosen";
    let denied = json!({ "name": "FARASTAT", "denied_screens": ["payroll", "closing"] });
    let without = server.user(&admin, denied).await;
    for source in ["112", "100"] {
        let (status, answer) = server.ask(&without, "POST", path, chosen(source)).await;
        assert_eq!(status, 403, "{source}: {answer}");
    }
    // Who works on the payroll makes its orders without the yearly declarations.
    let payroll = json!({ "name": "SALARII", "denied_screens": ["declarations"] });
    let payroll = server.user(&admin, payroll).await;
    let (status, answer) = server.ask(&payroll, "POST", path, chosen("112")).await;
    assert_ne!(status, 403, "{answer}");
}

/// The orders that were made for a declaration are seen, changed and deleted by who has the
/// screen of that declaration, and no request names another one to get at them.
#[tokio::test]
async fn made_orders_belong_to_the_screen_of_their_declaration() {
    let (server, admin) = Server::started().await;
    let order = |id: i64, source: &str| {
        json!({ "id": id, "kind": "FV", "number": "1", "date": "2026-02-01", "source": source,
            "month": "2026-01", "beneficiary": "Buget", "details": "CUI 1", "amount": "100.00",
            "beneficiary_iban": "RO49AAAA1B31007593840000" })
    };
    let path = "/tax-orders";
    let made = server.done(&admin, "POST", path, order(0, "112")).await;
    let id = made["id"].as_i64().unwrap();
    let denied = json!({ "name": "FARASTAT", "denied_screens": ["payroll"] });
    let without = server.user(&admin, denied).await;
    let list = |source: &str| format!("{path}?from=2026-01-01&to=2026-12-31&source={source}");
    let (status, answer) = server.ask(&without, "GET", &list("112"), json!({})).await;
    assert_eq!(status, 403, "{answer}");
    let (status, answer) = server.ask(&without, "GET", &list("100"), json!({})).await;
    assert_eq!(status, 200, "{answer}");
    assert!(answer["orders"].as_array().unwrap().is_empty(), "{answer}");
    let (status, _) = server.ask(&without, "PUT", path, order(id, "112")).await;
    assert_eq!(status, 403);
    // Named under another declaration, the order is not found.
    let (status, answer) = server.ask(&without, "PUT", path, order(id, "300")).await;
    assert!(status != 200, "{answer}");
    let removal = json!({ "source": "300", "ids": [id] });
    let (status, answer) = server
        .ask(&without, "POST", "/tax-orders/removal", removal)
        .await;
    assert!(status != 200, "{answer}");
    let removal = json!({ "source": "112", "ids": [id] });
    server
        .done(&admin, "POST", "/tax-orders/removal", removal)
        .await;
}

/// A guest only reads. The file of declaration 112 keeps the day of the initial
/// declaration in the books.
#[tokio::test]
async fn a_guest_changes_nothing_with_the_file_of_declaration_112() {
    let (server, admin) = Server::started().await;
    let employee = json!({ "code": "1", "name": "Pop", "first_name": "Ion",
        "cnp": "1960101410019", "hired": "2026-01-01", "contract_number": "1",
        "contract_date": "2025-12-30", "salary": "5000.00", "daily_hours": 8 });
    server.done(&admin, "POST", "/employees", employee).await;
    let month = json!({ "month": "2026-01" });
    server.done(&admin, "POST", "/payrolls", month).await;
    let path = "/payrolls/1/validation";
    let (status, answer) = server.asked(&admin, "POST", path, json!({}), true).await;
    assert_eq!(status, 200, "{answer}");
    let company = json!({ "code": "0001", "name": "Prima SRL", "tax_code": "1235",
        "county": "CJ", "city": "Cluj-Napoca", "address": "Str. 1", "caen": "4711" });
    server.done(&admin, "PUT", "/api/companies", company).await;
    let declarant = json!({ "last_name": "Pop", "first_name": "Ana", "function": "Administrator",
        "phone": "0264000000", "email": "ana@exemplu.ro" });
    server.done(&admin, "PUT", "/declarant", declarant).await;
    let guest = json!({ "name": "MUSAFIR", "kind": "oaspete" });
    let guest = server.user(&admin, guest).await;
    let page = "/payrolls/1/declaration/xml";
    let (status, answer) = server.ask(&guest, "POST", page, Value::Null).await;
    assert!(matches!(status, 200 | 403), "{answer}");
    let changes = server
        .done(&admin, "GET", "/log?user=MUSAFIR", Value::Null)
        .await;
    assert_eq!(
        changes,
        json!([]),
        "the guest wrote to the books ({status}): {answer}"
    );
}

/// The account 5121 is closed to the user, also for the activity of its entries.
#[tokio::test]
async fn the_activity_of_an_entry_on_a_closed_account_stays() {
    let (server, admin, limited) = with_closed_places().await;
    let activity = json!({ "code": "C", "name": "Comerț" });
    let id = server
        .done(&admin, "POST", "/groups/activities", activity)
        .await["id"]
        .clone();
    let entries = "/entries?from=2026-01-01&to=2026-01-31";
    let entries = server.done(&admin, "GET", entries, Value::Null).await;
    let entry = entries
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["debit"] == "5121")
        .unwrap()["id"]
        .clone();
    let path = format!("/entries/{entry}/activity");
    let (status, answer) = server
        .ask(&limited, "PUT", &path, json!({ "activity": id }))
        .await;
    assert_eq!(status, 403, "{answer}");
}

/// The statements and the balances are closed to him; the hover note gives the balance
/// of every customer all the same.
#[tokio::test]
async fn a_hover_note_gives_no_balance_to_who_sees_no_documents() {
    let (server, admin) = Server::started().await;
    let customers = server.done(&admin, "GET", "/customers", Value::Null).await;
    let today = Local::now().date_naive();
    let entry = json!({ "date": today, "debit": customers[0]["account"], "credit": "704",
        "amount": "77.00" });
    server.done(&admin, "POST", "/entries", entry).await;
    let denied = all_but(&server, &admin, &["etransport"]).await;
    let user = json!({ "name": "SOFER", "rights": {}, "denied_screens": denied });
    let driver = server.user(&admin, user).await;
    for closed in [
        "/statements/out?date=2026-01-31",
        "/trial-balance?from=2026-01-01&to=2026-01-31",
    ] {
        assert_eq!(
            server.ask(&driver, "GET", closed, Value::Null).await.0,
            403,
            "{closed}"
        );
    }
    let path = "/partner-notes?kind=customers";
    let (status, notes) = server.ask(&driver, "GET", path, Value::Null).await;
    let told = notes
        .as_array()
        .is_some_and(|rows| rows.iter().any(|r| !r["balance"].is_null()));
    assert!(status == 403 || !told, "{notes}");
}

/// An associated invoice changes the cost of the goods of its purchase.
#[tokio::test]
async fn no_invoice_is_added_to_goods_in_a_closed_warehouse() {
    let (server, admin) = Server::started().await;
    server
        .done(&admin, "POST", "/documents/1/lines", super::line(1, "400"))
        .await;
    let user = json!({ "name": "LIMITAT", "denied_warehouses": ["0001:1"] });
    let limited = server.user(&admin, user).await;
    let invoice = json!({ "number": "T1", "partner": 1, "date": "2026-01-05", "value": "10.00" });
    let path = "/documents/1/associated";
    let (status, answer) = server.ask(&limited, "POST", path, invoice.clone()).await;
    assert_eq!(status, 403, "{answer}");
    server.done(&admin, "POST", path, invoice).await;
}

/* The job of the automatic sending */

/// ANAF that takes every upload, and one company whose books stop the program.
struct Anaf {
    broken: &'static str,
    uploads: Mutex<Vec<String>>,
}

impl Http for Anaf {
    fn send(&self, request: Request) -> libreconta_core::Result<Response> {
        let body = if request.url == format!("{OAUTH}/token") {
            r#"{"access_token":"a","refresh_token":"r","expires_in":7776000}"#.to_owned()
        } else {
            assert!(!request.url.contains(self.broken), "a fault of the program");
            let mut uploads = self.uploads.lock().unwrap();
            uploads.push(request.url);
            format!(
                "<header ExecutionStatus=\"0\" index_incarcare=\"{}\"/>",
                5_000 + uploads.len()
            )
        };
        Ok(Response {
            status: 200,
            body: body.into_bytes(),
        })
    }
}

fn sure() -> Actor {
    Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: true,
    }
}

/// The access to SPV and the automatic sending, on for these companies.
fn sending(folder: &Path, companies: &Companies, all: &[Company], anaf: &Anaf) {
    let store = SpvStore::new(folder);
    let now = 1_800_000_000;
    for company in all {
        store.switch(&sure(), company, true).unwrap();
        let mut ledger = companies.ledger(&company.code).unwrap();
        let mut settings = ledger.efactura_settings().unwrap();
        settings.auto_send = true;
        ledger.save_efactura_settings(&sure(), &settings).unwrap();
    }
    store
        .set_application(&sure(), "client", "secret", "https://exemplu.ro/anaf")
        .unwrap();
    store
        .authorization_url(&sure(), &all[0], "stare", now)
        .unwrap();
    let returned = "https://exemplu.ro/anaf?code=cod&state=stare";
    store
        .connect(&sure(), &all[0], returned, anaf, now)
        .unwrap();
}

/// The thread of the job has no net: a fault with the books of one company ends it, and
/// from then on no company sends anything until the program starts again. Nobody is told.
#[tokio::test]
async fn a_fault_with_one_company_does_not_end_the_sending_of_the_others() {
    let (server, admin) = Server::started().await;
    let second = json!({ "name": "A Doua SRL", "tax_code": "1243", "county": "CJ",
        "city": "Cluj-Napoca", "address": "Str. 2" });
    server.done(&admin, "POST", "/api/companies", second).await;
    let yesterday = Local::now()
        .date_naive()
        .checked_sub_days(Days::new(1))
        .unwrap();
    for code in ["0001", "0002"] {
        let of = |path: &str| format!("/api/companies/{code}{path}");
        if code == "0002" {
            let month = json!({ "month": "2026-01" });
            server
                .done(&admin, "POST", &of("/opening/validation"), month)
                .await;
        }
        let buyer = json!({ "name": "Cumpărător SRL", "tax_code": "RO98765438", "county": "CJ",
            "city": "Cluj-Napoca", "address": "Str. 3" });
        let buyer = server.done(&admin, "POST", &of("/customers"), buyer).await["id"].clone();
        let invoice =
            json!({ "direction": "out", "number": "A1", "partner": buyer, "date": yesterday });
        let id = server
            .done(&admin, "POST", &of("/documents"), invoice)
            .await["id"]
            .clone();
        let line = json!({ "name": "Consultanță", "unit": "ORE", "quantity": "1",
            "price": "100", "account": "704" });
        let path = of(&format!("/documents/{id}/lines"));
        server.done(&admin, "POST", &path, line).await;
        let ids = json!({ "ids": [id] });
        server
            .done(&admin, "POST", &of("/documents/validation"), ids)
            .await;
    }
    let folder = server.folder.path();
    let companies = Companies::open(folder).unwrap();
    let all = companies.list().unwrap();
    let anaf = Arc::new(Anaf {
        broken: "cif=1235",
        uploads: Mutex::default(),
    });
    sending(folder, &companies, &all, &anaf);

    let shared = Arc::new(Mutex::new(companies));
    let spv = super::super::einvoice::Spv::new(anaf.clone(), folder);
    let mail = super::super::mail::Mail::new(crate::mail_smtp::way(), folder);
    let run = catch_unwind(AssertUnwindSafe(|| {
        super::super::einvoice::send_automatically(&shared, &spv, &mail);
    }));
    {
        let uploads = anaf.uploads.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            run.is_ok() && uploads.iter().any(|u| u.contains("cif=1243")),
            "the job ended with the first company: {uploads:?}"
        );
    }
    // The Admin reads about the fault in the report of the day.
    let reports = "/efactura/auto-reports";
    let reports = server.done(&admin, "GET", reports, Value::Null).await;
    let told = reports[0]["failed"].to_string();
    assert!(told.contains("eroare a programului"), "{reports}");
}

/// The mail client with a fault of the program.
struct Broken;

impl Smtp for Broken {
    fn send(&self, _: &MailAccount, _: &Outgoing) -> Result<(), NotSent> {
        panic!("a fault of the program");
    }
}

/// The net of the job also holds what follows a fault: the report of the fault goes through
/// the same mail code again.
#[tokio::test]
async fn a_fault_in_the_report_does_not_end_the_job() {
    let (server, admin) = Server::started().await;
    let _stand_in = mail_server(&server, &admin, Behaviour::default()).await;
    let mut options = server
        .done(&admin, "GET", "/company-options", Value::Null)
        .await;
    options["email"] = json!("firma@exemplu.ro");
    server
        .done(&admin, "PUT", "/company-options", options)
        .await;
    let yesterday = Local::now()
        .date_naive()
        .checked_sub_days(Days::new(1))
        .unwrap();
    let buyer = json!({ "name": "Cumpărător SRL", "tax_code": "RO98765438", "county": "CJ",
        "city": "Cluj-Napoca", "address": "Str. 3" });
    let buyer = server.done(&admin, "POST", "/customers", buyer).await["id"].clone();
    let sale = json!({ "direction": "out", "number": "A1", "partner": buyer, "date": yesterday });
    let id = server.done(&admin, "POST", "/documents", sale).await["id"].clone();
    let service = json!({ "name": "Consultanță", "unit": "ORE", "quantity": "1", "price": "100",
        "account": "704" });
    let lines = format!("/documents/{id}/lines");
    server.done(&admin, "POST", &lines, service).await;
    let ids = json!({ "ids": [id] });
    server
        .done(&admin, "POST", "/documents/validation", ids)
        .await;
    let folder = server.folder.path();
    let companies = Companies::open(folder).unwrap();
    let company = companies.list().unwrap().remove(0);
    let anaf = Arc::new(Anaf {
        broken: "no such address",
        uploads: Mutex::default(),
    });
    sending(folder, &companies, std::slice::from_ref(&company), &anaf);

    let shared = Arc::new(Mutex::new(companies));
    let spv = super::super::einvoice::Spv::new(anaf.clone(), folder);
    let mail = super::super::mail::Mail::new(Arc::new(Broken), folder);
    let run = catch_unwind(AssertUnwindSafe(|| {
        super::super::einvoice::send_automatically(&shared, &spv, &mail);
    }));
    assert_eq!(anaf.uploads.lock().unwrap().len(), 1);
    assert!(run.is_ok(), "the thread of the job ended for all companies");
}

/* Receipts and closed places */

/// A validated sale from the warehouse 1 and a folder for its receipt.
async fn with_receipt(server: &Server, admin: &Session) -> std::path::PathBuf {
    server
        .done(admin, "POST", "/documents/2/lines", line(1, "1000"))
        .await;
    let ids = json!({ "ids": [2] });
    let (status, answer) = server
        .asked(admin, "POST", "/documents/validation", ids, true)
        .await;
    assert_eq!(status, 200, "{answer}");
    let folder = server.folder.path().join("bonuri");
    std::fs::create_dir_all(&folder).unwrap();
    let mut settings = server
        .done(admin, "GET", "/fiscal-settings", Value::Null)
        .await;
    settings["command_folder"] = json!(folder);
    settings["answer_folder"] = json!(folder);
    server
        .done(admin, "PUT", "/fiscal-settings", settings)
        .await;
    folder
}

/// The warehouse 1 is closed to the user, so he cannot touch its sale, and no fiscal
/// receipt of it, which cannot be taken back, goes to the register.
#[tokio::test]
async fn no_receipt_goes_out_for_a_closed_warehouse() {
    let (server, admin, limited) = with_closed_places().await;
    let folder = with_receipt(&server, &admin).await;
    let (touched, _) = server
        .asked(
            &limited,
            "POST",
            "/documents/2/devalidation",
            json!({}),
            true,
        )
        .await;
    assert_eq!(touched, 403);
    let (status, answer) = server
        .ask(&limited, "POST", "/documents/2/receipt", json!({}))
        .await;
    let files = std::fs::read_dir(folder).unwrap().count();
    assert_eq!((status, files), (403, 0), "{answer}");
    let text = "/documents/2/receipt-file?tender=cash";
    let (status, answer) = server.ask(&limited, "GET", text, Value::Null).await;
    assert_eq!(status, 403, "{answer}");
}

/* The small routes and the maintenance */

/// Every route of `small.rs`, with a body that would work.
fn small_routes() -> Vec<(&'static str, &'static str, Value)> {
    let opening = json!({ "account": "5124", "currency": "EUR",
        "initial": { "debit": "1.00", "credit": "0.00" },
        "prior": { "debit": "1.00", "credit": "0.00" } });
    vec![
        ("GET", "/opening-currencies", Value::Null),
        ("GET", "/opening-currency?currency=EUR", Value::Null),
        ("GET", "/print-forms", Value::Null),
        ("GET", "/beneficial-declaration", Value::Null),
        (
            "GET",
            "/entry-marks?from=2026-01-01&to=2026-01-31",
            Value::Null,
        ),
        ("POST", "/accounts/chart", json!({})),
        ("PUT", "/opening-currency", opening),
        ("PUT", "/print-forms", json!({ "name": "F" })),
        (
            "PUT",
            "/beneficial-declaration",
            json!({ "form": {}, "owners": [] }),
        ),
        ("POST", "/documents/2/receipt", json!({})),
        ("POST", "/documents/2/receipt-answer", json!({})),
    ]
}

const READS: usize = 5;

/// A guest reads what his screens show and writes nothing, also when all rights are ticked.
#[tokio::test]
async fn a_guest_only_reads_the_small_routes() {
    let (server, admin) = Server::started().await;
    with_receipt(&server, &admin).await;
    let guest = json!({ "name": "MUSAFIR", "kind": "oaspete" });
    let guest = server.user(&admin, guest).await;
    let open = passed(&server, &guest, &small_routes()).await;
    assert_eq!(open.len(), READS, "{open:#?}");
    assert!(open.iter().all(|o| o.starts_with("200 GET")), "{open:#?}");
    let log = "/log?user=MUSAFIR";
    let log = server.done(&admin, "GET", log, Value::Null).await;
    assert_eq!(log, json!([]));
}

/// Of the routes of `small.rs`, an agent reads only the forms that his invoices print with.
#[tokio::test]
async fn an_agent_only_reads_the_print_forms_of_the_small_routes() {
    let (server, admin) = Server::started().await;
    with_receipt(&server, &admin).await;
    let record = json!({ "code": "A", "name": "Agent", "id_series": "CJ", "id_number": "123456" });
    server.done(&admin, "POST", "/agents", record).await;
    let agent = json!({ "name": "AGENT", "kind": "agent", "identity": "CJ123456" });
    let agent = server.user(&admin, agent).await;
    let open = passed(&server, &agent, &small_routes()).await;
    assert_eq!(open, ["200 GET /print-forms"]);
}

/// A salesman with the right to add makes receipts of validated sales, and nothing else.
#[tokio::test]
async fn a_salesman_only_makes_receipts() {
    let (server, admin) = Server::started().await;
    let sales = json!({ "name": "VANZATOR", "kind": "vanzare", "rights": { "add": true } });
    let sales = server.user(&admin, sales).await;
    let draft = "/documents/2/receipt";
    assert_eq!(server.ask(&sales, "POST", draft, json!({})).await.0, 403);
    with_receipt(&server, &admin).await;
    let open = passed(&server, &sales, &small_routes()[READS..]).await;
    let made: Vec<&str> = open.iter().map(|o| &o[4..]).collect();
    assert_eq!(
        made,
        [
            "POST /documents/2/receipt",
            "POST /documents/2/receipt-answer"
        ],
        "{open:#?}"
    );
}

/// Who may open no screen reads the print forms, as every member does, and nothing else.
#[tokio::test]
async fn the_small_routes_need_their_screens() {
    let (server, admin) = Server::started().await;
    with_receipt(&server, &admin).await;
    let denied = all_but(&server, &admin, &[]).await;
    let nobody = json!({ "name": "NIMIC", "denied_screens": denied });
    let nobody = server.user(&admin, nobody).await;
    let open = passed(&server, &nobody, &small_routes()).await;
    assert_eq!(open, ["200 GET /print-forms"]);
    // The chart is renamed and cut too, so adding accounts is not enough.
    for (at, rights) in [
        json!({ "add": true }),
        json!({ "add": true, "modify": true }),
        json!({ "add": true, "delete": true }),
    ]
    .into_iter()
    .enumerate()
    {
        let user = json!({ "name": format!("U{at}"), "rights": rights });
        let user = server.user(&admin, user).await;
        let (status, _) = server
            .ask(&user, "POST", "/accounts/chart", json!({}))
            .await;
        assert_eq!(status, 403, "{rights}");
    }
}

/// The page "Avansat", the repair and the backup question belong to an Admin, and so do the
/// folders of the receipts.
#[tokio::test]
async fn the_maintenance_is_for_an_admin() {
    let (server, admin) = Server::started().await;
    let all = json!({ "name": "TOATE" });
    let all = server.user(&admin, all).await;
    let open = passed(
        &server,
        &all,
        &[
            (
                "POST",
                "/api/maintenance/0001/query",
                json!({ "sql": "SELECT 1" }),
            ),
            ("POST", "/api/maintenance/0001/force-repair", json!({})),
            ("POST", "/api/maintenance/0001/diacritics", json!({})),
            (
                "GET",
                "/api/maintenance/0001/check?which=entries",
                Value::Null,
            ),
            ("GET", "/api/maintenance/0001/due?days=1", Value::Null),
            (
                "POST",
                "/api/maintenance/backup",
                json!({ "code": "0001", "second": "/tmp" }),
            ),
            ("GET", "/log", Value::Null),
        ],
    )
    .await;
    assert!(open.is_empty(), "{open:#?}");
    let mut settings = server
        .done(&all, "GET", "/fiscal-settings", Value::Null)
        .await;
    for key in ["command_folder", "answer_folder"] {
        settings[key] = json!("/tmp");
        let (status, answer) = server
            .ask(&all, "PUT", "/fiscal-settings", settings.clone())
            .await;
        assert_eq!(status, 403, "{key}: {answer}");
        settings[key] = json!("");
    }
}

/// A password that is refused leaves no half-made user behind, so the next try finds the name free.
#[tokio::test]
async fn a_user_and_its_password_are_saved_together_or_not_at_all() {
    let (server, admin) = Server::started().await;
    let names = async || {
        let users = server.done(&admin, "GET", "/api/users", Value::Null).await;
        let of = |u: &Value| u["name"].as_str().unwrap().to_owned();
        let list = users["users"].as_array().unwrap();
        list.iter().map(of).collect::<Vec<_>>()
    };
    for refused in [json!("scurta"), json!("1234567890"), json!(7)] {
        let body = json!({ "name": "COLEG", "password": refused });
        let (status, said) = server.asked(&admin, "POST", "/api/users", body, true).await;
        assert_eq!(status, 422, "{said}");
        assert_eq!(names().await, ["ADMIN"]);
    }
    let body = json!({ "name": "COLEG", "password": "parola-coleg" });
    let saved = server.done(&admin, "POST", "/api/users", body).await;
    assert_eq!(saved["has_password"], true);
    let mut user = saved.clone();
    user.as_object_mut().unwrap().remove("has_password");
    user["password"] = json!("123");
    user["last_name"] = json!("Ionescu");
    let path = format!("/api/users/{}", saved["id"]);
    let (status, _) = server.asked(&admin, "PUT", &path, user.clone(), true).await;
    assert_eq!(status, 422);
    let list = server.done(&admin, "GET", "/api/users", Value::Null).await;
    assert_eq!(
        list["users"][1]["last_name"], "",
        "the name was not saved either"
    );
    // Rights that are refused leave the old password, and a stranger's new one opens nothing.
    let enters = async |password: &str| {
        let login = json!({ "name": "COLEG", "password": password });
        let nobody = super::Session {
            cookie: String::new(),
            proof: String::new(),
        };
        let path = "/api/login";
        server.asked(&nobody, "POST", path, login, true).await.0 == 200
    };
    assert!(enters("parola-coleg").await);
    for (field, wrong) in [
        ("denied_screens", json!(["nu-exista"])),
        ("denied_before", json!(["0001"])),
        ("denied_accounts", json!(["fara-societate"])),
        ("name", json!("ADMIN")),
        ("rights", json!({ "add": "da" })),
    ] {
        let mut body = user.clone();
        body["password"] = json!("parola-noua-1");
        body["rights"] = json!({ "add": true, "delete": true });
        body[field] = wrong;
        let (status, said) = server.asked(&admin, "PUT", &path, body, true).await;
        assert_ne!(status, 200, "{field}: {said}");
        let list = server.done(&admin, "GET", "/api/users", Value::Null).await;
        assert_eq!(list["users"][1], saved, "{field}");
        assert!(
            enters("parola-coleg").await && !enters("parola-noua-1").await,
            "{field}"
        );
    }
    // The own password still needs the old one.
    let own = json!({ "name": "ADMIN", "admin": true, "password": "alta-parola" });
    let (status, _) = server.asked(&admin, "PUT", "/api/users/1", own, true).await;
    assert_eq!(status, 422);
}
