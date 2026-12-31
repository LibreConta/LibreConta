//! The limits of a user, the values that a page must survive and the secrets, against the
//! real router.
#![allow(clippy::unwrap_used)]

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::Request;
use libreconta_core::company::Companies;
use serde_json::{Value, json};
use tower::ServiceExt;

use super::access::Auth;

const PASSWORD: &str = "parola-de-test";
const FILE: &str = "application/octet-stream";

/// Sending by e-mail, with the same server of the tests.
#[path = "mail_tests.rs"]
mod mail_tests;

struct Server {
    app: Router,
    folder: tempfile::TempDir,
}

struct Session {
    cookie: String,
    proof: String,
}

impl Server {
    async fn send(
        &self,
        who: Option<&Session>,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
    ) -> (u16, Vec<u8>, String) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "127.0.0.1:7340");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        if let Some(session) = who {
            request = request
                .header("cookie", &session.cookie)
                .header("x-session", &session.proof);
        }
        let request = request.body(Body::from(body)).unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let cookie = response
            .headers()
            .get("set-cookie")
            .map(|v| v.to_str().unwrap().split(';').next().unwrap().to_owned())
            .unwrap_or_default();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, bytes.to_vec(), cookie)
    }

    async fn upload(&self, who: &Session, path: &str, body: Vec<u8>) -> (u16, String) {
        let kind = [("content-type", FILE)];
        let (status, bytes, _) = self.send(Some(who), "POST", path, &kind, body).await;
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn login(&self, path: &str, body: Value) -> Session {
        let kind = [("content-type", "application/json")];
        let (status, bytes, cookie) = self
            .send(None, "POST", path, &kind, body.to_string().into_bytes())
            .await;
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&bytes));
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        Session {
            cookie,
            proof: body["proof"].as_str().unwrap().to_owned(),
        }
    }

    /// A request about the company 0001, or about none when the path starts with `/api`.
    /// Partners are added here with a name alone, so the question about their address is answered.
    async fn ask(&self, who: &Session, method: &str, path: &str, body: Value) -> (u16, Value) {
        let partner = path.contains("/suppliers") || path.contains("/customers");
        self.asked(who, method, path, body, partner).await
    }

    async fn asked(
        &self,
        who: &Session,
        method: &str,
        path: &str,
        body: Value,
        confirmed: bool,
    ) -> (u16, Value) {
        let path = if path.starts_with("/api/") {
            path.to_owned()
        } else {
            format!("/api/companies/0001{path}")
        };
        let mut headers = Vec::new();
        if confirmed {
            headers.push(("confirmed", "1"));
        }
        let body = if body.is_null() {
            Vec::new()
        } else {
            headers.push(("content-type", "application/json"));
            body.to_string().into_bytes()
        };
        let (status, bytes, _) = self.send(Some(who), method, &path, &headers, body).await;
        let value = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
        (status, value)
    }

    async fn done(&self, who: &Session, method: &str, path: &str, body: Value) -> Value {
        let (status, value) = self.ask(who, method, path, body).await;
        assert_eq!(status, 200, "{method} {path}: {value}");
        value
    }

    async fn started() -> (Server, Session) {
        let folder = tempfile::tempdir().unwrap();
        let companies = Companies::open(folder.path()).unwrap();
        let auth = Auth::open(folder.path()).unwrap();
        let code = auth.setup_code().unwrap().to_owned();
        let server = Server {
            app: super::app(
                companies,
                auth,
                crate::net::Network::open(folder.path(), 7340).unwrap(),
                std::sync::Arc::default(),
            )
            .unwrap(),
            folder,
        };
        let first = json!({ "code": code, "password": PASSWORD });
        let admin = server.login("/api/setup", first).await;
        let company = json!({ "name": "Prima SRL", "tax_code": "1235", "county": "CJ",
            "city": "Cluj-Napoca", "address": "Str. 1" });
        server.done(&admin, "POST", "/api/companies", company).await;
        let month = json!({ "month": "2026-01" });
        server
            .done(&admin, "POST", "/opening/validation", month)
            .await;
        for (path, body) in [
            ("/suppliers", json!({ "name": "Furnizor" })),
            ("/customers", json!({ "name": "Client" })),
            ("/warehouses", json!({ "name": "Depozit" })),
            ("/warehouses", json!({ "name": "Magazin" })),
            (
                "/items",
                json!({ "name": "Televizor", "item_type": "01", "unit": "BUC", "price": "1000" }),
            ),
            (
                "/items",
                json!({ "name": "Surub", "item_type": "01", "unit": "BUC", "price": "1" }),
            ),
            (
                "/documents",
                json!({ "direction": "in", "number": "F1", "partner": 1, "date": "2026-01-05" }),
            ),
            (
                "/documents",
                json!({ "direction": "out", "number": "V1", "partner": 2, "date": "2026-01-06" }),
            ),
        ] {
            server.done(&admin, "POST", path, body).await;
        }
        (server, admin)
    }

    async fn user(&self, admin: &Session, mut user: Value) -> Session {
        user["admin"] = json!(false);
        if user["rights"].is_null() {
            user["rights"] = json!({ "add": true, "modify": true, "delete": true,
                "validate": true, "devalidate": true, "pay": true, "mail": true });
        }
        let name = user["name"].clone();
        let id = self.done(admin, "POST", "/api/users", user).await["id"].clone();
        let path = format!("/api/users/{id}/password");
        self.done(admin, "PUT", &path, json!({ "password": PASSWORD }))
            .await;
        self.login("/api/login", json!({ "name": name, "password": PASSWORD }))
            .await
    }

    /// A user of the type `Vânzare`, who keeps the sale prices.
    async fn salesman(&self, admin: &Session) -> Session {
        let user = json!({ "name": "VANZATOR", "kind": "vanzare" });
        self.user(admin, user).await
    }
}

/// A sale line of one article of the warehouse 1.
fn line(item: i64, price: &str) -> Value {
    sold(item, "1", price)
}

fn sold(item: i64, quantity: &str, price: &str) -> Value {
    json!({ "item_type": "01", "item": item, "warehouse": 1, "name": "", "unit": "",
        "quantity": quantity, "price": price })
}

