//! Purchases, sales, orders, cash and bank.

use serde_json::{Value, json};

use super::Firm;

/// A supplier, a customer, a warehouse and two articles, all with numbers from 1.
pub(super) async fn catalog(firm: &mut Firm) -> (i64, i64) {
    let supplier = json!({ "name": "Furnizor SRL", "tax_code": "1243", "county": "CJ",
        "city": "Cluj-Napoca", "address": "Str. 2" });
    let supplier = firm.made("/suppliers", supplier).await;
    let customer = json!({ "name": "Client SRL", "tax_code": "RO98765438", "county": "CJ",
        "city": "Cluj-Napoca", "address": "Str. 3" });
    let customer = firm.made("/customers", customer).await;
    firm.post("/warehouses", json!({ "name": "Depozit" })).await;
    for (name, price) in [("Televizor", "1000"), ("Suport", "50")] {
        let item = json!({ "name": name, "item_type": "01", "unit": "BUC", "price": price });
        firm.post("/items", item).await;
    }
    (supplier, customer)
}

pub(super) async fn document(firm: &mut Firm, direction: &str, partner: i64, number: &str) -> i64 {
    let header = json!({ "direction": direction, "number": number, "partner": partner,
        "date": "2026-01-10" });
    firm.made("/documents", header).await
}

pub(super) fn service(account: &str, price: &str) -> Value {
    json!({ "name": "Consultanță", "unit": "ORE", "quantity": "1", "price": price,
        "rate": "21", "account": account })
}

async fn line(firm: &mut Firm, document: i64, line: Value) -> i64 {
    firm.made(&format!("/documents/{document}/lines"), line)
        .await
}

async fn validate(firm: &mut Firm, document: i64) {
    let ids = json!({ "ids": [document] });
    firm.post("/documents/validation", ids).await;
}

