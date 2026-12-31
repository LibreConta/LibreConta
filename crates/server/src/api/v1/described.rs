//! Every operation of the public API has its shape, and is called here with real data, so
//! that the shape is learned from the program and held against it.
#![allow(clippy::unwrap_used)]

mod books;
mod einvoice;
mod records;
mod staff;
mod stock;
mod trade;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use super::super::security_tests::Server;
use super::table::{SHAPES, TABLE};

/// The operations of which the description says nothing yet: an operation that changes
/// something has no shape of its request, a `GET` none of its answer. The list only gets
/// shorter.
const NOT_SEEN: &[&str] = &[
    // They need ANAF, the national bank, VIES, a shop or a courier, and the tests go nowhere.
    // A message of SPV also comes only from ANAF.
    "GET /efactura/documents/{id}/pdf",
    "PUT /efactura/messages/{id}",
    "GET /efactura/messages/{id}/file",
    "POST /efactura/received/{id}/message",
    "GET /efactura/received/{id}/pdf",
    "POST /efactura/refresh",
    "POST /online/orders",
    "POST /online/statement",
    "POST /online/stock",
    "POST /rates/bnr",
    "POST /rates/fetch",
    "POST /reges/messages",
    "POST /reges/messages/all",
    "POST /reges/send",
    "GET /transports/messages",
    "POST /transports/{id}/check",
    "POST /transports/{id}/send",
    "POST /vies/check",
    // The signing program of ANAF opens a window on the computer.
    "POST /declaration-sign",
    // It takes an old Excel workbook, which no test of the server writes. Its answer is that
    // of `POST /assets/import`, which is held.
    "POST /assets/import-xls",
];

#[test]
fn each_operation_is_described_but_those_of_the_list() {
    let described = |method: &Method, key: &str| {
        SHAPES.get(key).is_some_and(|known| {
            // A change that was once done shows what it takes, also when it takes nothing.
            method != Method::GET || known.given.is_some() || known.gives.is_some()
        })
    };
    let missing: Vec<String> = TABLE
        .0
        .iter()
        .map(|o| (&o.method, format!("{} {}", o.method, o.path)))
        .filter(|(method, key)| !described(method, key))
        .map(|(_, key)| key)
        .collect();
    let new: Vec<&String> = missing
        .iter()
        .filter(|m| !NOT_SEEN.contains(&m.as_str()))
        .collect();
    assert!(
        new.is_empty(),
        "nothing is known of these operations: call them in a test of api/v1/described and \
         renew the shapes, see api/v1/shapes.rs: {new:#?}"
    );
    let known: Vec<&&str> = NOT_SEEN
        .iter()
        .filter(|n| !missing.iter().any(|m| m == *n))
        .collect();
    assert!(
        known.is_empty(),
        "these are described now, or are no operations: take them out of NOT_SEEN: {known:#?}"
    );
}

/// The books of one company, on which operations are called one after the other. What goes
/// wrong is told together at the end.
struct Firm {
    server: Server,
    admin: String,
    /// The company that is called.
    company: &'static str,
    wrong: Vec<String>,
}

impl Firm {
    /// Two companies; the first has its address and its opening validated for 2026-01.
    async fn new() -> Firm {
        Firm::starting("2026-01").await
    }

    /// The same, with books that start in another month.
    async fn starting(month: &str) -> Firm {
        let (server, admin) = Server::started().await;
        let mut firm = Firm {
            server,
            admin,
            company: "0001",
            wrong: Vec::new(),
        };
        let company = json!({ "code": "0001", "name": "Prima SRL", "tax_code": "1235",
            "county": "CJ", "city": "Cluj-Napoca", "address": "Str. 1",
            "trade_register": "J12/1/2020", "caen": "6201", "bank_1": "Banca Exemplu",
            "iban_1": "RO49AAAA1B31007593840000" });
        let reply = firm
            .server
            .put("/api/companies", &firm.admin, company)
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        firm.post("/opening/validation", json!({ "month": month }))
            .await;
        firm
    }

    async fn send(&mut self, method: &str, path: &str, kind: &str, body: &str) -> Value {
        let path = format!("/api/companies/{}{path}", self.company);
        // Every question of the program is answered with yes.
        let headers = [("confirmed", "1"), ("content-type", kind)];
        let headers = if body.is_empty() {
            &headers[..1]
        } else {
            &headers[..]
        };
        let reply = self
            .server
            .send_bytes(method, &path, &self.admin, body.as_bytes(), headers)
            .await;
        if reply.status != StatusCode::OK {
            let why = format!("{method} {path}: {} {}", reply.status, reply.body);
            self.wrong.push(why);
        }
        reply.body
    }

    async fn call(&mut self, method: &str, path: &str, body: Value) -> Value {
        let text = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        self.send(method, path, "application/json", &text).await
    }

    async fn get(&mut self, path: &str) -> Value {
        self.call("GET", path, Value::Null).await
    }

    async fn post(&mut self, path: &str, body: Value) -> Value {
        self.call("POST", path, body).await
    }

    async fn put(&mut self, path: &str, body: Value) -> Value {
        self.call("PUT", path, body).await
    }

    async fn delete(&mut self, path: &str) -> Value {
        self.call("DELETE", path, Value::Null).await
    }

    /// Sends a file, as the screens do when the user picks one.
    async fn file(&mut self, path: &str, text: &str) -> Value {
        self.send("POST", path, "application/octet-stream", text)
            .await
    }

    /// Puts a picture of the goods, sent as the bytes of a file.
    async fn picture(&mut self, name: &str, bytes: &[u8]) {
        let path = format!("/api/companies/0001/goods/images/{name}");
        let headers = [("content-type", "application/octet-stream")];
        let reply = self
            .server
            .send_bytes("PUT", &path, &self.admin, bytes, &headers)
            .await;
        if reply.status != StatusCode::OK {
            self.wrong.push(format!("PUT {path}: {}", reply.status));
        }
    }

    /// Adds a record and gives its number.
    async fn made(&mut self, path: &str, body: Value) -> i64 {
        let answer = self.post(path, body).await;
        answer.as_i64().or(answer["id"].as_i64()).unwrap_or(0)
    }

    fn end(self) {
        assert!(self.wrong.is_empty(), "{:#?}", self.wrong);
    }
}
