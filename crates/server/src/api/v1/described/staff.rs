//! Employees, payrolls, leaves, other incomes, cars and travel.

use serde_json::{Value, json};

use super::Firm;

pub(super) fn employee(name: &str, contract: u32) -> Value {
    json!({ "name": name, "first_name": "Ana", "cnp": "1960101410019", "hired": "2026-01-01",
        "contract_number": contract.to_string(), "contract_date": "2025-12-30", "salary": "5000.00",
        "daily_hours": 8, "leave_days": 20, "county": "CJ", "city": "Cluj-Napoca",
        "street": "Str. 4", "email": "ana@exemplu.ro" })
}

/// Books with one employee, number 1.
async fn employed() -> Firm {
    let mut firm = Firm::new().await;
    firm.post("/employees", employee("Popescu", 1)).await;
    firm
}

#[tokio::test]
async fn what_an_employee_has() {
    let mut firm = employed().await;
    let award = json!({ "name": "Primă" });
    let award = firm.made("/award-kinds", award).await;
    let given = json!({ "employee": 1, "month": "2026-01", "kind": award, "amount": "100" });
    let id = firm.made("/awards", given.clone()).await;
    firm.put(&format!("/awards/{id}"), given).await;
    firm.delete(&format!("/awards/{id}")).await;

    let held = json!({ "employee": 1, "name": "Poprire", "from": "2026-01-01", "percent": "10" });
    let id = firm.made("/retentions", held.clone()).await;
    firm.put(&format!("/retentions/{id}"), held).await;
    firm.delete(&format!("/retentions/{id}")).await;

    let leave = json!({ "employee": 1, "kind": "annual", "from": "2026-02-02",
        "to": "2026-02-06" });
    let id = firm.made("/leaves", leave.clone()).await;
    firm.put(&format!("/leaves/{id}"), leave).await;
    firm.get(&format!("/leaves/{id}/document?date=2026-02-01"))
        .await;
    firm.delete(&format!("/leaves/{id}")).await;
    let care = json!({ "employee": 1, "kind": "parental", "from": "2026-03-02",
        "to": "2026-03-03" });
    let id = firm.made("/leaves", care).await;
    firm.get(&format!("/leaves/{id}/declaration?date=2026-03-01"))
        .await;

    let sick = json!({ "employee": 1, "series": "AA", "number": "1", "code": "01",
        "diagnosis": "001", "place": 1, "granted": "2026-01-12", "from": "2026-01-12",
        "to": "2026-01-14", "base_days": 120, "base_income": "24000" });
    let id = firm.made("/sick-leaves", sick.clone()).await;
    firm.put(&format!("/sick-leaves/{id}"), sick).await;
    firm.get("/sick-codes?date=2026-01-12").await;
    firm.get(&format!("/sick-leaves/{id}/base")).await;
    firm.get("/sick-table?employee=1").await;
    firm.delete(&format!("/sick-leaves/{id}")).await;

    let bonus = json!({ "name": "Spor de vechime", "percent": "10" });
    let bonus = firm.made("/bonuses", bonus).await;
    let rule = json!({ "bonus": bonus, "on_salary": true, "on_worked": false });
    firm.put("/bonus-rules", rule).await;
    let assigned = json!([{ "employee": 1, "bonus": bonus, "from": "2026-01-01" }]);
    firm.put("/employees/1/bonuses", assigned).await;
    let setup = json!({ "employee": 1, "full_norm": 6 });
    firm.put("/employees/1/setup", setup).await;
    firm.get("/employees/1/evolution?date=2026-03-01").await;
    firm.post("/payrolls", json!({ "month": "2026-01" })).await;
    let raise = json!({ "since": "2026-02-01", "document": "AA 1",
        "lines": [{ "employee": 1, "salary": "5500" }] });
    firm.post("/salary-raise", raise).await;
    let history = firm.get("/employees/1/history").await;
    firm.delete(&format!("/salary-history/{}", history[0]["id"]))
        .await;

    let file = "nume;prenume;cnp;data_angajarii;nr_contract;salariu\n\
        Ionescu;Dan;2960101410011;01.01.2026;7;4500\n";
    firm.post("/employees/import", json!({ "content": file }))
        .await;
    let other = firm.made("/employees", employee("Vasile", 8)).await;
    firm.delete(&format!("/employees/{other}")).await;

    let wage = json!({ "month": "2026-07", "amount": "4325", "source": "HG 1" });
    firm.put("/minimum-wages", wage).await;
    firm.delete("/minimum-wages/2026-07").await;
    let wage = json!({ "month": "2026-01", "amount": "9192", "source": "Legea 1" });
    firm.put("/average-wages", wage).await;
    let day = json!({ "date": "2026-11-27", "name": "Zi liberă", "free": true });
    firm.put("/holidays", day).await;
    firm.delete("/holidays/2026-11-27").await;
    let percent = json!({ "code": "01", "since": "2026-01-01", "percent": 75 });
    firm.put("/sick-percents", percent).await;
    let templates = firm.get("/templates").await;
    let key = templates[0]["key"].as_str().unwrap_or_default();
    firm.get(&format!("/employees/1/document?key={key}&date=2026-03-01"))
        .await;
    firm.put("/employees/1/branch", json!({ "branch": null }))
        .await;
    let change = json!({ "employee": 1, "operation": "InregistrareSalariat", "effective": "2026-01-01",
        "recorded": "2025-12-30", "document_kind": "Decizie", "document_number": "1",
        "document_date": "2025-12-30" });
    let id = firm.made("/reges", change).await;
    firm.post("/reges/file", json!({ "ids": [id] })).await;
    let paper = format!("/reges/operations/{id}");
    firm.get(&format!("{paper}/document?date=2026-01-05")).await;
    firm.delete(&paper).await;
    // The register that Revisal wrote, with one employee and his contract.
    let register = r#"<?xml version="1.0" encoding="utf-8"?>
<XmlReport xmlns:i="http://www.w3.org/2001/XMLSchema-instance" xmlns="http://schemas.datacontract.org/2004/07/Revisal.Entities"><Header><ClientApplication>Revisal</ClientApplication><XmlVersion>2</XmlVersion></Header><Salariati><Salariat><Adresa>STR. EXEMPLULUI NR. 1</Adresa><Cnp>1900202400027</Cnp><CnpVechi i:nil="true" /><Contracte><Contract><Cor><Cod>251401</Cod><Versiune>9</Versiune></Cor><DataConsemnare>2020-01-30T00:00:00</DataConsemnare><DataContract>2020-01-30T00:00:00</DataContract><DataInceputContract>2020-02-03T00:00:00</DataInceputContract><DataSfarsitContract i:nil="true" /><NumarContract>77</NumarContract><Radiat>false</Radiat><Salariu>4050</Salariu><StareCurenta i:type="ContractStareActiv" /><TimpMunca><Durata i:nil="true" /><IntervalTimp i:nil="true" /><Norma>NormaIntreaga840</Norma><Repartizare>OreDeZi</Repartizare></TimpMunca><TipContract>ContractIndividualMunca</TipContract><TipDurata>Nedeterminata</TipDurata><TipNorma>NormaIntreaga</TipNorma></Contract></Contracte><Localitate><CodSiruta>1160</CodSiruta></Localitate><Nationalitate><Nume>România</Nume></Nationalitate><Nume>Exemplu</Nume><Prenume>Dan</Prenume><TaraDomiciliu><Nume>România</Nume></TaraDomiciliu><TipActIdentitate>CarteIdentitate</TipActIdentitate></Salariat></Salariati></XmlReport>"#;
    firm.post("/reges/import", json!({ "files": [register] }))
        .await;
    firm.end();
}