#[tokio::test]
async fn the_lines_of_a_document_and_what_hangs_on_it() {
    let mut firm = Firm::new().await;
    let (supplier, customer) = catalog(&mut firm).await;
    let bought = document(&mut firm, "in", supplier, "F1").await;
    let goods = |quantity: &str, price: &str, account: &str| {
        json!({ "item_type": "01", "item": 1, "warehouse": 1, "name": "", "unit": "",
            "quantity": quantity, "price": price, "rate": "21", "account": account })
    };
    let first = line(&mut firm, bought, goods("5", "800", "371")).await;
    let second = line(&mut firm, bought, service("628", "100")).await;
    let at = format!("/documents/{bought}/lines");
    firm.put(
        &format!("{at}/{second}/activity"),
        json!({ "activity": null }),
    )
    .await;
    firm.put(
        &format!("{at}/{second}/project"),
        json!({ "project": null }),
    )
    .await;
    let serials = json!({ "serials": [{ "serial": "S1" }] });
    firm.put(&format!("{at}/{first}/serials"), serials).await;
    firm.delete(&format!("{at}/{second}")).await;
    let associated = json!({ "number": "T1", "partner": supplier, "date": "2026-01-10",
        "value": "50" });
    let path = format!("/documents/{bought}/associated");
    let id = firm.made(&path, associated.clone()).await;
    firm.put(&format!("{path}/{id}"), associated).await;
    firm.delete(&format!("{path}/{id}")).await;
    let cost = document(&mut firm, "in", supplier, "F2").await;
    line(&mut firm, cost, service("628", "40")).await;
    validate(&mut firm, cost).await;
    let ids = json!({ "ids": [cost] });
    firm.put(&format!("/documents/{bought}/cost-documents"), ids)
        .await;
    validate(&mut firm, bought).await;

    let sold = document(&mut firm, "out", customer, "A1").await;
    let sale = line(&mut firm, sold, goods("2", "1000", "707")).await;
    let at = format!("/documents/{sold}/lines/{sale}");
    let chosen = json!({ "ids": [] });
    firm.put(&format!("{at}/stock-choice"), chosen).await;
    let excise = json!({ "debit": "635", "credit": "446", "amount": "1.00" });
    firm.put(&format!("/documents/{sold}/excise"), excise).await;
    validate(&mut firm, sold).await;
    firm.get(&format!("{at}/discharge")).await;
    firm.get(&format!("/documents/{sold}/receipt-file")).await;

    let back = document(&mut firm, "out", customer, "A2").await;
    line(&mut firm, back, goods("-1", "1000", "707")).await;
    validate(&mut firm, back).await;
    let settled = json!([{ "document": sold, "amount": "1210.00" }]);
    firm.post(&format!("/documents/{back}/settlement"), settled)
        .await;
    let unpaid = json!({ "unpaid": "100.00" });
    firm.put(&format!("/documents/{sold}/unpaid"), unpaid).await;
    let back = document(&mut firm, "out", customer, "A4").await;
    line(&mut firm, back, goods("-1", "1000", "707")).await;
    let storno = json!([{ "document": sold, "amount": "100.00" }]);
    firm.put(&format!("/documents/{back}/storno-links"), storno)
        .await;

    let free = document(&mut firm, "in", supplier, "F3").await;
    line(&mut firm, free, service("3022", "30")).await;
    validate(&mut firm, free).await;
    let used = json!({ "account": "3022", "date": "2026-01-10", "number": "BC1" });
    firm.post(&format!("/documents/{free}/free-consumption"), used)
        .await;
    let open = document(&mut firm, "in", supplier, "F4").await;
    let lines = "denumire,cantitate,pret\nSuport,2,50\n";
    let file = "file=l.csv&options=%7B%22account%22%3A%22628%22%7D";
    firm.file(&format!("/documents/{open}/line-import?{file}"), lines)
        .await;
    let paid = json!({ "date": "2026-01-12", "account": "5124", "amount": "10.00",
        "currency": "EUR", "rate": "5", "settled": "36.30" });
    firm.post(&format!("/documents/{free}/currency-payment"), paid)
        .await;

    let card = document(&mut firm, "out", customer, "A3").await;
    line(&mut firm, card, service("704", "10")).await;
    validate(&mut firm, card).await;
    firm.post(&format!("/documents/{card}/vouchers"), json!({}))
        .await;
    let paid = format!("/documents/{card}/payment");
    firm.get(&paid).await;
    let cash = json!({ "account": "5311", "amount": "12.10", "date": "2026-01-12",
        "number": "CH9" });
    firm.post(&paid, cash).await;
    let draft = document(&mut firm, "out", customer, "A5").await;
    line(&mut firm, draft, service("704", "10")).await;
    let off = json!({ "kind": "commercial", "percent": "10" });
    firm.post(&format!("/documents/{draft}/discount-preview"), off)
        .await;
    firm.post(&format!("/documents/{draft}/note-lines"), json!([]))
        .await;
    firm.end();
}

