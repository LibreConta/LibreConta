//! What a key or an assistant may cause without meaning to: a read that changes something, a call
//! that comes twice, a right that is gone, a record that changed while a person was asked.

use super::*;

const IBAN: &str = "RO49AAAA1B31007593840000";
const CNP: &str = "1960101410019";

impl Outside {
    /// A validated sale of the first company with its e-invoice, which the daily job may send.
    async fn invoiced(&self) -> Value {
        let firm = json!({ "code": "0001", "name": "Prima SRL", "tax_code": "1235", "county": "CJ",
            "city": "Cluj-Napoca", "address": "Str. 1", "trade_register": "J12/1/2020", "caen": "6201",
            "bank_1": "Banca Exemplu", "iban_1": IBAN });
        let kept = self.server.put("/api/companies", &self.admin, firm).await;
        assert_eq!(kept.status, StatusCode::OK, "{}", kept.body);
        let buyer = json!({ "name": "Partener Nou SRL", "tax_code": "RO98765438", "county": "CJ",
            "city": "Cluj-Napoca", "address": "Str. 3" });
        let buyer = self.does("POST", "/customers", &buyer).await["id"].clone();
        let sale =
            json!({ "direction": "out", "number": "A1", "partner": buyer, "date": "2026-01-10" });
        let sale = self.does("POST", "/documents", &sale).await["id"].clone();
        let line = json!({ "name": "Servicii", "unit": "ORE", "quantity": "1", "price": "100", "rate": "21", "account": "704" });
        let lines = format!("/documents/{sale}/lines");
        self.does("POST", &lines, &line).await;
        let chosen = json!({ "ids": [sale] });
        self.does("POST", "/documents/validation", &chosen).await;
        self.does("POST", "/efactura/generation", &chosen).await;
        let file = self.does("GET", "/efactura/files", &Value::Null).await[0]["id"].clone();
        let state = json!({ "state": "generated", "message": "Netransmisă automat" });
        self.does("PUT", &format!("/efactura/files/{file}"), &state)
            .await;
        file
    }
}

#[tokio::test]
async fn a_read_through_a_key_leaves_an_invoice_to_the_daily_sending() {
    let all = Outside::new().await;
    let file = all.invoiced().await;
    let state = async || {
        let files = all.does("GET", "/efactura/files", &Value::Null).await;
        files[0]["message"].as_str().unwrap().to_owned()
    };
    assert_eq!(state().await, "Netransmisă automat");
    let path = format!("/efactura/files/{file}");
    let (_, program) = all.key("magazin", json!({ "personal": true })).await;
    let read = format!("{BOOK}{path}");
    let read = all.ask(&program, "GET", &read, Value::Null).await;
    assert!(read.body["xml"].is_string(), "{}", read.body);
    assert_eq!(state().await, "Netransmisă automat", "a program read it");
    let whole = json!({ "kind": "assistant", "personal": true });
    let (_, assistant) = all.key("claude", whole).await;
    let call =
        json!({ "company": "0001", "function": "get_efactura_files_id", "path": { "id": file } });
    let (wrong, read) = all.tool(&assistant, "call_function", call).await;
    assert!(!wrong && read["xml"].is_string(), "{read}");
    assert_eq!(state().await, "Netransmisă automat", "an assistant read it");
    // On the screens nothing changes: who takes the file there may upload it by hand.
    all.does("GET", &path, &Value::Null).await;
    assert!(state().await.starts_with("Descărcată"));
}

