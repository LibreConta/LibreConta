//! Beginning a company from SAGA WEB through the addresses of the program, with someone who answers
//! for the service.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use libreconta_core::saga::Answer;
use serde_json::{Value, json};

use super::security_tests::{Reply, Server};
use crate::saga_web::Way;

const WEB: &str = "/api/saga/web/0001";
const KEY: &str = "CHEIE-SECRETA-1";
const NEW: &str = "CHEIE-SECRETA-2";

/// A company with a balance and a group of articles whose group above is missing. The first question
/// brings a new key. The balance is given after `early` refusals, each with ten minutes to wait.
fn service(early: usize) -> (Way, Arc<Mutex<Vec<String>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (seen, refusals) = (asked.clone(), AtomicUsize::new(early));
    let way = Way(Arc::new(move |ask| {
        let mut seen = seen.lock().unwrap();
        let good = if seen.is_empty() { KEY } else { NEW };
        seen.push(ask.path.split('?').next().unwrap().to_owned());
        assert_eq!(ask.key, good);
        let mut answer = Answer {
            status: 200,
            body: Vec::new(),
            new_key: (seen.len() == 1).then(|| NEW.to_owned()),
            wait: None,
        };
        let left = |n: usize| n.checked_sub(1);
        if ask.path.contains("GetBalanta") {
            let more = refusals.try_update(Ordering::SeqCst, Ordering::SeqCst, left);
            if more.is_ok() {
                (answer.status, answer.wait) = (429, Some(600));
                return Ok(answer);
            }
        }
        answer.body = match &*seen.last().unwrap().clone() {
            "/Situatii/GetBalanta" => {
                let row = |account: &str, debit: i32, credit: i32| {
                    format!(
                        "<LinieBalantaXML><CONT>{account}</CONT><DENUMIRE>Cont</DENUMIRE><TIP>B</TIP>\
                         <DEB_INIT /><CRED_INIT />\
                         <TOTAL_DEB>{debit}</TOTAL_DEB><TOTAL_CRED>{credit}</TOTAL_CRED><FIN_D>{debit}\
                         </FIN_D><FIN_C>{credit}</FIN_C></LinieBalantaXML>"
                    )
                };
                let rows = row("5121", 200, 0) + &row("1012", 0, 200);
                format!("<Balanta>{rows}</Balanta>").into_bytes()
            }
            "/Export/GetClienti" => {
                b"<Clienti><Linie><Cod>1</Cod><Denumire>Client</Denumire><Cod_fiscal>RO12345678\
                  </Cod_fiscal></Linie></Clienti>"
                    .to_vec()
            }
            "/Export/GetGrupe" => {
                b"<Grupe><Linie><Cod>07.1</Cod><Denumire>Ceai</Denumire></Linie></Grupe>".to_vec()
            }
            _ => {
                answer.status = 400;
                b"{\"success\":false,\"error\":\"Nu exista nicio inregistrare\"}".to_vec()
            }
        };
        Ok(answer)
    }));
    (way, asked)
}

fn begin() -> Value {
    json!({ "key": KEY, "start": "2026-01", "balances": true })
}

/// The state once `done` says so.
async fn until(server: &Server, user: &str, done: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..600 {
        let state = server.get(WEB, user).await;
        assert_eq!(state.status, StatusCode::OK, "{}", state.body);
        if done(&state.body) {
            return state.body;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the reading does not get there");
}

fn error(reply: &Reply) -> &str {
    reply.body["error"].as_str().unwrap_or_default()
}

/// Nothing is read and nothing waits to be written.
fn empty(state: &Value) -> bool {
    state["runs"] == false && state["ready"] == false && state["report"].is_null()
}

/// Every file under a folder that holds this text.
fn holding(folder: &Path, text: &str, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            holding(&path, text, found);
        } else if let Ok(bytes) = std::fs::read(&path)
            && bytes
                .windows(text.len())
                .any(|part| part == text.as_bytes())
        {
            found.push(path.display().to_string());
        }
    }
}