#[tokio::test]
async fn orders_contracts_and_what_is_paid_later() {
    let mut firm = Firm::new().await;
    let (_, customer) = catalog(&mut firm).await;
    let header = json!({ "direction": "out", "number": "C1", "partner": customer,
        "date": "2026-01-10" });
    let order = firm.made("/orders", header.clone()).await;
    let at = format!("/orders/{order}");
    firm.put(&at, header.clone()).await;
    let wanted = json!({ "name": "Televizor", "item": 1, "unit": "BUC", "quantity": "2",
        "price": "1000" });
    let line = firm.made(&format!("{at}/lines"), wanted.clone()).await;
    firm.put(&format!("{at}/lines/{line}"), wanted.clone())
        .await;
    let used = json!({ "item": 2, "quantity": "1" });
    firm.post(&format!("{at}/consumptions"), used.clone()).await;
    let used_id = firm.get(&at).await["consumptions"][0]["id"].clone();
    firm.put(&format!("{at}/consumptions/{used_id}"), used)
        .await;
    firm.delete(&format!("{at}/consumptions/{used_id}")).await;
    firm.get(&format!("{at}/xml")).await;
    let sale = document(&mut firm, "out", customer, "A1").await;
    let picks = json!([{ "order_line": line, "quantity": "1", "warehouse": 1 }]);
    firm.post(&format!("/documents/{sale}/order-lines"), picks)
        .await;
    let other = firm.made("/orders", header).await;
    let spare = firm.made(&format!("/orders/{other}/lines"), wanted).await;
    firm.delete(&format!("/orders/{other}/lines/{spare}")).await;
    firm.delete(&format!("/orders/{other}")).await;

    let kind = json!({ "name": "Chirie", "income_account": "706", "penalty": "0.1",
        "penalty_account": "7581" });
    let kind = firm.made("/contract-types", kind).await;
    let contract = json!({ "contract_type": kind, "number": "K1", "partner": customer,
        "start": "2026-01-01", "installments": 2, "amount": "100.00" });
    let id = firm.made("/contracts", contract.clone()).await;
    firm.put(&format!("/contracts/{id}"), contract).await;
    let installments = firm.get(&format!("/contracts/{id}/installments")).await;
    let first = installments[0]["id"].clone();
    let chosen = json!({ "ids": [first] });
    firm.post("/installments/printed", chosen).await;
    let billed = json!([{ "installment": first, "date": "2026-01-05", "due": "2026-01-20" }]);
    firm.post("/installments/invoices", billed).await;
    let day = json!({ "date": "2026-03-31" });
    firm.post(&format!("/installments/{first}/penalty"), day)
        .await;

    let deferral = json!({ "kind": "expense", "number": "D1", "start": "2026-01-01",
        "months": 3, "account": "471", "counterpart": "628", "value": "300.00" });
    let id = firm.made("/deferrals", deferral.clone()).await;
    firm.put(&format!("/deferrals/{id}"), deferral).await;

    let cheque = json!({ "account": "5112", "partner": customer, "number": "1",
        "date": "2026-01-10", "due": "2026-03-01", "amount": "100.00" });
    let id = firm.made("/instruments", cheque).await;
    let changed = json!({ "due": "2026-03-05" });
    firm.put(&format!("/instruments/{id}"), changed).await;
    firm.delete(&format!("/instruments/{id}")).await;

    let prices = json!([{ "item": 1, "price_with_vat": "1210" }]);
    firm.post("/sale-prices", prices).await;
    let shop = json!({ "name": "Magazin", "at_sale_price": true });
    let shop = firm.made("/warehouses", shop).await;
    let raise = json!({ "warehouse": shop, "date": "2026-01-15", "percent": "10" });
    firm.post("/price-change-generation", raise).await;
    let rows = firm.get(&format!("/contracts/{id}/installments")).await;
    firm.get("/contracts").await;
    firm.delete(&format!("/installments/{}", rows[1]["id"]))
        .await;
    let billed = json!({ "date": "2026-01-16", "warehouse": 1 });
    firm.post(&format!("/orders/{order}/invoice"), billed).await;
    firm.end();
}

