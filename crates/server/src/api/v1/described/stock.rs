//! Stock documents, production and what is said about an article.

use serde_json::{Value, json};

use super::Firm;
use super::trade::{catalog, document};

/// The catalog, a second warehouse, more articles and a validated purchase of them. The
/// articles 3 and 5 are materials, 4 is a product and 6 an inventory object.
async fn stocked() -> (Firm, i64) {
    let mut firm = Firm::new().await;
    let (supplier, _) = catalog(&mut firm).await;
    firm.post("/warehouses", json!({ "name": "Magazin" })).await;
    for (name, kind) in [
        ("Lemn", "02"),
        ("Masă", "04"),
        ("Pal", "02"),
        ("Scaun", "06"),
    ] {
        let item = json!({ "name": name, "item_type": kind, "unit": "BUC" });
        firm.post("/items", item).await;
    }
    let bought = document(&mut firm, "in", supplier, "F1").await;
    for (item, kind) in [(1, "01"), (2, "01"), (3, "02"), (5, "02"), (6, "06")] {
        let line = json!({ "item_type": kind, "item": item, "warehouse": 1, "name": "",
            "unit": "", "quantity": "50", "price": "10", "rate": "21" });
        firm.post(&format!("/documents/{bought}/lines"), line).await;
    }
    firm.post("/documents/validation", json!({ "ids": [bought] }))
        .await;
    (firm, supplier)
}

fn header(kind: &str) -> Value {
    json!({ "kind": kind, "date": "2026-01-15", "warehouse": 1 })
}

fn moved(item: i64, quantity: &str) -> Value {
    json!({ "item": item, "warehouse": 1, "quantity": quantity, "price": "10" })
}

/// A new stock document with one line, and the address of that line.
async fn with_line(firm: &mut Firm, header: Value, line: Value) -> (String, String) {
    let id = firm.made("/stock-documents", header).await;
    let at = format!("/stock-documents/{id}");
    let added = firm.made(&format!("{at}/lines"), line).await;
    let line = format!("{at}/lines/{added}");
    (at, line)
}

#[tokio::test]
async fn consumption_and_transfer() {
    let (mut firm, _) = stocked().await;
    let (at, line) = with_line(&mut firm, header("consumption"), moved(3, "3")).await;
    firm.put(&at, header("consumption")).await;
    firm.put(&line, moved(3, "2")).await;
    firm.put(&format!("{line}/activity"), json!({ "activity": null }))
        .await;
    firm.put(&format!("{line}/project"), json!({ "project": null }))
        .await;
    let serials = json!({ "serials": [{ "serial": "S1" }] });
    firm.put(&format!("{line}/serials"), serials).await;
    firm.put(&format!("{line}/stock-choice"), json!({ "parts": [] }))
        .await;
    let file = "denumire,cantitate\nPal,1\n";
    firm.file(&format!("{at}/import?file=b.csv"), file).await;
    let other = firm.made(&format!("{at}/lines"), moved(5, "1")).await;
    firm.delete(&format!("{at}/lines/{other}")).await;
    firm.post(&format!("{at}/validation"), json!({})).await;
    firm.get(&format!("{line}/discharge")).await;
    firm.post(&format!("{at}/devalidation"), json!({})).await;
    firm.post(&format!("{at}/duplicate"), json!({})).await;
    let (at, _) = with_line(&mut firm, header("use"), moved(6, "1")).await;
    let employee = json!({ "employee": null });
    firm.put(&format!("{at}/employee"), employee).await;

    let mut transfer = header("transfer");
    transfer["target"] = json!(2);
    let mut line = moved(1, "1");
    line["target"] = json!(2);
    let (at, line) = with_line(&mut firm, transfer, line).await;
    let price = json!({ "price": "12" });
    firm.put(&format!("{line}/transfer-price"), price).await;
    firm.post(&format!("{at}/validation"), json!({})).await;
    let number = at.rsplit('/').next().unwrap_or_default().to_owned();
    firm.post(&format!("/transports/from-transfer/{number}"), json!({}))
        .await;
    let vehicle = json!({ "vehicle": "CJ01ABC", "trailer_1": "", "trailer_2": "",
        "changed": "2026-01-16T10:00", "notes": "" });
    // The notification is completed until its file can be written.
    let mut told = firm.get("/transports").await[0].clone();
    for (name, value) in [
        ("vehicle", "CJ01ABC"),
        ("carrier_country", "RO"),
        ("carrier_code", "1235"),
        ("carrier_name", "Prima SRL"),
        ("start_county", "CJ"),
        ("start_city", "Cluj-Napoca"),
        ("start_street", "Str. 1"),
        ("end_county", "CJ"),
        ("end_city", "Turda"),
        ("end_street", "Str. 5"),
    ] {
        told["fields"][name] = json!(value);
    }
    // ANAF takes no transport of the past.
    told["fields"]["date"] = json!(chrono::Local::now().date_naive());
    for line in told["lines"].as_array_mut().into_iter().flatten() {
        line["nc_code"] = json!("85287240");
        line["gross"] = json!("12");
        line["net"] = json!("10");
    }
    let body = json!({ "fields": told["fields"], "lines": told["lines"] });
    firm.put("/transports/1", body).await;
    firm.get("/transports").await;
    firm.post("/transports/1/file", json!({})).await;
    // Fourteen signs and the last two figures of the sum of their codes.
    let code = json!({ "uit": "0000000000000072" });
    firm.put("/transports/1/uit", code).await;
    firm.post("/transports/1/correction", json!({})).await;
    firm.post("/transports/1/vehicle", vehicle).await;
    let received = json!({ "kind": "10", "notes": "" });
    firm.post("/transports/1/confirmation", received).await;
    firm.post("/transports/1/deletion", json!({})).await;
    firm.end();
}