/// Goes through every request and lists those that were not refused.
async fn passed(server: &Server, who: &Session, requests: &[(&str, &str, Value)]) -> Vec<String> {
    let mut open = Vec::new();
    for (method, path, body) in requests {
        let (status, _) = server.ask(who, method, path, body.clone()).await;
        if status != 403 {
            open.push(format!("{status} {method} {path}"));
        }
    }
    open
}

// ---------------------------------------------------------------- Sale prices

/// The television costs 1000 lei. The salesman gives the customer a discount of 99 %.
#[tokio::test]
async fn a_discount_of_the_customer_is_a_price_change() {
    let (server, admin) = Server::started().await;
    let sales = server.salesman(&admin).await;
    let (direct, _) = server
        .ask(&sales, "POST", "/documents/2/lines", line(1, "10"))
        .await;
    assert_eq!(direct, 403);
    let customer = json!({ "name": "Client", "discount": "99" });
    let (saved, _) = server.ask(&sales, "PUT", "/customers/2", customer).await;
    assert_eq!(saved, 403);
    let new = json!({ "name": "Alt client", "discount": "99" });
    assert_eq!(server.ask(&sales, "POST", "/customers", new).await.0, 403);
    let (sold, sale) = server
        .ask(&sales, "POST", "/documents/2/lines", line(1, "10"))
        .await;
    assert_eq!(sold, 403, "sold for 10 lei: {sale}");
    // The rest of a customer is the salesman's to change.
    let renamed = json!({ "name": "Client nou nume", "discount": "0" });
    server.done(&sales, "PUT", "/customers/2", renamed).await;
}

/// The same through the import of customers, which has a column for the discount.
#[tokio::test]
async fn an_import_of_customers_brings_no_discount() {
    let (server, admin) = Server::started().await;
    let sales = server.salesman(&admin).await;
    let path = "/api/companies/0001/imports?kind=customers&file=a.csv";
    let file = b"Denumire;Discount\nClient nou;99\n".to_vec();
    server.upload(&sales, path, file).await;
    let customers = server.done(&admin, "GET", "/customers", Value::Null).await;
    let given = customers
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["discount"] == "99.00");
    assert!(given.is_none(), "{given:?}");
}

/// A line of the screw at 1 leu becomes a line of the television at 1 leu.
#[tokio::test]
async fn a_kept_price_belongs_to_the_same_article() {
    let (server, admin) = Server::started().await;
    let sales = server.salesman(&admin).await;
    server
        .done(&sales, "POST", "/documents/2/lines", line(2, "1"))
        .await;
    let (status, sale) = server
        .ask(&sales, "PUT", "/documents/2/lines/1", line(1, "1"))
        .await;
    assert_eq!(status, 403, "{sale}");
    // A price that the Admin typed stays with its article, at any quantity.
    server
        .done(&admin, "PUT", "/documents/2/lines/1", line(1, "500"))
        .await;
    server
        .done(&sales, "PUT", "/documents/2/lines/1", sold(1, "2", "500"))
        .await;
    for other in [line(1, "400"), line(2, "500")] {
        let (status, _) = server
            .ask(&sales, "PUT", "/documents/2/lines/1", other)
            .await;
        assert_eq!(status, 403);
    }
}

/// 21% less VAT is 21% less to pay.
#[tokio::test]
async fn the_vat_rate_of_an_article_belongs_to_its_price() {
    let (server, admin) = Server::started().await;
    let sales = server.salesman(&admin).await;
    let rated = |rate: &str| {
        let mut line = line(1, "1000");
        line["rate"] = json!(rate);
        line
    };
    let (status, sale) = server
        .ask(&sales, "POST", "/documents/2/lines", rated("0"))
        .await;
    assert_eq!(status, 403, "{sale}");
    server
        .done(&sales, "POST", "/documents/2/lines", rated("21"))
        .await;
    let (status, _) = server
        .ask(&sales, "PUT", "/documents/2/lines/1", rated("11"))
        .await;
    assert_eq!(status, 403);
    // A rate that the Admin typed stays with its line.
    server
        .done(&admin, "PUT", "/documents/2/lines/1", rated("11"))
        .await;
    server
        .done(&sales, "PUT", "/documents/2/lines/1", rated("11"))
        .await;
}

/// An article that the salesman adds has no price, and no price makes any price.
#[tokio::test]
async fn an_article_without_a_price_is_not_sold_by_who_keeps_prices() {
    let (server, admin) = Server::started().await;
    let sales = server.salesman(&admin).await;
    let item = json!({ "name": "Nou", "item_type": "01", "unit": "BUC" });
    server.done(&sales, "POST", "/items", item).await;
    for price in ["1", "0"] {
        let (status, _) = server
            .ask(&sales, "POST", "/documents/2/lines", line(3, price))
            .await;
        assert_eq!(status, 403, "{price}");
    }
    let priced = json!({ "name": "Scump", "item_type": "01", "unit": "BUC", "price": "5" });
    assert_eq!(server.ask(&sales, "POST", "/items", priced).await.0, 403);
    let changed = json!({ "name": "Televizor", "item_type": "01", "unit": "BUC", "price": "1" });
    assert_eq!(server.ask(&sales, "PUT", "/items/1", changed).await.0, 403);
    let renamed = json!({ "name": "Televizor mare", "item_type": "01", "unit": "BUC",
        "price": "1000" });
    server.done(&sales, "PUT", "/items/1", renamed).await;
}

