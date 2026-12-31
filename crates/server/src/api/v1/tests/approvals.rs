//! What waits for a person: that it waits at all, and that the person decides about what stood
//! on the screen.

use super::rules::filled;
use super::*;
use crate::api::v1::Call;

const OWN: &str = "/api/companies/0001";

impl Outside {
    /// The requests that wait, as the screen of this person gets them.
    pub(super) async fn asked_of(&self, cookie: &str) -> Vec<Value> {
        let list = self.server.get("/api/approvals", cookie).await.body;
        list["waiting"].as_array().unwrap().clone()
    }

    pub(super) async fn approve(&self, cookie: &str, asked: &Value) -> Reply {
        let path = format!("/api/approvals/{}", asked["id"]);
        let seen = json!({ "seen": asked["seen"] });
        self.server.post(&path, cookie, seen).await
    }

    /// An assistant asks for something that has to wait.
    pub(super) async fn asks(&self, key: &str, method: &str, path: &str, body: Value) {
        let (path, yes) = (format!("{BOOK}{path}"), [("confirmed", "1")]);
        let reply = self.with(key, method, &path, body.clone(), &yes).await;
        assert_eq!(
            reply.status,
            StatusCode::ACCEPTED,
            "{method} {path} {body}: {}",
            reply.body
        );
    }

