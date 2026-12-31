//! Entries, opening balances, currency, fixed assets, financial statements and returns.

use serde_json::{Value, json};

use super::Firm;
use super::staff::employee;
use super::trade::{catalog, document, service};

/// The person who signs the returns.
async fn signer(firm: &mut Firm) {
    let mut settings = firm.get("/payroll-settings").await["settings"].clone();
    settings["representative"] =
        json!({ "name": "Pop", "first_name": "Ana", "function": "Director" });
    firm.put("/payroll-settings", settings).await;
}

fn entry(debit: &str, credit: &str, amount: &str) -> Value {
    json!({ "date": "2026-01-10", "document": "NC 1", "debit": debit, "credit": credit,
        "amount": amount, "explanation": "" })
}

#[tokio::test]
async fn entries_and_what_is_kept_beside_them() {
    let mut firm = Firm::new().await;
    let id = firm.made("/entries", entry("628", "401", "10")).await;
    let at = format!("/entries/{id}");
    firm.put(&at, entry("628", "401", "11")).await;
    firm.put(&format!("{at}/activity"), json!({ "activity": null }))
        .await;
    let paid = firm.made("/entries", entry("5121", "4111", "10")).await;
    let foreign = json!({ "currency": "EUR", "rate": "5", "amount": "2" });
    firm.post(&format!("/entries/{paid}/currency"), foreign)
        .await;
    firm.put("/saft/basis", json!({ "basis": "A" })).await;
    let code = json!({ "account": "628", "code": "" });
    firm.put("/saft/account-code", code).await;
    let tax = json!({ "entry": paid, "code": "", "base": "10", "percent": "16" });
    firm.put("/saft/payment", tax).await;
    let taken = json!({ "entry": paid, "taken": false });
    firm.put("/saft/payment-taken", taken).await;
    let (supplier, _) = catalog(&mut firm).await;
    let bought = document(&mut firm, "in", supplier, "F1").await;
    let lines = format!("/documents/{bought}/lines");
    firm.post(&lines, service("628", "100")).await;
    let code = json!({ "document": bought, "rate": "21", "code": "" });
    firm.put("/saft/document-code", code).await;
    let counted = json!({ "year": 2026, "account": "5121", "counted": "11" });
    firm.put("/inventory", counted).await;
    let form = json!({ "name": "Factură", "codes": true });
    firm.put("/print-forms", form).await;
    firm.put(
        "/beneficial-declaration",
        json!({ "form": {}, "owners": [] }),
    )
    .await;
    let range = json!({ "kind": "sale", "year": 2026, "first": "F001", "last": "F999" });
    let range_id = firm.made("/number-ranges", range.clone()).await;
    firm.put(&format!("/number-ranges/{range_id}"), range).await;
    let attached = format!("/attachments/document/{bought}?name=nota.txt");
    let file = firm.file(&attached, "o notă").await;
    firm.delete(&format!("/attachments/document/{bought}/{file}"))
        .await;
    let invoices = "furnizorcif;clientnume;facturanumar;facturadata;descriere;um;cantitate;\
        pret;proctva;cont\n1235;Client Nou SRL;I1;10.01.2026;Servicii;ORE;1;100;21;704\n";
    firm.file("/imports?kind=invoices&file=a.csv", invoices)
        .await;
    let import = firm.get("/imports").await[0]["id"].clone();
    firm.post(&format!("/imports/{import}/validation"), json!({}))
        .await;
    firm.get("/entry-currencies?from=2026-01-01&to=2026-01-31")
        .await;
    firm.put("/saft/entry-code", json!({ "entry": paid, "code": "" }))
        .await;
    let mut general = firm.get("/statements/data").await;
    for (field, value) in [
        ("contact_first_name", "Ana"),
        ("contact_last_name", "Pop"),
        ("phone", "0264000000"),
    ] {
        general[field] = json!(value);
    }
    firm.put("/statements/data", general).await;
    firm.get("/saft/file?declaration=L&month=2026-01&test=true")
        .await;
    firm.end();
}

