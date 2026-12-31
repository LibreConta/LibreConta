//! The electronic invoices that are made and received, as far as nothing goes to ANAF.

use serde_json::{Value, json};

use super::Firm;
use super::trade::{catalog, document, service};

/// A validated sale with its XML file; gives the address of the file.
async fn invoiced(firm: &mut Firm, customer: i64, number: &str) -> (i64, String) {
    let sale = document(firm, "out", customer, number).await;
    let lines = format!("/documents/{sale}/lines");
    firm.post(&lines, service("704", "100")).await;
    firm.post("/documents/validation", json!({ "ids": [sale] }))
        .await;
    firm.post("/efactura/generation", json!({ "ids": [sale] }))
        .await;
    let files = firm.get("/efactura/files").await;
    let made = files
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f["id"].as_i64())
        .max()
        .unwrap_or(0);
    (sale, format!("/efactura/files/{made}"))
}

#[tokio::test]
async fn an_invoice_made_by_one_company_is_received_by_the_other() {
    let mut firm = Firm::new().await;
    let (_, customer) = catalog(&mut firm).await;
    let (sale, first) = invoiced(&mut firm, customer, "A1").await;
    // An attached file goes inside the XML of the next generation.
    let attached = format!("/efactura/documents/{sale}/attachments");
    let name = format!("{attached}?name=nota.pdf");
    firm.file(&name, "%PDF-1.4").await;
    firm.post("/efactura/generation", json!({ "ids": [sale] }))
        .await;
    let list = firm.get(&attached).await;
    firm.delete(&format!("{attached}/{}", list[0]["id"])).await;
    let (_, second) = invoiced(&mut firm, customer, "A2").await;
    let mut sent = Vec::new();
    for file in [&first, &second] {
        let xml = firm.get(file).await["xml"].clone();
        sent.push(xml.as_str().unwrap_or_default().to_owned());
    }
    let state = json!({ "state": "accepted", "upload_id": "1", "message": "" });
    firm.put(&first, state).await;

    // The other company buys what this one has sold.
    firm.company = "0002";
    firm.post("/opening/validation", json!({ "month": "2026-01" }))
        .await;
    for (name, xml) in ["1.xml", "2.xml"].iter().zip(&sent) {
        firm.file(&format!("/efactura/received?name={name}"), xml)
            .await;
    }
    let received = firm.get("/efactura/received").await;
    let (typed, taken) = (received[0]["id"].clone(), received[1]["id"].clone());
    let at = format!("/efactura/received/{typed}");
    firm.put(&at, json!({ "cancelled": false })).await;
    firm.get(&format!("{at}/original")).await;
    firm.get(&format!("{at}/attachments/0")).await;
    let supplier = json!({ "name": "Prima SRL", "tax_code": "1235" });
    let supplier = firm.made("/suppliers", supplier).await;
    let identifier = json!({ "identifier": "1235" });
    firm.put(&format!("/efactura/partners/{supplier}"), identifier)
        .await;
    let bought = document(&mut firm, "in", supplier, "A1").await;
    let lines = format!("/documents/{bought}/lines");
    firm.post(&lines, service("628", "100")).await;
    let link = json!({ "document": bought });
    firm.post(&format!("{at}/link"), link).await;
    let accepted = json!({ "ids": [taken] });
    firm.post("/efactura/received/accept", accepted).await;
    let links: Value = firm.get("/efactura/links").await;
    let key = links[0]["key"].as_str().unwrap_or_default().to_owned();
    let partner = &links[0]["partner"];
    firm.delete(&format!("/efactura/links?partner={partner}&key={key}"))
        .await;

    // A place where goods are delivered.
    let place = json!({ "id": 0, "partner": null, "code": "D2", "name": "Depozit 2",
        "street": "Str. 5", "city": "Turda", "county": "CJ", "postal_code": "",
        "country": "RO" });
    firm.put("/places", place).await;
    let places = firm.get("/places").await;
    firm.delete(&format!("/places/{}", places[0]["id"])).await;
    firm.get(&at).await;
    firm.company = "0001";
    firm.get(&format!("/efactura/documents/{sale}")).await;
    firm.post("/efactura/issued/accept", json!({ "ids": [] }))
        .await;
    // With nothing chosen nothing goes to ANAF.
    firm.post("/efactura/send", json!({ "ids": [] })).await;
    firm.end();
}
