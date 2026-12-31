//! The routes of the online services against the real router: who is refused, where the
//! secrets stay and what a deleted company leaves behind. The way out is closed in tests.

use axum::http::Method;
use serde_json::{Value, json};

use super::{Server, Session, passed, with_closed_places};

const SECRETS: [&str; 2] = ["ck_SECRET-SHOP-1", "cs_SECRET-SHOP-2"];

fn shop() -> Value {
    json!({ "address": "https://magazin.example/shop", "user": SECRETS[0], "secret": SECRETS[1] })
}

fn orders() -> Value {
    json!({ "service": "woocommerce", "from": "2026-01-01", "to": "2026-01-31" })
}

fn stock() -> Value {
    json!({ "service": "woocommerce" })
}

fn payouts(account: &str) -> Value {
    json!({ "account": account, "from": "2026-01-01", "to": "2026-01-31" })
}

/// Every way of these routes to a service, or to a change of what is kept.
fn outward() -> Vec<(&'static str, &'static str, Value)> {
    vec![
        ("PUT", "/online/services/woocommerce", shop()),
        ("DELETE", "/online/services/woocommerce", Value::Null),
        ("POST", "/partner-verification/customers/2", json!({})),
        ("POST", "/partner-checks/customers", json!({})),
        ("POST", "/partner-lookup", json!({ "tax_code": "RO1243" })),
        ("POST", "/rates/fetch", json!({})),
        ("PUT", "/vies", json!({ "on": true })),
        (
            "POST",
            "/vies/check",
            json!({ "country": "DE", "code": "123456789" }),
        ),
        ("POST", "/online/stock", stock()),
        ("POST", "/online/orders", orders()),
        ("POST", "/online/statement", payouts("5121")),
        (
            "POST",
            "/documents/2/payment-link",
            json!({ "service": "euplatesc" }),
        ),
    ]
}

async fn connect(server: &Server, admin: &Session) -> String {
    let path = "/online/services/woocommerce";
    let (status, question) = server.ask(admin, "PUT", path, shop()).await;
    assert_eq!(status, 409, "{question}");
    let (status, saved) = server.asked(admin, "PUT", path, shop(), true).await;
    assert_eq!(status, 200, "{saved}");
    format!("{question}{saved}")
}

async fn configured(server: &Server, admin: &Session) -> usize {
    let services = server
        .done(admin, "GET", "/online/services", Value::Null)
        .await;
    services
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["configured"] == true)
        .count()
}

#[tokio::test]
async fn an_agent_and_a_reader_reach_no_online_service() {
    let (server, admin) = Server::started().await;
    let agent = json!({ "name": "Agent", "id_series": "RX", "id_number": "123456" });
    server.done(&admin, "POST", "/agents", agent).await;
    let user = json!({ "name": "AGENT", "kind": "agent", "identity": "RX 123456" });
    let agent = server.user(&admin, user).await;
    let user = json!({ "name": "CITITOR", "rights": {} });
    let reader = server.user(&admin, user).await;

    let mut all = outward();
    all.push(("GET", "/online/services", Value::Null));
    all.push(("GET", "/partner-checks/customers", Value::Null));
    all.push(("GET", "/partner-warning?partner=1", Value::Null));
    all.push(("GET", "/documents/2/payment-link", Value::Null));
    let open = passed(&server, &agent, &all).await;
    assert!(open.is_empty(), "{open:#?}");
    let open = passed(&server, &reader, &outward()).await;
    assert!(open.is_empty(), "{open:#?}");
}

#[tokio::test]
async fn who_keeps_prices_fetches_no_shop_orders() {
    let (server, admin) = Server::started().await;
    let salesman = server.salesman(&admin).await;
    let open = passed(&server, &salesman, &[("POST", "/online/orders", orders())]).await;
    assert!(open.is_empty(), "{open:#?}");
}

#[tokio::test]
async fn a_closed_place_is_not_reached_through_a_shop_or_a_courier() {
    let (server, _, limited) = with_closed_places().await;
    let open = passed(
        &server,
        &limited,
        &[
            ("POST", "/online/stock", stock()),
            ("POST", "/online/statement", payouts("5121")),
        ],
    )
    .await;
    assert!(open.is_empty(), "{open:#?}");
    // Another account passes the rights; the courier is just not connected.
    let (status, answer) = server
        .ask(&limited, "POST", "/online/statement", payouts("5124"))
        .await;
    assert_eq!(status, 422, "{answer}");
}

