//! What must hold in the server after the second look at the safeguards. The mail server and the
//! register of ANAF are stand-ins on this computer.
#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};

use libreconta_core::base64;
use libreconta_core::company::Companies;
use libreconta_core::employee::{Contract, Employee};
use libreconta_core::ledger::Actor;
use serde_json::{Value, json};

use super::{Server, Session, passed};
use crate::mail_stand_in::{Behaviour, PASSWORD, StandIn};

async fn mail_server(server: &Server, admin: &Session, slow: Duration) -> StandIn {
    let stand_in = StandIn::start(Behaviour {
        slow,
        ..Behaviour::default()
    });
    let form = json!({ "server": "127.0.0.1", "address": "firma@exemplu.ro",
        "password": PASSWORD, "port": stand_in.port, "ssl": true });
    let path = "/api/maintenance/0001/mail/test";
    server.done(admin, "POST", path, form).await;
    stand_in
}

/// A customer with an address and an unpaid invoice.
async fn owing(server: &Server, admin: &Session, name: &str, number: &str, email: &str) -> Value {
    let new = json!({ "name": name, "email": email });
    let id = server.done(admin, "POST", "/customers", new).await["id"].clone();
    let sale = json!({ "direction": "out", "number": number, "partner": id,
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

fn sure() -> Actor {
    Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: true,
    }
}

/* The register of ANAF */

/// A second passes between two questions to the register, so several of them wait in
/// line. The Admin turns the connection off meanwhile. At most the one that was already on its
/// way is still answered.
#[tokio::test]
async fn off_during_the_wait_for_the_register_keeps_the_questions_here() {
    let (server, admin) = Server::started().await;
    let known = json!({ "name": "Cumpărător", "tax_code": "1243" });
    let known = server.done(&admin, "POST", "/customers", known).await["id"].clone();
    let verification = format!("/partner-verification/customers/{known}");
    for (path, body) in [
        (verification.as_str(), json!({})),
        ("/partner-checks/customers", json!({ "after": 0 })),
        ("/partner-lookup", json!({ "tax_code": "1243" })),
    ] {
        let on = json!({ "on": true });
        let (status, _) = server.asked(&admin, "PUT", "/spv/switch", on, true).await;
        assert_eq!(status, 200);
        let question = || async {
            let (_, answer) = server.ask(&admin, "POST", path, body.clone()).await;
            // The stand-in answers with what only it knows.
            let text = answer.to_string();
            let answered = ["CLIENT SRL", "\"verified\""]
                .iter()
                .any(|t| text.contains(t));
            (Instant::now(), answered)
        };
        let switched = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let off = json!({ "on": false });
            let (status, answer) = server.asked(&admin, "PUT", "/spv/switch", off, true).await;
            assert_eq!(status, 200, "{answer}");
            Instant::now()
        };
        let (a, b, c, d, e, off) = tokio::join!(
            question(),
            question(),
            question(),
            question(),
            question(),
            switched
        );
        let late = [a, b, c, d, e]
            .iter()
            .filter(|(at, answered)| *answered && *at > off)
            .count();
        assert!(
            late <= 1,
            "{path}: {late} questions left after the connection was off"
        );
    }
}

/* Letters */

/// The hour holds a hundred single letters, whose text and page the user writes. With ten
/// addresses in each they reach a thousand strangers.
#[tokio::test]
async fn the_addresses_of_single_letters_are_counted() {
    let (server, admin) = Server::started().await;
    let stand_in = mail_server(&server, &admin, Duration::ZERO).await;
    let clerk = json!({ "name": "CLERK", "rights": { "mail": true } });
    let clerk = server.user(&admin, clerk).await;
    let before = stand_in.messages().len();
    for letter in 0..12 {
        let to: Vec<String> = (0..10)
            .map(|n| format!("necunoscut{letter}-{n}@exemplu.ro"))
            .collect();
        let body = json!({ "to": to.join(","), "subject": "Cont nou", "text": "Plătiți aici" });
        let (status, answer) = server
            .asked(&clerk, "POST", "/mail/report", body, true)
            .await;
        if status != 200 {
            assert!(answer.to_string().contains("ultima oră"), "{answer}");
            break;
        }
    }
    let reached: usize = stand_in
        .messages()
        .split_off(before)
        .iter()
        .map(|m| m.to.len())
        .sum();
    assert!(reached <= 100, "{reached} strangers in one hour");
    assert_eq!(reached, 100, "the hour is not shorter either");
}

/// The company is deleted, with its mail server, while its letters go.
#[tokio::test]
async fn a_deleted_company_sends_no_further_letter() {
    let (server, admin) = Server::started().await;
    let stand_in = mail_server(&server, &admin, Duration::from_millis(300)).await;
    let mut messages = Vec::new();
    for at in 0..6 {
        let (name, email) = (format!("C{at}"), format!("c{at}@exemplu.ro"));
        let id = owing(&server, &admin, &name, &format!("S{at}"), &email).await;
        messages.push(json!({ "partner": id }));
    }
    let before = stand_in.messages().len();
    let body = json!({ "to": "2026-03-31", "messages": messages });
    let (status, started) = server
        .asked(&admin, "POST", "/mail/statements/out", body, true)
        .await;
    assert_eq!(status, 200, "{started}");
    let path = "/api/maintenance/0001/delete";
    let (status, answer) = server.asked(&admin, "POST", path, json!({}), true).await;
    assert_eq!(status, 200, "{answer}");
    let at_once = stand_in.messages().len() - before;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let sent = stand_in.messages().len() - before;
    // The one that was on its way may still arrive.
    assert!(
        sent <= at_once + 1,
        "{sent} letters, {at_once} of them before the deletion"
    );
}

/* The other persons in the payroll */

const CNP: &str = "1850315120011";

/// The payroll of February with one employee, and one day labourer of 1 000 lei beside him.
fn with_a_labourer(server: &Server) {
    let companies = Companies::open(server.folder.path()).unwrap();
    let mut ledger = companies.ledger("0001").unwrap();
    let month = "2026-02".parse().unwrap();
    let person = |name: &str, contract, number: &str, cnp: &str, salary: &str| Employee {
        name: name.into(),
        first_name: "DAN".into(),
        hired: Some("2026-02-01".parse().unwrap()),
        contract,
        contract_number: number.into(),
        salary: salary.parse().unwrap(),
        cnp: cnp.into(),
        ..Employee::default()
    };
    for person in [
        person("ZILIER", Contract::DayLabourer, "9", CNP, "1000"),
        person("POPESCU", Contract::default(), "1", "1960101410019", "5000"),
    ] {
        ledger
            .save_employee(&sure(), "CLUJ", None, &person)
            .unwrap();
    }
    ledger.create_income_payroll(&sure(), month, None).unwrap();
    let payroll = ledger.create_payroll(&sure(), month, None).unwrap().id;
    assert_eq!(payroll, 1);
    ledger.validate_payroll(&sure(), payroll).unwrap();
}

/// The screen of the day labourers, authors and lessors is closed to the clerk of the
/// payroll. With one such person in the month, the difference of two sums is what he earned.
#[tokio::test]
async fn the_payroll_shows_nothing_of_persons_whose_screen_is_closed() {
    let (server, admin) = Server::started().await;
    with_a_labourer(&server);
    let rights = json!({ "add": true, "modify": true, "validate": true, "devalidate": true });
    let clerk = json!({ "name": "SALARII", "rights": rights, "denied_screens": ["incomes"] });
    let clerk = server.user(&admin, clerk).await;
    assert_eq!(
        server
            .ask(&clerk, "GET", "/income-payrolls", Value::Null)
            .await
            .0,
        403
    );
    // Who may open both screens sees the head as the reference program shows it.
    let all = server.done(&admin, "GET", "/payrolls/1", Value::Null).await;
    assert_eq!(all["payroll"]["gross"], "5000.00");
    assert_eq!(all["payroll"]["head"]["gross"], "6000.00");

    let one = server.done(&clerk, "GET", "/payrolls/1", Value::Null).await;
    let list = server.done(&clerk, "GET", "/payrolls", Value::Null).await;
    for head in [&one["payroll"]["head"], &list[0]["head"]] {
        assert_eq!(head["gross"], "5000.00", "{head}");
    }
    for path in [
        "/payrolls/1/entries",
        "/payrolls/1/d112",
        "/payrolls/1/d112-screen",
    ] {
        let (_, answer) = server.ask(&clerk, "GET", path, Value::Null).await;
        let text = answer.to_string();
        for seen in [CNP, "ZILIER", "zilieri", "1000.00"] {
            assert!(!text.contains(seen), "{path} shows {seen}");
        }
    }
    let body = json!({});
    let path = "/payrolls/1/declaration/xml";
    let (_, answer) = server.asked(&clerk, "POST", path, body, true).await;
    assert!(!answer.to_string().contains(CNP), "{path}");
}

/// A month without other persons stays open to the same clerk.
#[tokio::test]
async fn a_payroll_of_employees_alone_stays_open() {
    let (server, admin) = Server::started().await;
    let employee = json!({ "name": "Pop", "first_name": "Ana", "cnp": "1960101410019",
        "hired": "2025-01-01", "salary": "5000", "contract_number": "7" });
    server.done(&admin, "POST", "/employees", employee).await;
    let clerk = json!({ "name": "SALARII", "rights": { "add": true, "modify": true },
        "denied_screens": ["incomes"] });
    let clerk = server.user(&admin, clerk).await;
    let month = json!({ "month": "2026-03" });
    let made = server.done(&clerk, "POST", "/payrolls", month).await;
    assert_eq!(made["head"]["gross"], made["gross"]);
    for (method, path, body) in [
        ("GET", "/payrolls/1/entries", Value::Null),
        ("GET", "/payrolls/1/d112", Value::Null),
        ("GET", "/payrolls/1/d112-screen", Value::Null),
        ("POST", "/payrolls/1/refresh", json!({})),
    ] {
        let (status, answer) = server.ask(&clerk, method, path, body).await;
        assert_ne!(status, 403, "{path}: {answer}");
    }
}

/* The repair and the other companies */

/// Somebody is at work in the first company, so its repair waits. The second company has
/// nothing to do with it.
#[tokio::test]
async fn the_other_companies_go_on_during_a_repair() {
    let (server, admin) = Server::started().await;
    let second = json!({ "name": "A Doua SRL", "tax_code": "1243" });
    server.done(&admin, "POST", "/api/companies", second).await;
    let companies = Companies::open(server.folder.path()).unwrap();
    let at_work = companies.ledger("0001").unwrap();
    let repair = server.asked(
        &admin,
        "POST",
        "/api/maintenance/0001/force-repair",
        json!({}),
        true,
    );
    let others = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let started = Instant::now();
        // The users of the first company do not hold the others up either.
        let (first, _) = server.ask(&admin, "GET", "/state", Value::Null).await;
        let path = "/api/companies/0002/state";
        let (second, answer) = server.ask(&admin, "GET", path, Value::Null).await;
        (first, second, answer, started.elapsed())
    };
    let ((repaired, said), (first, second, answer, took)) = tokio::join!(repair, others);
    assert_ne!(repaired, 200, "somebody is at work: {said}");
    assert_eq!(second, 200, "{answer}");
    assert!(took < Duration::from_secs(2), "they waited {took:?}");
    assert_ne!(first, 200, "the books in repair stay closed");
    // The one at work leaves, with the handle of its own that kept the books open.
    drop((at_work, companies));
    // Everything is open again, and the repair works.
    server.done(&admin, "GET", "/state", Value::Null).await;
    let path = "/api/maintenance/0001/force-repair";
    let (status, answer) = server.asked(&admin, "POST", path, json!({}), true).await;
    assert_eq!(status, 200, "{answer}");
    server.done(&admin, "GET", "/state", Value::Null).await;
}