/// The table says of an operation that it changes nothing, and the books hold it to that.
#[tokio::test]
async fn no_read_of_a_key_writes_in_the_books() {
    let all = Outside::new().await;
    let file = all.invoiced().await;
    let (_, key) = all.key("tot", json!({ "personal": true })).await;
    let yes = [("confirmed", "1")];
    let books = || {
        let read = |name: &str| std::fs::read(all.server.folder().join(name)).unwrap_or_default();
        [read("0001/registre.db"), read("0001/registre.db-wal")]
    };
    let mut before = books();
    let (mut good, mut wrote) = (0, Vec::new());
    let requests = super::super::super::security_tests::company_requests();
    for (method, path, body) in requests {
        let inside = path.split('?').next().unwrap();
        let found = TABLE.find(&method.parse().unwrap(), inside);
        if !found.is_ok_and(|o| o.only_reads()) {
            continue;
        }
        let path = path.replace("/efactura/files/1", &format!("/efactura/files/{file}"));
        let body = serde_json::from_str(body).unwrap_or(Value::Null);
        let path = format!("{BOOK}{path}");
        let reply = all.with(&key, method, &path, body, &yes).await;
        good += usize::from(reply.status == StatusCode::OK);
        let after = books();
        if after != before {
            wrote.push(format!("{method} {path}"));
            before = after;
        }
    }
    assert!(wrote.is_empty(), "{wrote:#?}");
    assert!(good > 200, "only {good} of them were answered");
}

#[tokio::test]
async fn personal_data_in_the_notes_of_a_partner_are_covered() {
    let all = Outside::new().await;
    let notes = format!(
        "cont {} si {}, CNP{CNP}, CI seria KX nr 123456, tel 0700000000",
        IBAN.to_lowercase(),
        "RO49 AAAA 1B31 0075 9384 0000"
    );
    let customer =
        json!({ "name": "Partener Nou SRL", "notes": notes, "id_issuer": "SPCLEP Cluj" });
    all.does("POST", "/customers", &customer).await;
    let (_, key) = all.key("magazin", json!({})).await;
    let list = format!("{BOOK}/customers");
    let shown = all.ask(&key, "GET", &list, Value::Null).await;
    let shown = &shown.body["data"][0];
    assert_eq!(
        shown["notes"],
        "cont [ascuns] si [ascuns], CNP[ascuns], CI seria [ascuns], tel 0700000000"
    );
    assert_eq!(shown["id_issuer"], "[ascuns]");
    // Brought back in another writing it would still replace what is kept.
    let mut back = shown.clone();
    back["id_issuer"] = json!("");
    back["notes"] = json!("cont [ASCUNS], platit");
    let path = format!("{BOOK}/customers/{}", shown["id"]);
    let reply = all.ask(&key, "PUT", &path, back).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.body["fields"][0]["field"], "notes", "{}", reply.body);
}