#[tokio::test]
async fn a_reading_goes_on_by_itself_and_is_written_when_the_admin_says_so() {
    let (server, admin) = Server::started().await;
    let (way, asked) = service(0);
    let server = server.with_web(way);
    assert!(empty(&server.get(WEB, &admin).await.body));
    let take = format!("{WEB}/take");
    let none = server.post(&take, &admin, json!({})).await;
    assert!(error(&none).contains("Citiți-le din nou"), "{}", none.body);

    let mut other = json!({ "name": "AL DOILEA" });
    let (id, second) = server.user(&admin, other.clone()).await;
    other["admin"] = json!(true);
    let raised = server.put(&format!("/api/users/{id}"), &admin, other).await;
    assert!(raised.status.is_success(), "{}", raised.body);
    let begun = server.post(WEB, &admin, begin()).await;
    assert_eq!(begun.status, StatusCode::OK, "{}", begun.body);
    let state = until(&server, &admin, |s| s["runs"] == false).await;
    assert_eq!(state["problem"], Value::Null, "{state}");
    assert_eq!(
        (&state["ready"], &state["key"]),
        (&json!(true), &json!(NEW))
    );
    assert_eq!(state["report"]["accounts"], 2);
    assert!(
        state["report"]["refused"][0]
            .as_str()
            .unwrap()
            .contains("07.1")
    );
    // The key is of who typed it.
    let seen = server.get(WEB, &second).await.body;
    assert_eq!((&seen["ready"], &seen["key"]), (&json!(true), &Value::Null));

    // What was wrong is put right here, and the service is not asked again.
    let count = asked.lock().unwrap().len();
    let group = json!({ "code": "07", "name": "Alimente" });
    let made = server
        .post("/api/companies/0001/groups/items", &admin, group)
        .await;
    assert!(made.status.is_success(), "{}", made.body);
    let look = server.post(&format!("{WEB}/look"), &admin, json!({})).await;
    assert_eq!(look.body["report"]["refused"], json!([]), "{}", look.body);
    assert_eq!(asked.lock().unwrap().len(), count);

    let taken = server.post(&take, &admin, json!({})).await;
    assert_eq!(taken.status, StatusCode::OK, "{}", taken.body);
    assert!(taken.body["archive"].as_str().unwrap().ends_with(".zip"));
    let state = server.get("/api/companies/0001/state", &admin).await;
    assert_eq!(state.body["start"], "2026-01", "{}", state.body);
    // The key stays for who typed the one before it, and for nobody else.
    let state = server.get(WEB, &admin).await.body;
    assert!(empty(&state) && state["key"] == NEW, "{state}");
    assert_eq!(server.get(WEB, &second).await.body["key"], Value::Null);

    let log = server.get("/api/access-log", &admin).await.body.to_string();
    assert!(log.contains("citire din SAGA WEB") && log.contains("preluare din SAGA WEB"));
    let mut found = Vec::new();
    holding(server.folder(), "CHEIE-SECRETA", &mut found);
    assert!(
        found.is_empty() && !log.contains("CHEIE-SECRETA"),
        "{found:?}"
    );

    // The balances are there now, so the service is not even asked.
    let again = server.post(WEB, &admin, begin()).await;
    assert!(error(&again).contains("deja validată"), "{}", again.body);
}