    /// A person does something at the screens, with yes to every question.
    pub(super) async fn does(&self, method: &str, path: &str, body: &Value) -> Value {
        let (path, yes) = (format!("{OWN}{path}"), [("confirmed", "1")]);
        let reply = self
            .server
            .send(method, &path, &self.admin, &body.to_string(), &yes)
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

fn order(notes: &str) -> Value {
    json!({ "direction": "in", "number": "C1", "partner": 1, "date": "2026-01-10", "notes": notes })
}

#[tokio::test]
async fn a_waiting_record_stays_locked_however_its_address_is_written() {
    let all = Outside::new().await;
    let (_, key) = all.key("claude", json!({ "kind": "assistant" })).await;
    all.does("POST", "/orders", &order("cum a fost")).await;
    all.asks(&key, "DELETE", "/orders/1", Value::Null).await;
    for (written, code) in [
        ("1", "waiting"),
        ("%31", "waiting"),
        ("01", "waiting"),
        ("%2B1", "invalid"),
        ("+1", "invalid"),
        ("%2531", "invalid"),
        ("1%2Flines", "invalid"),
        ("1%00", "invalid"),
        ("1%0A", "invalid"),
        ("%FF", "invalid"),
    ] {
        let path = format!("{BOOK}/orders/{written}");
        let reply = all.ask(&key, "PUT", &path, order("schimbat")).await;
        assert_eq!(reply.body["code"], code, "{written}: {}", reply.body);
    }
    let kept = all.does("GET", "/orders", &Value::Null).await;
    assert_eq!(kept[0]["notes"], "cum a fost");

    // A code with a dot, a space or a letter with a mark is still an address.
    for symbol in ["628", "%36%32%38", "628.X"] {
        let path = format!("{BOOK}/accounts/{symbol}");
        let reply = all.ask(&key, "DELETE", &path, Value::Null).await;
        assert_ne!(reply.body["code"], "invalid", "{symbol}: {}", reply.body);
    }
    let path = format!("{BOOK}/item-types/t%C8%9B%20a");
    let reply = all.ask(&key, "DELETE", &path, Value::Null).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.body);
}

#[tokio::test]
async fn an_approval_is_refused_when_any_kind_of_record_has_changed_since() {
    let all = Outside::new().await;
    let (_, key) = all.key("claude", json!({ "kind": "assistant" })).await;
    for (list, own, first, then) in [
        ("/orders", "/orders/1", order("a"), order("b")),
        (
            "/agents",
            "/agents/1",
            json!({ "name": "Agent" }),
            json!({ "name": "Agent", "phone": "0700000000" }),
        ),
        (
            "/warehouses",
            "/warehouses/2",
            json!({ "name": "Magazin" }),
            json!({ "name": "Magazin mic" }),
        ),
        (
            "/groups/items",
            "/groups/items/1",
            json!({ "code": "G", "name": "Grupa" }),
            json!({ "code": "G", "name": "Altă grupă" }),
        ),
        (
            "/reminders",
            "/reminders/1",
            json!({ "id": 0, "text": "a", "due": "2026-05-01", "warn_days": 1, "prepared": false, "done": false }),
            json!({ "id": 1, "text": "b", "due": "2026-05-01", "warn_days": 1, "prepared": false, "done": false }),
        ),
    ] {
        all.does("POST", list, &first).await;
        all.asks(&key, "DELETE", own, Value::Null).await;
        let seen = all.asked_of(&all.admin).await;
        all.does("PUT", own, &then).await;
        let late = all.approve(&all.admin, &seen[0]).await;
        assert_eq!(late.status, StatusCode::UNPROCESSABLE_ENTITY, "{own}");
        let said = late.body["error"].as_str().unwrap();
        assert!(said.contains("s-a schimbat"), "{own}: {said}");

        // It waits as before. Who looks again decides about what is there now.
        let again = all.asked_of(&all.admin).await;
        assert_eq!(again.len(), 1, "{own}");
        let done = all.approve(&all.admin, &again[0]).await;
        assert_eq!(done.status, StatusCode::OK, "{own}: {}", done.body);
        assert!(all.asked_of(&all.admin).await.is_empty());
    }
}

#[tokio::test]
async fn a_change_of_another_record_does_not_stand_in_the_way_of_an_approval() {
    let all = Outside::new().await;
    let (_, key) = all.key("claude", json!({ "kind": "assistant" })).await;
    for _ in 0..2 {
        let order = json!({ "direction": "in", "partner": 1, "date": "2026-01-10" });
        all.does("POST", "/orders", &order).await;
    }
    all.asks(&key, "DELETE", "/orders/1", Value::Null).await;
    let seen = all.asked_of(&all.admin).await;
    all.does("PUT", "/orders/2", &order("b")).await;
    let done = all.approve(&all.admin, &seen[0]).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
}

#[tokio::test]
async fn a_day_of_the_cash_book_is_removed_only_as_it_was_seen() {
    let all = Outside::new().await;
    let (_, key) = all.key("claude", json!({ "kind": "assistant" })).await;
    let line = |amount: &str| json!({ "date": "2026-01-10", "document": "1", "debit": "5311", "credit": "7588", "amount": amount, "explanation": "" });
    all.does("POST", "/entries", &line("5.00")).await;
    // The same day in another writing is the same day.
    let day = json!({ "account": "5311", "date": "2026-1-10" });
    all.asks(&key, "POST", "/treasury/day/delete", day).await;
    let seen = all.asked_of(&all.admin).await;
    all.does("POST", "/entries", &line("900.00")).await;
    let late = all.approve(&all.admin, &seen[0]).await;
    assert_eq!(
        late.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        late.body
    );
}

/// A person decides about what stood on the screen, so each operation says what it changes, in
/// words that the books and its own address know.
#[tokio::test]
async fn every_change_says_what_it_changes() {
    let all = Outside::new().await;
    let gateway = all.server.gateway();
    let ledger = gateway.companies.lock().unwrap().ledger("0001").unwrap();
    let mut told = 0;
    for operation in TABLE.0.iter().filter(|o| !o.only_reads()) {
        let name = format!("{} {}", operation.method, operation.path);
        // A value under every name that a body can have.
        let fields = operation
            .changes
            .split(' ')
            .filter_map(|c| c.split_once('='));
        let body: Value = fields
            .map(|(_, from)| (from.to_owned(), json!(1)))
            .collect();
        let stands = operation.stands(&filled(operation.path), &body);
        let places = operation.changes.split(' ').filter(|c| c.len() > 1).count();
        assert_eq!(stands.len(), places, "{name}: {}", operation.changes);
        assert!(
            places > 0 || ["+", "-"].contains(&operation.changes),
            "{name}"
        );
        for stand in stands {
            let mut bytes = 0;
            ledger
                .tell_stand(&stand, &mut |b| bytes += b.len())
                .unwrap_or_else(|e| panic!("{name}: {stand:?}: {e}"));
            told += usize::from(bytes > stand.table.len());
        }
        // Who changes one record of the address does not get away with "nothing" or "it adds".
        let numbered = ["{id}", "{symbol}", "{code}"];
        assert!(
            places > 0 || !numbered.iter().any(|n| operation.path.contains(n)),
            "{name} changes a record"
        );
    }
    assert!(told > 50, "only {told} of them were found");
}

#[tokio::test]
async fn a_decision_for_the_firm_or_for_money_waits_for_a_person() {
    let all = Outside::new().await;
    let given = json!({ "kind": "assistant", "personal": true });
    let (_, key) = all.key("claude", given).await;
    all.does(
        "POST",
        "/items",
        &json!({ "name": "Marfă", "unit": "buc", "item_type": "01", "price": "10" }),
    )
    .await;
    let firm = json!({ "code": "0001", "name": "Prima SRL", "tax_code": "1235", "county": "CJ" });
    let kept = all.server.put("/api/companies", &all.admin, firm).await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.body);
    let person = json!({ "name": "Pop", "first_name": "Ana", "cnp": "1960101410019", "salary": "5000", "daily_hours": 8, "leave_days": 20, "hired": "2026-01-01", "contract_number": "1", "contract_date": "2025-12-30" });
    all.does("POST", "/employees", &person).await;
    let iban = "RO49AAAA1B31007593840000";
    let before = all.does("GET", "/suppliers", &Value::Null).await;
    let buyer = json!({ "name": "Partener Nou SRL" });
    all.does("POST", "/customers", &buyer).await;
    let buyers = all.does("GET", "/customers", &Value::Null).await;

