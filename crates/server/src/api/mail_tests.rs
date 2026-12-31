//! Sending by e-mail against the real router, with a small SMTP server of this computer.
#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{Days, Local, NaiveDate};
use libreconta_core::base64;
use libreconta_core::company::Companies;
use libreconta_core::efactura_auto::AutoReport;
use libreconta_core::ledger::Actor;
use libreconta_core::spv::{Http, OAUTH, Request, Response, SpvStore};
use serde_json::{Value, json};

use super::{Server, Session};
use crate::mail_stand_in::{Behaviour, PASSWORD, Received, StandIn};

const MAIL: &str = "/api/maintenance/0001/mail";
const SENDER: &str = "firma@exemplu.ro";

fn form(server: &StandIn) -> Value {
    json!({ "server": "127.0.0.1", "address": SENDER, "password": PASSWORD,
        "port": server.port, "ssl": true })
}

/// No answer carries the password, in clear or as a line of the login.
fn clean(answer: &Value) {
    let text = answer.to_string();
    for secret in [
        PASSWORD.to_owned(),
        base64::encode(PASSWORD.as_bytes()),
        base64::encode(format!("\0{SENDER}\0{PASSWORD}").as_bytes()),
    ] {
        assert!(!text.contains(&secret), "{text}");
    }
}

/// The books of `limits_tests`, with the mail server of the first company set.
async fn configured(behaviour: Behaviour) -> (Server, Session, StandIn) {
    let (server, admin) = Server::started().await;
    let stand_in = StandIn::start(behaviour);
    let test = format!("{MAIL}/test");
    server.done(&admin, "POST", &test, form(&stand_in)).await;
    (server, admin, stand_in)
}

/// A header with its encoded words read back.
fn header(data: &str, name: &str) -> String {
    let headers = data.split("\r\n\r\n").next().unwrap();
    let unfolded = headers.replace("?=\r\n =?", "?= =?");
    let line = unfolded
        .split("\r\n")
        .find_map(|l| l.strip_prefix(&format!("{name}: ")))
        .unwrap_or_default();
    let mut text = String::new();
    let mut after_coded = false;
    for (at, word) in line.split(' ').enumerate() {
        let coded = word.strip_prefix("=?UTF-8?B?").map(|w| {
            let bytes = base64::decode(w.trim_end_matches("?=")).unwrap();
            String::from_utf8(bytes).unwrap()
        });
        // The space between two encoded words only folds the line.
        if at > 0 && !(after_coded && coded.is_some()) {
            text.push(' ');
        }
        after_coded = coded.is_some();
        text.push_str(coded.as_deref().unwrap_or(word));
    }
    text
}

/// The decoded parts of a message.
fn parts(message: &Received) -> Vec<String> {
    message
        .data
        .split("\r\n\r\n")
        .skip(1)
        .filter_map(|block| {
            let block = block.split("\r\n--").next()?;
            String::from_utf8(base64::decode(block)?).ok()
        })
        .collect()
}

async fn log(server: &Server, admin: &Session) -> String {
    let lines = server.done(admin, "GET", "/log", Value::Null).await;
    clean(&lines);
    lines.to_string()
}