#[tokio::test]
async fn a_reading_that_waits_says_so_and_can_be_stopped_and_gone_on_with() {
    let (server, admin) = Server::started().await;
    let (way, asked) = service(1);
    let server = server.with_web(way);
    server.post(WEB, &admin, begin()).await;
    let state = until(&server, &admin, |s| s["wait"].is_number()).await;
    assert_eq!(
        (&state["step"], &state["runs"]),
        (&json!("balanța"), &json!(true))
    );
    assert!(state["wait"].as_u64().unwrap() > 590);
    let twice = server.post(WEB, &admin, begin()).await;
    assert!(
        error(&twice).contains("citește sau scrie chiar acum"),
        "{}",
        twice.body
    );
    let take = server.post(&format!("{WEB}/take"), &admin, json!({})).await;
    assert!(!take.status.is_success());

    let stopped = server.send("DELETE", WEB, &admin, "", &[]).await;
    assert_eq!(stopped.status, StatusCode::OK);
    let state = until(&server, &admin, |s| s["runs"] == false).await;
    assert_eq!(state["problem"], "Citirea a fost oprită");
    assert_eq!(
        (&state["key"], &state["ready"]),
        (&json!(NEW), &json!(false))
    );
    assert_eq!(asked.lock().unwrap().len(), 6);

    // Only the balance is asked for, and with the key that came meanwhile: the window still sends
    // the one that was typed in it.
    server.post(WEB, &admin, begin()).await;
    let state = until(&server, &admin, |s| s["runs"] == false).await;
    assert_eq!(state["ready"], true, "{state}");
    assert_eq!(asked.lock().unwrap().len(), 7);
    // Forgotten when the user wants that.
    server.send("DELETE", WEB, &admin, "", &[]).await;
    let state = server.get(WEB, &admin).await.body;
    assert!(empty(&state) && state["key"] == NEW, "{state}");
}

/// One key can be good for more than one company. The ones that were replaced are known whoever
/// sends them, and a slip of the hand does not cost the good one.
#[tokio::test]
async fn a_replaced_key_is_known_everywhere_and_a_wrong_one_loses_nothing() {
    let (server, admin) = Server::started().await;
    let good = Arc::new(Mutex::new("K1".to_owned()));
    let now = good.clone();
    let server = server.with_web(Way(Arc::new(move |ask| {
        let mut now = now.lock().unwrap();
        let right = ask.key == *now;
        let new_key = (right && *now == "K1").then(|| "K2".to_owned());
        if let Some(new) = &new_key {
            now.clone_from(new);
        }
        let body = "{\"error\":\"Nu exista nicio inregistrare\"}";
        Ok(Answer {
            status: if right { 400 } else { 401 },
            body: if right { body.into() } else { Vec::new() },
            new_key,
            wait: None,
        })
    })));
    let read = async |code: &str, key: &str| {
        let path = format!("/api/saga/web/{code}");
        let body = json!({ "key": key, "start": "2026-01" });
        let begun = server.post(&path, &admin, body).await;
        assert_eq!(begun.status, StatusCode::OK, "{}", begun.body);
        for _ in 0..200 {
            let state = server.get(&path, &admin).await.body;
            if state["runs"] == false {
                return state;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the reading does not end");
    };
    let state = read("0001", "K1").await;
    assert_eq!(
        (&state["ready"], &state["key"]),
        (&json!(true), &json!("K2"))
    );
    let state = read("0002", "K1").await;
    assert_eq!(
        (&state["ready"], &state["key"]),
        (&json!(true), &json!("K2"))
    );
    let state = read("0001", "K2x").await;
    assert!(
        state["problem"]
            .as_str()
            .unwrap()
            .contains("nu a primit cheia")
    );
    assert_eq!(state["key"], "K2", "it comes back");

    // The user made another one there, and it is taken.
    *good.lock().unwrap() = "K9".to_owned();
    let state = read("0001", "K9").await;
    assert_eq!(
        (&state["ready"], &state["key"]),
        (&json!(true), &Value::Null)
    );
    let state = server.get("/api/saga/web/0002", &admin).await.body;
    assert_eq!(state["key"], "K2", "what was not tried is not forgotten");
}

/// A second Admin can begin again or forget what the first one read. The new key of the first
/// stays with him, and work that goes on is not taken away.
#[tokio::test]
async fn another_admin_takes_no_key_and_no_work_that_goes_on() {
    let (server, admin) = Server::started().await;
    let (way, _) = service(0);
    let server = server.with_web(way);
    let mut other = json!({ "name": "AL DOILEA" });
    let (id, second) = server.user(&admin, other.clone()).await;
    other["admin"] = json!(true);
    server.put(&format!("/api/users/{id}"), &admin, other).await;
    server.post(WEB, &admin, begin()).await;
    until(&server, &admin, |s| s["runs"] == false).await;
    server.send("DELETE", WEB, &second, "", &[]).await;
    let state = server.get(WEB, &admin).await.body;
    assert!(empty(&state) && state["key"] == NEW, "{state}");

    // While it is written nobody begins again, forgets it or writes it twice.
    server.post(WEB, &admin, begin()).await;
    until(&server, &admin, |s| s["runs"] == false).await;
    let take = format!("{WEB}/take");
    let (taken, begun, forgotten, twice) = tokio::join!(
        server.post(&take, &admin, json!({})),
        async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            server.post(WEB, &second, begin()).await
        },
        async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            server.send("DELETE", WEB, &second, "", &[]).await
        },
        async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            server.post(&take, &second, json!({})).await
        },
    );
    assert_eq!(taken.status, StatusCode::OK, "{}", taken.body);
    // Too late to forget it is no harm; in the middle it is refused.
    drop(forgotten);
    for reply in [begun, twice] {
        assert!(!reply.status.is_success(), "{}", reply.body);
    }
}