/// The till, the orders, the returns, the discount and the storno.
#[tokio::test]
async fn every_way_to_a_sale_line_keeps_the_price() {
    let (server, admin) = Server::started().await;
    let sales = server.salesman(&admin).await;
    let receipt = |price: Value| {
        json!({ "date": "2026-01-07", "partner": 2, "warehouse": 1, "accumulate": true,
            "lines": [{ "item": 1, "quantity": "1", "price": price }] })
    };
    let (status, _) = server
        .ask(&sales, "POST", "/pos/receipts", receipt(json!("1")))
        .await;
    assert_eq!(status, 403);
    for price in [Value::Null, json!("1210")] {
        server
            .done(&sales, "POST", "/pos/receipts", receipt(price))
            .await;
    }

    let order = json!({ "direction": "out", "date": "2026-01-06", "partner": 2 });
    server.done(&sales, "POST", "/orders", order).await;
    let ordered = |price: &str| json!({ "item": 1, "quantity": "1", "price": price });
    let (status, _) = server
        .ask(&sales, "POST", "/orders/1/lines", ordered("1"))
        .await;
    assert_eq!(status, 403);
    server
        .done(&sales, "POST", "/orders/1/lines", ordered("1000"))
        .await;

    // Goods that come back go into a warehouse; a minus without one is a discount.
    server
        .done(&sales, "POST", "/documents/2/lines", sold(1, "-1", "1000"))
        .await;
    let mut loose = sold(1, "-1", "1000");
    loose["warehouse"] = Value::Null;
    let (status, _) = server
        .ask(&sales, "POST", "/documents/2/lines", loose)
        .await;
    assert_eq!(status, 403);

    // A discount on a purchase changes no sale price.
    server
        .done(&admin, "POST", "/documents/1/lines", sold(1, "5", "400"))
        .await;
    let percent = json!({ "kind": "lines", "percent": "10" });
    server
        .done(&sales, "POST", "/documents/1/discount", percent)
        .await;

    // A storno copies the price of the Admin, which is not one of the articles.
    let sale = json!({ "direction": "out", "number": "V2", "partner": 2, "date": "2026-01-07" });
    let id = server.done(&admin, "POST", "/documents", sale).await["id"].clone();
    let path = format!("/documents/{id}/lines");
    server.done(&admin, "POST", &path, line(1, "777")).await;
    let ids = json!({ "ids": [1, id] });
    let (status, answer) = server
        .asked(&admin, "POST", "/documents/validation", ids, true)
        .await;
    assert_eq!(status, 200, "{answer}");
    let path = format!("/documents/{id}/storno");
    server.done(&sales, "POST", &path, json!({})).await;
}

/// The price of one customer does not move with the draft to another one.
#[tokio::test]
async fn a_draft_keeps_no_price_of_another_customer() {
    let (server, admin) = Server::started().await;
    let own = json!({ "prices": [{ "partner": 2, "price": "900" }], "codes": [] });
    server.done(&admin, "PUT", "/items/1/extras", own).await;
    let other = json!({ "name": "Alt client" });
    let other = server.done(&admin, "POST", "/customers", other).await["id"].clone();
    let sales = server.salesman(&admin).await;
    server
        .done(&sales, "POST", "/documents/2/lines", line(1, "900"))
        .await;
    let moved = json!({ "direction": "out", "number": "V1", "partner": other,
        "date": "2026-01-06" });
    let (status, _) = server.ask(&sales, "PUT", "/documents/2", moved).await;
    assert_eq!(status, 403);
}

/// The deposit of a packaging is a price of the program: it moves with its line.
#[tokio::test]
async fn a_draft_with_a_deposit_can_still_change_its_customer() {
    let (server, admin) = Server::started().await;
    let bottle = json!({ "name": "Sticla", "item_type": "GR", "unit": "BUC" });
    server.done(&admin, "POST", "/items", bottle).await;
    let packaging = json!({ "item": 3, "volume": 500, "material": "glass" });
    server.done(&admin, "PUT", "/sgr/items", packaging).await;
    let linked = json!({ "item": 1, "packaging": 3 });
    server.done(&admin, "PUT", "/sgr/items", linked).await;
    let other = json!({ "name": "Alt client" });
    let other = server.done(&admin, "POST", "/customers", other).await["id"].clone();
    let sales = server.salesman(&admin).await;
    server
        .done(&sales, "POST", "/documents/2/lines", line(1, "1000"))
        .await;
    let sale = server
        .done(&admin, "GET", "/documents/2", Value::Null)
        .await;
    assert_eq!(sale["lines"].as_array().unwrap().len(), 2, "{sale}");
    let moved = json!({ "direction": "out", "number": "V1", "partner": other,
        "date": "2026-01-06" });
    server.done(&sales, "PUT", "/documents/2", moved).await;
}

/// A contract has its own prices, and its instalment becomes an invoice with them. The
/// salesman sets none; the contracts of others are still invoiced by the salesman.
#[tokio::test]
async fn a_contract_does_not_set_a_sale_price() {
    let (server, admin) = Server::started().await;
    let sales = server.salesman(&admin).await;
    let kind = json!({ "name": "Vanzare", "income_account": "707" });
    let (status, _) = server
        .ask(&sales, "POST", "/contract-types", kind.clone())
        .await;
    assert_eq!(status, 403);
    server.done(&admin, "POST", "/contract-types", kind).await;
    let contract = |price: &str| {
        json!({ "contract_type": 1, "partner": 2, "installments": 1, "value": price,
            "start": "2026-01-10",
            "lines": [{ "name": "Televizor", "quantity": "1", "price": price }] })
    };
    let (status, _) = server
        .ask(&sales, "POST", "/contracts", contract("1"))
        .await;
    assert_eq!(status, 403);
    let wanted = json!([{ "installment": 1 }]);
    let (status, made) = server
        .ask(&sales, "POST", "/installments/invoices", wanted.clone())
        .await;
    assert_ne!(status, 200, "invoices made: {made}");
    server
        .done(&admin, "POST", "/contracts", contract("1000"))
        .await;
    server
        .done(&sales, "POST", "/installments/invoices", wanted)
        .await;
}

/// A free line has no article, so its price is not looked at: a negative one is a discount.
#[tokio::test]
async fn a_free_line_is_no_discount() {
    let (server, admin) = Server::started().await;
    let sales = server.salesman(&admin).await;
    server
        .done(&sales, "POST", "/documents/2/lines", line(1, "1000"))
        .await;
    let percent = json!({ "kind": "lines", "percent": "99" });
    let (refused, _) = server
        .ask(&sales, "POST", "/documents/2/discount", percent)
        .await;
    assert_eq!(refused, 403);
    let free = |quantity: &str| {
        json!({ "name": "Reducere", "unit": "", "quantity": quantity, "price": "990",
            "account": "707" })
    };
    let (status, made) = server
        .ask(&sales, "POST", "/documents/2/lines", free("-1"))
        .await;
    let sale = server
        .done(&admin, "GET", "/documents/2", Value::Null)
        .await;
    assert_eq!(
        status, 403,
        "{made}, the sale is {}",
        sale["document"]["value"]
    );
    // A free line that adds to the invoice is the salesman's to write.
    server
        .done(&sales, "POST", "/documents/2/lines", free("1"))
        .await;
}