#[tokio::test]
async fn a_payroll() {
    let mut firm = employed().await;
    let hours = json!({ "name": "Ore de noapte", "percent": "25" });
    let hours = firm.made("/hour-kinds", hours).await;
    let award = firm.made("/award-kinds", json!({ "name": "Primă" })).await;
    firm.post("/payrolls", json!({ "month": "2026-01" })).await;
    let line = "/payrolls/1/lines/1";
    firm.put(line, json!({ "night_hours": 2, "vouchers": "100" }))
        .await;
    let extra = json!([{ "kind": hours, "hours": 4 }]);
    firm.put(&format!("{line}/hours"), extra).await;
    let extra = json!([{ "kind": award, "amount": "100" }]);
    firm.put(&format!("{line}/awards"), extra).await;
    firm.get(&format!("{line}/awards")).await;
    let tickets = json!([{ "count": 20, "unit": "30" }]);
    firm.put(&format!("{line}/tickets"), tickets).await;
    firm.put(&format!("{line}/override"), json!({ "norm": 8 }))
        .await;
    firm.post(
        &format!("{line}/item-value"),
        json!({ "item": 0, "percent": "10" }),
    )
    .await;
    let row = json!({ "code": "9", "name": "Zilier", "first_name": "Ion", "norm": 8,
        "days": vec![""; 31] });
    let row_id = firm.made("/payrolls/1/timesheet", row.clone()).await;
    let at = format!("/payrolls/1/timesheet/{row_id}");
    firm.put(&at, row).await;
    firm.delete(&at).await;
    firm.post("/payrolls/1/timesheet-refresh", json!({})).await;
    firm.put("/payrolls/1/d112-screen", json!({ "values": {} }))
        .await;
    firm.delete("/payrolls/1/d112-screen").await;
    let paid = json!({ "payment_date": "2026-02-10" });
    firm.put("/payrolls/1", paid).await;
    firm.post("/payrolls/1/validation", json!({})).await;
    firm.post("/payrolls/1/devalidation", json!({})).await;
    firm.post("/payrolls/1/validation", json!({})).await;
    let path = "/payment-orders?source=112&month=2026-01&date=2026-02-10";
    let due = firm.get(path).await;
    let chosen = json!({ "source": "112", "month": "2026-01", "date": "2026-02-10",
        "lines": [{ "code": due[0]["lines"][0]["code"], "amount": "10" }] });
    firm.post("/payment-orders/chosen", chosen).await;
    let second = firm.made("/payrolls", json!({ "month": "2026-02" })).await;
    firm.post(&format!("/payrolls/{second}/ticket-copy"), json!({}))
        .await;
    firm.delete(&format!("/payrolls/{second}")).await;

    firm.put("/reges/records/1", json!({ "employee": 1 })).await;
    firm.get("/payrolls/1/timesheet").await;
    let due = firm.get("/payrolls/1/payment").await;
    let lines: Vec<Value> = (due["lines"].as_array().into_iter().flatten())
        .map(|l| json!({ "account": l["account"], "treasury": "5311", "amount": l["balance"] }))
        .collect();
    let paid = json!({ "date": "2026-02-10", "lines": lines });
    firm.post("/payrolls/1/payment", paid).await;
    // The payslip is made as a letter to send; nothing goes out from the program.
    firm.post(&format!("{line}/mail"), json!({})).await;
    firm.post("/payrolls/1/mails", json!({})).await;
    firm.end();
}