/// What stands in a record that is there and decides on accounts, prices, rates or terms.
#[tokio::test]
async fn an_assistant_changes_no_terms_of_a_record_that_is_there() {
    let all = Outside::new().await;
    let whole = json!({ "kind": "assistant", "personal": true });
    let (_, key) = all.key("claude", whole).await;
    let yes = [("confirmed", "1")];
    let firm = json!({ "code": "0001", "name": "Prima SRL", "tax_code": "1235", "county": "CJ" });
    let kept = all.server.put("/api/companies", &all.admin, firm).await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.body);
    let kind = json!({ "name": "Chirie", "income_account": "706" });
    all.does("POST", "/contract-types", &kind).await;
    all.does("POST", "/customers", &json!({ "name": "Partener Nou SRL" }))
        .await;
    let order = json!({ "direction": "in", "number": "C1", "partner": 1, "date": "2026-01-10", "notes": "" });
    let line =
        json!({ "name": "Servicii", "unit": "buc", "quantity": "1", "price": "10", "rate": "21" });
    let deferral = json!({ "kind": "expense", "number": "D1", "start": "2026-01-01", "months": 3, "account": "471", "counterpart": "628", "value": "300.00", "notes": "" });
    let contract = json!({ "contract_type": 1, "number": "K1", "partner": 2, "start": "2026-01-01", "installments": 2, "amount": "100.00" });
    let asset = json!({ "id": 0, "number": "", "name": "STRUNG", "document": "", "warehouse": null, "class": "2.2.9.",
        "date": "2026-01-05", "value": "12000", "months": 100, "method": "linear", "account": null,
        "depreciation_account": null, "expense_account": null, "remaining": null, "remaining_months": null });
    let person = json!({ "name": "Pop", "first_name": "Ana", "cnp": CNP, "salary": "5000", "daily_hours": 8, "leave_days": 20, "hired": "2026-01-01", "contract_number": "1", "contract_date": "2025-12-30" });
    let cases = [
        (
            "/orders",
            "/orders/1",
            order,
            "currency",
            json!("EUR"),
            "notes",
        ),
        (
            "/orders/1/lines",
            "/orders/1/lines/1",
            line.clone(),
            "price",
            json!("11"),
            "unit",
        ),
        (
            "/orders/1/lines",
            "/orders/1/lines/2",
            line,
            "rate",
            json!("11"),
            "unit",
        ),
        (
            "/deferrals",
            "/deferrals/1",
            deferral.clone(),
            "counterpart",
            json!("612"),
            "notes",
        ),
        (
            "/deferrals",
            "/deferrals/2",
            deferral,
            "months",
            json!(9),
            "notes",
        ),
        ("/assets", "/assets/1", asset, "months", json!(50), "name"),
        (
            "/employees",
            "/employees/1",
            person,
            "payment_method",
            json!("card"),
            "job",
        ),
        (
            "/contracts",
            "/contracts/1",
            contract,
            "amount",
            json!("999.00"),
            "",
        ),
    ];
    let mut wrong = Vec::new();
    for (list, own, first, decides, value, free) in cases {
        // A new one goes in at once.
        let made = format!("{BOOK}{list}");
        let made = all.with(&key, "POST", &made, first.clone(), &yes).await;
        assert_eq!(made.status, StatusCode::OK, "{list}: {}", made.body);
        let own = format!("{BOOK}{own}");
        let mut now = first.clone();
        if !free.is_empty() {
            now[free] = json!("altfel");
            let reply = all.with(&key, "PUT", &own, now.clone(), &yes).await;
            if reply.status != StatusCode::OK {
                wrong.push(format!("{own} {free}: {} {}", reply.status, reply.body));
            }
        }
        now[decides] = value;
        let reply = all.with(&key, "PUT", &own, now, &yes).await;
        if reply.status != StatusCode::ACCEPTED {
            wrong.push(format!("{own} {decides}: {} {}", reply.status, reply.body));
        }
        for asked in all.asked_of(&all.admin).await {
            let path = format!("/api/approvals/{}", asked["id"]);
            all.server.send("DELETE", &path, &all.admin, "", &[]).await;
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[tokio::test]
async fn a_tool_that_is_called_twice_with_its_repeat_key_works_once() {
    let all = Outside::new().await;
    let (id, key) = all.key("claude", json!({ "kind": "assistant" })).await;
    let partner = json!({ "company": "0001", "kind": "supplier", "name": "Partener Nou SRL", "tax_code": "1235", "repeat_key": "p1", "confirmed": "1" });
    let document = json!({ "company": "0001", "direction": "in", "partner": 1, "number": "MCP 1", "date": "2026-01-15", "repeat_key": "d1",
        "lines": [{ "name": "Consultanță", "account": "628", "quantity": "1", "price": "100", "rate": "21" }] });
    let validation = json!({ "company": "0001", "ids": [1], "repeat_key": "v1" });
    let called = json!({ "company": "0001", "function": "post_orders", "repeat_key": "c1", "confirmed": "1",
        "body": { "direction": "in", "partner": 1, "date": "2026-01-10" } });
    let mut answers = Vec::new();
    for (tool, sent) in [
        ("add_partner", &partner),
        ("add_document", &document),
        ("ask_validation", &validation),
        ("call_function", &called),
    ] {
        let (wrong, first) = all.tool(&key, tool, sent.clone()).await;
        assert!(!wrong, "{tool}: {first}");
        let (wrong, second) = all.tool(&key, tool, sent.clone()).await;
        assert!(!wrong && first == second, "{tool}: {first} {second}");
        answers.push(first);
    }
    let span = "/documents?direction=in&from=2026-01-01&to=2026-01-31";
    for (list, count) in [("/suppliers", 2), (span, 2), ("/orders", 1)] {
        let list = all.does("GET", list, &Value::Null).await;
        assert_eq!(list.as_array().unwrap().len(), count, "{list}");
    }
    assert_eq!(all.asked_of(&all.admin).await.len(), 1);

    // The same text with something else is a mistake, and nothing is done.
    let mut other = document.clone();
    other["lines"][0]["price"] = json!("900");
    let (wrong, why) = all.tool(&key, "add_document", other.clone()).await;
    assert!(wrong && why["code"] == "other_request", "{why}");
    // What was refused may come again, corrected, with the same text.
    other["repeat_key"] = json!("d2");
    other["number"] = json!("MCP 2");
    let mut bad = other.clone();
    bad["lines"][0]["account"] = json!("9999");
    let (wrong, why) = all.tool(&key, "add_document", bad).await;
    assert!(wrong && why["kept"] == "nothing", "{why}");
    let (wrong, made) = all.tool(&key, "add_document", other).await;
    assert!(!wrong, "{made}");

    // The kept answer goes only to who could still send it.
    let less = json!({ "name": "claude", "kind": "assistant", "user": 1, "per_minute": 6000, "rights": {} });
    let path = format!("/api/automation/keys/{id}");
    all.server.put(&path, &all.admin, less).await;
    let (wrong, why) = all.tool(&key, "add_document", document).await;
    assert!(wrong && why["code"] == "forbidden", "{why}");
}

#[tokio::test]
async fn an_assistant_reads_beforehand_what_waits_for_a_person() {
    let all = Outside::new().await;
    let (_, key) = all.key("claude", json!({ "kind": "assistant" })).await;
    for (function, waits) in [
        ("delete_documents_id", true),
        ("post_entries", true),
        ("post_treasury_lines", true),
        ("post_documents_validation", true),
        ("post_documents_id_payment", true),
        ("post_stock_documents_id_validation", true),
        ("put_tax_settings", true),
        ("post_efactura_send", true),
        ("post_documents", false),
        ("post_documents_id_lines", false),
        ("post_suppliers", false),
        ("get_accounts", false),
    ] {
        let asked = json!({ "function": function });
        let (_, how) = all.tool(&key, "describe_function", asked).await;
        assert_eq!(how["waits_for_a_person"], waits, "{function}: {how}");
    }
}

#[tokio::test]
async fn what_a_key_may_not_ask_any_more_is_not_approved() {
    let all = Outside::new().await;
    let mut less = all_rights();
    less["delete"] = json!(false);
    for (at, change) in [
        json!({ "rights": less }),
        json!({ "rights": {} }),
        json!({ "companies": ["0002"] }),
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("claude {at}");
        let (id, key) = all.key(&name, json!({ "kind": "assistant" })).await;
        all.asks(&key, "DELETE", "/entries/1", Value::Null).await;
        let seen = all.asked_of(&all.admin).await;
        let mut whole = json!({ "name": name, "kind": "assistant", "user": 1, "per_minute": 60, "rights": all_rights() });
        for (field, value) in change.as_object().unwrap() {
            whole[field] = value.clone();
        }
        let path = format!("/api/automation/keys/{id}");
        let changed = all.server.put(&path, &all.admin, whole).await;
        assert_eq!(changed.status, StatusCode::OK, "{}", changed.body);
        let late = all.approve(&all.admin, &seen[0]).await;
        assert_eq!(late.status, StatusCode::UNPROCESSABLE_ENTITY, "{change}");
        let said = late.body["error"].as_str().unwrap();
        assert!(said.contains("nu mai are dreptul"), "{said}");
        assert!(all.asked_of(&all.admin).await.is_empty(), "it has ended");
        let list = all.server.get("/api/approvals", &all.admin).await.body;
        let ended = &list["decided"][0];
        assert!(
            ended["state"] == "failed" && ended["answer"]["error"] == said,
            "{ended}"
        );
        let entries = "/entries?from=2026-01-01&to=2026-01-31";
        let entries = all.does("GET", entries, &Value::Null).await;
        assert_eq!(entries.as_array().unwrap().len(), 1);
    }
}

fn bought(price: &str) -> Value {
    json!({ "name": "Servicii", "unit": "buc", "rate": "21.00", "quantity": "1", "price": price, "value": price, "vat": "0.00", "total": price, "account": "628" })
}

#[tokio::test]
async fn a_payment_is_asked_again_when_an_invoice_that_it_names_has_changed() {
    let all = Outside::new().await;
    all.does("POST", "/documents/1/lines", &bought("100.00"))
        .await;
    let one = json!({ "ids": [1] });
    all.does("POST", "/documents/validation", &one).await;
    let (_, key) = all.key("claude", json!({ "kind": "assistant" })).await;
    let payment = json!({ "account": "5311", "date": "2026-01-12", "number": "CH1", "debit": "401", "credit": "5311", "amount": "50.00", "partner": 1, "settle": [{ "document": 1, "amount": "50.00" }] });
    all.asks(&key, "POST", "/treasury/lines", payment.clone())
        .await;
    // It only names the invoice, so another payment of it can be asked for too.
    all.asks(&key, "POST", "/treasury/lines", payment).await;
    let seen = all.asked_of(&all.admin).await;
    all.does("POST", "/documents/devalidation", &one).await;
    all.does("POST", "/documents/1/lines", &bought("7.00"))
        .await;
    all.does("POST", "/documents/validation", &one).await;
    let late = all.approve(&all.admin, &seen[0]).await;
    assert_eq!(
        late.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        late.body
    );
    let said = late.body["error"].as_str().unwrap();
    assert!(said.contains("s-a schimbat"), "{said}");
    let again = all.asked_of(&all.admin).await;
    let done = all.approve(&all.admin, &again[0]).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
}

/// The names of the fields that hold the number of a record.
const NUMBERED: [(&str, &str); 9] = [
    ("document", "document"),
    ("entry", "entry"),
    ("partner", "partner"),
    ("item", "item"),
    ("warehouse", "warehouse"),
    ("employee", "employee"),
    ("instrument", "instrument"),
    ("installment", "installment"),
    ("contract_type", "contract_type"),
];

#[tokio::test]
async fn a_request_that_waits_says_every_record_that_its_body_names() {
    let mut missing = Vec::new();
    for (request, known) in super::super::table::SHAPES.iter() {
        let (method, path) = request.split_once(' ').unwrap();
        let operation = TABLE.find(&method.parse().unwrap(), path);
        let Some(sent) = known.sent.as_ref() else {
            continue;
        };
        let Ok(operation) = operation else { continue };
        let at_once = super::approvals::done_at_once(request);
        if operation.only_reads() || at_once {
            continue;
        }
        let fields = sent.schema(false).to_string();
        for (field, table) in NUMBERED {
            let named = format!("\"{field}\":{{\"type\":\"integer\"");
            let maybe = format!("\"{field}\":{{\"type\":[\"integer\"");
            let place = format!("{table}.id={field}");
            // The address names the same one.
            let own = format!("{table}.id={{id}}");
            let told =
                |c: &str| c.trim_start_matches('&') == place || c == own && field == "employee";
            let said = operation.changes.split(' ').any(told);
            if (fields.contains(&named) || fields.contains(&maybe)) && !said {
                missing.push(format!("{request}: {place}"));
            }
        }
    }
    assert!(missing.is_empty(), "{missing:#?}");
}