/// A file typed by the salesman is a sale at any price.
#[tokio::test]
async fn an_issued_e_invoice_does_not_set_a_sale_price() {
    let (server, admin) = Server::started().await;
    let sales = server.salesman(&admin).await;
    let file = invoice(("Prima SRL", "RO1235"), ("Client nou SRL", "RO98765438"));
    let path = "/api/companies/0001/efactura/issued?name=1.xml&upload_id=1";
    let (kept, answer) = server.upload(&sales, path, file).await;
    assert_eq!(kept, 200, "{answer}");
    let wanted = json!({ "ids": [1] });
    let (status, made) = server
        .ask(&sales, "POST", "/efactura/issued/accept", wanted)
        .await;
    assert_eq!(status, 403, "{made}");
}

// ---------------------------------------------------------------- Drafts and markup

/// The invoice V1 is not validated. Its export has everything that the paper has.
#[tokio::test]
async fn a_draft_is_not_exported_either() {
    let (server, admin) = Server::started().await;
    server
        .done(&admin, "POST", "/documents/2/lines", line(1, "1000"))
        .await;
    let user = json!({ "name": "OPERATOR", "kind": "operare" });
    let operator = server.user(&admin, user).await;
    let (printed, _) = server
        .ask(&operator, "GET", "/print/invoice/2", Value::Null)
        .await;
    assert_eq!(printed, 403);
    let (status, xml) = server
        .ask(&operator, "GET", "/exports/invoices?id=2", Value::Null)
        .await;
    assert_eq!(status, 403, "{}", xml.as_str().unwrap_or_default());
    // The export of a period leaves the drafts out.
    let all = server
        .done(&operator, "GET", "/exports/invoices", Value::Null)
        .await;
    assert!(!all.as_str().unwrap().contains("<Factura>"), "{all}");
    let all = server
        .done(&admin, "GET", "/exports/invoices", Value::Null)
        .await;
    assert!(all.as_str().unwrap().contains("<Factura>"), "{all}");
}

/// The percent over the cost is the markup too.
#[tokio::test]
async fn the_percent_of_the_markup_is_hidden_too() {
    let (server, admin) = Server::started().await;
    server
        .done(&admin, "POST", "/documents/1/lines", line(1, "400"))
        .await;
    server
        .done(&admin, "POST", "/documents/2/lines", line(1, "1000"))
        .await;
    let ids = json!({ "ids": [1, 2] });
    server
        .done(&admin, "POST", "/documents/validation", ids)
        .await;
    let sales = server.salesman(&admin).await;
    for path in [
        "/stock/reports/sales?from=2026-01-01&to=2026-01-31",
        "/documents/1/sale-prices",
    ] {
        let rows = server.done(&sales, "GET", path, Value::Null).await;
        assert_eq!(rows[0]["markup"], Value::Null);
        assert_eq!(rows[0]["percent"], Value::Null, "{path}: {rows}");
    }
    let path = "/documents/1/sale-prices";
    let rows = server.done(&sales, "GET", path, Value::Null).await;
    assert_eq!(rows[0]["cost"], Value::Null, "{rows}");
    // A price proposed for a percent gives the cost back.
    let path = "/documents/1/sale-prices?percent=0";
    assert_eq!(server.ask(&sales, "GET", path, Value::Null).await.0, 403);
    let rows = server.done(&admin, "GET", path, Value::Null).await;
    assert_ne!(rows[0]["cost"], Value::Null, "{rows}");
}

// ---------------------------------------------------------------- Closed accounts and places

/// The bank 5121 and the warehouse 1 are closed to the user.
async fn with_closed_places() -> (Server, Session, Session) {
    let (server, admin) = Server::started().await;
    let entry = json!({ "date": "2026-01-05", "debit": "5121", "credit": "4111",
        "amount": "77.00", "explanation": "secret" });
    server.done(&admin, "POST", "/entries", entry).await;
    server
        .done(&admin, "POST", "/documents/1/lines", line(1, "400"))
        .await;
    server
        .done(
            &admin,
            "POST",
            "/documents/validation",
            json!({ "ids": [1] }),
        )
        .await;
    let transfer = json!({ "kind": "transfer", "date": "2026-01-07", "warehouse": 1, "target": 2,
        "quantity": "0", "price": "0" });
    server
        .done(&admin, "POST", "/stock-documents", transfer)
        .await;
    let receipt = json!({ "date": "2026-01-07", "partner": 2, "warehouse": 1, "accumulate": true,
        "lines": [{ "item": 1, "quantity": "1" }] });
    server.done(&admin, "POST", "/pos/receipts", receipt).await;
    let user = json!({ "name": "LIMITAT", "denied_accounts": ["0001:5121"],
        "denied_warehouses": ["0001:1"] });
    let limited = server.user(&admin, user).await;
    (server, admin, limited)
}

#[tokio::test]
async fn a_closed_bank_account_is_not_read_or_changed_by_other_routes() {
    let (server, _, limited) = with_closed_places().await;
    let register = "/treasury?account=5121&from=2026-01-01&to=2026-01-31";
    let count = json!({ "year": 2026, "account": "5121", "counted": "1.00", "reason": "x" });
    let open = passed(
        &server,
        &limited,
        &[
            ("GET", register, Value::Null),
            ("GET", "/print/cash/1", Value::Null),
            ("POST", "/entries/1/currency", json!({})),
            ("PUT", "/inventory", count),
            ("GET", "/attachments/entry/1", Value::Null),
            ("GET", "/entry-source/1", Value::Null),
            ("DELETE", "/payment-links/entry/1", Value::Null),
            ("DELETE", "/treasury/lines/1", Value::Null),
        ],
    )
    .await;
    assert!(open.is_empty(), "{open:#?}");
    let path = "/api/companies/0001/bank-import/preview?account=5121&file=a.csv";
    assert_eq!(server.upload(&limited, path, b"x".to_vec()).await.0, 403);
}