#[tokio::test]
async fn other_incomes_cars_and_travel() {
    let mut firm = employed().await;
    let mut tenant = employee("Marin", 2);
    tenant["contract"] = json!("lease");
    let tenant = firm.made("/employees", tenant).await;
    let record = json!({ "employee": tenant, "date": "2026-01-20", "gross": "1000" });
    let id = firm.made("/income-records", record.clone()).await;
    firm.put(&format!("/income-records/{id}"), record.clone())
        .await;
    firm.delete(&format!("/income-records/{id}")).await;
    firm.post("/income-records", record).await;
    let accounts = json!({ "expense": "612", "payable": "462", "tax": "446", "cas": "4315",
        "cass": "4316" });
    firm.put("/income-accounts/lease", accounts).await;
    let month = json!({ "month": "2026-01" });
    let id = firm.made("/income-payrolls", month.clone()).await;
    let at = format!("/income-payrolls/{id}");
    firm.post(&format!("{at}/refresh"), json!({})).await;
    firm.post(&format!("{at}/validation"), json!({})).await;
    firm.post(&format!("{at}/devalidation"), json!({})).await;
    firm.delete(&at).await;
    let id = firm.made("/income-payrolls", month).await;
    let at = format!("/income-payrolls/{id}");
    firm.get(&at).await;
    firm.post(&format!("{at}/validation"), json!({})).await;
    let due = firm.get(&format!("{at}/payment")).await;
    let lines: Vec<Value> = (due["lines"].as_array().into_iter().flatten())
        .map(|l| json!({ "account": l["account"], "treasury": "5311", "amount": l["balance"] }))
        .collect();
    let paid = json!({ "date": "2026-02-10", "lines": lines });
    firm.post(&format!("{at}/payment"), paid).await;

    let car = json!({ "registration": "CJ01ABC", "model": "Dacia", "fuel": "benzină",
        "consumption": "6.5" });
    let id = firm.made("/vehicles", car.clone()).await;
    let paper = json!({ "vehicle": id, "kind": "insurance", "number": "R1",
        "valid_from": "2026-01-01", "valid_until": "2026-12-31", "cost": "500" });
    firm.post("/vehicle-papers", paper.clone()).await;
    let papers = firm.get(&format!("/vehicles/{id}/papers")).await;
    let paper_id = papers[0]["id"].clone();
    firm.put(&format!("/vehicle-papers/{paper_id}"), paper)
        .await;
    firm.delete(&format!("/vehicle-papers/{paper_id}")).await;
    firm.put(&format!("/vehicles/{id}"), car.clone()).await;
    let legs = json!([{ "origin": "Cluj-Napoca", "target": "Turda", "km": 30 }]);
    let road = json!({ "vehicle": id, "number": "1", "date": "2026-01-15", "driver": "Ana",
        "purpose": "Marfă", "odometer_start": 100, "odometer_end": 130, "legs": legs });
    firm.post("/trips", road).await;
    let span = "from=2026-01-01&to=2026-12-31";
    let roads = firm.get(&format!("/vehicles/{id}/trips?{span}")).await;
    firm.delete(&format!("/trips/{}", roads[0]["id"])).await;
    let mut spare = car;
    spare["registration"] = json!("CJ02ABC");
    let spare = firm.made("/vehicles", spare).await;
    firm.delete(&format!("/vehicles/{spare}")).await;

    let travel = json!({ "employee": 1, "country": "România",
        "departure": "2026-01-12T07:00", "arrival": "2026-01-14T19:00", "purpose": "Târg",
        "destination": "Iași" });
    let id = firm.made("/per-diem", travel.clone()).await;
    let at = format!("/per-diem/{id}");
    firm.put(&at, travel.clone()).await;
    firm.get(&format!("{at}/travel")).await;
    let paid = json!({ "date": "2026-01-20", "account": "5311" });
    firm.post(&format!("{at}/payment"), paid).await;
    let asked = json!({ "employee": 1, "country": "România",
        "departure": "2026-01-12T07:00", "arrival": "2026-01-14T19:00" });
    firm.post("/per-diem/amounts", asked).await;
    let mut long = travel.clone();
    long["granted"] = json!("500");
    long["paid_on"] = json!("2026-01-20");
    firm.post("/payrolls", json!({ "month": "2026-01" })).await;
    let id = firm.made("/per-diem", long).await;
    firm.post(&format!("/per-diem/{id}/payroll"), json!({}))
        .await;
    let id = firm.made("/per-diem", travel).await;
    firm.delete(&format!("/per-diem/{id}")).await;

    let norm = json!({ "name": "Montaj", "unit": "BUC", "minutes": 30, "price": "10" });
    let norm = firm.made("/norms", norm).await;
    let work = json!({ "date": "2026-01-15", "employee": 1, "norm": norm, "quantity": "4" });
    let id = firm.made("/work-records", work.clone()).await;
    firm.put(&format!("/work-records/{id}"), work).await;
    firm.delete(&format!("/work-records/{id}")).await;

    let owner = json!({ "name": "Asociat", "first_name": "Unu", "tax_code": "1960101410019",
        "share": "100", "shares": 10 });
    let id = firm.made("/shareholders", owner.clone()).await;
    firm.put(&format!("/shareholders/{id}"), owner).await;
    let dividend = json!({ "number": "1", "date": "2026-01-20", "year": 2025, "total": "1000" });
    firm.post("/dividends/split", dividend.clone()).await;
    let supplier = format!("/shareholders/{id}/supplier");
    firm.post(&supplier, Value::Null).await;
    firm.get(&supplier).await;
    let id = firm.made("/dividends", dividend).await;
    firm.delete(&format!("/dividends/{id}")).await;
    firm.end();
}