#[tokio::test]
async fn production_counting_and_orders() {
    let (mut firm, _) = stocked().await;
    // With a long cycle the consumption of a production is validated apart.
    let mut options = firm.get("/company-options").await["options"].clone();
    options["long_production"] = json!(true);
    firm.put("/company-options", options).await;
    let recipe = json!([{ "component": 3, "quantity": "1" }]);
    firm.put("/items/4/recipe", recipe).await;
    let pair = json!([{ "component": 3, "alternative": 5, "quantity": "1" }]);
    firm.put("/items/4/alternatives", pair).await;
    let mut product = header("production");
    product["item"] = json!(4);
    product["quantity"] = json!("1");
    product["price"] = json!("100");
    let (at, _) = with_line(&mut firm, product.clone(), moved(3, "1")).await;
    let cost = json!({ "date": "2026-01-15", "name": "Manoperă", "value": "5.00" });
    firm.post(&format!("{at}/production-costs"), cost).await;
    // The first cost of these books.
    firm.delete(&format!("{at}/production-costs/1")).await;
    let lot = json!({ "lot": "L1", "parts": [] });
    firm.put(&format!("{at}/product-lot"), lot).await;
    let serials = json!({ "serials": [{ "serial": "P1" }] });
    firm.put(&format!("{at}/product-serials"), serials).await;
    firm.post(&format!("{at}/alternatives"), json!({})).await;
    firm.post(&format!("{at}/consumption-validation"), json!({}))
        .await;
    firm.delete(&format!("{at}/consumption-validation")).await;

    let count = firm.made("/stock-documents", header("count")).await;
    let at = format!("/stock-documents/{count}");
    firm.post(&format!("{at}/fill"), json!({})).await;
    firm.get(&format!("{at}/count-sheet")).await;
    firm.put(
        &format!("{at}/count-type"),
        json!({ "kind": "intermittent" }),
    )
    .await;

    let order = json!({ "number": "P1", "date": "2026-01-15", "item": 4, "quantity": "2" });
    let id = firm.made("/production-orders", order.clone()).await;
    let at = format!("/production-orders/{id}");
    firm.put(&at, order.clone()).await;
    let note = firm.made(&format!("{at}/notes"), product).await;
    let line = moved(3, "1");
    firm.post(&format!("/stock-documents/{note}/lines"), line)
        .await;
    let note = format!("/stock-documents/{note}");
    firm.post(&format!("{note}/consumption-validation"), json!({}))
        .await;
    firm.post(&format!("{note}/validation"), json!({})).await;
    let day = json!({ "date": "2026-01-20" });
    firm.post(&format!("{at}/closing"), day).await;
    firm.delete(&format!("{at}/closing")).await;
    let id = firm.made("/production-orders", order).await;
    firm.delete(&format!("/production-orders/{id}")).await;
    let file = "denumire,cantitate,pret\nMasă,1,100\n";
    let path = "/goods/productions?file=p.csv&options=%7B%22warehouse%22%3A1%7D";
    firm.file(path, file).await;
    firm.end();
}