#[tokio::test]
async fn a_closed_warehouse_is_not_read_or_changed_by_other_routes() {
    let (server, admin, limited) = with_closed_places().await;
    let period = "from=2026-01-01&to=2026-01-31";
    let renamed = json!({ "code": "1", "name": "Preluat", "keeper": "EU" });
    let management = format!("/stock/management?{period}&warehouse=1");
    let open = passed(
        &server,
        &limited,
        &[
            ("GET", "/stock-documents/1", Value::Null),
            ("GET", "/stock-documents/1/goods", Value::Null),
            ("GET", "/stock-documents/1/entries", Value::Null),
            ("GET", "/attachments/stock/1", Value::Null),
            ("GET", "/goods/available?item=1&warehouse=1", Value::Null),
            ("GET", &management, Value::Null),
            ("PUT", "/warehouses/1", renamed),
            ("DELETE", "/pos/receipts/1", Value::Null),
        ],
    )
    .await;
    // These lists stay open, but without the rows of the closed warehouse.
    let mut shown = Vec::new();
    for path in [
        "/stock/current".to_owned(),
        format!("/stock/status?{period}"),
        format!("/stock/card?{period}&item=1"),
        format!("/stock-documents?kind=transfer&{period}"),
        format!("/stock/reports/purchases?{period}"),
        format!("/stock/management?{period}"),
        "/pos/receipts".to_owned(),
    ] {
        let seen = server.done(&admin, "GET", &path, Value::Null).await;
        let (status, answer) = server.ask(&limited, "GET", &path, Value::Null).await;
        assert_eq!(status, 200, "{path}: {answer}");
        let text = answer.to_string();
        if text.contains("Depozit") || text.contains("\"warehouse\":1") || answer == seen {
            shown.push(path);
        }
    }
    assert!(open.is_empty() && shown.is_empty(), "{open:#?} {shown:#?}");
}

/// Before the books start, the balance of the closed account is typed without an entry.
#[tokio::test]
async fn the_opening_balance_of_a_closed_account_is_refused() {
    let (server, admin) = Server::started().await;
    let company = json!({ "name": "A Doua SRL", "tax_code": "1235" });
    server.done(&admin, "POST", "/api/companies", company).await;
    let user = json!({ "name": "LIMITAT", "denied_accounts": ["0002:5121"] });
    let limited = server.user(&admin, user).await;
    let balance = json!({ "account": "5121", "initial": { "debit": "999.00", "credit": "0.00" },
        "prior": { "debit": "0.00", "credit": "0.00" } });
    let path = "/api/companies/0002/opening";
    let (status, answer) = server.ask(&limited, "PUT", path, balance).await;
    assert_eq!(status, 403, "{answer}");
}

// ---------------------------------------------------------------- The bank account of the company

/// An Agent has no right to the settings, but its account is offered on every invoice.
#[tokio::test]
async fn an_agent_does_not_add_a_bank_account_of_the_company() {
    let (server, admin) = Server::started().await;
    let agent = json!({ "name": "Agent", "id_series": "RX", "id_number": "123456" });
    server.done(&admin, "POST", "/agents", agent).await;
    let user = json!({ "name": "AGENT", "kind": "agent", "identity": "RX 123456" });
    let agent = server.user(&admin, user).await;
    let own = json!({ "name": "Clientul meu" });
    let customer = server.done(&agent, "POST", "/customers", own).await["id"].clone();
    let sale = json!({ "direction": "out", "number": "A1", "partner": customer,
        "date": "2026-01-06" });
    let id = server.done(&agent, "POST", "/documents", sale).await["id"].clone();
    let (settings, _) = server
        .ask(&agent, "PUT", "/print-settings", json!({}))
        .await;
    assert_eq!(settings, 403);
    let account = json!({ "account": "RO49AAAA1B31007593840000 CONTUL AGENTULUI" });
    let path = format!("/documents/{id}/print-account");
    let (status, _) = server.ask(&agent, "PUT", &path, account.clone()).await;
    let printed = server
        .done(&admin, "GET", "/print/invoice/2", Value::Null)
        .await;
    assert!(
        status == 403 && printed["accounts"] == json!([]),
        "{status}: the invoice of the Admin offers {}",
        printed["accounts"]
    );
    // An account that the Admin added is the Agent's to choose.
    server.done(&admin, "PUT", &path, account.clone()).await;
    server.done(&agent, "PUT", &path, account).await;
}

// ---------------------------------------------------------------- E-invoices

/// An invoice of one line for 10 lei and 21 % VAT.
fn invoice(seller: (&str, &str), buyer: (&str, &str)) -> Vec<u8> {
    let party = |(name, code): (&str, &str)| {
        format!(
            "<Party><PostalAddress><Country><IdentificationCode>RO</IdentificationCode></Country>\
             </PostalAddress><PartyTaxScheme><CompanyID>{code}</CompanyID></PartyTaxScheme>\
             <PartyLegalEntity><RegistrationName>{name}</RegistrationName></PartyLegalEntity>\
             </Party>"
        )
    };
    let tax = "<ID>S</ID><Percent>21</Percent>";
    format!(
        "<Invoice><ID>H1</ID><IssueDate>2026-01-10</IssueDate>\
         <InvoiceTypeCode>380</InvoiceTypeCode><DocumentCurrencyCode>RON</DocumentCurrencyCode>\
         <AccountingSupplierParty>{}</AccountingSupplierParty>\
         <AccountingCustomerParty>{}</AccountingCustomerParty>\
         <PaymentMeans><PayeeFinancialAccount><ID>RO49AAAA1B31007593840000</ID>\
         </PayeeFinancialAccount></PaymentMeans>\
         <TaxTotal><TaxAmount>2.10</TaxAmount><TaxSubtotal><TaxAmount>2.10</TaxAmount>\
         <TaxCategory>{tax}</TaxCategory></TaxSubtotal></TaxTotal>\
         <LegalMonetaryTotal><TaxExclusiveAmount>10.00</TaxExclusiveAmount>\
         <TaxInclusiveAmount>12.10</TaxInclusiveAmount><PayableAmount>12.10</PayableAmount>\
         </LegalMonetaryTotal><InvoiceLine><InvoicedQuantity unitCode=\"H87\">1\
         </InvoicedQuantity><LineExtensionAmount>10.00</LineExtensionAmount>\
         <Item><Name>Televizor</Name><ClassifiedTaxCategory>{tax}</ClassifiedTaxCategory></Item>\
         <Price><PriceAmount>10</PriceAmount></Price></InvoiceLine></Invoice>",
        party(seller),
        party(buyer)
    )
    .into_bytes()
}

