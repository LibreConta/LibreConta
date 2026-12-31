//! What must hold whatever a program or an assistant sends: a key stays inside what it was given,
//! a repeated request makes one record, and an assistant books nothing alone. The books are
//! read from their file here, so an answer that only says so is not enough.
#![allow(clippy::unwrap_used)]

use axum::http::StatusCode;
use libreconta_core::company::Companies;
use libreconta_core::document::{Direction, DocumentFilter};
use libreconta_core::ledger::Ledger;
use libreconta_core::partner::PartnerKind;
use libreconta_core::stock::StockKind;
use serde_json::{Value, json};

use super::super::security_tests::{admin_routes, company_routes};
use super::table::TABLE;
use super::tests::{BOOK, Outside, all_rights, entry};

const STOCK: [StockKind; 11] = [
    StockKind::Opening,
    StockKind::Transfer,
    StockKind::Consumption,
    StockKind::Production,
    StockKind::Count,
    StockKind::Use,
    StockKind::Scrap,
    StockKind::Disassembly,
    StockKind::Special,
    StockKind::Adjustment,
    StockKind::Price,
];

impl Outside {
    fn ledger(&self) -> Ledger {
        Companies::open(self.server.folder())
            .unwrap()
            .ledger("0001")
            .unwrap()
    }

    /// What counts in the books: entries, openings, payments and every mark of a validation.
    fn counts(&self) -> Vec<String> {
        let ledger = self.ledger();
        let (from, to) = ("2000-01-01".parse().unwrap(), "2100-01-01".parse().unwrap());
        let mut all = vec![format!(
            "{:?} {:?}",
            ledger.opening().unwrap(),
            ledger.opening_fx().unwrap()
        )];
        for direction in [Direction::In, Direction::Out] {
            for d in ledger
                .documents(direction, &DocumentFilter::default())
                .unwrap()
            {
                if d.validated {
                    let head = (
                        d.id,
                        &d.header.number,
                        d.header.date,
                        d.total,
                        d.vat,
                        d.unpaid,
                    );
                    all.push(format!("{head:?} {:?}", ledger.payments(d.id).unwrap()));
                }
            }
        }
        for kind in STOCK {
            let list = ledger.stock_documents(kind, from, to).unwrap();
            all.extend(
                list.iter()
                    .filter(|d| d.validated)
                    .map(|d| format!("{kind:?} {}", d.id)),
            );
        }
        for asset in ledger.assets().unwrap() {
            all.push(format!(
                "{:?}",
                ledger.validated_asset_events(asset.asset.id).unwrap()
            ));
        }
        all.extend(
            ledger
                .payrolls()
                .unwrap()
                .iter()
                .filter(|p| p.validated)
                .map(|p| format!("{p:?}")),
        );
        all.extend(
            ledger
                .income_payrolls()
                .unwrap()
                .iter()
                .filter(|p| p.validated)
                .map(|p| format!("{p:?}")),
        );
        all.extend(
            ledger
                .entries(from, to)
                .unwrap()
                .iter()
                .map(|e| format!("{e:?}")),
        );
        all
    }

    fn entries(&self, document: &str) -> usize {
        let (from, to) = ("2000-01-01".parse().unwrap(), "2100-01-01".parse().unwrap());
        let all = self.ledger().entries(from, to).unwrap();
        all.iter().filter(|e| e.document == document).count()
    }

    /// The files themselves, with what waits in their journals.
    fn files(&self, names: &[&str]) -> Vec<Vec<u8>> {
        let read =
            |name: String| std::fs::read(self.server.folder().join(name)).unwrap_or_default();
        names
            .iter()
            .flat_map(|n| [read((*n).to_owned()), read(format!("{n}-wal"))])
            .collect()
    }

    async fn waiting(&self) -> Vec<Value> {
        let list = self.server.get("/api/approvals", &self.admin).await.body;
        list["waiting"].as_array().unwrap().clone()
    }

    /// Does it as the Admin at the screens.
    async fn admin(&self, method: &str, path: &str, body: Value) -> Value {
        let path = format!("/api/companies/0001{path}");
        let text = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        let reply = self
            .server
            .send(method, &path, &self.admin, &text, &[("confirmed", "1")])
            .await;
        assert_eq!(
            reply.status,
            StatusCode::OK,
            "{method} {path}: {}",
            reply.body
        );
        reply.body
    }
}