#[tokio::test]
async fn the_opening_balances() {
    let mut firm = Firm::new().await;
    firm.delete("/opening/validation").await;
    let balance = json!({ "account": "5124", "currency": "EUR",
        "initial": { "debit": "100", "credit": "0" },
        "prior": { "debit": "0", "credit": "0" } });
    firm.put("/opening-currency", balance).await;
    let start = json!({ "account": "1012", "initial": { "debit": "0", "credit": "100" },
        "prior": { "debit": "0", "credit": "0" } });
    firm.put("/opening", start).await;
    let back = json!({ "account": "5121", "initial": { "debit": "100", "credit": "0" },
        "prior": { "debit": "0", "credit": "0" } });
    firm.put("/opening", back).await;
    let fx = json!({ "account": "5124", "currency": "USD", "amount": "10" });
    firm.put("/fx/opening", fx).await;
    let month = json!({ "month": "2026-01" });
    firm.post("/opening/validation", month).await;
    firm.post("/entries", entry("5121", "1012", "100")).await;
    // The new company takes over what the first one ends the year with.
    firm.company = "0002";
    let source = json!({ "source": "0001", "month": "2027-01" });
    firm.post("/opening/take-over", source).await;
    firm.end();
}

/// The balances of the partners come from the invoices of before the books. They can be
/// typed while the opening has balances of suppliers, and they book nothing.
#[tokio::test]
async fn the_balances_of_the_partners() {
    let mut firm = Firm::new().await;
    let (supplier, _) = catalog(&mut firm).await;
    firm.delete("/opening/validation").await;
    for (account, debit, credit) in [("401", "0", "100"), ("1012", "100", "0")] {
        let sides = json!({ "debit": debit, "credit": credit });
        let balance = json!({ "account": account, "initial": sides, "prior": sides });
        firm.put("/opening", balance).await;
    }
    let month = json!({ "month": "2026-01" });
    firm.post("/opening/validation", month.clone()).await;
    let header = json!({ "direction": "in", "number": "F0", "partner": supplier,
        "date": "2025-12-20" });
    let old = firm.made("/documents", header).await;
    let mut line = service("628", "100");
    line["rate"] = json!("0");
    firm.post(&format!("/documents/{old}/lines"), line).await;
    firm.post("/documents/validation", json!({ "ids": [old] }))
        .await;
    firm.delete("/opening/validation").await;
    firm.post("/opening/partner-balances", month).await;
    firm.end();
}

#[tokio::test]
async fn documents_and_money_in_a_currency() {
    let mut firm = Firm::new().await;
    let (supplier, _) = catalog(&mut firm).await;
    let header = json!({ "direction": "in", "number": "V1", "partner": supplier,
        "date": "2026-01-10", "currency": "EUR", "rate": "5.0000" });
    let id = firm.made("/fx/documents", header.clone()).await;
    let at = format!("/fx/documents/{id}");
    firm.put(&at, header).await;
    let line = json!({ "name": "Servicii", "unit": "ORE", "quantity": "1", "price": "100",
        "account": "628" });
    let added = firm.made(&format!("{at}/lines"), line.clone()).await;
    firm.put(&format!("{at}/lines/{added}"), line).await;
    let lei = json!({ "value": "501", "vat": null });
    firm.put(&format!("{at}/lines/{added}/lei"), lei).await;
    // Only an import from outside the Union has tariff positions.
    let abroad = json!({ "name": "Supplier Inc", "country": "US" });
    let abroad = firm.made("/suppliers", abroad).await;
    let import = json!({ "direction": "in", "type": "I", "number": "I1", "partner": abroad,
        "date": "2026-01-10", "currency": "EUR", "rate": "5.0000" });
    let at = format!("/fx/documents/{}", firm.made("/fx/documents", import).await);
    let position = json!({ "code": "1", "transport": "10" });
    firm.post(&format!("{at}/tariffs"), position.clone()).await;
    let tariff = firm.get(&at).await["tariffs"][0]["id"].clone();
    firm.put(&format!("{at}/tariffs/{tariff}"), position).await;
    firm.delete(&format!("{at}/tariffs/{tariff}")).await;

    let cash = json!({ "account": "5124", "date": "2026-01-12", "currency": "EUR",
        "rate": "5.0000", "debit": "5124", "credit": "461", "amount": "100" });
    let line = firm.made("/fx/register", cash.clone()).await;
    firm.put(&format!("/fx/register/{line}"), cash).await;
    let rates = json!({ "rates": { "EUR": "5.1000" }, "accounts": ["5124"] });
    firm.post("/fx/revaluation/preview", rates.clone()).await;
    firm.post("/fx/revaluation", rates).await;
    firm.delete("/fx/revaluation").await;

    let feed = r#"<DataSet><Body><OrigCurrency>RON</OrigCurrency><Cube date="2026-01-09">
<Rate currency="EUR">5.0900</Rate></Cube></Body></DataSet>"#;
    firm.post("/rates/import", json!({ "xml": feed })).await;
    let day = json!({ "currency": "EUR", "date": "2026-01-09" });
    firm.post("/rates/removal", day).await;
    firm.post("/documents/validation", json!({ "ids": [id] }))
        .await;
    let due = format!("/fx/documents/{id}/payment");
    firm.get(&due).await;
    let paid = json!({ "date": "2026-01-20", "account": "5124", "amount": "10",
        "currency": "EUR", "rate": "5.0000", "number": "OP2" });
    firm.post(&due, paid).await;
    firm.end();
}