/// The list of suppliers is closed to the user, who adds one with its bank account.
#[tokio::test]
async fn an_e_invoice_adds_no_partner_without_that_right() {
    let (server, admin) = Server::started().await;
    let user = json!({ "name": "FACTURI", "denied_screens": ["suppliers"] });
    let clerk = server.user(&admin, user).await;
    let new = json!({ "name": "Strain" });
    assert_eq!(server.ask(&clerk, "POST", "/suppliers", new).await.0, 403);
    let file = invoice(("Strain SRL", "RO98765438"), ("Prima SRL", "RO1235"));
    let path = "/api/companies/0001/efactura/received?name=1.xml&upload_id=1";
    let (kept, answer) = server.upload(&clerk, path, file).await;
    assert_eq!(kept, 200, "{answer}");
    let path = "/efactura/received/1/import";
    let (status, answer) = server.ask(&clerk, "POST", path, json!({})).await;
    assert_eq!(status, 403, "{answer}");
    let suppliers = server.done(&admin, "GET", "/suppliers", Value::Null).await;
    let added = suppliers
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "Strain SRL");
    assert!(added.is_none(), "{added:?}");
    // A supplier that exists can be chosen.
    server
        .done(&clerk, "POST", path, json!({ "partner": 1 }))
        .await;
}

// ---------------------------------------------------------------- One value that stops a page

/// Saves something as a limited user and tells which pages of the Admin stop working.
async fn broken(save: (&str, &str, Value), pages: &[&str]) -> Vec<String> {
    let (server, admin) = Server::started().await;
    let employee = json!({ "name": "Pop", "first_name": "Ion", "cnp": "1960101410019",
        "hired": "2026-01-01", "contract_number": "1", "contract_date": "2025-12-30",
        "salary": "5000.00", "daily_hours": 8, "leave_days": 20 });
    server.done(&admin, "POST", "/employees", employee).await;
    server
        .done(&admin, "POST", "/payrolls", json!({ "month": "2026-01" }))
        .await;
    let shop = json!({ "code": "2", "name": "Magazin", "kind": "quantity", "at_sale_price": true });
    let (status, answer) = server
        .asked(&admin, "PUT", "/warehouses/2", shop, true)
        .await;
    assert_eq!(status, 200, "{answer}");
    // Stock in the shop at sale price, and in the warehouse that sends to it.
    for warehouse in [2, 1] {
        let mut bought = sold(2, "5000", "0.5");
        bought["warehouse"] = json!(warehouse);
        server
            .done(&admin, "POST", "/documents/1/lines", bought)
            .await;
    }
    server
        .done(
            &admin,
            "POST",
            "/documents/validation",
            json!({ "ids": [1] }),
        )
        .await;
    let transfer = json!({ "kind": "transfer", "date": "2026-01-07", "warehouse": 1, "target": 2,
        "quantity": "0", "price": "0" });
    server
        .done(&admin, "POST", "/stock-documents", transfer)
        .await;
    let moved = json!({ "item": 2, "quantity": "2", "price": "0", "notes": "" });
    server
        .done(&admin, "POST", "/stock-documents/1/lines", moved)
        .await;
    for page in pages {
        server.done(&admin, "GET", page, Value::Null).await;
    }
    let limited = server.user(&admin, json!({ "name": "LIMITAT" })).await;
    let (status, answer) = server.ask(&limited, save.0, save.1, save.2).await;
    println!("{} {}: {status} {answer}", save.0, save.1);
    let mut broken = Vec::new();
    for page in pages {
        let (status, answer) = server.ask(&admin, "GET", page, Value::Null).await;
        if status != 200 {
            broken.push(format!("{status} {page} {answer}"));
        }
    }
    broken
}

#[tokio::test]
async fn an_asset_of_the_year_262142_leaves_the_list_open() {
    let asset = json!({ "name": "Utilaj", "document": "1", "class": "2.1.1.1.",
        "date": "+262142-12-31", "value": "10000.00", "months": 60 });
    let pages = broken(
        ("POST", "/assets", asset),
        &["/assets", "/depreciation-plan"],
    )
    .await;
    assert!(pages.is_empty(), "{pages:#?}");
}

#[tokio::test]
async fn a_leave_without_end_leaves_the_leave_days_open() {
    for end in ["9999-12-31", "2199-12-31"] {
        let leave = json!({ "employee": 1, "kind": "annual", "from": "2026-01-12",
            "to": end, "note": "" });
        let pages = broken(("POST", "/leaves", leave), &["/leave-days"]).await;
        assert!(pages.is_empty(), "{end}: {pages:#?}");
    }
}

/// The dates of every request are within the same years.
#[tokio::test]
async fn a_date_outside_1900_to_2199_is_refused() {
    let (server, admin) = Server::started().await;
    for date in ["1899-12-31", "2200-01-01"] {
        let entry = json!({ "date": date, "debit": "628", "credit": "401", "amount": "1.00" });
        let (status, answer) = server.ask(&admin, "POST", "/entries", entry).await;
        assert!(
            status == 422 && answer.to_string().contains("2199"),
            "{status} {answer}"
        );
    }
    // A number that only looks like a date of the year 1 is not one.
    let entry = json!({ "date": "2026-01-05", "document": "1-2-3", "debit": "628",
        "credit": "401", "amount": "1.00" });
    server.done(&admin, "POST", "/entries", entry).await;
}

#[tokio::test]
async fn an_employee_with_no_daily_hours_leaves_the_declaration_open() {
    let employee = json!({ "code": "1", "name": "Pop", "first_name": "Ion",
        "cnp": "1960101410019", "hired": "2026-01-01", "contract_number": "1",
        "contract_date": "2025-12-30", "salary": "5000.00", "daily_hours": 0,
        "monthly_hours": 10 });
    let (server, admin) = Server::started().await;
    let mut right = employee.clone();
    right["daily_hours"] = json!(8);
    server.done(&admin, "POST", "/employees", right).await;
    server
        .done(&admin, "POST", "/payrolls", json!({ "month": "2026-01" }))
        .await;
    let limited = server.user(&admin, json!({ "name": "LIMITAT" })).await;
    let page = "/payrolls/1/declaration/xml";
    let (before, _) = server.ask(&admin, "POST", page, Value::Null).await;
    let (saved, _) = server.ask(&limited, "PUT", "/employees/1", employee).await;
    assert_eq!(saved, 200);
    let (after, answer) = server.ask(&admin, "POST", page, Value::Null).await;
    assert_ne!(after, 500, "before {before}: {answer}");
}