/* Attacks that were withstood */

/// A name, a number and an address that carry code or headers.
#[tokio::test]
async fn the_books_put_no_code_into_a_mass_letter() {
    let (server, admin) = Server::started().await;
    let stand_in = mail_server(&server, &admin, Duration::ZERO).await;
    let name = "<script>alert(1)</script>\"'><img src=https://rau.example/x onerror=a> & Fiii";
    let number = "<b onmouseover=x>\"1\"</b>";
    let good = owing(&server, &admin, name, number, "bun@exemplu.ro").await;
    let bad = owing(
        &server,
        &admin,
        "Rău\r\nBcc: ascuns@rau.example",
        "S2",
        "bun2@exemplu.ro\r\nBcc: ascuns@rau.example",
    )
    .await;
    let before = stand_in.messages().len();
    let messages = json!([{ "partner": good }, { "partner": bad }]);
    let body = json!({ "to": "2026-03-31", "messages": messages });
    let (status, started) = server
        .asked(&admin, "POST", "/mail/statements/out", body, true)
        .await;
    assert_eq!(status, 200, "{started}");
    let path = format!("/mail/jobs/{}", started["job"]);
    for _ in 0..500 {
        let progress = server.done(&admin, "GET", &path, Value::Null).await;
        if progress["finished"] == true {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let sent = stand_in.messages().split_off(before);
    assert!(!sent.is_empty());
    for letter in &sent {
        let (headers, _) = letter.data.split_once("\r\n\r\n").unwrap();
        assert!(!headers.contains("Bcc"), "{headers}");
        assert!(
            letter.to.iter().all(|to| to.starts_with("bun")),
            "{letter:?}"
        );
        for part in letter.data.split("\r\n\r\n").filter_map(|block| {
            let block = block.split("\r\n--").next()?;
            String::from_utf8(base64::decode(block)?).ok()
        }) {
            for code in ["<script", "<img", "<b ", "onerror=a>"] {
                assert!(!part.contains(code), "{code}: {part}");
            }
        }
    }
}

/// The routes that came since the fourth review: a user without their screens reads and
/// changes nothing, an agent neither, and a guest only reads.
#[tokio::test]
async fn the_new_routes_need_their_screens() {
    let (server, admin) = Server::started().await;
    with_a_labourer(&server);
    let simulation = json!({ "month": "2026-02", "employee": 1, "gross": "5000" });
    let row = json!({ "year": 2026, "kind": "08", "name": "X", "cnp": CNP });
    let retention = json!({ "employee": 2, "name": "Poprire", "amount": "100" });
    let routes = [
        ("POST", "/payroll-simulation", simulation),
        ("GET", "/payrolls", Value::Null),
        ("GET", "/payrolls/1", Value::Null),
        ("GET", "/payrolls/1/entries", Value::Null),
        ("GET", "/payrolls/1/d112", Value::Null),
        ("GET", "/d205?year=2026", Value::Null),
        ("GET", "/bonus-rules", Value::Null),
        ("GET", "/employee-bonuses", Value::Null),
        ("GET", "/retentions", Value::Null),
        (
            "GET",
            "/entry-marks?from=2026-01-01&to=2026-12-31",
            Value::Null,
        ),
        ("POST", "/d205", row),
        ("POST", "/d205/refresh", json!({ "year": 2026 })),
        ("POST", "/retentions", retention),
        ("PUT", "/bonus-rules", json!({ "bonus": 1 })),
        ("POST", "/payrolls/1/devalidation", json!({})),
    ];
    let reads = 10;
    let known = server.done(&admin, "GET", "/api/users", Value::Null).await;
    let everything = known["screens"].clone();
    let rights = json!({ "add": true, "modify": true, "delete": true, "validate": true,
        "devalidate": true, "pay": true, "mail": true });
    let nobody = json!({ "name": "NIMIC", "rights": rights, "denied_screens": everything });
    let nobody = server.user(&admin, nobody).await;
    assert!(passed(&server, &nobody, &routes).await.is_empty());

    let record = json!({ "code": "A", "name": "Agent", "id_series": "CJ", "id_number": "123456" });
    server.done(&admin, "POST", "/agents", record).await;
    let agent = json!({ "name": "AGENT", "kind": "agent", "identity": "CJ123456",
        "rights": rights });
    let agent = server.user(&admin, agent).await;
    assert!(passed(&server, &agent, &routes).await.is_empty());

    let guest = json!({ "name": "MUSAFIR", "kind": "oaspete", "rights": rights });
    let guest = server.user(&admin, guest).await;
    let open = passed(&server, &guest, &routes).await;
    assert_eq!(open.len(), reads, "{open:#?}");
    let log = server
        .done(&admin, "GET", "/log?user=MUSAFIR", Value::Null)
        .await;
    assert_eq!(log, json!([]));
}

/// No CNP in the operation log or in an error of these routes, also for a wrong one.
#[tokio::test]
async fn no_personal_code_reaches_the_log_or_an_error() {
    let (server, admin) = Server::started().await;
    with_a_labourer(&server);
    let wrong = "1850315120012";
    let row = |cnp: &str| {
        json!({ "year": 2026, "kind": "09", "name": "ANA", "cnp": cnp, "regime": 2,
            "base": "100.00", "tax": "10.00" })
    };
    let (status, answer) = server.ask(&admin, "POST", "/d205", row(wrong)).await;
    assert_ne!(status, 200);
    assert!(!answer.to_string().contains(wrong), "{answer}");
    server.done(&admin, "POST", "/d205", row(CNP)).await;
    let year = json!({ "year": 2026 });
    server
        .asked(&admin, "POST", "/d205/refresh", year, true)
        .await;
    let log = server.done(&admin, "GET", "/log", Value::Null).await;
    let text = log.to_string();
    for code in [CNP, wrong, "1960101410019"] {
        assert!(!text.contains(code), "{code}");
    }
}