fn filled(path: &str) -> String {
    let part = |p: &str| match p {
        "{month}" => "2026-01".to_owned(),
        p if p.starts_with('{') => "1".to_owned(),
        p => p.to_owned(),
    };
    path.split('/').map(part).collect::<Vec<_>>().join("/")
}

/// A key stays inside what it was given.
mod keys {
    use super::*;

    #[tokio::test]
    async fn a_key_reaches_no_operation_of_another_company() {
        let all = Outside::new().await;
        let before = all.files(&["0002/registre.db"]);
        for kind in ["program", "assistant"] {
            let given = json!({ "kind": kind, "personal": true, "companies": ["0001"] });
            let (_, key) = all.key(kind, given).await;
            for operation in &TABLE.0 {
                let path = format!("/api/v1/companies/0002{}", filled(operation.path));
                let reply = all
                    .ask(&key, operation.method.as_str(), &path, Value::Null)
                    .await;
                assert_eq!(
                    reply.status,
                    StatusCode::FORBIDDEN,
                    "{} {path}: {}",
                    operation.method,
                    reply.body
                );
            }
        }
        assert!(all.waiting().await.is_empty(), "and nobody is asked for it");
        assert!(all.files(&["0002/registre.db"]) == before);
    }

    /// A takeover works in one company and reads another one.
    #[tokio::test]
    async fn a_key_reads_no_other_company_through_its_own() {
        let all = Outside::new().await;
        // Balances that a new year can begin with.
        all.admin("DELETE", "/entries/1", Value::Null).await;
        let goods =
            json!({ "date": "2026-01-05", "debit": "371", "credit": "401", "amount": "777.77" });
        all.admin("POST", "/entries", goods).await;
        let before = all.files(&["0002/registre.db"]);
        let body = json!({ "source": "0001", "month": "2027-01" });
        let ways = ["/opening/take-over", "/goods/opening-stock/take-over"];
        let mut read = Vec::new();
        for kind in ["program", "assistant"] {
            let (_, key) = all
                .key(kind, json!({ "kind": kind, "companies": ["0002"] }))
                .await;
            for way in ways {
                let path = format!("/api/v1/companies/0002{way}");
                let reply = all
                    .with(&key, "POST", &path, body.clone(), &[("confirmed", "1")])
                    .await;
                if reply.status != StatusCode::FORBIDDEN {
                    read.push(format!("{kind} {way}: {} {}", reply.status, reply.body));
                }
            }
        }
        assert!(
            read.is_empty(),
            "company 0001 was read with a key for 0002: {read:#?}"
        );
        assert!(all.waiting().await.is_empty(), "and nobody is asked for it");
        assert!(all.files(&["0002/registre.db"]) == before);
        // A key for both companies takes it over.
        let (_, both) = all
            .key("ambele", json!({ "companies": ["0001", "0002"] }))
            .await;
        let path = format!("/api/v1/companies/0002{}", ways[0]);
        let reply = all
            .with(&both, "POST", &path, body, &[("confirmed", "1")])
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        assert!(all.files(&["0002/registre.db"]) != before);
    }

    #[tokio::test]
    async fn a_key_opens_nothing_of_the_settings_by_any_address() {
        let all = Outside::new().await;
        let (_, key) = all.key("tot", json!({ "personal": true })).await;
        let bearer = format!("Bearer {key}");
        let files = || all.files(&["utilizatori.db", "societati.db"]);
        let before = files();
        // As it stands, and as if it were part of the API.
        for (method, path, body) in admin_routes() {
            let direct = all
                .server
                .send(method, path, "", body, &[("authorization", &bearer)])
                .await;
            assert_eq!(direct.status, StatusCode::UNAUTHORIZED, "{method} {path}");
            let inside = path.replacen("/api", "/api/v1", 1);
            let inside = all
                .server
                .send(method, &inside, "", body, &[("authorization", &bearer)])
                .await;
            let closed = matches!(
                inside.status,
                StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED | StatusCode::FORBIDDEN
            ) || path.starts_with("/api/companies") && *method == "GET";
            assert!(closed, "{method} {path}: {} {}", inside.status, inside.body);
        }
        let [_, admin_of_company] = company_routes();
        for (method, path) in admin_of_company {
            let reply = all
                .ask(&key, method, &format!("{BOOK}{path}"), json!({}))
                .await;
            assert!(
                matches!(
                    reply.status,
                    StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED | StatusCode::FORBIDDEN
                ),
                "{method} {path}: {} {}",
                reply.status,
                reply.body
            );
        }
        assert!(files() == before);
    }