#[tokio::test]
async fn fixed_assets() {
    let mut firm = Firm::new().await;
    let class = json!({ "code": "9.9.9.", "name": "Clasă proprie", "years": 5 });
    firm.put("/asset-classes", class).await;
    firm.get("/asset-classes/9.9.9.").await;
    let asset = json!({ "number": "1", "name": "Strung", "class": "9.9.9.", "date": "2025-01-10",
        "value": "12000", "months": 60, "account": "2131", "depreciation_account": "2813",
        "expense_account": "6811" });
    let id = firm.made("/assets", asset.clone()).await;
    let at = format!("/assets/{id}");
    firm.put(&at, asset.clone()).await;
    firm.get(&format!("{at}/plan")).await;
    let list = "nr_inventar;denumire;cod_clasa;data;valoare;luni;cont;cont_amortizare;cont_cheltuieli\n\
        7;Presă;9.9.9.;10.01.2025;1000;60;2131;2813;6811\n";
    firm.post("/assets/import", json!({ "content": list }))
        .await;
    let event = json!({ "kind": "suspension", "date": "2026-01-20" });
    let added = firm.made(&format!("{at}/events"), event.clone()).await;
    firm.post(&format!("{at}/events/{added}/validation"), Value::Null)
        .await;
    firm.delete(&format!("{at}/events/{added}/validation"))
        .await;
    firm.delete(&format!("{at}/events/{added}")).await;
    let gone = json!({ "kind": "scrapping", "date": "2026-01-25", "document": "PV 1" });
    let added = firm.made(&format!("{at}/events"), gone).await;
    firm.post(&format!("{at}/events/{added}/validation"), Value::Null)
        .await;
    firm.post(&format!("{at}/events/{added}/entries"), json!({}))
        .await;
    let mut spare = asset;
    spare["number"] = json!("9");
    let spare = firm.made("/assets", spare).await;
    firm.delete(&format!("/assets/{spare}")).await;
    firm.end();
}