#[tokio::test]
async fn what_is_said_about_an_article() {
    let (mut firm, _) = stocked().await;
    let flags = json!({ "item": 1, "lots": true });
    firm.put("/goods/item-flags", flags).await;
    let lot = json!({ "item": 1, "code": "L7" });
    firm.put("/goods/lots", lot).await;
    let lots = firm.get("/goods/lots?item=1").await;
    firm.delete(&format!("/goods/lots/{}", lots[0]["id"])).await;
    let note = json!({ "value": r#"{"months":12}"# });
    firm.put("/goods/settings/warranty", note).await;
    let png = b"\x89PNG\r\n\x1a\n0000";
    let jpeg = b"\xff\xd8\xff\xe00000";
    for picture in [&png[..], &jpeg[..]] {
        firm.picture("label", picture).await;
        firm.get("/goods/images/label").await;
    }
    firm.delete("/goods/images/label").await;
    let rate = json!({ "currency": "EUR", "date": "2026-01-15", "rate": "5.0000" });
    firm.post("/rates", rate).await;
    firm.get("/goods/currency-price?item=1&date=2026-01-16")
        .await;
    firm.get("/goods/general-prices?item=1").await;
    let shop = json!({ "name": "La preț de vânzare", "at_sale_price": true });
    let shop = firm.made("/warehouses", shop).await;
    firm.get(&format!(
        "/goods/price-differences?warehouse={shop}&date=2026-01-31"
    ))
    .await;
    let price = json!({ "price_with_vat": "121" });
    firm.post("/items/1/price-panel", price).await;
    firm.get("/items/1/price-panel").await;
    let recipe = json!([{ "component": 3, "quantity": "1" }]);
    firm.put("/items/4/recipe", recipe).await;
    let card = json!({ "quantity": "1", "lines": [{ "component": 3, "quantity": "2" }] });
    firm.put("/items/4/recipe-card", card).await;
    firm.post("/items/vat", json!({ "to": "11" })).await;
    let spare = json!({ "name": "De șters", "item_type": "01", "unit": "BUC" });
    let spare = firm.made("/items", spare).await;
    firm.delete(&format!("/items/{spare}")).await;
    let file = "denumire,cantitate,pret\nCablu,3,5\n";
    firm.file("/goods/columns?file=c.csv", file).await;
    firm.file("/goods/serials?file=s.csv", "serie,explicatie\nS1,\n")
        .await;
    firm.get("/items/1/offer?date=2026-01-15&partner=1").await;
    firm.get("/partner-notes?kind=suppliers").await;
    firm.end();
}

#[tokio::test]
async fn the_stock_at_the_start() {
    let mut firm = Firm::new().await;
    catalog(&mut firm).await;
    let line = json!({ "warehouse": 1, "item": 1, "quantity": "5", "price": "10" });
    let id = firm.made("/opening-stock/lines", line.clone()).await;
    let at = format!("/opening-stock/lines/{id}");
    firm.put(&at, line.clone()).await;
    firm.delete(&at).await;
    firm.put("/opening-stock/month", json!({ "month": "2026-01" }))
        .await;
    firm.post("/opening-stock/lines", line).await;
    firm.post("/opening-stock/validation", json!({})).await;
    firm.post("/opening-stock/devalidation", json!({})).await;
    let file = "denumire,cantitate,pret\nCablu,3,5\n";
    let options = "options=%7B%22warehouse%22%3A1%2C%22item_type%22%3A%2201%22%7D";
    firm.file(&format!("/goods/opening-stock?file=o.csv&{options}"), file)
        .await;
    // From the other company of these books.
    firm.company = "0002";
    firm.post("/opening/validation", json!({ "month": "2026-01" }))
        .await;
    catalog(&mut firm).await;
    let line = json!({ "warehouse": 1, "item": 1, "quantity": "5", "price": "10" });
    firm.post("/opening-stock/lines", line).await;
    firm.post("/opening-stock/validation", json!({})).await;
    firm.company = "0001";
    let take = json!({ "source": "0002", "month": "2026-02" });
    firm.post("/goods/opening-stock/take-over", take).await;
    firm.end();
}