    #[tokio::test]
    async fn a_key_without_rights_changes_nothing_by_any_operation() {
        let all = Outside::new().await;
        let before = all.files(&["0001/registre.db"]);
        for kind in ["program", "assistant"] {
            let (_, key) = all
                .key(
                    kind,
                    json!({ "kind": kind, "personal": true, "rights": {} }),
                )
                .await;
            for operation in TABLE.0.iter().filter(|o| !o.read) {
                let path = format!("{BOOK}{}", filled(operation.path));
                let body =
                    json!({ "direction": "in", "kind": "consumption", "ids": [1], "name": "X" });
                let reply = all
                    .with(
                        &key,
                        operation.method.as_str(),
                        &path,
                        body,
                        &[("confirmed", "1")],
                    )
                    .await;
                assert!(
                    !reply.status.is_server_error(),
                    "{} {path}: {}",
                    operation.method,
                    reply.body
                );
                // What needs only the right to read may be asked for: what leaves the program, and
                // the split of a dividend, which is only calculated.
                let reads = operation.outside || operation.path == "/dividends/split";
                let asks = reply.status == StatusCode::ACCEPTED && !reads;
                assert!(!asks, "{} {path} asks a person", operation.method);
            }
        }
        assert!(all.files(&["0001/registre.db"]) == before);
    }

    #[tokio::test]
    async fn a_key_ends_with_its_last_day_and_follows_its_user() {
        let all = Outside::new().await;
        let today = chrono::Local::now().date_naive();
        let day = |back: i64| (today - chrono::Duration::days(back)).to_string();
        let rights = json!({ "add": true });
        let (user, _) = all
            .server
            .user(&all.admin, json!({ "name": "ANA", "rights": rights }))
            .await;
        let named = |until: String| json!({ "name": "magazin", "kind": "assistant", "user": user, "per_minute": 6000, "rights": all_rights(), "until": until });
        let (id, key) = all.key("magazin", named(day(0))).await;
        let doors = || async {
            let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} });
            [
                all.ask(&key, "GET", "/api/v1/companies", Value::Null)
                    .await
                    .status,
                all.ask(&key, "GET", &format!("{BOOK}/accounts"), Value::Null)
                    .await
                    .status,
                all.ask(&key, "POST", "/mcp", call).await.status,
            ]
        };
        assert_eq!(doors().await, [StatusCode::OK; 3], "the last day counts");
        let path = format!("/api/automation/keys/{id}");
        let ended = all.server.put(&path, &all.admin, named(day(1))).await;
        assert_eq!(ended.status, StatusCode::OK, "{}", ended.body);
        assert_eq!(doors().await, [StatusCode::UNAUTHORIZED; 3]);
        all.server.put(&path, &all.admin, named(day(-30))).await;
        assert_eq!(doors().await, [StatusCode::OK; 3]);
        // Without its user there is nobody in whose name it could work.
        let gone = all
            .server
            .send("DELETE", &format!("/api/users/{user}"), &all.admin, "", &[])
            .await;
        assert_eq!(gone.status, StatusCode::OK, "{}", gone.body);
        let left = doors().await;
        assert_eq!(
            (left[0], left[1]),
            (StatusCode::UNAUTHORIZED, StatusCode::UNAUTHORIZED)
        );
    }
}

/// The same request makes one record.
mod repeats {
    use super::*;