#[tokio::test]
async fn a_huge_sale_price_leaves_the_stock_open() {
    let status = "/stock/status?from=2026-01-01&to=2026-01-31&sale_price=true";
    let pages = [
        "/stock-documents/1",
        status,
        "/stock/current",
        "/goods/price-changes?from=2026-01-01&to=2026-01-31",
    ];
    // The second price is the highest one; 5 000 pieces of it are more than one operation.
    for price in ["9000000000", "10000000"] {
        let item = json!({ "code": "00000002", "name": "Surub", "item_type": "01",
            "unit": "BUC", "price": price });
        let broken = broken(("PUT", "/items/2", item), &pages).await;
        assert!(broken.is_empty(), "{price}: {broken:#?}");
    }
    let (server, admin) = Server::started().await;
    let item =
        |price: &str| json!({ "name": "Nou", "item_type": "01", "unit": "BUC", "price": price });
    let (above, _) = server
        .ask(&admin, "POST", "/items", item("10000000.01"))
        .await;
    assert_eq!(above, 422);
    server
        .done(&admin, "POST", "/items", item("10000000"))
        .await;
}

#[tokio::test]
async fn a_customer_with_endless_days_can_still_be_invoiced() {
    let customer = json!({ "name": "Client", "due_days": 4_294_967_295_u32 });
    let page = "/partner-defaults?partner=2&date=2026-01-05";
    let pages = broken(("PUT", "/customers/2", customer), &[page]).await;
    assert!(pages.is_empty(), "{pages:#?}");
    let (server, admin) = Server::started().await;
    let customer = |days: u32| json!({ "name": "Client", "due_days": days });
    let (above, _) = server
        .ask(&admin, "PUT", "/customers/2", customer(3651))
        .await;
    assert_eq!(above, 422);
    server
        .done(&admin, "PUT", "/customers/2", customer(3650))
        .await;
}

/// The page of the labels reads this value as JSON before it shows anything.
#[tokio::test]
async fn the_label_settings_are_json() {
    let (server, admin) = Server::started().await;
    let limited = server.user(&admin, json!({ "name": "LIMITAT" })).await;
    let path = "/screen-settings/labels";
    for value in ["nu este JSON", "null", "[1]"] {
        let value = json!({ "value": value });
        let (status, _) = server.ask(&limited, "PUT", path, value).await;
        assert_eq!(status, 422);
    }
    let value = json!({ "value": "{\"copies\":2}" });
    server.done(&limited, "PUT", path, value).await;
}

/// A partner that does not exist is not found; it is not an error of the database.
#[tokio::test]
async fn an_unknown_partner_is_not_found() {
    let (server, admin) = Server::started().await;
    let place = json!({ "partner": 99, "code": "A", "name": "Depozit", "street": "Str. 1",
        "city": "Cluj-Napoca", "county": "CJ", "postal_code": "" });
    let (status, answer) = server.ask(&admin, "PUT", "/places", place).await;
    assert_eq!(status, 404, "{answer}");
    let invoice = json!({ "direction": "out", "number": "X", "partner": 99,
        "date": "2026-01-06", "currency": "EUR", "rate": "5" });
    let (status, answer) = server.ask(&admin, "POST", "/fx/documents", invoice).await;
    assert_eq!(status, 404, "{answer}");
}

// ---------------------------------------------------------------- ANAF and REGES

#[tokio::test]
async fn reading_is_not_enough_to_call_anaf() {
    let (server, admin) = Server::started().await;
    let user = json!({ "name": "CITITOR", "rights": {} });
    let reader = server.user(&admin, user).await;
    let open = passed(
        &server,
        &reader,
        &[
            ("GET", "/transports/messages?days=5", Value::Null),
            ("GET", "/efactura/documents/2/pdf", Value::Null),
            ("GET", "/efactura/received/1/pdf", Value::Null),
        ],
    )
    .await;
    assert!(open.is_empty(), "{open:#?}");
}

#[tokio::test]
async fn the_authorisation_page_carries_a_new_state() {
    let (server, admin) = Server::started().await;
    let on = json!({ "on": true });
    let (status, _) = server.asked(&admin, "PUT", "/spv/switch", on, true).await;
    assert_eq!(status, 200);
    let application = json!({ "client_id": "id", "client_secret": "secret",
        "redirect_uri": "https://firma.example/callback" });
    server
        .done(&admin, "PUT", "/spv/application", application)
        .await;
    let mut states = Vec::new();
    for _ in 0..2 {
        let made = server
            .done(&admin, "POST", "/spv/authorization", json!({}))
            .await;
        let url = made["url"].as_str().unwrap();
        let state = url.split_once("&state=").unwrap().1.to_owned();
        assert_eq!(state.len(), 64, "{url}");
        states.push(state);
    }
    assert_ne!(states[0], states[1]);
}

fn reges() -> Value {
    json!({ "employer_id": "1", "user": "u", "password": "PAROLA-REGES-1",
        "client_secret": "SECRET-REGES-2", "since": null, "enabled": true })
}

