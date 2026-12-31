//! The short lists: each record is added, changed and removed.

use serde_json::json;

use super::Firm;

#[tokio::test]
async fn the_short_lists_are_added_changed_and_removed() {
    let mut firm = Firm::new().await;
    let records = [
        ("/agents", json!({ "code": "A1", "name": "Agent" })),
        ("/warehouses", json!({ "name": "Depozit" })),
        ("/suppliers", json!({ "name": "Furnizor" })),
        ("/customers", json!({ "name": "Client" })),
        (
            "/groups/items",
            json!({ "code": "G1", "name": "Electronice" }),
        ),
        ("/award-kinds", json!({ "name": "Primă" })),
        (
            "/bonuses",
            json!({ "name": "Spor de vechime", "percent": "10" }),
        ),
        (
            "/branches",
            json!({ "tax_code": "1243", "address": "Str. 2" }),
        ),
        (
            "/contract-types",
            json!({ "name": "Servicii", "income_account": "704" }),
        ),
        (
            "/hour-kinds",
            json!({ "name": "Ore de noapte", "percent": "25" }),
        ),
        (
            "/reminders",
            json!({ "text": "Declarații", "due": "2026-02-25", "warn_days": 3 }),
        ),
        (
            "/work-points",
            json!({ "name": "Magazin", "county": "CJ", "city": "Cluj-Napoca" }),
        ),
        (
            "/norms",
            json!({ "name": "Montaj", "unit": "BUC", "minutes": 30, "price": "10" }),
        ),
    ];
    for (list, record) in records {
        let id = firm.made(list, record.clone()).await;
        firm.put(&format!("{list}/{id}"), record).await;
        firm.delete(&format!("{list}/{id}")).await;
    }
    let item = json!({ "code": "11", "name": "Ambalaje", "account": "381", "consumable": true });
    firm.post("/item-types", item.clone()).await;
    firm.put("/item-types/11", item).await;
    firm.delete("/item-types/11").await;
    let account = json!({ "symbol": "628.01", "name": "Servicii", "function": "A" });
    firm.post("/accounts", account.clone()).await;
    firm.put("/accounts", account).await;
    firm.end();
}