    #[tokio::test]
    async fn many_at_once_and_one_that_hangs_up_make_one_record() {
        let all = Outside::new().await;
        let (_, key) = all.key("magazin", json!({})).await;
        let path = format!("{BOOK}/entries");
        let count = |document: &str| all.entries(document);
        let named = |document: &str| {
            let mut entry = entry("7.00");
            entry["document"] = json!(document);
            entry
        };
        let repeat = [("idempotency-key", "deodata")];
        let sent = (0..12).map(|_| all.with(&key, "POST", &path, named("D1"), &repeat));
        let mut good = 0;
        for reply in futures_all(sent).await {
            match reply.status {
                StatusCode::OK => good += 1,
                StatusCode::CONFLICT => assert_eq!(reply.body["code"], "in_progress"),
                other => panic!("{other}: {}", reply.body),
            }
        }
        assert!(good >= 1);
        assert_eq!(count("D1"), 1);

        // The other side hangs up at every moment, and asks again until it knows.
        for wait in 0..40 {
            let (document, name) = (format!("H{wait}"), format!("inchis-{wait}"));
            let repeat = [("idempotency-key", name.as_str())];
            let first = all.with(&key, "POST", &path, named(&document), &repeat);
            let _ = tokio::time::timeout(std::time::Duration::from_micros(wait * 150), first).await;
            let mut tries = 0;
            loop {
                let again = all
                    .with(&key, "POST", &path, named(&document), &repeat)
                    .await;
                if again.status == StatusCode::OK {
                    break;
                }
                assert_eq!(again.body["code"], "in_progress", "{}", again.body);
                tries += 1;
                assert!(tries < 2000, "nobody finishes the first one");
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            assert_eq!(count(&document), 1, "{document}");
        }
    }

    /// Runs them side by side, in the order in which they are given.
    async fn futures_all<F: Future>(all: impl Iterator<Item = F>) -> Vec<F::Output> {
        let mut all: Vec<_> = all.map(|f| (Box::pin(f), None)).collect();
        std::future::poll_fn(|cx| {
            let mut waits = false;
            for (future, done) in &mut all {
                if done.is_none() {
                    match future.as_mut().poll(cx) {
                        std::task::Poll::Ready(value) => *done = Some(value),
                        std::task::Poll::Pending => waits = true,
                    }
                }
            }
            if waits {
                std::task::Poll::Pending
            } else {
                std::task::Poll::Ready(())
            }
        })
        .await;
        all.into_iter().map(|(_, done)| done.unwrap()).collect()
    }

    #[tokio::test]
    async fn a_question_and_a_refusal_do_not_use_up_the_repeat_key() {
        let all = Outside::new().await;
        let (_, key) = all.key("magazin", json!({})).await;
        let path = format!("{BOOK}/customers");
        let count = || {
            let all = all.ledger().partners(PartnerKind::Customer).unwrap();
            all.iter().filter(|p| p.name == "Partener Nou SRL").count()
        };
        let body = json!({ "name": "Partener Nou SRL" });
        let repeat = ("idempotency-key", "client-1");
        let asked = all.with(&key, "POST", &path, body.clone(), &[repeat]).await;
        assert_eq!(asked.body["code"], "question", "{}", asked.body);
        assert_eq!(count(), 0);
        let answer = asked.body["key"].as_str().unwrap().to_owned();
        let answered = [repeat, ("confirmed", answer.as_str())];
        let first = all.with(&key, "POST", &path, body.clone(), &answered).await;
        assert_eq!(first.status, StatusCode::OK, "{}", first.body);
        // With the answer and without it: it is the same request.
        for more in [&answered[..], &[repeat]] {
            let again = all.with(&key, "POST", &path, body.clone(), more).await;
            assert_eq!((again.status, &again.body), (StatusCode::OK, &first.body));
        }
        assert_eq!(count(), 1);
        // What waits for a person is asked for once.
        let (_, assistant) = all.key("claude", json!({ "kind": "assistant" })).await;
        for _ in 0..3 {
            let path = format!("{BOOK}/entries");
            let reply = all
                .with(&assistant, "POST", &path, entry("5.00"), &[repeat])
                .await;
            assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.body);
        }
        assert_eq!(all.waiting().await.len(), 1);
    }
}

/// An assistant books nothing alone.
mod assistants {
    use super::*;