/// Waits for a mass sending to end.
async fn finished(server: &Server, who: &Session, job: &Value) -> Value {
    for _ in 0..500 {
        let path = format!("/mail/jobs/{job}");
        let progress = server.done(who, "GET", &path, Value::Null).await;
        if progress["finished"] == true {
            return progress;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the sending did not end");
}

async fn customer(server: &Server, admin: &Session, name: &str, email: &str) -> Value {
    let new = json!({ "name": name, "email": email });
    server.done(admin, "POST", "/customers", new).await["id"].clone()
}

/// A customer with an unpaid invoice.
async fn debtor(server: &Server, admin: &Session, name: &str, email: &str) -> Value {
    let id = customer(server, admin, name, email).await;
    let sale = json!({ "direction": "out", "number": format!("N{id}"), "partner": id,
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

#[tokio::test]
async fn only_the_admin_sets_the_server_and_no_answer_holds_the_password() {
    let (server, admin, first) = configured(Behaviour::default()).await;
    let user = server.salesman(&admin).await;
    for (method, path, body) in [
        ("GET", MAIL.to_owned(), Value::Null),
        ("POST", format!("{MAIL}/test"), form(&first)),
        ("POST", format!("{MAIL}/everywhere"), json!({})),
        ("DELETE", MAIL.to_owned(), Value::Null),
    ] {
        let (status, answer) = server.ask(&user, method, &path, body).await;
        assert_eq!(status, 403, "{method} {path}: {answer}");
    }
    // The test went to the sender's own address, over TLS.
    let test = first.messages();
    assert_eq!((test.len(), test[0].encrypted), (1, true));
    assert_eq!(test[0].to, [SENDER]);

    let shown = server.done(&admin, "GET", MAIL, Value::Null).await;
    clean(&shown);
    assert_eq!(shown["has_password"], true);
    assert_eq!(shown["configured"], true);
    let member = server.done(&user, "GET", "/mail", Value::Null).await;
    assert_eq!(
        member,
        json!({ "smtp": true, "report": true, "from": SENDER })
    );

    // The password that is not typed again stays with its server.
    let mut blank = form(&first);
    blank["password"] = json!("");
    let test = format!("{MAIL}/test");
    clean(&server.done(&admin, "POST", &test, blank.clone()).await);
    assert_eq!(first.attempts(), 2);
    // Another server does not get it.
    let second = StandIn::start(Behaviour::default());
    blank["port"] = json!(second.port);
    server.done(&admin, "POST", &test, blank).await;
    assert_eq!(second.login(), None);

    // A failed test says why, without the password, and saves nothing.
    let third = StandIn::start(Behaviour {
        echo: true,
        logins: 0,
        ..Behaviour::default()
    });
    let (status, answer) = server.ask(&admin, "POST", &test, form(&third)).await;
    clean(&answer);
    assert_eq!(status, 422, "{answer}");
    assert!(
        answer["error"].as_str().unwrap().contains("cod 535"),
        "{answer}"
    );
    let shown = server.done(&admin, "GET", MAIL, Value::Null).await;
    assert_eq!(shown["port"], second.port);

    // The data folder holds it, the books do not.
    let folder = server.folder.path();
    let books = std::fs::read(folder.join("0001/registre.db")).unwrap();
    let secret = PASSWORD.as_bytes();
    assert!(!books.windows(secret.len()).any(|w| w == secret));
    let lines = log(&server, &admin).await;
    assert!(lines.contains("setări de mail") && lines.contains("e-mail netrimis"));

    // The same settings for all the companies, after a question.
    let company = json!({ "name": "A Doua SRL", "tax_code": "1243" });
    server.done(&admin, "POST", "/api/companies", company).await;
    let everywhere = format!("{MAIL}/everywhere");
    let (status, question) = server.ask(&admin, "POST", &everywhere, json!({})).await;
    assert_eq!(status, 409, "{question}");
    let other = "/api/maintenance/0002/mail";
    let shown = server.done(&admin, "GET", other, Value::Null).await;
    assert_eq!(shown["configured"], false);
    let (status, answer) = server
        .asked(&admin, "POST", &everywhere, json!({}), true)
        .await;
    assert_eq!((status, &answer["companies"]), (200, &json!(2)), "{answer}");
    let shown = server.done(&admin, "GET", other, Value::Null).await;
    assert_eq!(
        (&shown["configured"], &shown["port"]),
        (&json!(true), &json!(second.port))
    );

    server.done(&admin, "DELETE", MAIL, Value::Null).await;
    let member = server.done(&user, "GET", "/mail", Value::Null).await;
    assert_eq!(member["smtp"], false);
    let report = json!({ "to": "a@b.ro", "subject": "x" });
    let (status, answer) = server.ask(&user, "POST", "/mail/report", report).await;
    assert_eq!(status, 422, "{answer}");
}

#[tokio::test]
async fn a_report_goes_to_the_typed_addresses_and_nothing_adds_a_header() {
    let (server, admin, stand_in) = configured(Behaviour::default()).await;
    let user = server.salesman(&admin).await;
    let sheet = base64::encode(b"PK\x03\x04 tabel");
    let report = json!({ "to": "a@b.ro; c@d.ro", "subject": "Situație clienți – Țării",
        "text": "Bună ziua", "document": "Situație clienți",
        "files": [{ "name": "situatie.html", "html": "<p>Sold Ștefan</p>" },
            { "name": "situatie.xlsx", "base64": sheet }] });
    let (status, question) = server
        .ask(&user, "POST", "/mail/report", report.clone())
        .await;
    assert_eq!(status, 409, "{question}");
    assert!(
        question["question"]
            .as_str()
            .unwrap()
            .contains("a@b.ro, c@d.ro")
    );
    assert_eq!(stand_in.messages().len(), 1, "nothing before the yes");
    let (status, answer) = server
        .asked(&user, "POST", "/mail/report", report.clone(), true)
        .await;
    assert_eq!(status, 200, "{answer}");
    clean(&answer);
    let sent = stand_in.messages().remove(1);
    assert_eq!(sent.to, ["a@b.ro", "c@d.ro"]);
    assert_eq!(header(&sent.data, "Subject"), "Situație clienți – Țării");
    assert_eq!(header(&sent.data, "From"), format!("Prima SRL <{SENDER}>"));
    let parts = parts(&sent);
    assert_eq!(parts[0], "Bună ziua");
    assert!(parts[1].contains("<p>Sold Ștefan</p>") && parts[1].contains("default-src 'none'"));
    assert!(sent.data.contains("filename=\"situatie.xlsx\""));
    let lines = log(&server, &admin).await;
    assert!(
        lines.contains("către a@b.ro, c@d.ro") && lines.contains("VANZATOR"),
        "{lines}"
    );

    for (field, value) in [
        ("to", json!("a@b.ro\r\nBcc: x@y.ro")),
        ("to", json!("a@b.ro>\r\nRCPT TO:<x@y.ro")),
        ("to", json!("")),
        ("subject", json!("Sold\r\nBcc: x@y.ro")),
        ("subject", json!("Sold\nDATA")),
        ("files", json!([{ "name": "x.exe", "base64": sheet }])),
        ("files", json!([{ "name": "x.html", "base64": sheet }])),
        (
            "files",
            json!([{ "name": "x.xlsx", "base64": base64::encode(b"MZ program") }]),
        ),
    ] {
        let mut bad = report.clone();
        bad[field] = value;
        let (status, answer) = server.asked(&user, "POST", "/mail/report", bad, true).await;
        assert_eq!(status, 422, "{field}: {answer}");
    }
    assert_eq!(stand_in.messages().len(), 2);

    // A guest reads and sends nothing through the server; his button keeps the draft.
    let guest = json!({ "name": "OASPETE", "kind": "oaspete" });
    let guest = server.user(&admin, guest).await;
    let state = server.done(&guest, "GET", "/mail", Value::Null).await;
    assert_eq!(
        (&state["smtp"], &state["report"]),
        (&json!(false), &json!(false))
    );
    for path in ["/mail/report", "/documents/2/mail", "/mail/statements/out"] {
        let (status, _) = server
            .asked(&guest, "POST", path, report.clone(), true)
            .await;
        assert_eq!(status, 403, "{path}");
    }
}

#[tokio::test]
async fn each_partner_gets_its_own_message_and_those_without_address_are_listed() {
    let (server, admin, stand_in) = configured(Behaviour::default()).await;
    let first = debtor(&server, &admin, "Șoimul SRL", "soimul@exemplu.ro").await;
    let second = debtor(&server, &admin, "Fără Poștă SRL", "").await;
    let third = debtor(&server, &admin, "Greșit SRL", "a@b.ro\r\nBcc: x@y.ro").await;
    let messages: Vec<Value> = [&first, &second, &third, &first]
        .iter()
        .map(|id| json!({ "partner": id, "html": format!("<p>Sold {id}</p>") }))
        .collect();
    let body = json!({ "to": "2026-03-31", "messages": messages });
    let path = "/mail/statements/out";
    let (status, question) = server.ask(&admin, "POST", path, body.clone()).await;
    assert_eq!(status, 409, "{question}");
    let question = question["question"].as_str().unwrap();
    assert!(question.contains("Trimit 1 mesaje"), "{question}");
    assert!(
        question.contains("Fără Poștă SRL, Greșit SRL"),
        "{question}"
    );

    let (status, started) = server.asked(&admin, "POST", path, body, true).await;
    assert_eq!(status, 200, "{started}");
    assert_eq!(started["without"], json!(["Fără Poștă SRL", "Greșit SRL"]));
    let progress = finished(&server, &admin, &started["job"]).await;
    assert_eq!(progress["total"], 1);
    assert_eq!(progress["results"][0]["sent"], true, "{progress}");
    assert_eq!(progress["results"][0]["name"], "Șoimul SRL");
    let sent = stand_in.messages().remove(1);
    assert_eq!(sent.to, ["soimul@exemplu.ro"]);
    assert!(
        sent.data
            .contains("filename=\"facturi-neachitate-Soimul-SRL.html\"")
    );
    assert!(parts(&sent)[0].contains("la data de 31.03.2026"));
    let lines = log(&server, &admin).await;
    assert!(lines.contains("facturi neachitate Șoimul SRL; către soimul@exemplu.ro"));

    // Another user does not see what was sent to whom.
    let user = server.salesman(&admin).await;
    let job = format!("/mail/jobs/{}", started["job"]);
    assert_eq!(server.ask(&user, "GET", &job, Value::Null).await.0, 404);
    // Without the statements of the customers there is nothing to send.
    let closed = json!({ "name": "FARA", "denied_screens": ["customerStatement", "sales"] });
    let closed = server.user(&admin, closed).await;
    let body = json!({ "to": "2026-03-31", "messages": [{ "partner": first, "html": "" }] });
    for path in [path, "/documents/2/mail"] {
        let (status, answer) = server
            .asked(&closed, "POST", path, body.clone(), true)
            .await;
        assert_eq!(status, 403, "{path}: {answer}");
    }
}

#[tokio::test]
async fn a_refused_login_is_not_tried_for_every_partner() {
    // The test of the settings is the one login that is accepted.
    let behaviour = Behaviour {
        logins: 1,
        ..Behaviour::default()
    };
    let (server, admin, stand_in) = configured(behaviour).await;
    let mut messages = Vec::new();
    for n in 0..3 {
        let id = debtor(
            &server,
            &admin,
            &format!("C{n}"),
            &format!("c{n}@exemplu.ro"),
        )
        .await;
        messages.push(json!({ "partner": id, "html": "" }));
    }
    let body = json!({ "to": "2026-03-31", "messages": messages });
    let (status, started) = server
        .asked(&admin, "POST", "/mail/statements/out", body, true)
        .await;
    assert_eq!(status, 200, "{started}");
    let progress = finished(&server, &admin, &started["job"]).await;
    clean(&progress);
    let results = progress["results"].as_array().unwrap();
    assert_eq!(results.len(), 3);
    assert!(results.iter().all(|r| r["sent"] == false));
    assert!(
        results[2]["error"]
            .as_str()
            .unwrap()
            .starts_with("Nu s-a mai încercat")
    );
    assert_eq!(stand_in.attempts(), 2);
    assert!(log(&server, &admin).await.contains("e-mail netrimis"));
}

/// An invoice goes to the customer's address, and a user who may not print a draft may not
/// mail it either.
#[tokio::test]
async fn an_invoice_follows_the_rights_of_printing() {
    let (server, admin, stand_in) = configured(Behaviour::default()).await;
    let sales = server.salesman(&admin).await;
    let page = json!({ "html": "<p>Factura V1</p>" });
    let line = json!({ "name": "Consultanță", "unit": "ORE", "quantity": "1", "price": "100",
        "account": "704" });
    server
        .done(&admin, "POST", "/documents/2/lines", line)
        .await;
    let (status, _) = server
        .asked(&sales, "POST", "/documents/2/mail", page.clone(), true)
        .await;
    assert_eq!(status, 403, "a draft");
    let ids = json!({ "ids": [2] });
    server
        .done(&admin, "POST", "/documents/validation", ids)
        .await;
    let (status, answer) = server
        .asked(&sales, "POST", "/documents/2/mail", page.clone(), true)
        .await;
    assert_eq!(status, 422, "{answer}");
    assert!(
        answer["error"]
            .as_str()
            .unwrap()
            .contains("adresă de e-mail"),
        "{answer}"
    );

    let named = json!({ "name": "Client", "email": "client@exemplu.ro" });
    server.done(&admin, "PUT", "/customers/2", named).await;
    let (status, question) = server
        .ask(&sales, "POST", "/documents/2/mail", page.clone())
        .await;
    assert_eq!(status, 409, "{question}");
    let (status, answer) = server
        .asked(&sales, "POST", "/documents/2/mail", page, true)
        .await;
    assert_eq!(status, 200, "{answer}");
    let sent = stand_in.messages().remove(1);
    assert_eq!(sent.to, ["client@exemplu.ro"]);
    assert_eq!(header(&sent.data, "Subject"), "Factură V1 - Prima SRL");
    assert!(parts(&sent)[0].contains("Factură V1"));
    assert!(sent.data.contains("filename=\"Factura-V1.html\""));
    let marks = server
        .done(&admin, "GET", "/document-marks?direction=out", Value::Null)
        .await;
    assert_eq!(marks["2"]["mailed"], true, "{marks}");
    assert!(
        log(&server, &admin)
            .await
            .contains("Factură V1; către client@exemplu.ro")
    );

    // An agent sends only the invoices that he entered.
    let agent = json!({ "name": "AGENT", "kind": "agent", "identity": "CJ123456" });
    let record = json!({ "name": "Agent", "id_series": "CJ", "id_number": "123456" });
    server.done(&admin, "POST", "/agents", record).await;
    let agent = server.user(&admin, agent).await;
    let body = json!({ "html": "" });
    let (status, answer) = server
        .asked(&agent, "POST", "/documents/2/mail", body, true)
        .await;
    assert_eq!(status, 403, "{answer}");
    let report = json!({ "to": "x@y.ro", "subject": "s" });
    let (status, _) = server
        .asked(&agent, "POST", "/mail/report", report, true)
        .await;
    assert_eq!(status, 403);
}

#[tokio::test]
async fn a_payslip_goes_to_its_employee_alone() {
    let (server, admin, stand_in) = configured(Behaviour::default()).await;
    let employee = json!({ "name": "Pop", "first_name": "Ana", "email": "ana@exemplu.ro",
        "cnp": "1960101410019", "hired": "2025-01-01", "salary": "5000", "contract_number": "7" });
    let employee = server.done(&admin, "POST", "/employees", employee).await["id"].clone();
    let month = json!({ "month": "2026-03" });
    let payroll = server.done(&admin, "POST", "/payrolls", month).await["id"].clone();
    let validation = format!("/payrolls/{payroll}/validation");
    let (status, answer) = server
        .asked(&admin, "POST", &validation, json!({}), true)
        .await;
    assert_eq!(status, 200, "{answer}");
    let send = format!("/payrolls/{payroll}/lines/{employee}/send");
    let (status, question) = server.ask(&admin, "POST", &send, json!({})).await;
    assert_eq!(status, 409, "{question}");
    let (status, answer) = server.asked(&admin, "POST", &send, json!({}), true).await;
    assert_eq!(status, 200, "{answer}");
    let sent = stand_in.messages().remove(1);
    assert_eq!(sent.to, ["ana@exemplu.ro"]);
    assert!(
        sent.data
            .contains("filename=\"fluturas-2026-03-000001.html\"")
    );
    let closed = json!({ "name": "FARA", "denied_screens": ["payroll"] });
    let closed = server.user(&admin, closed).await;
    let (status, _) = server.asked(&closed, "POST", &send, json!({}), true).await;
    assert_eq!(status, 403);
}

#[tokio::test]
async fn an_invoice_in_currency_is_mailed_with_its_amount_in_that_currency() {
    let (server, admin, stand_in) = configured(Behaviour::default()).await;
    let buyer = customer(&server, &admin, "Client extern", "buyer@example.com").await;
    let invoice = json!({ "direction": "out", "number": "X1", "partner": buyer,
        "date": "2026-01-06", "currency": "EUR", "rate": "5" });
    let id = server.done(&admin, "POST", "/fx/documents", invoice).await["id"].clone();
    let line = json!({ "name": "Consultanță", "unit": "ORE", "quantity": "2", "price": "100",
        "account": "704" });
    server
        .done(&admin, "POST", &format!("/fx/documents/{id}/lines"), line)
        .await;
    let ids = json!({ "ids": [id] });
    server
        .done(&admin, "POST", "/documents/validation", ids)
        .await;
    let path = format!("/documents/{id}/mail");
    let (status, answer) = server
        .asked(&admin, "POST", &path, json!({ "html": "<p>X1</p>" }), true)
        .await;
    assert_eq!(status, 200, "{answer}");
    let sent = stand_in.messages().remove(1);
    let text = &parts(&sent)[0];
    // 200 EUR and the VAT of 21 %.
    assert!(text.contains("în valoare de 242.00 EUR"), "{text}");
}

/// ANAF in the tests of the automatic sending: it gives a token and then answers nothing.
struct Anaf;

impl Http for Anaf {
    fn send(&self, request: Request) -> libreconta_core::Result<Response> {
        if request.url == format!("{OAUTH}/token") {
            let body = br#"{"access_token":"a","refresh_token":"r","expires_in":7776000}"#;
            return Ok(Response {
                status: 200,
                body: body.to_vec(),
            });
        }
        Err(libreconta_core::Error::Unanswered("test".to_owned()))
    }
}

#[tokio::test]
async fn the_daily_report_goes_to_the_company_only_when_something_happened() {
    let (server, admin, stand_in) = configured(Behaviour::default()).await;
    let options = server
        .done(&admin, "GET", "/company-options", Value::Null)
        .await;
    let mut options = options["options"].clone();
    options["email"] = json!("contabil@exemplu.ro");
    server
        .done(&admin, "PUT", "/company-options", options)
        .await;

    let folder = server.folder.path();
    let shared = Arc::new(Mutex::new(Companies::open(folder).unwrap()));
    let company = shared.lock().unwrap().get("0001").unwrap();
    let actor = Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: true,
    };
    let store = SpvStore::new(folder);
    let now = 1_800_000_000;
    store.switch(&actor, &company, true).unwrap();
    store
        .set_application(&actor, "client", "secret", "https://exemplu.ro/anaf")
        .unwrap();
    store
        .authorization_url(&actor, &company, "stare", now)
        .unwrap();
    let returned = "https://exemplu.ro/anaf?code=cod&state=stare";
    store
        .connect(&actor, &company, returned, &Anaf, now)
        .unwrap();
    let mut ledger = shared.lock().unwrap().ledger("0001").unwrap();
    let mut settings = ledger.efactura_settings().unwrap();
    settings.auto_send = true;
    ledger.save_efactura_settings(&actor, &settings).unwrap();

    let spv = super::super::einvoice::Spv::new(Arc::new(Anaf), folder);
    let mail = super::super::mail::Mail::new(crate::mail_smtp::way(), folder);
    // A day without anything sends no mail.
    let empty = AutoReport::default();
    mail.daily_report(&company, &mut ledger, &empty).unwrap();
    assert_eq!(stand_in.messages().len(), 1);

    let today = Local::now().date_naive();
    let yesterday: NaiveDate = today.checked_sub_days(Days::new(1)).unwrap();
    let invoice = json!({ "direction": "out", "number": "AUTO1", "partner": 2, "date": yesterday });
    let id = server.done(&admin, "POST", "/documents", invoice).await["id"].clone();
    let line = json!({ "name": "Consultanță", "unit": "ORE", "quantity": "1", "price": "100",
        "account": "704" });
    server
        .done(&admin, "POST", &format!("/documents/{id}/lines"), line)
        .await;
    let ids = json!({ "ids": [id] });
    server
        .done(&admin, "POST", "/documents/validation", ids)
        .await;
    let run = || super::super::einvoice::send_automatically(&shared, &spv, &mail);
    run();
    let sent = stand_in.messages();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[1].to, ["contabil@exemplu.ro"]);
    assert!(header(&sent[1].data, "Subject").starts_with("Raport e-Factura"));
    assert!(
        parts(&sent[1])[0].contains("AUTO1"),
        "{:?}",
        parts(&sent[1])
    );
    // Once a day.
    run();
    assert_eq!(stand_in.messages().len(), 2);
    assert!(
        log(&server, &admin)
            .await
            .contains("raport e-Factura; către contabil@exemplu.ro")
    );
}