#[tokio::test]
async fn cash_bank_and_the_files_of_the_shops() {
    let mut firm = Firm::new().await;
    let (_, customer) = catalog(&mut firm).await;
    let sale = document(&mut firm, "out", customer, "A1").await;
    line(&mut firm, sale, service("704", "100")).await;
    validate(&mut firm, sale).await;
    let taken = json!({ "account": "5311", "date": "2026-01-12", "number": "CH1",
        "debit": "5311", "credit": "4111", "amount": "50.00", "partner": customer });
    let id = firm.made("/treasury/lines", taken.clone()).await;
    firm.put(&format!("/treasury/lines/{id}"), taken.clone())
        .await;
    let moved = json!({ "account": "5311", "date": "2026-01-12", "to": "2026-01-13" });
    firm.post("/treasury/day/move", moved).await;
    let gone = json!({ "account": "5311", "date": "2026-01-13" });
    firm.post("/treasury/day/delete", gone).await;
    let id = firm.made("/treasury/lines", taken).await;
    firm.delete(&format!("/treasury/lines/{id}")).await;

    let owed = firm.get(&format!("/documents/{sale}")).await["document"]["account"].clone();
    let paid = json!({ "date": "2026-01-14", "document": "OP1", "debit": "5121",
        "credit": owed, "amount": "121.00" });
    let entry = firm.made("/entries", paid).await;
    firm.get(&format!("/print/cash/{entry}")).await;
    let link = json!({ "entry": entry, "document": sale, "amount": "20.00" });
    firm.post("/payment-links", link).await;
    // The first payment of these books.
    firm.delete("/payment-links/1").await;

    let statement = "data,explicatie,suma,referinta\n2026-01-15,Incasare Client SRL,100.00,R1\n";
    firm.file(
        "/bank-import/preview?account=5121&file=extras.csv",
        statement,
    )
    .await;
    let order = r#"<ComandaLibreconta versiune="1" sens="iesire"><Numar>C7</Numar>
<Data>2026-01-15</Data><Emitent><Denumire>Client SRL</Denumire></Emitent><Destinatar><Denumire>Furnizor SRL</Denumire></Destinatar>
<Linie><Denumire>Televizor</Denumire><Cantitate>1</Cantitate><Pret>10</Pret></Linie>
</ComandaLibreconta>"#;
    firm.file("/order-files", order).await;
    let z = r#"<msj xmlns="mfp:anaf:dgti:a4203:declaratie:v1" idM="800000000120260115200000">
<rB idR="8000000001202601152000000007" nrAv="0" nrB="1" totB="121.00">
<pl tipP="1" valPl="121.00" monPl="RON"/><coteZ cota="21" valOp="121.00" tva="21.00"/>
</rB></msj>"#;
    firm.file("/z-files", z).await;
    let drafts = json!({ "drafts": [{ "name": "A1", "to": "client@exemplu.ro",
        "subject": "Factura A1", "html": "<p>Factura</p>" }] });
    firm.post("/mail-drafts/out", drafts).await;
    let lines = json!([{ "account": "628", "amount": "10", "explanation": "" }]);
    let compound = json!({ "date": "2026-01-16", "document": "NC 2", "account": "401",
        "side": "C", "lines": lines, "total": "10" });
    firm.post("/compounds", compound).await;
    let unsigned = json!({ "name": "d300.xml", "xml": "<a/>" });
    firm.post("/declaration-check", unsigned).await;
    let cheque = json!({ "account": "5112", "partner": customer, "number": "7",
        "date": "2026-01-16", "due": "2026-03-01", "amount": "30.00" });
    let cheque = firm.made("/instruments", cheque).await;
    let shares = json!([{ "instrument": cheque, "amount": "30.00" }]);
    let settled = json!({ "bank": "5121", "date": "2026-01-20", "number": "OP7",
        "shares": shares });
    firm.post("/instrument-settlements", settled).await;
    // Who pays at the till is a customer whose account is a money account.
    let till = json!({ "name": "Numerar", "account": "5311" });
    let till = firm.made("/customers", till).await;
    let sold = json!([{ "rate": "21", "total": "121.00", "partner": till }]);
    let shop = json!({ "name": "Magazin", "kind": "value" });
    let shop = firm.made("/warehouses", shop).await;
    let report = json!({ "date": "2026-01-16", "number": "Z2", "warehouse": shop, "kind": "goods",
        "receipts": 1, "lines": sold });
    firm.post("/z-report", report).await;
    let partners = "Denumire\nAlt Furnizor SRL\n";
    for step in ["columns", "preview"] {
        let path = format!("/imports/{step}?file=a.csv&kind=suppliers");
        firm.file(&path, partners).await;
    }
    let done = firm
        .file("/imports?kind=suppliers&file=a.csv", partners)
        .await;
    firm.delete(&format!("/imports/{}", done["batch"])).await;
    // The till: a receipt that waits is printed by the file for the register, then booked.
    let mut options = firm.get("/company-options").await["options"].clone();
    options["cash_register"] = json!("DATECS");
    firm.put("/company-options", options).await;
    let waiting = json!({ "date": "2026-01-16", "partner": customer, "warehouse": 1,
        "accumulate": true, "lines": [{ "item": 2, "quantity": "1", "price": "50" }] });
    let receipt = firm.post("/pos/receipts", waiting).await["receipt"].clone();
    let at = format!("/pos/receipts/{receipt}");
    let paid = json!({ "tickets": "0.00", "card": "0.00", "ok": true });
    firm.put(&at, paid).await;
    firm.post(&format!("{at}/receipt"), json!({})).await;
    let booked = json!({ "date": "2026-01-16", "ids": [receipt] });
    firm.post("/pos/posting", booked).await;
    // The link of EuPlătesc is signed here, without asking the service.
    let shop = json!({ "address": "", "user": "1234567890", "secret": "00112233445566778899" });
    firm.put("/online/services/euplatesc", shop).await;
    let owed = format!("/documents/{sale}/payment-link");
    firm.post(&owed, json!({ "service": "euplatesc" })).await;
    firm.delete(&owed).await;
    firm.end();
}