    /// A machine that was scrapped, with the scrapping validated and not booked.
    async fn scrapped(all: &Outside) {
        let asset = json!({ "id": 0, "number": "", "name": "STRUNG", "document": "", "warehouse": null, "class": "2.2.9.",
            "date": "2026-01-05", "value": "12000", "months": 100, "method": "linear", "account": null,
            "depreciation_account": null, "expense_account": null, "remaining": null, "remaining_months": null });
        all.admin("POST", "/assets", asset).await;
        let event = json!({ "id": 0, "asset": 1, "kind": "scrapping", "date": "2026-01-20", "document": "PV1", "amount": "0", "months": 0, "note": "" });
        all.admin("POST", "/assets/1/events", event).await;
        all.admin("POST", "/assets/1/events/1/validation", json!({}))
            .await;
    }

    #[tokio::test]
    async fn what_an_assistant_would_book_at_once_waits_for_a_person() {
        let all = Outside::new().await;
        scrapped(&all).await;
        let (_, key) = all
            .key("claude", json!({ "kind": "assistant", "personal": true }))
            .await;
        let before = all.counts();
        let asked = [
            ("POST", "/assets/1/events/1/entries", json!({})),
            (
                "PUT",
                "/fx/opening",
                json!({ "account": "5124", "currency": "EUR", "amount": "100" }),
            ),
            ("POST", "/documents/validation", json!({ "ids": [1] })),
            ("POST", "/entries", entry("5.00")),
        ];
        let mut alone = Vec::new();
        for (method, path, body) in &asked {
            let reply = all
                .ask(&key, method, &format!("{BOOK}{path}"), body.clone())
                .await;
            if reply.status != StatusCode::ACCEPTED {
                alone.push(format!("{method} {path}: {} {}", reply.status, reply.body));
            }
        }
        assert!(
            all.counts() == before && alone.is_empty(),
            "done without a person: {alone:#?}"
        );
        assert_eq!(all.waiting().await.len(), asked.len());

        // The person approves the first one, and then it is booked.
        let first = all.waiting().await[0].clone();
        let done = all
            .server
            .post(
                &format!("/api/approvals/{}", first["id"]),
                &all.admin,
                json!({ "seen": first["seen"] }),
            )
            .await;
        assert_eq!(done.status, StatusCode::OK, "{}", done.body);
        assert_eq!(all.counts().len(), before.len() + 1);
    }

    /// Everything that an assistant can call, one after the other, with bodies that fit the test
    /// records as far as one body can.
    #[tokio::test]
    async fn no_operation_of_an_assistant_changes_what_counts() {
        let all = Outside::new().await;
        let line = json!({ "name": "Servicii", "unit": "buc", "rate": "21.00", "quantity": "1", "price": "100.00", "value": "100.00", "vat": "21.00", "total": "121.00", "account": "628" });
        all.admin("POST", "/documents/1/lines", line.clone()).await;
        all.admin("POST", "/documents/validation", json!({ "ids": [1] }))
            .await;
        scrapped(&all).await;
        let (_, key) = all
            .key("claude", json!({ "kind": "assistant", "personal": true }))
            .await;
        let before = all.counts();
        let bodies = [
            json!({}),
            json!({ "ids": [1], "id": 1, "direction": "in", "kind": "consumption", "number": "F1", "partner": 1, "date": "2026-01-05",
                "month": "2026-01", "warehouse": 1, "quantity": "1", "price": "1", "amount": "1.00", "account": "5311",
                "currency": "EUR", "name": "X", "document": "X", "debit": "628", "credit": "401", "source": "0002" }),
            line,
            json!([]),
        ];
        let mut seen = Vec::new();
        for trial in ["false", "true"] {
            for operation in TABLE.0.iter().filter(|o| !o.read) {
                for body in &bodies {
                    let path = format!("{BOOK}{}", filled(operation.path));
                    let more = [("confirmed", "1"), ("check-only", trial)];
                    all.with(&key, operation.method.as_str(), &path, body.clone(), &more)
                        .await;
                }
                let path = operation.path;
                // To read the books takes long, and most of these leave the file as it was.
                let file = all.files(&["0001/registre.db"]);
                if file == seen {
                    continue;
                }
                seen = file;
                assert!(
                    all.counts() == before,
                    "{} {path}, trial: {trial}",
                    operation.method
                );
            }
        }
        // Nor does it decide about its own requests.
        let bearer = format!("Bearer {key}");
        let first = all.waiting().await[0]["id"].clone();
        for path in [
            format!("/api/approvals/{first}"),
            format!("/api/v1/approvals/{first}"),
        ] {
            let reply = all
                .server
                .send("POST", &path, "", "{}", &[("authorization", &bearer)])
                .await;
            assert!(
                matches!(
                    reply.status,
                    StatusCode::UNAUTHORIZED | StatusCode::NOT_FOUND
                ),
                "{path}"
            );
        }
        assert!(all.counts() == before);
    }
}