#[tokio::test]
async fn a_secret_of_a_connection_stays_in_its_file() {
    let (server, admin) = Server::started().await;
    let mut said = connect(&server, &admin).await;
    let file = server.folder.path().join("online.json");
    let kept = std::fs::read_to_string(&file).unwrap();
    assert!(SECRETS.iter().all(|s| kept.contains(s)), "{kept}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    for (method, path, body) in [
        (Method::GET, "/online/services", Value::Null),
        (Method::POST, "/online/orders", orders()),
        (Method::POST, "/online/stock", stock()),
    ] {
        let (_, answer) = server
            .asked(&admin, method.as_str(), path, body, true)
            .await;
        said.push_str(&answer.to_string());
    }
    let shown = server
        .done(&admin, "GET", "/state", Value::Null)
        .await
        .to_string();
    said.push_str(&shown);
    assert!(said.contains("magazin.example"), "{said}");
    assert!(SECRETS.iter().all(|s| !said.contains(s)), "{said}");

    // The file is beside the companies, so no archive of a company has it.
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
    let holds = |text: &str| bytes.windows(text.len()).any(|w| w == text.as_bytes());
    assert!(!holds("online.json") && SECRETS.iter().all(|s| !holds(s)));
}

/// The secrets of a deleted company do not stay on the disk.
#[tokio::test]
async fn a_deleted_company_leaves_no_secret_of_a_connection() {
    let (server, admin) = Server::started().await;
    connect(&server, &admin).await;
    assert_eq!(configured(&server, &admin).await, 1);
    let path = "/api/maintenance/0001/delete";
    let (status, answer) = server.asked(&admin, "POST", path, json!({}), true).await;
    assert_eq!(status, 200, "{answer}");
    let kept = std::fs::read_to_string(server.folder.path().join("online.json")).unwrap();
    assert!(SECRETS.iter().all(|s| !kept.contains(s)), "{kept}");
}

/// The register is a stand-in of the tests (spv_http.rs).
#[tokio::test]
async fn the_register_is_asked_for_one_partner_and_for_all() {
    let (server, admin) = Server::started().await;
    let add = |name: &str, tax_code: &str| json!({ "name": name, "tax_code": tax_code });
    let supplier = server
        .done(&admin, "POST", "/suppliers", add("Marfă", "1243"))
        .await["id"]
        .clone();
    let known = server
        .done(&admin, "POST", "/customers", add("Cumpărător", "1243"))
        .await["id"]
        .clone();
    server
        .done(&admin, "POST", "/customers", add("Necunoscut", "19"))
        .await;
    let typed = json!({ "tax_code": "1243" });
    let verification = format!("/partner-verification/customers/{known}");
    let warning = format!("/partner-warning?partner={supplier}");

    // Off: nothing is asked and nothing is said.
    let found = server
        .done(&admin, "POST", "/partner-lookup", typed.clone())
        .await;
    assert_eq!(found, Value::Null);
    let (status, answer) = server.ask(&admin, "POST", &verification, json!({})).await;
    assert_ne!(status, 200, "{answer}");
    let said = server.done(&admin, "GET", &warning, Value::Null).await;
    assert_eq!(said["warning"], Value::Null);

    let on = json!({ "on": true });
    let (status, answer) = server.asked(&admin, "PUT", "/spv/switch", on, true).await;
    assert_eq!(status, 200, "{answer}");
    let found = server.done(&admin, "POST", "/partner-lookup", typed).await;
    assert_eq!(found["tax_code"], "RO1243", "{found}");
    assert_eq!(found["register"]["name"], "CLIENT SRL");

    let said = server.done(&admin, "GET", &warning, Value::Null).await;
    assert!(said["warning"].to_string().contains("Marfă"), "{said}");
    let path = format!("/partner-verification/suppliers/{supplier}");
    server.done(&admin, "POST", &path, json!({})).await;
    let said = server.done(&admin, "GET", &warning, Value::Null).await;
    assert_eq!(said["warning"], Value::Null);

    let one = server.done(&admin, "POST", &verification, json!({})).await;
    assert_eq!(one["checked"]["outcome"], "verified", "{one}");
    assert_eq!(one["partner"]["tax_code"], "RO1243");
    assert_eq!(
        one["partner"]["name"], "Cumpărător",
        "a name is not replaced"
    );
    assert_eq!(one["partner"]["trade_register"], "J12/5/2020");

    let after = json!({ "after": 0 });
    let all = server
        .done(&admin, "POST", "/partner-checks/customers", after)
        .await;
    let outcomes: Vec<&str> = all["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["outcome"].as_str().unwrap())
        .collect();
    // The first customer of the books has no code.
    assert_eq!(outcomes, ["skipped", "verified", "unknown"], "{all}");
    assert_eq!((&all["next"], &all["left"]), (&Value::Null, &json!(0)));
    let kept = server
        .done(&admin, "GET", "/partner-checks/customers", Value::Null)
        .await;
    assert_eq!(kept.as_array().unwrap().len(), 2, "{kept}");
}