    let changed = |list: &Value, field: &str, value: Value| {
        let mut one = list[0].clone();
        one[field] = value;
        one
    };
    let items = all.does("GET", "/items", &Value::Null).await;
    // One of the two prices is sent, and the other follows.
    let priced = json!([changed(&items, "price_with_vat", Value::Null)]);
    let people = all.does("GET", "/employees", &Value::Null).await;
    let waits = [
        ("PUT", "/suppliers/1", changed(&before, "iban", json!(iban))),
        ("PUT", "/suppliers/1", changed(&before, "bank", json!("X"))),
        (
            "PUT",
            "/suppliers/1",
            changed(&before, "account", json!("404")),
        ),
        (
            "PUT",
            "/suppliers/1",
            changed(&before, "due_days", json!(90)),
        ),
        (
            "PUT",
            "/customers/2",
            changed(&buyers, "discount", json!("5")),
        ),
        (
            "PUT",
            "/customers/2",
            changed(&buyers, "balance_limit", json!("9")),
        ),
        (
            "PUT",
            "/items/1",
            changed(&priced, "item_type", json!("02")),
        ),
        ("PUT", "/items/1", changed(&priced, "price", json!("20"))),
        ("PUT", "/items/1", changed(&priced, "vat", json!("11"))),
        (
            "PUT",
            "/employees/1",
            changed(&people, "salary", json!("9000")),
        ),
        (
            "PUT",
            "/employees/1/detail",
            json!({ "employee": 1, "iban": iban }),
        ),
        (
            "PUT",
            "/tax/settings",
            json!({ "regime": "micro", "micro_rate": 1, "since": null }),
        ),
        (
            "PUT",
            "/trade-options",
            json!({ "cash_vat": true, "cash_vat_suppliers": [1] }),
        ),
        (
            "POST",
            "/rates",
            json!({ "currency": "EUR", "date": "2026-01-05", "rate": "9" }),
        ),
        (
            "POST",
            "/items/1/price-panel",
            json!({ "price_with_vat": "1" }),
        ),
        (
            "PUT",
            "/items/1/extras",
            json!({ "prices": [], "codes": [] }),
        ),
    ];
    let mut alone = Vec::new();
    for (method, path, body) in &waits {
        let yes = [("confirmed", "1")];
        let own = format!("{BOOK}{path}");
        let reply = all.with(&key, method, &own, body.clone(), &yes).await;
        if reply.status != StatusCode::ACCEPTED {
            alone.push(format!("{method} {path}: {}", reply.body));
        }
        // Decided, so that the record is free for the next one.
        for asked in all.asked_of(&all.admin).await {
            let path = format!("/api/approvals/{}", asked["id"]);
            all.server.send("DELETE", &path, &all.admin, "", &[]).await;
        }
    }
    assert!(alone.is_empty(), "done without a person: {alone:#?}");
    for (path, was) in [
        ("/suppliers", &before),
        ("/customers", &buyers),
        ("/items", &items),
        ("/employees", &people),
    ] {
        assert_eq!(&all.does("GET", path, &Value::Null).await, was, "{path}");
    }