/// Each message is delivered, or marked as failed after its last attempt.
mod messages {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use libreconta_core::feed::Place;

    use super::*;
    use crate::hooks::Post;

    /// The other side: what it heard, by address, and what it answers.
    #[derive(Default)]
    struct Heard {
        all: Mutex<HashMap<String, usize>>,
        deaf: Vec<&'static str>,
    }

    impl Post for Heard {
        fn post(&self, url: &str, _: &[(&str, String)], _: &str) -> Result<u16, String> {
            *self.all.lock().unwrap().entry(url.to_owned()).or_default() += 1;
            match self.deaf.contains(&url) {
                true => Err("nu a răspuns la timp".to_owned()),
                false => Ok(200),
            }
        }
    }

    impl Heard {
        fn times(&self, url: &str) -> usize {
            self.all
                .lock()
                .unwrap()
                .get(url)
                .copied()
                .unwrap_or_default()
        }
    }

    const FIRST: &str = "https://unu.example/x";
    const SECOND: &str = "https://doi.example/x";

    impl Outside {
        async fn hook(&self, url: &str, company: &str, events: &[&str]) -> i64 {
            let hook = json!({ "name": url, "url": url, "company": company, "events": events });
            let made = self
                .server
                .post("/api/automation/webhooks", &self.admin, hook)
                .await;
            assert_eq!(made.status, StatusCode::OK, "{}", made.body);
            made.body["id"].as_i64().unwrap()
        }

        async fn deliveries(&self, hook: i64) -> Vec<Value> {
            let path = format!("/api/automation/webhooks/{hook}/deliveries");
            let list = self.server.get(&path, &self.admin).await.body;
            list.as_array().unwrap().clone()
        }

        async fn validated(&self) {
            let line = json!({ "name": "Servicii", "unit": "buc", "rate": "21.00", "quantity": "1", "price": "100.00", "value": "100.00", "vat": "21.00", "total": "121.00", "account": "628" });
            self.admin("POST", "/documents/1/lines", line).await;
            self.admin("POST", "/documents/validation", json!({ "ids": [1] }))
                .await;
        }
    }

    /// The document of a message can be gone before the message is made.
    #[tokio::test]
    async fn a_document_that_is_gone_stops_no_message() {
        let all = Outside::new().await;
        let kinds = [
            "document.validated",
            "document.devalidated",
            "month.closed",
            "payment.made",
        ];
        let first = all.hook(FIRST, "0001", &kinds).await;
        all.hook(SECOND, "0002", &kinds).await;
        let (gateway, heard) = (all.server.gateway(), Heard::default());
        gateway.send_round(&heard).unwrap();
        all.validated().await;
        all.admin("POST", "/documents/1/devalidation", json!({}))
            .await;
        all.admin("DELETE", "/documents/1", Value::Null).await;
        validated_in_the_second(&all).await;
        let said: Vec<_> = (0..3).map(|_| gateway.send_round(&heard)).collect();
        assert_eq!(
            heard.times(SECOND),
            1,
            "the other company waits for ever: {said:?}"
        );
        // What happened after it in the same company is told too.
        let head = json!({ "direction": "in", "number": "F3", "partner": 1, "date": "2026-01-06" });
        let id = all.admin("POST", "/documents", head).await["id"].clone();
        let line = json!({ "name": "Servicii", "unit": "buc", "rate": "21.00", "quantity": "1", "price": "100.00", "value": "100.00", "vat": "21.00", "total": "121.00", "account": "628" });
        all.admin("POST", &format!("/documents/{id}/lines"), line)
            .await;
        all.admin("POST", "/documents/validation", json!({ "ids": [id] }))
            .await;
        let said = gateway.send_round(&heard);
        let told = all.deliveries(first).await;
        let of = |number: &str| {
            told.iter()
                .filter(|d| d["body"].as_str().unwrap().contains(number))
                .count()
        };
        assert_eq!(of("\"F3\""), 1, "{said:?} {told:#?}");
    }