#[tokio::test]
async fn statements_and_returns() {
    let mut firm = Firm::new().await;
    firm.post("/entries", entry("5121", "1012", "1000")).await;
    let (supplier, customer) = catalog(&mut firm).await;
    for (direction, partner, account) in [("in", supplier, "628"), ("out", customer, "704")] {
        let id = document(&mut firm, direction, partner, "1").await;
        let lines = format!("/documents/{id}/lines");
        firm.post(&lines, service(account, "100")).await;
        firm.post("/documents/validation", json!({ "ids": [id] }))
            .await;
    }
    for (direction, partner) in [("in", supplier), ("out", customer)] {
        let span = format!("from=2026-01-01&to=2026-12-31&partner={partner}");
        firm.get(&format!("/statement/{direction}/advances?{span}"))
            .await;
        firm.get(&format!("/statement/{direction}/page?{span}"))
            .await;
    }

    let formula = json!({ "entity": "micro", "form": "F10", "code": "001", "formula": "" });
    firm.put("/statements/formula", formula).await;
    let note = json!({ "end": "2026-12-31", "note": 1, "text": "Notă" });
    firm.put("/statements/notes", note).await;
    let typed = json!({ "end": "2026-12-31", "entity": "micro", "form": "F10", "code": "001",
        "column": 1, "value": 10 });
    firm.put("/statements/value", typed).await;
    let kept = json!({ "end": "2026-12-31", "entity": "micro" });
    let version = firm.made("/statements/versions", kept).await;
    firm.delete(&format!("/statements/versions/{version}"))
        .await;

    signer(&mut firm).await;
    let mut person = firm.get("/declarant").await;
    person["phone"] = json!("0264000000");
    firm.put("/declarant", person).await;
    let row = json!({ "code": 103, "name": "Impozit pe profit", "due_amount": "100",
        "taken": true });
    let month = json!({ "month": "2026-03", "rows": [row] });
    firm.put("/d100", month.clone()).await;
    firm.get("/d100?month=2026-03").await;
    firm.post("/d100/xml", month).await;
    let correction = json!({ "code": 103, "due_initial": "100", "due": "90" });
    firm.post(
        "/d710/xml",
        json!({ "month": "2026-03", "rows": [correction] }),
    )
    .await;

    firm.post("/employees", employee("Popescu", 1)).await;
    let other = json!({ "employee": 1, "name": "Asociația Exemplu", "tax_code": "1243",
        "iban": "RO49AAAA1B31007593840000", "percent": "3.5", "amount": "0" });
    firm.put("/tax-redirects", other).await;
    let paid = json!({ "year": 2025, "kind": "08", "name": "Asociat Unu",
        "cnp": "1960101410019", "base": "1000", "tax": "100",
        "regime": 2 });
    let id = firm.made("/d205", paid.clone()).await;
    firm.post("/d205/xml", json!({ "year": 2025 })).await;
    firm.put(&format!("/d205/{id}"), paid).await;
    firm.delete(&format!("/d205/{id}")).await;

    let union = json!({ "name": "Lieferant GmbH", "country": "DE",
        "tax_code": "DE123456789" });
    let union = firm.made("/suppliers", union).await;
    let bought = json!({ "direction": "in", "type": "L", "number": "R1", "partner": union,
        "date": "2026-01-10" });
    let bought = firm.made("/documents", bought).await;
    let lines = format!("/documents/{bought}/lines");
    firm.post(&lines, service("628", "100")).await;
    firm.post("/documents/validation", json!({ "ids": [bought] }))
        .await;
    firm.get("/d390/2026-01/xml").await;
    firm.get("/d398/2026-01/xml").await;
    firm.get("/d300/2026-01/xml").await;
    firm.get("/d394/2026-01/xml").await;
    let mut contact = json!({ "contact_last": "Pop", "contact_first": "Ana",
        "contact_phone": "0264000000" });
    for version in [
        "country",
        "eu_country",
        "mode",
        "terms",
        "nature_a",
        "nature_b",
        "county",
        "locality",
        "unit",
    ] {
        contact[format!("{version}_version")] = json!("2026");
    }
    firm.put("/declarations/intrastat/-", contact).await;
    firm.get("/intrastat/2026-01/arrivals/xml?nil=true").await;

    firm.put(
        "/tax/settings",
        json!({ "regime": "profit", "micro_rate": 1 }),
    )
    .await;
    firm.put("/tax/nondeductible", json!({ "applied": false }))
        .await;
    let order = json!({ "kind": "OP", "number": "1", "details": "Impozit", "beneficiary": "Trezoreria",
        "beneficiary_iban": "RO49AAAA1B31007593840000", "payer_iban": "RO49AAAA1B31007593840000", "date": "2026-02-25",
        "source": "100", "month": "2026-01", "codes": "103", "amount": "100" });
    firm.put("/tax-orders", order).await;

    let change = json!({ "kind": "vat", "value": "quarterly", "effective": "2026-01-01" });
    let id = firm.made("/fiscal-changes", change.clone()).await;
    let at = format!("/fiscal-changes/{id}");
    firm.put(&at, change).await;
    let offered = firm.get(&format!("{at}/d700")).await;
    let asked = json!({ "change": id, "reason": offered["reasons"][0][0], "date": "2026-02-01",
        "turnover": 100_000 });
    firm.post(&format!("{at}/d700"), asked).await;
    firm.delete(&at).await;
    firm.end();
}