    // What decides nothing is still done at once.
    let phone = json!("0700000000");
    for (path, body) in [
        ("/suppliers/1", changed(&before, "phone", phone.clone())),
        ("/items/1", changed(&priced, "notes", json!("raftul 3"))),
        ("/employees/1", changed(&people, "phone", phone)),
        (
            "/employees/1/detail",
            json!({ "employee": 1, "previous_years": 2 }),
        ),
    ] {
        let yes = [("confirmed", "1")];
        let reply = all
            .with(&key, "PUT", &format!("{BOOK}{path}"), body, &yes)
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{path}: {}", reply.body);
    }
    // And a person approves the account of a supplier as anything else.
    let now = all.does("GET", "/suppliers", &Value::Null).await;
    all.asks(
        &key,
        "PUT",
        "/suppliers/1",
        changed(&now, "iban", json!(iban)),
    )
    .await;
    // The question about the missing tax code goes to the person as well.
    let asked = all.asked_of(&all.admin).await;
    let question = all.approve(&all.admin, &asked[0]).await;
    assert_eq!(question.status, StatusCode::CONFLICT, "{}", question.body);
    let path = format!("/api/approvals/{}", asked[0]["id"]);
    let seen = json!({ "seen": asked[0]["seen"] }).to_string();
    let yes = [("confirmed", "1")];
    let server = &all.server;
    let done = server.send("POST", &path, &all.admin, &seen, &yes).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    let now = all.does("GET", "/suppliers", &Value::Null).await;
    assert_eq!(now[0]["iban"], iban);
}

/// These wait by the right that they need: to validate, to take back, to pay, to remove.
const BY_RIGHT: &str = "a right that an assistant uses only through a person";

/// These are done at once as long as they leave the terms of the record alone.
const REFUSED: &str =
    "the books refuse it: it writes an entry, or changes an account, a rate, a price or a term";