    /// Validates a purchase of 0002, which has no records yet.
    async fn validated_in_the_second(all: &Outside) {
        let line = json!({ "name": "Servicii", "unit": "buc", "rate": "21.00", "quantity": "1", "price": "100.00", "value": "100.00", "vat": "21.00", "total": "121.00", "account": "628" });
        for (path, body) in [
            ("/opening/validation", json!({ "month": "2026-01" })),
            ("/suppliers", json!({ "name": "Partener Nou SRL" })),
            (
                "/documents",
                json!({ "direction": "in", "number": "F2", "partner": 1, "date": "2026-01-05" }),
            ),
            ("/documents/1/lines", line),
            ("/documents/validation", json!({ "ids": [1] })),
        ] {
            let path = format!("/api/companies/0002{path}");
            let reply = all.server.post(&path, &all.admin, body).await;
            assert_eq!(reply.status, StatusCode::OK, "{path}: {}", reply.body);
        }
    }

    #[tokio::test]
    async fn damaged_books_hold_up_no_other_company() {
        let all = Outside::new().await;
        let kinds = ["document.validated"];
        all.hook(FIRST, "0001", &kinds).await;
        all.hook(SECOND, "0002", &kinds).await;
        let (gateway, heard) = (all.server.gateway(), Heard::default());
        gateway.send_round(&heard).unwrap();
        all.validated().await;
        validated_in_the_second(&all).await;
        // One page of the file is damaged: it still opens, and the messages cannot be read.
        let file = all.server.folder().join("0001/registre.db");
        let whole = std::fs::read(&file).unwrap();
        let place = gateway.store().place("0001").unwrap().unwrap();
        let place: Place = serde_json::from_str(&place).unwrap();
        let damaged = (1..whole.len() / 4096).any(|page| {
            let mut books = whole.clone();
            books[page * 4096..(page + 1) * 4096].fill(0x55);
            std::fs::write(&file, books).unwrap();
            let ledger = Companies::open(all.server.folder()).unwrap().ledger("0001");
            ledger.is_ok_and(|l| l.events(&place).is_err())
        });
        assert!(damaged, "no page that only the messages need");

        // The program that still has the good pages in memory does not see it, so each round
        // opens the books anew here, as after a start.
        let round = || {
            crate::hooks::round(
                &|work| work(&mut gateway.store()),
                &|code| Companies::open(all.server.folder())?.ledger(code),
                &heard,
            )
        };
        let said: Vec<_> = (0..3).map(|_| round()).collect();
        assert_eq!(
            heard.times(SECOND),
            1,
            "the other company waits for ever: {said:?}"
        );
        assert!(
            said.iter().all(Result::is_err),
            "and the fault is told: {said:?}"
        );
    }

    /// Its further attempts are tried in the core, where the time can be moved.
    #[tokio::test]
    async fn a_deaf_address_holds_up_nobody() {
        let all = Outside::new().await;
        let kinds = ["document.validated"];
        let deaf = all.hook(FIRST, "0001", &kinds).await;
        let good = all.hook(SECOND, "0001", &kinds).await;
        let gateway = all.server.gateway();
        let heard = Heard {
            deaf: vec![FIRST],
            ..Heard::default()
        };
        gateway.send_round(&heard).unwrap();
        all.validated().await;
        for _ in 0..3 {
            gateway.send_round(&heard).unwrap();
        }
        assert_eq!((heard.times(FIRST), heard.times(SECOND)), (1, 1));
        assert_eq!(all.deliveries(good).await[0]["state"], "delivered");
        let waits = all.deliveries(deaf).await.remove(0);
        assert_eq!(
            (&waits["state"], &waits["attempts"]),
            (&json!("waiting"), &json!(1))
        );
        assert!(waits["next"].is_string(), "{waits}");
    }
}