/// Books whose month of work is December, when the returns of the year are made.
#[tokio::test]
async fn the_returns_of_december() {
    let mut firm = Firm::starting("2026-12").await;
    signer(&mut firm).await;
    let mut income = entry("4111", "704", "100000");
    income["date"] = json!("2026-12-10");
    firm.post("/entries", income).await;
    firm.get("/tax/register?month=2026-12").await;
    firm.get("/tax?month=2026-12").await;
    firm.get("/d101?year=2026").await;
    let values = json!({ "year": 2026, "values": {} });
    firm.put("/d101", values).await;
    let formula = json!({ "key": "P1", "formula": "" });
    firm.put("/d101/formula", formula).await;
    firm.put("/d101/payer", json!({ "payer": 103 })).await;
    firm.post("/d101/xml", json!({ "year": 2026 })).await;

    firm.get("/d107?year=2026").await;
    let given = json!({ "name": "Asociația Exemplu", "tax_code": "1243", "address": "Str. 4",
        "amount": "100",
        "reported": "0", "deducted": "100" });
    firm.put("/d107", json!({ "year": 2026, "lines": [given] }))
        .await;
    firm.post("/d107/xml", json!({ "year": 2026 })).await;
    firm.get("/d177?year=2026").await;
    let wanted = json!({ "kind": 1, "tax_code": "1243", "name": "Asociația Exemplu",
        "contract": "1/2025", "iban": "RO49AAAA1B31007593840000", "amount": "50" });
    let request = json!({ "year": 2026, "previous": "0", "beneficiaries": [wanted] });
    firm.put("/d177", request).await;
    firm.post("/d177/xml", json!({ "year": 2026 })).await;
    firm.get("/tax/yearly?year=2026").await;
    let values = json!({ "year": 2026, "values": {} });
    firm.put("/tax/yearly", values).await;
    firm.post("/tax/yearly/refresh", json!({ "year": 2026 }))
        .await;
    firm.get("/tax/yearly/xml?year=2026").await;
    firm.end();
}

/// The reduced profit tax was only until 2025.
#[tokio::test]
async fn the_end_of_2025() {
    let mut firm = Firm::starting("2025-12").await;
    signer(&mut firm).await;
    let mut capital = entry("5121", "1012", "1000");
    capital["date"] = json!("2025-12-10");
    firm.post("/entries", capital).await;
    firm.get("/tax/bonus").await;
    firm.put("/tax/bonus", json!({ "previous": "0" })).await;
    let month = json!({ "month": "2025-12" });
    firm.post("/closing/vat", month.clone()).await;
    firm.post("/closing/result", month.clone()).await;
    firm.post("/closing/month", month).await;
    firm.get("/closed-month?month=2025-12").await;
    let mut general = firm.get("/statements/data").await;
    for (field, value) in [
        ("ownership", "35"),
        ("capacity", "11"),
        ("administrator", "Ana Pop"),
        ("prepared_by", "Ana Pop"),
    ] {
        general[field] = json!(value);
    }
    firm.put("/statements/data", general).await;
    firm.put("/declarations/statements/2025", json!({ "approved": "1" }))
        .await;
    firm.get("/statements/xml?end=2025-12-31&entity=micro")
        .await;
    firm.end();
}

/// A company that is not registered for VAT has a return of its own for it.
#[tokio::test]
async fn without_vat() {
    let mut firm = Firm::new().await;
    signer(&mut firm).await;
    let mut settings = firm.get("/state").await["settings"].clone();
    settings["vat"] = json!("none");
    firm.put("/settings", settings).await;
    let union = json!({ "name": "Lieferant GmbH", "country": "DE",
        "tax_code": "DE123456789" });
    let union = firm.made("/suppliers", union).await;
    let bought = json!({ "direction": "in", "type": "L", "number": "R1", "partner": union,
        "date": "2026-01-10" });
    let bought = firm.made("/documents", bought).await;
    let lines = format!("/documents/{bought}/lines");
    firm.post(&lines, service("628", "100")).await;
    firm.post("/documents/validation", json!({ "ids": [bought] }))
        .await;
    firm.get("/d301/2026-01").await;
    firm.get("/d301/2026-01/xml").await;
    firm.end();
}