/// A yes to one question is no yes to another, and no `no` either: what was shown is what comes.
#[tokio::test]
async fn what_is_written_after_a_question_is_what_was_shown() {
    let (server, admin) = Server::started().await;
    let (way, _) = service(0);
    let server = server.with_web(way);
    let typed = json!({
        "account": "5311",
        "initial": { "debit": "5.00", "credit": "0.00" },
        "prior": { "debit": "5.00", "credit": "0.00" },
    });
    let put = server
        .put("/api/companies/0001/opening", &admin, typed)
        .await;
    assert!(put.status.is_success(), "{}", put.body);
    server.post(WEB, &admin, begin()).await;
    let shown = until(&server, &admin, |s| s["runs"] == false).await;
    let customers = |report: &Value| report["lists"][2].clone();
    // Its fiscal code has a wrong digit, which the program asks about.
    assert_eq!(customers(&shown["report"])["added"], 1, "{shown}");
    let take = format!("{WEB}/take");
    let asked = server.post(&take, &admin, json!({})).await;
    assert_eq!(asked.status, StatusCode::CONFLICT, "{}", asked.body);
    let key = asked.body["key"].as_str().unwrap();
    let taken = server
        .send("POST", &take, &admin, "{}", &[("confirmed", key)])
        .await;
    assert_eq!(taken.status, StatusCode::OK, "{}", taken.body);
    assert_eq!(taken.body["lists"], shown["report"]["lists"]);
    assert_eq!(taken.body["refused"], shown["report"]["refused"]);
}

#[tokio::test]
async fn only_what_can_be_taken_is_asked_for() {
    let (server, admin) = Server::started().await;
    let (way, asked) = service(0);
    let server = server.with_web(way);
    let elsewhere = server.post("/api/saga/web/0099", &admin, begin()).await;
    assert_eq!(elsewhere.status, StatusCode::NOT_FOUND);
    for (change, said) in [
        (json!({ "start": "2999-01" }), "nu s-a terminat"),
        (
            json!({ "balances": false, "stock": true }),
            "odată cu soldurile",
        ),
    ] {
        let mut body = begin();
        for (key, value) in change.as_object().unwrap() {
            body[key] = value.clone();
        }
        let reply = server.post(WEB, &admin, body).await;
        assert!(error(&reply).contains(said), "{}", reply.body);
    }
    // A key that cannot be one is not sent either.
    let mut body = begin();
    body["key"] = json!("  ");
    let reply = server.post(WEB, &admin, body).await;
    assert!(error(&reply).contains("Cheia de acces"), "{}", reply.body);
    assert!(empty(&server.get(WEB, &admin).await.body));
    assert!(asked.lock().unwrap().is_empty());
}