/// Each change that a request of an assistant can do at once, with the reason. A new operation
/// comes here, or gets the mark `decides`.
const AT_ONCE: [(&str, &str); 7] = [
    (
        "a draft: it counts when a person validates it, books it at the closing or sends it",
        "POST /assets/{id}/events | POST /contracts | POST /deferrals | POST /documents | PUT /documents/{id} | \
         POST /documents/{id}/associated | PUT /documents/{id}/associated/{at} | \
         PUT /documents/{id}/cost-documents | POST /documents/{id}/discount | \
         POST /documents/{id}/duplicate | PUT /documents/{id}/extra | \
         POST /documents/{id}/line-import | POST /documents/{id}/lines | \
         PUT /documents/{id}/lines/{line} | PUT /documents/{id}/lines/{line}/serials | \
         PUT /documents/{id}/lines/{line}/stock-choice | POST /documents/{id}/note-lines | \
         POST /documents/{id}/order-lines | POST /documents/{id}/storno | \
         PUT /documents/{id}/storno-links | POST /documents/{id}/vouchers | \
         POST /efactura/documents/{id}/attachments | PUT /efactura/documents/{id}/extra | \
         POST /efactura/issued | POST /efactura/issued/accept | POST /efactura/received | \
         POST /efactura/received/accept | PUT /efactura/received/{id} | \
         POST /efactura/received/{id}/import | POST /efactura/received/{id}/link | \
         POST /fx/documents | PUT /fx/documents/{id} | \
         POST /fx/documents/{id}/lines | PUT /fx/documents/{id}/lines/{line} | \
         PUT /fx/documents/{id}/lines/{line}/lei | POST /fx/documents/{id}/tariffs | \
         PUT /fx/documents/{id}/tariffs/{tariff} | POST /goods/productions | \
         POST /income-payrolls | POST /income-payrolls/{id}/refresh | POST /income-records | \
         PUT /income-records/{id} | PUT /items/{id}/alternatives | PUT /items/{id}/recipe | \
         PUT /items/{id}/recipe-card | POST /leaves | PUT /leaves/{id} | POST /order-files | \
         POST /orders | POST /orders/{id}/consumptions | \
         PUT /orders/{id}/consumptions/{line} | POST /orders/{id}/invoice | \
         POST /orders/{id}/lines | POST /payrolls | \
         PUT /payrolls/{id} | PUT /payrolls/{id}/lines/{employee} | \
         PUT /payrolls/{id}/lines/{employee}/awards | \
         PUT /payrolls/{id}/lines/{employee}/hours | \
         PUT /payrolls/{id}/lines/{employee}/override | \
         PUT /payrolls/{id}/lines/{employee}/tickets | POST /payrolls/{id}/refresh | \
         POST /payrolls/{id}/ticket-copy | POST /payrolls/{id}/timesheet | \
         POST /payrolls/{id}/timesheet-refresh | PUT /payrolls/{id}/timesheet/{row} | \
         POST /per-diem | PUT /per-diem/{id} | POST /per-diem/{id}/payroll | \
         POST /pos/receipts | PUT /pos/receipts/{id} | POST /price-change-generation | \
         POST /production-orders | PUT /production-orders/{id} | \
         POST /production-orders/{id}/closing | POST /production-orders/{id}/notes | \
         POST /reges | POST /reges/import | POST /reges/push | PUT /reges/records/{employee} \
         | POST /reges/suspensions | POST /sick-leaves | PUT /sick-leaves/{id} | \
         POST /stock-adjustments | POST /stock-documents | PUT /stock-documents/{id} | \
         POST /stock-documents/{id}/alternatives | PUT /stock-documents/{id}/count-type | \
         POST /stock-documents/{id}/duplicate | POST /stock-documents/{id}/fill | \
         POST /stock-documents/{id}/import | POST /stock-documents/{id}/lines | \
         PUT /stock-documents/{id}/lines/{line} | \
         PUT /stock-documents/{id}/lines/{line}/serials | \
         PUT /stock-documents/{id}/lines/{line}/stock-choice | \
         PUT /stock-documents/{id}/lines/{line}/transfer-price | \
         PUT /stock-documents/{id}/product-lot | PUT /stock-documents/{id}/product-serials | \
         POST /stock-documents/{id}/production-costs | POST /transports | \
         POST /transports/from-document/{id} | POST /transports/from-transfer/{id} | \
         PUT /transports/{id} | POST /transports/{id}/correction | POST /z-files",
    ),
    (
        "a new record of a list: it counts only through a document, a payroll or a closing",
        "POST /assets | POST /assets/import | POST /assets/import-xls | POST /customers | \
         POST /employees | POST /employees/import | POST /items | POST /suppliers",
    ),
    (
        BY_RIGHT,
        "POST /assets/{id}/events/{event}/validation | POST /deferral-closing | \
         POST /documents/devalidation | POST /documents/validation | \
         POST /documents/{id}/currency-payment | POST /documents/{id}/devalidation | \
         POST /documents/{id}/free-consumption | POST /documents/{id}/payment | \
         POST /documents/{id}/settlement | PUT /documents/{id}/unpaid | \
         POST /fx/documents/{id}/payment | POST /income-payrolls/{id}/devalidation | \
         POST /income-payrolls/{id}/payment | POST /income-payrolls/{id}/validation | \
         POST /installments/invoices | POST /instrument-settlements | \
         POST /payrolls/{id}/card | POST /payrolls/{id}/devalidation | \
         POST /payrolls/{id}/payment | POST /payrolls/{id}/validation | \
         POST /per-diem/{id}/payment | POST /rates/removal | POST /statement/in/matching | \
         POST /statement/out/matching | POST /stock-documents/{id}/consumption-validation | \
         POST /stock-documents/{id}/devalidation | POST /stock-documents/{id}/validation | \
         POST /tax-orders/removal | POST /z-report",
    ),
    (
        REFUSED,
        "PUT /assets/{id} | POST /assets/{id}/events/{event}/entries | PUT /customers/{id} | \
         PUT /deferrals/{id} | PUT /employees/{id} | PUT /employees/{id}/detail | \
         PUT /employees/{id}/setup | POST /installments/{id}/penalty | PUT /items/{id} | \
         PUT /orders/{id} | PUT /orders/{id}/lines/{line} | PUT /suppliers/{id}",
    ),
    (
        "a part of a return, which a person reads, signs and sends",
        "PUT /beneficial-declaration | PUT /d107 | PUT /d177 | POST /d205 | \
         POST /d205/refresh | PUT /d205/{id} | PUT /declarations/{form}/{period} | \
         PUT /documents/{id}/excise | PUT /payrolls/{id}/d112-screen | \
         PUT /saft/document-code | PUT /saft/entry-code | PUT /saft/payment | \
         PUT /saft/payment-taken | PUT /statements/data | PUT /statements/notes | \
         PUT /statements/value | POST /statements/versions",
    ),
    (
        "it only gives a file, a calculation or a list",
        "POST /fiscal-changes/{id}/d700 | POST /goods/serials | POST /installments/due | \
         POST /mail-drafts/{direction} | POST /payment-orders/chosen | \
         POST /payrolls/{id}/declaration/xml | \
         POST /payrolls/{id}/lines/{employee}/item-value | \
         POST /payrolls/{id}/lines/{employee}/mail | POST /payrolls/{id}/mails | \
         POST /reges/file | POST /transports/{id}/file",
    ),
    (
        "a name, an address, a mark or a note: no sum comes from it",
        "POST /agents | PUT /agents/{id} | PUT /alerts/{id}/done | \
         POST /attachments/{what}/{id} | POST /branches | PUT /branches/{id} | \
         PUT /documents/{id}/lines/{line}/activity | PUT /documents/{id}/lines/{line}/project \
         | POST /documents/{id}/mark | POST /documents/{id}/receipt-answer | \
         PUT /efactura/files/{id} | PUT /efactura/messages/{id} | PUT /efactura/partners/{id} \
         | PUT /employees/{id}/branch | PUT /goods/item-flags | PUT /goods/lots | \
         POST /groups/{category} | PUT /groups/{category}/{id} | POST /installments/printed | \
         PUT /places | POST /reminders | PUT /reminders/{id} | PUT /sgr/items | \
         PUT /stock-documents/{id}/employee | PUT /stock-documents/{id}/lines/{line}/activity \
         | PUT /stock-documents/{id}/lines/{line}/project | PUT /transports/{id}/uit | \
         POST /trips | POST /vehicle-papers | PUT /vehicle-papers/{id} | POST /vehicles | \
         PUT /vehicles/{id} | POST /work-points | PUT /work-points/{id} | POST /work-records \
         | PUT /work-records/{id}",
    ),
];