#[tokio::test]
async fn the_reges_connection_is_a_file_of_its_own_and_can_be_deleted() {
    let (server, admin) = Server::started().await;
    server
        .done(&admin, "PUT", "/reges/connection", reges())
        .await;
    let file = server.folder.path().join("reges.json");
    let kept = std::fs::read_to_string(&file).unwrap();
    assert!(kept.contains("PAROLA-REGES-1"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let shown = server
        .done(&admin, "GET", "/reges/connection", Value::Null)
        .await;
    assert!(shown["has_password"] == true && !shown.to_string().contains("REGES-"));
    server
        .done(&admin, "DELETE", "/reges/connection", Value::Null)
        .await;
    let shown = server
        .done(&admin, "GET", "/reges/connection", Value::Null)
        .await;
    assert!(shown["has_password"] == false && shown["enabled"] == false);
    assert!(!std::fs::read_to_string(&file).unwrap().contains("REGES-"));
}

/// A copy is a company to try things in. It must not hold a live connection.
#[tokio::test]
async fn a_copy_of_a_company_has_no_reges_connection() {
    let (server, admin) = Server::started().await;
    server
        .done(&admin, "PUT", "/reges/connection", reges())
        .await;
    let path = "/api/maintenance/0001/copy";
    server
        .done(&admin, "POST", path, json!({ "name": "Copie de test" }))
        .await;
    let path = "/api/companies/0002/reges/connection";
    let copy = server.done(&admin, "GET", path, Value::Null).await;
    assert!(
        copy["enabled"] == false && copy["has_password"] == false,
        "{copy}"
    );
}

/// An archive is sent to an accountant or kept on a stick. The password must not travel.
#[tokio::test]
async fn an_archive_holds_no_reges_password() {
    let (server, admin) = Server::started().await;
    server
        .done(&admin, "PUT", "/reges/connection", reges())
        .await;
    let code = json!({ "code": "0001" });
    let made = server
        .done(&admin, "POST", "/api/maintenance/backup", code)
        .await;
    let name = made[0]["archive"]["name"].as_str().unwrap();
    let path = format!("/api/maintenance/0001/archives/{name}");
    let (status, bytes, _) = server
        .send(Some(&admin), "GET", &path, &[], Vec::new())
        .await;
    assert_eq!(status, 200);
    for secret in ["PAROLA-REGES-1", "SECRET-REGES-2"] {
        let secret = secret.as_bytes();
        assert!(!bytes.windows(secret.len()).any(|w| w == secret));
    }
}

// ---------------------------------------------------------------- Files and doubled keys

/// The files of a deleted record count against the 500 MB of the company for ever.
#[tokio::test]
async fn a_deleted_entry_takes_its_files_along() {
    let (server, admin) = Server::started().await;
    let entry = json!({ "date": "2026-01-05", "debit": "628", "credit": "401", "amount": "1.00" });
    server.done(&admin, "POST", "/entries", entry).await;
    let path = "/api/companies/0001/attachments/entry/1?name=a.pdf";
    assert_eq!(server.upload(&admin, path, b"x".to_vec()).await.0, 200);
    let (status, answer) = server
        .asked(&admin, "DELETE", "/entries/1", Value::Null, true)
        .await;
    assert_eq!(status, 200, "{answer}");
    let left = server
        .done(&admin, "GET", "/attachments/entry/1", Value::Null)
        .await;
    assert_eq!(left, json!([]));
}

/// A key that stands twice is not read in two ways.
#[tokio::test]
async fn a_doubled_key_does_not_go_around_a_closed_screen() {
    let (server, admin) = Server::started().await;
    let user = json!({ "name": "LIMITAT", "denied_screens": ["sales", "salesFx"],
        "denied_warehouses": ["0001:1"] });
    let limited = server.user(&admin, user).await;
    let kind = [("content-type", "application/json")];
    for path in ["/documents", "/fx/documents"] {
        let body = r#"{"direction":"out","direction":"in","number":"X","partner":2,"date":"2026-01-06","currency":"EUR","rate":"5"}"#;
        let path = format!("/api/companies/0001{path}");
        let (status, _, _) = server
            .send(Some(&limited), "POST", &path, &kind, body.into())
            .await;
        assert_ne!(status, 200, "{path}");
    }
    let twice = "/stock/status?from=2026-01-01&to=2026-01-31&warehouse=1&warehouse=2";
    assert_ne!(server.ask(&limited, "GET", twice, Value::Null).await.0, 200);
}

/// Two pages show the same supplier. The one that saves second is asked first.
#[tokio::test]
async fn a_record_that_another_station_changed_is_not_written_over_unasked() {
    let (server, admin) = Server::started().await;
    let new = json!({ "name": "Furnizor" });
    server.done(&admin, "POST", "/suppliers", new).await;
    let send = async |method: &str, path: &str, name: &str, headers: &[(&str, &str)]| {
        let mut all = vec![("content-type", "application/json")];
        all.extend_from_slice(headers);
        let path = format!("/api/companies/0001{path}");
        let body = if name.is_empty() {
            Vec::new()
        } else {
            json!({ "code": "00001", "name": name, "tax_code": "RO1243", "address": "Str. Lungă 1" })
                .to_string()
                .into_bytes()
        };
        let request = Request::builder()
            .method(method)
            .uri(&path)
            .header("host", "127.0.0.1:7340");
        let request = all.iter().fold(request, |r, (k, v)| r.header(*k, *v));
        let request = request
            .header("cookie", &admin.cookie)
            .header("x-session", &admin.proof)
            .body(Body::from(body))
            .unwrap();
        let response = server.app.clone().oneshot(request).await.unwrap();
        let seen = response
            .headers()
            .get("seen")
            .map(|v| v.to_str().unwrap().to_owned());
        let status = response.status().as_u16();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, seen, body)
    };
    let (_, seen, list) = send("GET", "/suppliers", "", &[]).await;
    let seen = seen.unwrap();
    let path = format!("/suppliers/{}", list[0]["id"]);
    let first = [("station", "a"), ("seen", seen.as_str())];
    let second = [("station", "b"), ("seen", seen.as_str())];
    assert_eq!(send("PUT", &path, "De la primul", &first).await.0, 200);
    let (status, _, asked) = send("PUT", &path, "De la al doilea", &second).await;
    assert_eq!(status, 409, "{asked}");
    assert!(
        asked["question"]
            .as_str()
            .unwrap()
            .contains("ADMIN a modificat")
    );
    let (_, now, list) = send("GET", "/suppliers", "", &[]).await;
    assert_eq!(list[0]["name"], "De la primul");

    // With a yes, or on a page drawn since, it is saved.
    let key = asked["key"].as_str().unwrap();
    let agreed = [second[0], second[1], ("confirmed", key)];
    assert_eq!(send("PUT", &path, "De la al doilea", &agreed).await.0, 200);
    let (_, now_again, _) = send("GET", "/suppliers", "", &[]).await;
    assert_ne!(now, now_again);
    let fresh = [("station", "a"), ("seen", now_again.as_deref().unwrap())];
    assert_eq!(send("PUT", &path, "Iar primul", &fresh).await.0, 200);
}

#[path = "online_tests.rs"]
mod online;

#[path = "safeguard_tests.rs"]
mod safeguard_tests;

#[path = "safeguards_second_tests.rs"]
mod safeguards_second_tests;