/// Does an assistant do it without a person, also when the books refuse some of its values?
pub(super) fn done_at_once(name: &str) -> bool {
    AT_ONCE
        .iter()
        .filter(|(reason, _)| *reason != BY_RIGHT && *reason != REFUSED)
        .any(|(_, list)| list.split('|').any(|one| one.trim() == name))
}

#[tokio::test]
async fn every_change_waits_or_has_a_reason_to_be_done_at_once() {
    let all = Outside::new().await;
    all.key("claude", json!({ "kind": "assistant" })).await;
    let gateway = all.server.gateway();
    let key = gateway.store().keys().unwrap().remove(0);
    let mut known = std::collections::HashMap::new();
    for (reason, list) in AT_ONCE {
        for name in list.split('|').map(str::trim) {
            assert_eq!(known.insert(name, reason), None, "{name} stands twice");
        }
    }
    let mut wrong = Vec::new();
    for operation in TABLE.0.iter().filter(|o| !o.read) {
        let name = format!("{} {}", operation.method, operation.path);
        // The names that say which screen it is.
        let path = operation.path.replace("{what}", "document");
        let path = filled(&path.replace("{direction}", "in"));
        let body = json!({ "ids": [1], "source": "100", "account": "5311", "direction": "in", "kind": "consumption" });
        let call = Call {
            key: key.clone(),
            method: operation.method.clone(),
            company: "0001".to_owned(),
            path,
            body: body.to_string().into(),
            kind: None,
            confirmed: None,
            trial: false,
            approved: None,
        };
        // Of a record that is not there nobody knows the rights.
        let waits = gateway.waits(&call, operation).ok();
        match known.remove(name.as_str()) {
            None if waits != Some(true) => wrong.push(format!("{name} has no reason")),
            Some(BY_RIGHT) if waits == Some(false) => wrong.push(format!("{name} does not wait")),
            Some(reason) if reason != BY_RIGHT && waits == Some(true) => {
                wrong.push(format!("{name} waits, so it needs no reason"));
            }
            _ => {}
        }
    }
    wrong.extend(known.keys().map(|name| format!("{name} is no operation")));
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[tokio::test]
async fn whatever_decides_for_the_firm_is_asked_of_a_person() {
    let all = Outside::new().await;
    let given = json!({ "kind": "assistant", "personal": true });
    let (_, key) = all.key("claude", given).await;
    let (mut asked, mut alone) = (0, Vec::new());
    for operation in TABLE.0.iter().filter(|o| o.decides) {
        assert!(!operation.read, "{}", operation.path);
        let path = format!("{BOOK}{}", filled(operation.path));
        let method = operation.method.as_str();
        let reply = all.ask(&key, method, &path, json!({})).await;
        // A record that is not there, or that waits already, is refused before it is asked.
        let code = reply.body["code"].as_str().unwrap_or_default();
        if reply.status == StatusCode::ACCEPTED {
            asked += 1;
        } else if !["waiting", "forbidden", "internal"].contains(&code) {
            alone.push(format!("{method} {path}: {} {}", reply.status, reply.body));
        }
    }
    assert!(alone.is_empty(), "{alone:#?}");
    assert!(asked > 60, "only {asked} were asked");
    let described = all
        .ask(&key, "GET", "/api/v1/openapi.json", Value::Null)
        .await;
    let taxes = &described.body["paths"]["/companies/{company}/tax/settings"];
    assert_eq!(taxes["put"]["x-decides"], true);
}

#[tokio::test]
async fn what_a_stopped_or_ended_key_asked_for_ends_with_it() {
    let all = Outside::new().await;
    for (name, change, word) in [
        ("oprit", json!({ "stopped": true }), "oprită"),
        ("expirat", json!({ "until": "2020-01-01" }), "expirat"),
    ] {
        let given = json!({ "kind": "assistant" });
        let (id, key) = all.key(name, given).await;
        all.does("POST", "/orders", &order("a")).await;
        let last = all.does("GET", "/orders", &Value::Null).await;
        let last = last.as_array().unwrap().iter().map(|o| o["id"].as_i64());
        let own = format!("/orders/{}", last.max().unwrap().unwrap());
        all.asks(&key, "DELETE", &own, Value::Null).await;
        let seen = all.asked_of(&all.admin).await;
        assert_eq!(seen.len(), 1);

        let path = format!("/api/automation/keys/{id}");
        let changed = if change["stopped"] == true {
            let path = format!("{path}/stopped");
            all.server.put(&path, &all.admin, change).await
        } else {
            let whole = json!({ "name": name, "kind": "assistant", "user": 1, "per_minute": 60, "rights": all_rights(), "until": change["until"] });
            all.server.put(&path, &all.admin, whole).await
        };
        assert_eq!(changed.status, StatusCode::OK, "{}", changed.body);
        // Who still has the old list on the screen reads why nothing is done.
        let late = all.approve(&all.admin, &seen[0]).await;
        assert_eq!(late.status, StatusCode::UNPROCESSABLE_ENTITY, "{name}");
        let said = late.body["error"].as_str().unwrap();
        assert!(said.contains(word), "{said}");
        assert!(all.asked_of(&all.admin).await.is_empty(), "{name}");
        let list = all.server.get("/api/approvals", &all.admin).await.body;
        let ended = &list["decided"][0];
        assert_eq!(ended["state"], "failed", "{ended}");
        assert!(ended["answer"]["error"].as_str().unwrap().contains(word));
        all.does("GET", &own, &Value::Null).await;

        // The key that works again asks again; the old request does not come back.
        if name == "oprit" {
            let path = format!("{path}/stopped");
            let again = json!({ "stopped": false });
            all.server.put(&path, &all.admin, again).await;
            assert!(all.asked_of(&all.admin).await.is_empty());
        }
    }
}
