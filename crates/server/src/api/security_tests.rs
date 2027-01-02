//! Sessions, rights and requests from elsewhere, against the real router.
#![allow(clippy::unwrap_used)]

mod rules;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use libreconta_core::company::Companies;
use serde_json::{Value, json};
use tower::ServiceExt;

use super::access::Auth;
use crate::net::doors::Peer;
use crate::net::{Door, Network};

const HOST: &str = "127.0.0.1:7340";
const PASSWORD: &str = "parola-de-test";

/// Every route of one company, with a query or body that says which screen it is about.
const COMPANY_ROUTES: &[(&str, &str, &str)] = &[
    ("GET", "/changes", ""),
    ("POST", "/efactura/documents/1/folder", "{}"),
    ("POST", "/efactura/received/1/folder", "{}"),
    ("GET", "/print/invoice/1", ""),
    ("GET", "/print/cash/1", ""),
    ("POST", "/treasury/lines/1/payment-file", "{}"),
    (
        "GET",
        "/print/statement/in?kind=unpaid&from=2026-01-01&to=2026-01-31",
        "",
    ),
    ("POST", "/mail-drafts/out", r#"{"drafts":[]}"#),
    ("GET", "/mail", ""),
    ("POST", "/mail/report", "{}"),
    ("POST", "/documents/1/mail", "{}"),
    ("POST", "/mail/statements/out", "{}"),
    ("POST", "/payrolls/1/lines/1/send", "{}"),
    ("GET", "/mail/jobs/1", ""),
    ("DELETE", "/mail/jobs/1", ""),
    ("GET", "/orders/1/xml", ""),
    ("POST", "/bank-import", r#"{"account":"5121","lines":[]}"#),
    ("POST", "/bank-import/preview?account=5121&file=x.csv", ""),
    ("GET", "/documents/1/extra", ""),
    ("PUT", "/documents/1/extra", "{}"),
    ("POST", "/documents/1/mark", r#"{"mark":"mailed"}"#),
    ("GET", "/document-marks?direction=out", ""),
    ("GET", "/line-names?direction=in", ""),
    ("GET", "/documents/1/storno-targets", ""),
    ("PUT", "/documents/1/storno-links", "[]"),
    ("POST", "/documents/1/currency-payment", "{}"),
    ("PUT", "/documents/1/unpaid", r#"{"unpaid":"0"}"#),
    ("GET", "/documents/1/free-consumption", ""),
    ("POST", "/documents/1/free-consumption", "{}"),
    ("DELETE", "/payment-links/entry/1", ""),
    ("POST", "/documents/1/line-import?file=x.csv", ""),
    ("POST", "/order-files", ""),
    ("POST", "/z-files", ""),
    ("GET", "/state", ""),
    ("PUT", "/settings", "{}"),
    ("GET", "/accounts", ""),
    ("POST", "/accounts", "{}"),
    ("POST", "/accounts/chart", "{}"),
    ("GET", "/opening-currencies", ""),
    ("GET", "/opening-currency?currency=EUR", ""),
    ("PUT", "/opening-currency", "{}"),
    ("GET", "/entry-marks?from=2026-01-01&to=2026-01-31", ""),
    ("PUT", "/accounts", "{}"),
    ("DELETE", "/accounts/5121", ""),
    ("GET", "/opening", ""),
    ("PUT", "/opening", "{}"),
    ("POST", "/opening/validation", "{}"),
    ("DELETE", "/opening/validation", ""),
    ("GET", "/opening/entries", ""),
    ("GET", "/entries?from=2026-01-01&to=2026-01-31", ""),
    ("POST", "/entries", "{}"),
    ("PUT", "/entries/1", "{}"),
    ("DELETE", "/entries/1", ""),
    ("POST", "/compounds", "{}"),
    ("GET", "/trial-balance?from=2026-01-01&to=2026-01-31", ""),
    ("GET", "/book-currencies", ""),
    (
        "GET",
        "/currency-sheet?account=5124&from=2026-01-01&to=2026-01-31",
        "",
    ),
    ("POST", "/entries/1/currency", "{}"),
    ("GET", "/account-note?account=401", ""),
    (
        "GET",
        "/account-sheet?from=2026-01-01&to=2026-01-31&account=401",
        "",
    ),
    ("GET", "/journal?from=2026-01-01&to=2026-01-31", ""),
    ("GET", "/general-ledger?from=2026-01-01&to=2026-01-31", ""),
    ("GET", "/inventory?year=2026", ""),
    ("PUT", "/inventory", "{}"),
    ("GET", "/closing/vat", ""),
    ("POST", "/closing/vat", "{}"),
    ("DELETE", "/closing/vat", ""),
    ("GET", "/closing-turnover", ""),
    ("GET", "/closing/discharge/calculation", ""),
    ("GET", "/documents?direction=in", ""),
    ("POST", "/documents", r#"{"direction":"in"}"#),
    ("POST", "/documents/validation", r#"{"ids":[1]}"#),
    ("GET", "/documents/1", ""),
    ("PUT", "/documents/1", r#"{"direction":"in"}"#),
    ("DELETE", "/documents/1", ""),
    ("POST", "/documents/1/lines", "{}"),
    ("PUT", "/documents/1/lines/1", "{}"),
    ("DELETE", "/documents/1/lines/1", ""),
    ("POST", "/documents/1/devalidation", "{}"),
    ("GET", "/documents/1/entries", ""),
    ("POST", "/documents/1/storno", "{}"),
    ("GET", "/documents/1/payment", ""),
    ("POST", "/documents/1/payment", "{}"),
    ("POST", "/documents/1/settlement", "[]"),
    ("GET", "/open-documents?direction=in&partner=1", ""),
    ("GET", "/line-amounts?quantity=1&price=1&rate=0", ""),
    ("GET", "/units", ""),
    (
        "GET",
        "/treasury?account=5311&from=2026-01-01&to=2026-01-31",
        "",
    ),
    ("POST", "/treasury/lines", r#"{"account":"5311"}"#),
    ("POST", "/treasury/day/delete", r#"{"account":"5311"}"#),
    ("POST", "/treasury/day/move", r#"{"account":"5311"}"#),
    ("GET", "/treasury/lines/1", ""),
    ("PUT", "/treasury/lines/1", r#"{"account":"5311"}"#),
    ("DELETE", "/treasury/lines/1", ""),
    ("GET", "/vat-journal/in?from=2026-01-01&to=2026-01-31", ""),
    ("GET", "/vat-return?from=2026-01-01&to=2026-01-31", ""),
    ("GET", "/statements/in?date=2026-01-31", ""),
    ("GET", "/agents", ""),
    ("POST", "/agents", "{}"),
    ("PUT", "/agents/1", "{}"),
    ("DELETE", "/agents/1", ""),
    ("GET", "/warehouses", ""),
    ("POST", "/warehouses", "{}"),
    ("PUT", "/warehouses/1", "{}"),
    ("DELETE", "/warehouses/1", ""),
    ("GET", "/items", ""),
    ("POST", "/items", "{}"),
    ("PUT", "/items/1", "{}"),
    ("DELETE", "/items/1", ""),
    ("GET", "/item-types", ""),
    ("POST", "/item-types", "{}"),
    ("PUT", "/item-types/01", "{}"),
    ("DELETE", "/item-types/01", ""),
    ("GET", "/suppliers", ""),
    ("POST", "/suppliers", "{}"),
    ("PUT", "/suppliers/1", "{}"),
    ("DELETE", "/suppliers/1", ""),
    ("GET", "/customers", ""),
    ("POST", "/customers", "{}"),
    ("PUT", "/customers/1", "{}"),
    ("DELETE", "/customers/1", ""),
    ("GET", "/groups/items", ""),
    ("POST", "/groups/items", "{}"),
    ("PUT", "/groups/items/1", "{}"),
    ("DELETE", "/groups/items/1", ""),
    ("GET", "/next-code/items", ""),
    ("GET", "/barcode?code=1", ""),
    ("GET", "/item-price?vat=0", ""),
    (
        "GET",
        "/stock-documents?kind=consumption&from=2026-01-01&to=2026-01-31",
        "",
    ),
    ("POST", "/stock-documents", r#"{"kind":"consumption"}"#),
    ("GET", "/stock-documents/1", ""),
    ("PUT", "/stock-documents/1", r#"{"kind":"consumption"}"#),
    ("DELETE", "/stock-documents/1", ""),
    ("POST", "/stock-documents/1/lines", "{}"),
    ("PUT", "/stock-documents/1/lines/1", "{}"),
    ("DELETE", "/stock-documents/1/lines/1", ""),
    ("POST", "/stock-documents/1/validation", "{}"),
    ("POST", "/stock-documents/1/devalidation", "{}"),
    ("GET", "/stock-documents/1/entries", ""),
    ("POST", "/stock-documents/1/fill", "{}"),
    ("POST", "/stock-adjustments", r#"{"date":"2026-01-31"}"#),
    ("GET", "/items/1/recipe", ""),
    ("PUT", "/items/1/recipe", "[]"),
    ("GET", "/stock/current", ""),
    ("GET", "/stock/status?from=2026-01-01&to=2026-01-31", ""),
    (
        "GET",
        "/stock/card?from=2026-01-01&to=2026-01-31&item=1",
        "",
    ),
    (
        "GET",
        "/stock/management?from=2026-01-01&to=2026-01-31&warehouse=1",
        "",
    ),
    (
        "GET",
        "/stock/reports/sales?from=2026-01-01&to=2026-01-31",
        "",
    ),
    ("GET", "/bonuses", ""),
    ("POST", "/bonuses", "{}"),
    ("PUT", "/bonuses/1", "{}"),
    ("DELETE", "/bonuses/1", ""),
    ("GET", "/leaves", ""),
    ("POST", "/leaves", "{}"),
    ("PUT", "/leaves/1", "{}"),
    ("DELETE", "/leaves/1", ""),
    ("GET", "/retentions", ""),
    ("POST", "/retentions", "{}"),
    ("PUT", "/retentions/1", "{}"),
    ("DELETE", "/retentions/1", ""),
    ("GET", "/employees", ""),
    ("POST", "/employees", "{}"),
    ("PUT", "/employees/1", "{}"),
    ("DELETE", "/employees/1", ""),
    ("GET", "/employees/1/months?from=2026-01&to=2026-02", ""),
    ("GET", "/leave-status?year=2026", ""),
    ("GET", "/payroll-settings", ""),
    ("PUT", "/payroll-settings", "{}"),
    ("GET", "/minimum-wages", ""),
    ("PUT", "/minimum-wages", "{}"),
    ("DELETE", "/minimum-wages/2026-07", ""),
    ("GET", "/holidays?year=2026", ""),
    ("PUT", "/holidays", "{}"),
    ("DELETE", "/holidays/2026-01-01", ""),
    ("POST", "/payroll-simulation", "{}"),
    ("GET", "/payrolls", ""),
    ("POST", "/payrolls", "{}"),
    ("GET", "/payrolls/1", ""),
    ("PUT", "/payrolls/1", "{}"),
    ("DELETE", "/payrolls/1", ""),
    ("POST", "/payrolls/1/refresh", "{}"),
    ("PUT", "/payrolls/1/lines/1", "{}"),
    ("POST", "/payrolls/1/validation", "{}"),
    ("POST", "/payrolls/1/devalidation", "{}"),
    ("GET", "/payrolls/1/entries", ""),
    ("GET", "/payrolls/1/payment", ""),
    ("POST", "/payrolls/1/payment", "{}"),
    ("GET", "/payrolls/1/d112", ""),
    ("GET", "/assets", ""),
    ("POST", "/assets", "{}"),
    ("GET", "/asset-number?date=2026-01-31", ""),
    ("PUT", "/assets/1", "{}"),
    ("DELETE", "/assets/1", ""),
    ("GET", "/assets/1/events", ""),
    ("POST", "/assets/1/events", "{}"),
    ("DELETE", "/assets/1/events/1", ""),
    ("POST", "/assets/1/events/1/validation", ""),
    ("DELETE", "/assets/1/events/1/validation", ""),
    ("GET", "/assets/1/plan", ""),
    ("GET", "/depreciation-plan", ""),
    ("GET", "/asset-register?date=2026-01-31", ""),
    ("GET", "/company-options", ""),
    ("PUT", "/company-options", "{}"),
    ("PUT", "/auto-accounts", "{}"),
    ("GET", "/items/1/extras", ""),
    ("PUT", "/items/1/extras", "{}"),
    ("GET", "/items/1/offer", ""),
    ("POST", "/items/vat", r#"{"to":"11"}"#),
    ("GET", "/number-ranges", ""),
    ("POST", "/number-ranges", "{}"),
    ("PUT", "/number-ranges/1", "{}"),
    ("DELETE", "/number-ranges/1", ""),
    ("POST", "/number-ranges/generate", r#"{"year":2026}"#),
    ("GET", "/number-kinds", ""),
    ("PUT", "/number-kinds", "{}"),
    ("GET", "/imports", ""),
    ("POST", "/imports?kind=suppliers&file=a.csv", "{}"),
    ("POST", "/imports/preview?kind=suppliers&file=a.csv", "{}"),
    ("POST", "/imports/columns?kind=suppliers&file=a.csv", "{}"),
    ("DELETE", "/imports/1", ""),
    ("POST", "/imports/1/validation", "{}"),
    ("GET", "/exports/suppliers", ""),
    (
        "POST",
        "/opening/partner-balances",
        r#"{"month":"2026-01"}"#,
    ),
    (
        "POST",
        "/opening/take-over",
        r#"{"source":"0001","month":"2027-01"}"#,
    ),
    ("GET", "/reminders", ""),
    ("POST", "/reminders", "{}"),
    ("PUT", "/reminders/1", "{}"),
    ("DELETE", "/reminders/1", ""),
    ("GET", "/alerts", ""),
    ("GET", "/alert-settings", ""),
    ("PUT", "/alert-settings", "{}"),
    ("PUT", "/alerts/1/done", "{}"),
    ("GET", "/branches", ""),
    ("POST", "/branches", "{}"),
    ("PUT", "/branches/1", "{}"),
    ("DELETE", "/branches/1", ""),
    ("GET", "/employee-branches", ""),
    ("PUT", "/employees/1/branch", "{}"),
    ("GET", "/asset-classes", ""),
    ("PUT", "/asset-classes", "{}"),
    ("GET", "/asset-classes/2.1.", ""),
    ("DELETE", "/asset-classes/2.1.", ""),
    ("GET", "/employee-names", ""),
    ("POST", "/payrolls/1/card", "{}"),
    ("GET", "/awards", ""),
    ("POST", "/awards", "{}"),
    ("PUT", "/awards/1", "{}"),
    ("DELETE", "/awards/1", ""),
    ("GET", "/award-kinds", ""),
    ("POST", "/award-kinds", "{}"),
    ("PUT", "/award-kinds/1", "{}"),
    ("DELETE", "/award-kinds/1", ""),
    ("GET", "/work-points", ""),
    ("POST", "/work-points", "{}"),
    ("PUT", "/work-points/1", "{}"),
    ("DELETE", "/work-points/1", ""),
    ("GET", "/employees/1/detail", ""),
    ("PUT", "/employees/1/detail", "{}"),
    ("GET", "/employees/1/history", ""),
    ("GET", "/employees/1/document?key=x&date=2026-01-31", ""),
    ("GET", "/seniority?date=2026-01-31", ""),
    ("DELETE", "/salary-history/1", ""),
    ("GET", "/templates", ""),
    ("PUT", "/templates/x", "{}"),
    ("GET", "/salary-raise?since=2026-03-01&by=minimum", ""),
    ("POST", "/salary-raise", "{}"),
    ("POST", "/employees/import", "{}"),
    ("POST", "/assets/import", "{}"),
    ("POST", "/assets/import-xls", ""),
    ("GET", "/occupations?q=a", ""),
    ("GET", "/income-register", ""),
    ("GET", "/income-records", ""),
    ("POST", "/income-records", "{}"),
    ("PUT", "/income-records/1", "{}"),
    ("DELETE", "/income-records/1", ""),
    ("GET", "/income-payrolls", ""),
    ("POST", "/income-payrolls", "{}"),
    ("GET", "/income-payrolls/1", ""),
    ("DELETE", "/income-payrolls/1", ""),
    ("POST", "/income-payrolls/1/refresh", "{}"),
    ("POST", "/income-payrolls/1/validation", "{}"),
    ("POST", "/income-payrolls/1/devalidation", "{}"),
    ("GET", "/income-payrolls/1/entries", ""),
    ("GET", "/income-payrolls/1/payment", ""),
    ("POST", "/income-payrolls/1/payment", "{}"),
    ("GET", "/income-accounts/lease", ""),
    ("PUT", "/income-accounts/lease", "{}"),
    ("GET", "/d205?year=2026", ""),
    ("POST", "/d205", "{}"),
    ("POST", "/d205/refresh", "{}"),
    ("POST", "/d205/xml", "{}"),
    ("PUT", "/d205/1", "{}"),
    ("DELETE", "/d205/1", ""),
    ("GET", "/d101", ""),
    ("PUT", "/d101/formula", "{}"),
    ("POST", "/d101/formulas/reset", "{}"),
    ("PUT", "/d101/payer", "{}"),
    ("PUT", "/d101", "{}"),
    ("POST", "/d101/xml", "{}"),
    ("POST", "/d710/xml", "{}"),
    ("GET", "/treasury-accounts", ""),
    ("PUT", "/treasury-accounts", "{}"),
    ("GET", "/payment-orders?form=100&month=2026-01", ""),
    ("POST", "/payment-orders/xml", "{}"),
    ("GET", "/reges", ""),
    ("POST", "/reges", "{}"),
    ("DELETE", "/reges/operations/1", ""),
    ("GET", "/reges/records/1", ""),
    ("PUT", "/reges/records/1", "{}"),
    ("POST", "/reges/file", "{}"),
    ("POST", "/reges/send", "{}"),
    ("POST", "/reges/messages", "{}"),
    ("POST", "/reges/suspensions", "{}"),
    ("GET", "/asset-purchases", ""),
    ("GET", "/counties", ""),
    ("GET", "/localities?county=CJ", ""),
    ("GET", "/nationalities", ""),
    ("GET", "/reges/lists", ""),
    ("GET", "/employees/1/setup", ""),
    ("PUT", "/employees/1/setup", "{}"),
    ("PUT", "/employees/1/bonuses", "[]"),
    ("GET", "/employee-bonuses", ""),
    ("GET", "/employees/1/evolution?date=2026-03-01", ""),
    ("GET", "/bonus-types", ""),
    ("GET", "/bonus-rules", ""),
    ("PUT", "/bonus-rules", "{}"),
    ("GET", "/hour-kinds", ""),
    ("POST", "/hour-kinds", "{}"),
    ("PUT", "/hour-kinds/1", "{}"),
    ("DELETE", "/hour-kinds/1", ""),
    ("GET", "/average-wages", ""),
    ("PUT", "/average-wages", "{}"),
    ("GET", "/sick-percents", ""),
    ("PUT", "/sick-percents", "{}"),
    ("GET", "/payroll-options", ""),
    ("PUT", "/payroll-options", "{}"),
    ("GET", "/deduction-table?month=2026-03", ""),
    ("GET", "/sick-base?employee=1&from=2026-03-01", ""),
    ("GET", "/sick-table?employee=1", ""),
    ("GET", "/leave-days", ""),
    ("GET", "/leaves/1/document?date=2026-03-01", ""),
    ("GET", "/tax-redirects", ""),
    ("PUT", "/tax-redirects", "{}"),
    ("GET", "/payrolls/1/lines/1/hours", ""),
    ("PUT", "/payrolls/1/lines/1/hours", "[]"),
    ("GET", "/payrolls/1/lines/1/awards", ""),
    ("PUT", "/payrolls/1/lines/1/awards", "[]"),
    ("GET", "/payrolls/1/lines/1/tickets", ""),
    ("PUT", "/payrolls/1/lines/1/tickets", "[]"),
    ("POST", "/payrolls/1/lines/1/mail", "{}"),
    ("GET", "/payrolls/1/tickets", ""),
    ("POST", "/payrolls/1/ticket-copy", "{}"),
    ("GET", "/payrolls/1/parts", ""),
    ("GET", "/reges/connection", ""),
    ("PUT", "/reges/connection", "{}"),
    ("DELETE", "/reges/connection", ""),
    ("GET", "/reges/log", ""),
    ("GET", "/reges/operations/1/document?date=2026-03-01", ""),
    ("POST", "/reges/import", "{\"files\":[]}"),
    ("POST", "/reges/push", "{}"),
    ("POST", "/reges/messages/all", "{}"),
    ("GET", "/declarant", ""),
    ("PUT", "/declarant", "{}"),
    ("GET", "/declarations/300/2026-01", ""),
    ("PUT", "/declarations/300/2026-01", "{}"),
    ("GET", "/fiscal-codes", ""),
    (
        "POST",
        "/declaration-check",
        r#"{"name":"d300.xml","xml":""}"#,
    ),
    (
        "POST",
        "/declaration-sign",
        r#"{"name":"d300.xml","xml":""}"#,
    ),
    ("GET", "/statements/xml?end=2025-12-31", ""),
    (
        "GET",
        "/efactura/documents?from=2026-01-01&to=2026-01-31",
        "",
    ),
    ("GET", "/efactura/documents/1", ""),
    ("PUT", "/efactura/documents/1/extra", "{}"),
    ("POST", "/efactura/generation", "{}"),
    ("GET", "/efactura/files", ""),
    ("GET", "/efactura/files/1", ""),
    ("PUT", "/efactura/files/1", "{}"),
    ("POST", "/efactura/refresh", "{}"),
    ("GET", "/efactura/received", ""),
    ("POST", "/efactura/received", "{}"),
    ("GET", "/efactura/received/1", ""),
    ("PUT", "/efactura/received/1", "{}"),
    ("GET", "/efactura/received/1/original", ""),
    ("POST", "/efactura/received/1/import", "{}"),
    ("GET", "/filings", ""),
    ("POST", "/filings/scan", "{}"),
    ("GET", "/filings/certificates", ""),
    ("POST", "/filings/messages", "{}"),
    ("POST", "/filings/messages/1", "{}"),
    ("PUT", "/filings/1", "{}"),
    ("POST", "/filings/1/check", "{}"),
    ("POST", "/filings/1/sign", "{}"),
    ("POST", "/filings/1/window", "{}"),
    ("POST", "/filings/1/send", "{}"),
    ("POST", "/filings/1/state", "{}"),
    ("GET", "/filings/1/receipt", ""),
    ("GET", "/filings/1/file/pdf", ""),
    ("POST", "/filings/1/show", "{}"),
    ("GET", "/spv/status", ""),
    ("GET", "/efactura/settings", ""),
    ("PUT", "/efactura/settings", "{}"),
    ("POST", "/efactura/send", "{}"),
    ("GET", "/efactura/messages", ""),
    ("PUT", "/efactura/messages/1", "{}"),
    ("GET", "/efactura/messages/1/file", ""),
    ("GET", "/efactura/history/1", ""),
    ("GET", "/efactura/documents/1/attachments", ""),
    ("POST", "/efactura/documents/1/attachments?name=a.pdf", "{}"),
    ("DELETE", "/efactura/documents/1/attachments/1", ""),
    ("GET", "/efactura/documents/1/pdf", ""),
    ("POST", "/efactura/received/accept", "{}"),
    ("GET", "/efactura/issued", ""),
    ("POST", "/efactura/issued?name=a.xml", "{}"),
    ("POST", "/efactura/issued/accept", "{}"),
    ("POST", "/efactura/received/1/link", "{}"),
    ("POST", "/efactura/received/1/message", "{}"),
    ("GET", "/efactura/received/1/pdf", ""),
    ("GET", "/efactura/received/1/attachments/0", ""),
    ("GET", "/efactura/links", ""),
    ("DELETE", "/efactura/links?partner=1&key=a", ""),
    ("GET", "/efactura/partners/1", ""),
    ("PUT", "/efactura/partners/1", "{}"),
    ("GET", "/places", ""),
    ("PUT", "/places", "{}"),
    ("DELETE", "/places/1", ""),
    ("POST", "/partner-verification/customers/1", "{}"),
    ("GET", "/partner-checks/customers", ""),
    ("POST", "/partner-checks/customers", r#"{"after":0}"#),
    ("POST", "/partner-lookup", r#"{"tax_code":"1243"}"#),
    ("GET", "/partner-warning?partner=1", ""),
    ("GET", "/rates/source", ""),
    ("GET", "/vies", ""),
    ("POST", "/vies/check", "{}"),
    ("GET", "/online/services", ""),
    ("POST", "/online/stock", r#"{"service":"woocommerce"}"#),
    (
        "POST",
        "/online/orders",
        r#"{"service":"woocommerce","from":"2026-01-01","to":"2026-01-31"}"#,
    ),
    (
        "POST",
        "/online/statement",
        r#"{"account":"5121","from":"2026-01-01","to":"2026-01-31"}"#,
    ),
    ("GET", "/documents/1/payment-link", ""),
    (
        "POST",
        "/documents/1/payment-link",
        r#"{"service":"euplatesc"}"#,
    ),
    ("DELETE", "/documents/1/payment-link", ""),
    ("GET", "/transports/messages?days=5", ""),
    ("POST", "/transports/1/send", "{}"),
    ("POST", "/transports/1/check", "{}"),
    ("POST", "/transports/1/correction", "{}"),
    ("POST", "/transports/1/deletion", "{}"),
    ("POST", "/transports/1/vehicle", "{}"),
    ("GET", "/d300/2026-01", ""),
    ("POST", "/d300/2026-01/saved", "{}"),
    ("DELETE", "/d300/2026-01/saved", ""),
    ("GET", "/d300/2026-01/xml", ""),
    ("POST", "/d300/2026-01/form", "{}"),
    ("POST", "/d301/2026-01/form", r#"{}"#),
    ("POST", "/d394/2026-01/form", r#"{}"#),
    ("POST", "/d398/2026-01/form", r#"{}"#),
    ("POST", "/payrolls/1/declaration/form", r#"{}"#),
    ("POST", "/d100/form", r#"{"month":"2026-01","rows":[]}"#),
    ("POST", "/d101/form", r#"{}"#),
    ("POST", "/d710/form", r#"{"month":"2026-01","rows":[]}"#),
    ("POST", "/d205/form", r#"{"year":2026}"#),
    ("POST", "/d107/form", r#"{}"#),
    ("POST", "/d177/form", r#"{}"#),
    ("POST", "/tax/yearly/form", r#"{}"#),
    ("POST", "/tax/yearly/form-700", r#"{}"#),
    (
        "POST",
        "/fiscal-changes/1/d700/form",
        r#"{"change":1,"reason":""}"#,
    ),
    ("POST", "/statements/form", r#"{"end":"2025-12-31"}"#),
    ("GET", "/d394/2026-01", ""),
    ("GET", "/d394/2026-01/xml", ""),
    ("GET", "/d390/2026-01", ""),
    ("GET", "/d390/2026-01/xml", ""),
    ("POST", "/d390/2026-01/form", "{}"),
    ("POST", "/form-open/D300/Ianuarie2026", "{}"),
    ("GET", "/d301/2026-01", ""),
    ("GET", "/d301/2026-01/xml", ""),
    ("GET", "/d398/2026-01", ""),
    ("GET", "/d398/2026-01/xml", ""),
    ("GET", "/vat-offers", ""),
    ("POST", "/payrolls/1/declaration/xml", ""),
    ("GET", "/transports", ""),
    ("POST", "/transports", "{}"),
    ("PUT", "/transports/1", "{}"),
    ("DELETE", "/transports/1", ""),
    ("POST", "/transports/1/file", "{}"),
    ("PUT", "/transports/1/uit", "{}"),
    ("POST", "/transports/1/confirmation", "{}"),
    ("POST", "/transports/from-document/1", "{}"),
    ("POST", "/transports/from-transfer/1", "{}"),
    ("GET", "/intrastat/2026-01/arrivals", ""),
    ("GET", "/intrastat/2026-01/arrivals/xml", ""),
    ("GET", "/sgr/items", ""),
    ("PUT", "/sgr/items", "{}"),
    ("GET", "/sgr/report?from=2026-01-01&to=2026-01-31", ""),
    (
        "GET",
        "/statement/in/totals?from=2026-01-01&to=2026-01-31",
        "",
    ),
    (
        "GET",
        "/statement/in/page?from=2026-01-01&to=2026-01-31",
        "",
    ),
    ("GET", "/statement/in/overdue?date=2026-01-31", ""),
    (
        "GET",
        "/statement/in/advances?from=2026-01-01&to=2026-01-31",
        "",
    ),
    (
        "GET",
        "/statement/in/notes?from=2026-01-01&to=2026-01-31",
        "",
    ),
    (
        "GET",
        "/statement/in/advance-totals?from=2026-01-01&to=2026-01-31",
        "",
    ),
    ("GET", "/statement/in/broken-links", ""),
    ("POST", "/statement/in/matching", "{}"),
    (
        "GET",
        "/statement/out/totals?from=2026-01-01&to=2026-01-31",
        "",
    ),
    (
        "GET",
        "/statement/out/page?from=2026-01-01&to=2026-01-31",
        "",
    ),
    ("GET", "/statement/out/overdue?date=2026-01-31", ""),
    (
        "GET",
        "/statement/out/advances?from=2026-01-01&to=2026-01-31",
        "",
    ),
    (
        "GET",
        "/statement/out/notes?from=2026-01-01&to=2026-01-31",
        "",
    ),
    (
        "GET",
        "/statement/out/advance-totals?from=2026-01-01&to=2026-01-31",
        "",
    ),
    ("GET", "/statement/out/broken-links", ""),
    ("POST", "/statement/out/matching", "{}"),
    ("GET", "/last-receipts?item=1", ""),
    ("GET", "/last-preset-price?item=1", ""),
    ("POST", "/goods/opening-stock?file=a.csv", ""),
    (
        "POST",
        "/goods/opening-stock/take-over",
        r#"{"source":"0002"}"#,
    ),
    ("GET", "/goods/opening-stock/template", ""),
    ("POST", "/goods/columns?file=a.csv", ""),
    ("POST", "/goods/serials?file=a.csv", ""),
    ("POST", "/goods/productions?file=a.csv", ""),
    (
        "GET",
        "/production-orders?from=2026-01-01&to=2026-12-31",
        "",
    ),
    ("POST", "/production-orders", "{}"),
    ("PUT", "/production-orders/1", "{}"),
    ("DELETE", "/production-orders/1", ""),
    ("POST", "/production-orders/1/notes", "{}"),
    ("POST", "/production-orders/1/closing", "{}"),
    ("DELETE", "/production-orders/1/closing", ""),
    ("GET", "/opening-stock", ""),
    ("POST", "/opening-stock/lines", "{}"),
    ("PUT", "/opening-stock/lines/1", "{}"),
    ("DELETE", "/opening-stock/lines/1", ""),
    ("PUT", "/opening-stock/month", "{}"),
    ("POST", "/opening-stock/validation", "{}"),
    ("POST", "/opening-stock/devalidation", "{}"),
    ("POST", "/stock-documents/1/import?file=a.csv", ""),
    ("GET", "/stock-documents/1/count-sheet", ""),
    ("GET", "/stock-documents/1/goods", ""),
    ("POST", "/stock-documents/1/production-costs", "{}"),
    ("DELETE", "/stock-documents/1/production-costs/1", ""),
    ("POST", "/stock-documents/1/consumption-validation", "{}"),
    ("DELETE", "/stock-documents/1/consumption-validation", ""),
    ("POST", "/stock-documents/1/alternatives", "{}"),
    ("PUT", "/stock-documents/1/count-type", "{}"),
    ("PUT", "/stock-documents/1/product-lot", "{}"),
    ("GET", "/stock-documents/1/product-serials", ""),
    (
        "PUT",
        "/stock-documents/1/product-serials",
        r#"{"serials":[]}"#,
    ),
    ("PUT", "/stock-documents/1/lines/1/transfer-price", "{}"),
    ("PUT", "/stock-documents/1/lines/1/stock-choice", "{}"),
    ("PUT", "/stock-documents/1/lines/1/project", "{}"),
    ("GET", "/documents/1/goods", ""),
    ("PUT", "/documents/1/lines/1/stock-choice", "{}"),
    ("GET", "/documents/1/open-discharges", ""),
    ("GET", "/documents/1/lines/1/discharge", ""),
    ("GET", "/stock-documents/1/open-discharges", ""),
    ("GET", "/stock-documents/1/lines/1/discharge", ""),
    ("GET", "/goods/lots?item=1", ""),
    ("PUT", "/goods/lots", "{}"),
    ("DELETE", "/goods/lots/1", ""),
    ("PUT", "/documents/1/lines/1/project", "{}"),
    ("GET", "/goods/item-flags", ""),
    ("GET", "/goods/codes?list=nc", ""),
    (
        "GET",
        "/goods/price-changes?from=2026-01-01&to=2026-01-31",
        "",
    ),
    (
        "GET",
        "/goods/price-differences?warehouse=1&date=2026-01-31",
        "",
    ),
    ("GET", "/goods/recipes", ""),
    ("GET", "/items/1/recipe-card", ""),
    ("GET", "/items/1/price-panel", ""),
    ("POST", "/items/1/price-panel", "{}"),
    ("PUT", "/items/1/recipe-card", "{}"),
    ("GET", "/goods/general-prices?item=1", ""),
    ("PUT", "/goods/item-flags", "{}"),
    ("GET", "/goods/available?item=1&warehouse=1", ""),
    ("GET", "/goods/currency-price?item=1&date=2026-01-01", ""),
    ("GET", "/pos/deposits", ""),
    ("GET", "/items/1/alternatives", ""),
    ("PUT", "/items/1/alternatives", "[]"),
    ("GET", "/goods/images/label", ""),
    (
        "GET",
        "/print/expense-report?account=542&from=2026-01-01&to=2026-01-31",
        "",
    ),
    ("PUT", "/goods/images/label", ""),
    ("DELETE", "/goods/images/label", ""),
    ("PUT", "/goods/settings/warranty", "{}"),
    ("GET", "/stock-documents/1/employee", ""),
    ("PUT", "/stock-documents/1/employee", "{}"),
    ("POST", "/price-change-generation", "{}"),
    ("GET", "/documents/1/extras", ""),
    ("GET", "/documents/1/note-lines", ""),
    ("POST", "/documents/1/note-lines", "{}"),
    ("GET", "/documents/1/order-lines", ""),
    ("POST", "/documents/1/order-lines", "{}"),
    ("POST", "/documents/1/discount-preview", "{}"),
    ("POST", "/documents/1/discount", "{}"),
    ("GET", "/documents/1/cost-documents", ""),
    ("PUT", "/documents/1/cost-documents", "{}"),
    ("PUT", "/documents/1/lines/1/serials", "{}"),
    ("PUT", "/documents/1/lines/1/activity", "{}"),
    ("GET", "/stock-documents/1/serials", ""),
    ("PUT", "/stock-documents/1/lines/1/serials", "{}"),
    ("GET", "/stock-documents/1/activities", ""),
    ("PUT", "/stock-documents/1/lines/1/activity", "{}"),
    ("GET", "/serials?serial=S1", ""),
    ("GET", "/available-serials?item=1", ""),
    ("POST", "/documents/1/vouchers", "{}"),
    ("GET", "/documents/1/sale-prices", ""),
    ("POST", "/sale-prices", "{}"),
    ("GET", "/documents/1/deferral-suggestions", ""),
    ("GET", "/documents/1/asset-suggestions", ""),
    ("GET", "/documents/1/receipt-file", ""),
    ("POST", "/documents/1/receipt", "{}"),
    ("POST", "/documents/1/receipt-answer", "{}"),
    ("GET", "/partner-defaults?partner=1&date=2026-01-05", ""),
    ("GET", "/sale-number?type=B&date=2026-01-05", ""),
    ("GET", "/trade-options", ""),
    ("PUT", "/trade-options", "{}"),
    ("GET", "/instruments", ""),
    ("POST", "/instruments", "{}"),
    ("DELETE", "/instruments/1", ""),
    ("PUT", "/instruments/1", "{\"due\":\"2026-03-01\"}"),
    ("GET", "/instrument-alerts", ""),
    ("GET", "/instrument-settlements?account=403", ""),
    ("POST", "/instrument-settlements", "{}"),
    (
        "POST",
        "/payment-links",
        r#"{"entry":1,"document":1,"amount":"1"}"#,
    ),
    ("DELETE", "/payment-links/1", ""),
    ("GET", "/orders", ""),
    ("POST", "/orders", "{}"),
    ("GET", "/orders/1", ""),
    ("PUT", "/orders/1", "{}"),
    ("DELETE", "/orders/1", ""),
    ("POST", "/orders/1/lines", "{}"),
    ("PUT", "/orders/1/lines/1", "{}"),
    ("DELETE", "/orders/1/lines/1", ""),
    ("POST", "/orders/1/consumptions", "{}"),
    ("DELETE", "/orders/1/consumptions/1", ""),
    ("PUT", "/orders/1/consumptions/1", "{}"),
    ("POST", "/orders/1/invoice", "{}"),
    ("GET", "/contract-types", ""),
    ("POST", "/contract-types", "{}"),
    ("PUT", "/contract-types/1", "{}"),
    ("DELETE", "/contract-types/1", ""),
    ("GET", "/contracts", ""),
    ("POST", "/contracts", "{}"),
    ("PUT", "/contracts/1", "{}"),
    ("DELETE", "/contracts/1", ""),
    ("GET", "/contracts/1/installments", ""),
    ("POST", "/installments/due", "{}"),
    ("POST", "/installments/invoices", "{}"),
    ("POST", "/installments/printed", "{}"),
    ("DELETE", "/installments/1", ""),
    ("POST", "/installments/1/penalty", "{}"),
    (
        "GET",
        "/order-status?direction=out&from=2026-01-01&to=2026-01-31",
        "",
    ),
    ("GET", "/deferrals", ""),
    ("POST", "/deferrals", "{}"),
    ("PUT", "/deferrals/1", "{}"),
    ("DELETE", "/deferrals/1", ""),
    ("GET", "/deferral-closing", ""),
    ("POST", "/deferral-closing", "{}"),
    ("DELETE", "/deferral-closing", ""),
    ("GET", "/deferral-closing/entries", ""),
    ("GET", "/pos/receipts", ""),
    ("POST", "/pos/receipts", "{}"),
    ("DELETE", "/pos/receipts/1", ""),
    ("PUT", "/pos/receipts/1", "{}"),
    ("POST", "/pos/receipts/1/receipt", "{}"),
    ("POST", "/pos/posting", "{}"),
    ("POST", "/z-report", "{}"),
    ("GET", "/fiscal-settings", ""),
    ("PUT", "/fiscal-settings", "{}"),
    ("GET", "/screen-settings?key=labels", ""),
    ("PUT", "/screen-settings/labels", "{}"),
    ("GET", "/rates", ""),
    ("POST", "/rates", "{}"),
    ("POST", "/rates/removal", "{}"),
    ("POST", "/rates/import", "{}"),
    ("GET", "/rates/of?currency=EUR&date=2026-01-05", ""),
    ("GET", "/fx/documents?direction=in", ""),
    ("GET", "/fx/documents/1", ""),
    ("POST", "/fx/documents/1/lines", "{}"),
    ("PUT", "/fx/documents/1/lines/1", "{}"),
    ("POST", "/fx/documents/1/tariffs", "{}"),
    ("PUT", "/fx/documents/1/tariffs/1", "{}"),
    ("DELETE", "/fx/documents/1/tariffs/1", ""),
    ("GET", "/fx/documents/1/payment", ""),
    ("POST", "/fx/documents/1/payment", "{}"),
    (
        "GET",
        "/fx/register?account=5124&from=2026-01-01&to=2026-01-31",
        "",
    ),
    ("GET", "/fx/opening", ""),
    ("PUT", "/fx/opening", "{}"),
    ("GET", "/fx/revaluation", ""),
    ("POST", "/fx/revaluation", "{}"),
    ("DELETE", "/fx/revaluation", ""),
    ("POST", "/fx/revaluation/preview", "{}"),
    ("GET", "/fx/revaluation/entries", ""),
    ("GET", "/fx/revaluation/validated", ""),
    ("POST", "/documents/devalidation", r#"{"ids":[1]}"#),
    ("POST", "/fx/documents", r#"{"direction":"in"}"#),
    ("PUT", "/fx/documents/1", r#"{"direction":"in"}"#),
    ("POST", "/fx/register", r#"{"account":"5124"}"#),
    ("PUT", "/fx/register/1", r#"{"account":"5124"}"#),
    ("GET", "/currency-advances", ""),
    ("GET", "/documents/1/associated", ""),
    ("POST", "/documents/1/associated", "{}"),
    ("PUT", "/documents/1/associated/2", "{}"),
    ("DELETE", "/documents/1/associated/2", ""),
    ("GET", "/distributed-costs", ""),
    ("GET", "/reverse-codes", ""),
    ("GET", "/opening/turnover-entries", ""),
    ("GET", "/entry-currencies", ""),
    ("POST", "/rates/fetch", "{}"),
    ("GET", "/documents/1/excise", ""),
    ("PUT", "/documents/1/excise", "{}"),
    ("PUT", "/fx/documents/1/lines/1/lei", "{}"),
    ("GET", "/partner-notes", ""),
    ("GET", "/efactura/auto-reports", ""),
    ("GET", "/sick-codes", ""),
    ("GET", "/sick-leaves", ""),
    ("POST", "/sick-leaves", "{}"),
    ("PUT", "/sick-leaves/1", "{}"),
    ("DELETE", "/sick-leaves/1", ""),
    ("GET", "/sick-leaves/1/base", ""),
    ("GET", "/payrolls/1/sick", ""),
    ("GET", "/payrolls/1/timesheet", ""),
    ("POST", "/payrolls/1/timesheet", "{}"),
    ("PUT", "/payrolls/1/timesheet/1", "{}"),
    ("DELETE", "/payrolls/1/timesheet/1", ""),
    ("POST", "/payrolls/1/timesheet-refresh", "{}"),
    ("POST", "/payrolls/1/lines/1/item-value", "{}"),
    ("POST", "/assets/1/events/1/entries", "{}"),
    ("GET", "/tax", ""),
    ("GET", "/closed-month?month=2026-01", ""),
    ("GET", "/tax/regime?month=2026-01", ""),
    ("GET", "/tax/settings", ""),
    ("PUT", "/tax/settings", "{}"),
    ("PUT", "/tax/input", "{}"),
    ("GET", "/d100", ""),
    ("PUT", "/d100", "{}"),
    ("POST", "/d100/refresh", "{}"),
    ("POST", "/d100/xml", "{}"),
    ("GET", "/statements?end=2026-01-31", ""),
    ("PUT", "/statements/value", "{}"),
    (
        "DELETE",
        "/statements/value?entity=micro&end=2026-01-31",
        "",
    ),
    ("PUT", "/statements/formula", "{}"),
    (
        "DELETE",
        "/statements/formulas?entity=micro&end=2026-01-31",
        "",
    ),
    ("GET", "/statements/paper?paper=meeting&end=2026-12-31", ""),
    ("GET", "/statements/notes?end=2026-12-31&entity=small", ""),
    ("PUT", "/statements/notes", "{}"),
    ("GET", "/statements/data", ""),
    ("PUT", "/statements/data", "{}"),
    ("GET", "/statements/versions", ""),
    ("POST", "/statements/versions", "{}"),
    ("GET", "/statements/versions/1", ""),
    ("DELETE", "/statements/versions/1", ""),
    ("GET", "/saft?month=2026-01", ""),
    ("GET", "/saft/file?month=2026-01", ""),
    ("GET", "/saft/codes", ""),
    ("DELETE", "/saft/codes-chosen", ""),
    ("PUT", "/saft/entry-code", "{}"),
    ("PUT", "/saft/document-code", "{}"),
    ("PUT", "/saft/account-code", "{}"),
    ("PUT", "/saft/payment", "{}"),
    ("PUT", "/saft/payment-taken", "{}"),
    ("GET", "/shareholders", ""),
    ("POST", "/shareholders", "{}"),
    ("PUT", "/shareholders/1", "{}"),
    ("DELETE", "/shareholders/1", ""),
    ("GET", "/shareholders/1/supplier", ""),
    ("POST", "/shareholders/1/supplier", ""),
    ("GET", "/beneficial-owners", ""),
    ("GET", "/print-forms", ""),
    ("PUT", "/print-forms", "{}"),
    ("GET", "/beneficial-declaration", ""),
    ("PUT", "/beneficial-declaration", "{}"),
    ("GET", "/dividends", ""),
    ("POST", "/dividends", "{}"),
    ("POST", "/dividends/split", "{}"),
    ("DELETE", "/dividends/1", ""),
    ("GET", "/management?from=2026-01-01&to=2026-01-31", ""),
    (
        "GET",
        "/management/activities?from=2026-01-01&to=2026-01-31",
        "",
    ),
    ("GET", "/vehicles", ""),
    ("POST", "/vehicles", "{}"),
    ("PUT", "/vehicles/1", "{}"),
    ("DELETE", "/vehicles/1", ""),
    ("GET", "/vehicles/1/papers", ""),
    ("GET", "/vehicles/1/trips?from=2026-01-01&to=2026-01-31", ""),
    ("GET", "/vehicle-papers?from=2026-01-01&to=2026-01-31", ""),
    ("POST", "/vehicle-papers", "{}"),
    ("PUT", "/vehicle-papers/1", "{}"),
    ("DELETE", "/vehicle-papers/1", ""),
    ("POST", "/trips", "{}"),
    ("DELETE", "/trips/1", ""),
    ("GET", "/per-diem?from=2026-01-01&to=2026-01-31", ""),
    ("POST", "/per-diem", "{}"),
    ("GET", "/per-diem/rates", ""),
    ("POST", "/per-diem/amounts", "{}"),
    ("PUT", "/per-diem/1", "{}"),
    ("DELETE", "/per-diem/1", ""),
    ("POST", "/per-diem/1/payment", "{}"),
    ("POST", "/per-diem/1/payroll", "{}"),
    ("GET", "/attachments/document/1", ""),
    ("POST", "/attachments/document/1?name=a.pdf", "{}"),
    ("GET", "/attachments/document/1/1", ""),
    ("DELETE", "/attachments/document/1/1", ""),
    ("POST", "/documents/1/duplicate", "{}"),
    ("POST", "/stock-documents/1/duplicate", "{}"),
    ("GET", "/entry-source/1", ""),
    ("GET", "/document-source/1", ""),
    ("DELETE", "/payment-links/entry/1", ""),
    ("GET", "/per-diem/1/travel", ""),
    ("GET", "/fiscal-changes", ""),
    ("GET", "/fiscal-changes/1/d700", ""),
    ("POST", "/fiscal-changes/1/d700", "{}"),
    ("POST", "/fiscal-changes", "{}"),
    ("PUT", "/fiscal-changes/1", "{}"),
    ("DELETE", "/fiscal-changes/1", ""),
    ("GET", "/print-settings", ""),
    ("PUT", "/print-settings", "{}"),
    ("PUT", "/documents/1/print-account", "{}"),
    ("GET", "/norms", ""),
    ("POST", "/norms", "{}"),
    ("PUT", "/norms/1", "{}"),
    ("DELETE", "/norms/1", ""),
    ("GET", "/work-records?from=2026-01-01&to=2026-01-31", ""),
    ("POST", "/work-records", "{}"),
    ("PUT", "/work-records/1", "{}"),
    ("DELETE", "/work-records/1", ""),
    ("GET", "/tax/extras", ""),
    ("PUT", "/tax/nondeductible", "{}"),
    ("GET", "/tax/bonus", ""),
    ("PUT", "/tax/bonus", "{}"),
    ("GET", "/tax/register", ""),
    ("GET", "/tax/yearly", ""),
    ("GET", "/tax/yearly/xml", ""),
    ("PUT", "/tax/yearly", "{}"),
    ("POST", "/tax/yearly/refresh", "{}"),
    ("GET", "/d107", ""),
    ("PUT", "/d107", "{}"),
    ("POST", "/d107/xml", "{}"),
    ("GET", "/d177", ""),
    ("PUT", "/d177", "{}"),
    ("POST", "/d177/xml", "{}"),
    ("GET", "/vat-adjustments", ""),
    ("POST", "/payment-orders/chosen", "{}"),
    ("GET", "/tax-orders?from=2026-01-01&to=2026-12-31", ""),
    ("POST", "/tax-orders", "{}"),
    ("PUT", "/tax-orders", "{}"),
    ("POST", "/tax-orders/removal", "{}"),
    ("GET", "/payrolls/1/d112-screen", ""),
    ("PUT", "/payrolls/1/d112-screen", "{}"),
    ("DELETE", "/payrolls/1/d112-screen", ""),
    ("GET", "/payrolls/1/lines/1/override", ""),
    ("PUT", "/payrolls/1/lines/1/override", "{}"),
    ("POST", "/mobility-clause", "{}"),
    ("GET", "/employee-activities", ""),
    ("POST", "/payrolls/1/mails", "{}"),
    ("GET", "/leaves/1/declaration?date=2026-01-05", ""),
    ("GET", "/d300/2026-01/information", ""),
    (
        "GET",
        "/activity-journal?from=2026-01-01&to=2026-01-31&activity=1",
        "",
    ),
    ("GET", "/entry-activities?from=2026-01-01&to=2026-01-31", ""),
    ("GET", "/entry-projects?from=2026-01-01&to=2026-01-31", ""),
    ("PUT", "/entries/1/activity", "{}"),
    ("GET", "/saft/basis", ""),
    ("PUT", "/saft/basis", "{}"),
    ("POST", "/rates/bnr", "{}"),
];

/// Company routes that only an Admin may use.
const ADMIN_COMPANY_ROUTES: &[(&str, &str, &str)] = &[
    ("PUT", "/spv/account", r#"{"on":true}"#),
    ("POST", "/spv/check", "{}"),
    ("GET", "/spv/companies", ""),
    ("PUT", "/spv/companies", r#"{"codes":[]}"#),
    ("GET", "/log", ""),
    ("GET", "/log/activity?user=ADMIN", ""),
    ("DELETE", "/closing/month", ""),
    ("GET", "/history/document/1", ""),
    ("PUT", "/spv/switch", "{}"),
    ("PUT", "/spv/application", "{}"),
    ("POST", "/spv/authorization", "{}"),
    ("POST", "/spv/code", "{}"),
    ("DELETE", "/spv/access", ""),
    ("PUT", "/rates/source", "{}"),
    ("PUT", "/vies", "{}"),
    ("PUT", "/online/services/dpd", "{}"),
    ("DELETE", "/online/services/dpd", ""),
];

const ADMIN_ROUTES: &[(&str, &str, &str)] = &[
    ("GET", "/api/automation/places", ""),
    ("GET", "/api/automation/keys", ""),
    ("POST", "/api/automation/keys", "{}"),
    ("PUT", "/api/automation/keys/1", "{}"),
    ("DELETE", "/api/automation/keys/1", ""),
    (
        "PUT",
        "/api/automation/keys/1/stopped",
        r#"{"stopped":true}"#,
    ),
    ("GET", "/api/automation/webhooks", ""),
    ("POST", "/api/automation/webhooks", "{}"),
    ("PUT", "/api/automation/webhooks/1", "{}"),
    ("DELETE", "/api/automation/webhooks/1", ""),
    (
        "PUT",
        "/api/automation/webhooks/1/stopped",
        r#"{"stopped":true}"#,
    ),
    ("GET", "/api/automation/webhooks/1/deliveries", ""),
    ("POST", "/api/automation/webhooks/1/test", "{}"),
    ("POST", "/api/automation/deliveries/1/again", "{}"),
    ("GET", "/api/sessions", ""),
    ("DELETE", "/api/sessions/1", ""),
    ("DELETE", "/api/users/1/second-step", ""),
    ("POST", "/api/maintenance/network/look", "{}"),
    ("POST", "/api/maintenance/network/again", "{}"),
    (
        "POST",
        "/api/maintenance/network/certificate",
        r#"{"chain":"","key":""}"#,
    ),
    ("GET", "/api/maintenance/service", ""),
    ("PUT", "/api/maintenance/service", r#"{"on":true}"#),
    ("GET", "/api/users", ""),
    ("POST", "/api/users", r#"{"name":"X","admin":true}"#),
    ("PUT", "/api/users/1", r#"{"name":"ADMIN"}"#),
    ("DELETE", "/api/users/1", ""),
    (
        "PUT",
        "/api/users/1/password",
        r#"{"password":"alta-parola-1"}"#,
    ),
    ("GET", "/api/access-log", ""),
    ("GET", "/api/saga/places", ""),
    ("GET", "/api/saga/folders", ""),
    ("GET", "/api/saga/reports/0001", ""),
    ("GET", "/api/saga?place=x", ""),
    ("POST", "/api/saga", r#"{"place":"x","code":"0001"}"#),
    ("GET", "/api/saga/link/0001", ""),
    ("POST", "/api/saga/link/0001", r#"{"mode":"off"}"#),
    ("POST", "/api/saga/link/0001/sync", r#"{"look":true}"#),
    ("POST", "/api/saga/link/0001/export", r#"{"empty":"x"}"#),
    ("GET", "/api/saga/link/0001/export/x.zip", ""),
    ("GET", "/api/saga/web/0001", ""),
    (
        "POST",
        "/api/saga/web/0001",
        r#"{"key":"x","start":"2026-01"}"#,
    ),
    ("DELETE", "/api/saga/web/0001", ""),
    ("POST", "/api/saga/web/0001/look", "{}"),
    ("POST", "/api/saga/web/0001/take", "{}"),
    ("GET", "/api/maintenance/0001/mail", ""),
    ("POST", "/api/maintenance/0001/folder", "{}"),
    ("DELETE", "/api/maintenance/0001/mail", ""),
    ("POST", "/api/maintenance/0001/mail/test", "{}"),
    ("POST", "/api/maintenance/0001/mail/everywhere", "{}"),
    ("POST", "/api/maintenance/backup", r#"{"code":"0001"}"#),
    ("GET", "/api/maintenance/anaf-tool", ""),
    ("PUT", "/api/maintenance/anaf-tool", r#"{"folder":""}"#),
    ("POST", "/api/maintenance/anaf-tool/prepare", "{}"),
    ("GET", "/api/maintenance/filings-folder", ""),
    ("PUT", "/api/maintenance/filings-folder", r#"{"folder":""}"#),
    ("GET", "/api/maintenance/network", ""),
    ("PUT", "/api/maintenance/network", r#"{"on":false}"#),
    ("POST", "/api/maintenance/stop", "{}"),
    ("GET", "/api/maintenance/0001/archives", ""),
    ("GET", "/api/maintenance/0001/archives/x.db", ""),
    (
        "POST",
        "/api/maintenance/0001/restore",
        r#"{"archive":"x.db"}"#,
    ),
    ("POST", "/api/maintenance/0001/restore-file", "{}"),
    ("POST", "/api/maintenance/0001/copy", r#"{"name":"Copie"}"#),
    ("POST", "/api/maintenance/0001/delete", "{}"),
    ("GET", "/api/maintenance/0001/verify", ""),
    ("POST", "/api/maintenance/0001/repair", "{}"),
    ("GET", "/api/maintenance/0001/check?which=stock", ""),
    ("POST", "/api/maintenance/0001/force-repair", "{}"),
    (
        "POST",
        "/api/maintenance/0001/query",
        r#"{"sql":"SELECT 1"}"#,
    ),
    ("POST", "/api/maintenance/0001/diacritics", "{}"),
    ("POST", "/api/maintenance/0001/compact", "{}"),
    (
        "POST",
        "/api/maintenance/0001/cleanup",
        r#"{"what":"supplier"}"#,
    ),
    (
        "POST",
        "/api/maintenance/0001/recode",
        r#"{"what":"item","from":"1","to":"2"}"#,
    ),
    ("GET", "/api/maintenance/0001/duplicates?kind=supplier", ""),
    ("GET", "/api/maintenance/0001/due?days=10", ""),
];

/// `book("PUT", "/accounts", ...)` in a script: the method, the address with 1 for what the
/// screen fills in, and whether it fills in anything.
fn asked(script: &str) -> Vec<(&str, String, bool)> {
    let mut found = Vec::new();
    for call in script.split("book(\"").skip(1) {
        let Some((method, rest)) = call.split_once("\", ") else {
            continue;
        };
        let mut letters = rest.chars();
        let Some(quote @ ('"' | '`')) = letters.next() else {
            continue;
        };
        let (mut address, mut depth, mut before, mut filled) = (String::new(), 0, ' ', false);
        while let Some(letter) = letters.next() {
            match letter {
                _ if depth == 0 && letter == quote => break,
                '{' if depth > 0 || before == '$' => {
                    if depth == 0 {
                        address.pop();
                        // The questions come after the address.
                        if letters.as_str().starts_with("query(") {
                            break;
                        }
                        address.push('1');
                        filled = true;
                    }
                    depth += 1;
                }
                '}' if depth > 0 => depth -= 1,
                _ if depth == 0 => address.push(letter),
                _ => {}
            }
            before = letter;
        }
        if address.starts_with('/') && !address.ends_with('/') {
            found.push((method, address, filled));
        }
    }
    found
}

/// A screen that asks for an address without a route ends in "Eroare 404" or "Eroare 405".
#[tokio::test]
async fn the_screens_ask_only_for_addresses_that_have_a_route() {
    let (server, admin) = Server::started().await;
    let mut wrong = Vec::new();
    let mut count = 0;
    for (name, script) in super::SCRIPTS {
        for (method, address, filled) in asked(script) {
            count += 1;
            let path = format!("/api/companies/0001{address}");
            let reply = server.send(method, &path, &admin, "", &[]).await;
            // With 1 in the place of a word, an address that is right can lead nowhere.
            let none = !filled && reply.status == StatusCode::NOT_FOUND && reply.body.is_null();
            if none || reply.status == StatusCode::METHOD_NOT_ALLOWED {
                wrong.push(format!("{name}: {method} {address} {}", reply.status));
            }
        }
    }
    assert!(count > 500, "only {count} calls were found");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

pub(super) struct Server {
    app: Router,
    gateway: Arc<super::v1::Gateway>,
    auth: Arc<Auth>,
    _folder: tempfile::TempDir,
}

pub(super) struct Reply {
    pub(super) status: StatusCode,
    cookie: String,
    set_cookie: String,
    pub(super) body: Value,
}

impl Server {
    fn new() -> Server {
        let folder = tempfile::tempdir().unwrap();
        let companies = Companies::open(folder.path()).unwrap();
        let auth = Auth::open(folder.path()).unwrap();
        let network = Network::open(folder.path(), 7340).unwrap();
        let (app, gateway) =
            super::whole(companies, auth.clone(), network, Arc::default()).unwrap();
        Server {
            app,
            gateway,
            auth,
            _folder: folder,
        }
    }

    /// The same server with another tool of Firebird, or without one.
    pub(super) fn with_tool(self, finder: crate::firebird_tool::Finder) -> Server {
        let app = self.app.clone().layer(axum::Extension(finder));
        Server { app, ..self }
    }

    /// The same server with someone who answers for SAGA WEB.
    pub(super) fn with_web(self, way: crate::saga_web::Way) -> Server {
        let app = self.app.clone().layer(axum::Extension(way));
        Server { app, ..self }
    }

    pub(super) fn gateway(&self) -> &super::v1::Gateway {
        &self.gateway
    }

    /// The data folder, for who looks at what was really kept.
    pub(super) fn folder(&self) -> &std::path::Path {
        self._folder.path()
    }

    pub(super) async fn send(
        &self,
        method: &str,
        path: &str,
        cookie: &str,
        body: &str,
        extra: &[(&str, &str)],
    ) -> Reply {
        let mut headers = Vec::new();
        if !body.is_empty() {
            headers.push(("content-type", "application/json"));
        }
        headers.extend_from_slice(extra);
        self.send_bytes(method, path, cookie, body.as_bytes(), &headers)
            .await
    }

    /// The same for bytes, with no other headers about them than those of `extra`.
    pub(super) async fn send_bytes(
        &self,
        method: &str,
        path: &str,
        cookie: &str,
        body: &[u8],
        extra: &[(&str, &str)],
    ) -> Reply {
        let mut request = Request::builder().method(method).uri(path);
        if !extra.iter().any(|(name, _)| *name == "host") {
            request = request.header("host", HOST);
        }
        // The helpers keep the cookie and the proof of a session together.
        let (cookie, proof) = cookie.split_once('|').unwrap_or((cookie, ""));
        if !cookie.is_empty() {
            request = request.header("cookie", cookie);
        }
        if !proof.is_empty() {
            request = request.header("x-session", proof);
        }
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        let request = request.body(Body::from(body.to_vec())).unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        // An answer that the description does not promise, also from a task of its own.
        if let Some(text) = super::v1::shapes::contract::BROKEN.take() {
            panic!("{text}");
        }
        let status = response.status();
        let set_cookie = response
            .headers()
            .get("set-cookie")
            .map(|v| v.to_str().unwrap().to_owned())
            .unwrap_or_default();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let token = set_cookie.split(';').next().unwrap_or_default();
        let proof = body
            .get("proof")
            .and_then(Value::as_str)
            .unwrap_or_default();
        Reply {
            status,
            cookie: if token.is_empty() {
                String::new()
            } else {
                format!("{token}|{proof}")
            },
            set_cookie,
            body,
        }
    }

    pub(super) async fn get(&self, path: &str, cookie: &str) -> Reply {
        self.send("GET", path, cookie, "", &[]).await
    }

    /// Partners are added here with a name alone, so the question about their address is answered.
    pub(super) async fn post(&self, path: &str, cookie: &str, body: Value) -> Reply {
        let partner = path.contains("/suppliers") || path.contains("/customers");
        let answered = [("confirmed", "1")];
        let headers = if partner { &answered[..] } else { &[] };
        self.send("POST", path, cookie, &body.to_string(), headers)
            .await
    }

    pub(super) async fn put(&self, path: &str, cookie: &str, body: Value) -> Reply {
        self.send("PUT", path, cookie, &body.to_string(), &[]).await
    }

    fn first_start(&self, password: &str) -> Value {
        json!({ "code": self.auth.setup_code(), "password": password })
    }

    /// The first start, then two companies. Gives the Admin's cookie.
    pub(super) async fn started() -> (Server, String) {
        let server = Server::new();
        let reply = server
            .post("/api/setup", "", server.first_start(PASSWORD))
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        let admin = reply.cookie;
        for name in ["Prima SRL", "A Doua SRL"] {
            let company = json!({ "name": name, "tax_code": "1235" });
            let reply = server.post("/api/companies", &admin, company).await;
            assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        }
        (server, admin)
    }

    /// A normal user made by the Admin, logged in.
    pub(super) async fn user(&self, admin: &str, mut user: Value) -> (i64, String) {
        let name = user["name"].as_str().unwrap().to_owned();
        user["admin"] = json!(false);
        let made = self.post("/api/users", admin, user).await;
        assert_eq!(made.status, StatusCode::OK, "{}", made.body);
        let id = made.body["id"].as_i64().unwrap();
        let password = json!({ "password": PASSWORD });
        let path = format!("/api/users/{id}/password");
        assert_eq!(
            self.put(&path, admin, password).await.status,
            StatusCode::OK
        );
        let login = json!({ "name": name, "password": PASSWORD });
        let reply = self.post("/api/login", "", login).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        (id, reply.cookie)
    }

    /// Books with a supplier's document, a stock document and an entry, all with id 1.
    pub(super) async fn records(&self, admin: &str) {
        let book = "/api/companies/0001";
        let start = json!({ "month": "2026-01" });
        let steps = [
            ("/opening/validation", start),
            ("/suppliers", json!({ "name": "Furnizor" })),
            ("/warehouses", json!({ "name": "Depozit" })),
            (
                "/documents",
                json!({ "direction": "in", "number": "F1", "partner": 1, "date": "2026-01-05" }),
            ),
            (
                "/entries",
                json!({ "date": "2026-01-05", "debit": "628", "credit": "401", "amount": "1.00" }),
            ),
            (
                "/stock-documents",
                json!({ "kind": "consumption", "date": "2026-01-05", "warehouse": 1, "quantity": "0", "price": "0" }),
            ),
        ];
        for (path, body) in steps {
            let reply = self.post(&format!("{book}{path}"), admin, body).await;
            assert_eq!(reply.status, StatusCode::OK, "{path}: {}", reply.body);
        }
    }
}

fn all_rights() -> Value {
    json!({ "add": true, "modify": true, "delete": true, "validate": true, "devalidate": true,
        "pay": true, "mail": true })
}

fn company_path(code: &str, route: &str) -> String {
    format!("/api/companies/{code}{route}")
}

#[tokio::test]
async fn the_first_start_sets_the_admin_password_once() {
    let server = Server::new();
    let state = server.get("/api/session", "").await;
    assert_eq!(state.body["setup"], true);
    assert_eq!(state.body["user"], Value::Null);
    let early = json!({ "name": "ADMIN", "password": PASSWORD });
    assert_eq!(
        server.post("/api/login", "", early).await.status,
        StatusCode::UNAUTHORIZED
    );
    let short = server
        .post("/api/setup", "", server.first_start("scurt"))
        .await;
    assert_eq!(short.status, StatusCode::UNPROCESSABLE_ENTITY);

    let made = server
        .post("/api/setup", "", server.first_start(PASSWORD))
        .await;
    assert_eq!(made.status, StatusCode::OK);
    for part in ["HttpOnly", "SameSite=Strict", "Path=/api", "Max-Age=43200"] {
        assert!(made.set_cookie.contains(part), "{}", made.set_cookie);
    }
    let (token, proof) = made.cookie.split_once('|').unwrap();
    let token = token.strip_prefix("libreconta_7340=").unwrap();
    assert_eq!((token.len(), proof.len()), (64, 64), "256 bits each");

    let again = server
        .post("/api/setup", "", server.first_start("alta-parola-1"))
        .await;
    assert_eq!(again.status, StatusCode::UNPROCESSABLE_ENTITY);
    let state = server.get("/api/session", &made.cookie).await;
    assert_eq!(state.body["user"]["name"], "ADMIN");
    assert!(state.body["user"].get("password").is_none());
}

#[tokio::test]
async fn every_route_needs_a_session() {
    let (server, _) = Server::started().await;
    let forged = format!("libreconta_7340={}", "0".repeat(64));
    let books = COMPANY_ROUTES
        .iter()
        .chain(ADMIN_COMPANY_ROUTES)
        .map(|(m, p, b)| (*m, company_path("0001", p), *b));
    let global = ADMIN_ROUTES
        .iter()
        .map(|(m, p, b)| (*m, (*p).to_owned(), *b))
        .chain([
            ("GET", "/api/companies".to_owned(), ""),
            ("POST", "/api/companies".to_owned(), "{}"),
            ("PUT", "/api/companies".to_owned(), "{}"),
            ("PUT", "/api/password".to_owned(), "{}"),
        ]);
    for (method, path, body) in books.chain(global) {
        for cookie in ["", forged.as_str()] {
            let reply = server.send(method, &path, cookie, body, &[]).await;
            assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method} {path}");
        }
    }
}

#[tokio::test]
async fn requests_from_elsewhere_are_refused() {
    let (server, admin) = Server::started().await;
    let company = r#"{"name":"Intrus SRL","tax_code":"1235"}"#;
    let foreign: [&[(&str, &str)]; 5] = [
        &[("origin", "http://rau.example")],
        &[("origin", "http://127.0.0.1:8080")],
        &[("sec-fetch-site", "same-site")],
        &[("sec-fetch-site", "cross-site")],
        &[("host", "rau.example:7340")],
    ];
    for headers in foreign {
        let reply = server
            .send("POST", "/api/companies", &admin, company, headers)
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{headers:?}");
        let reply = server
            .send("GET", "/api/companies", &admin, "", headers)
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{headers:?}");
    }
    // A form of another site cannot say that it sends JSON.
    let form = server
        .send(
            "POST",
            "/api/companies",
            &admin,
            "",
            &[("content-type", "text/plain")],
        )
        .await;
    assert_eq!(form.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let list = server.get("/api/companies", &admin).await;
    assert_eq!(list.body.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn only_the_window_on_this_computer_keeps_a_file_and_only_after_login() {
    let (server, admin) = Server::started().await;
    let kept = "/api/window/file?name=..%2FD300.xml";
    let binary = [("content-type", "application/octet-stream")];
    let reply = server.send("POST", kept, &admin, "", &binary).await;
    assert_eq!(
        reply.status,
        StatusCode::NOT_FOUND,
        "a browser saves by itself"
    );

    let folder = server._folder.path().join("Downloads");
    let window = super::Window::new(Box::new(|| {}), folder.clone());
    let app = server.app.clone().layer(axum::Extension(window));
    let windowed = Server { app, ..server };
    let reply = windowed.send("POST", kept, "", "", &binary).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    let form = [("content-type", "text/plain")];
    let reply = windowed.send("POST", kept, &admin, "", &form).await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "as another site could send it"
    );
    assert!(!folder.exists());
    let reply = windowed.send("POST", kept, &admin, "", &binary).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body, json!({ "number": 0, "name": "D300.xml" }));
    assert!(folder.join("D300.xml").is_file());

    let (cookie, proof) = admin.split_once('|').unwrap();
    for (from, file, front) in [
        (
            "192.168.1.20",
            StatusCode::UNPROCESSABLE_ENTITY,
            StatusCode::NOT_FOUND,
        ),
        ("127.0.0.1", StatusCode::OK, StatusCode::NO_CONTENT),
    ] {
        for (path, status) in [(kept, file), ("/api/window", front)] {
            let mut request = Request::builder()
                .method("POST")
                .uri(path)
                .header("host", HOST)
                .header("cookie", cookie)
                .header("x-session", proof)
                .header("content-type", "application/octet-stream")
                .body(Body::from("b"))
                .unwrap();
            let from: SocketAddr = format!("{from}:50000").parse().unwrap();
            let door = Door::Office;
            request.extensions_mut().insert(ConnectInfo(Peer {
                from,
                door,
                at: SocketAddr::from(([127, 0, 0, 1], 7340)),
                work: Default::default(),
            }));
            let response = windowed.app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), status, "{path} from {from}");
        }
    }
}

#[tokio::test]
async fn other_computers_wait_for_the_admin_and_open_no_folder() {
    let (server, admin) = Server::started().await;
    let here = [("host", "192.168.1.10:7340")];
    let list = "/api/companies";
    let reply = server.send("GET", list, &admin, "", &here).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "off until chosen");
    let chosen = server
        .put("/api/maintenance/network", &admin, json!({ "bind": "all" }))
        .await;
    assert_eq!(chosen.body["settings"]["bind"], "all");
    assert!(chosen.body["address"].as_str().unwrap().ends_with(":7340"));
    let again = server;
    let login = json!({ "name": "ADMIN", "password": PASSWORD }).to_string();
    let reply = again.send("POST", "/api/login", "", &login, &here).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let admin = reply.cookie;
    assert_eq!(
        again.send("GET", list, &admin, "", &here).await.status,
        StatusCode::OK
    );
    for foreign in [
        ("host", "rau.example:7340"),
        ("origin", "http://rau.example"),
    ] {
        let reply = again.send("GET", list, &admin, "", &[foreign]).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{foreign:?}");
    }

    // A folder opens only in front of the one who asks.
    let (cookie, proof) = admin.split_once('|').unwrap();
    for (from, status) in [
        ("127.0.0.1", StatusCode::OK),
        ("192.168.1.20", StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        let mut request = Request::builder()
            .method("POST")
            .uri("/api/maintenance/0001/folder")
            .header("host", "192.168.1.10:7340")
            .header("cookie", cookie)
            .header("x-session", proof)
            .body(Body::empty())
            .unwrap();
        let from: std::net::IpAddr = from.parse().unwrap();
        request.extensions_mut().insert(ConnectInfo(Peer {
            from: SocketAddr::from((from, 50000)),
            door: Door::Office,
            at: SocketAddr::from(([192, 168, 1, 10], 7340)),
            work: Default::default(),
        }));
        let reply = again.app.clone().oneshot(request).await.unwrap();
        assert_eq!(reply.status(), status, "{from}");
    }
}

#[tokio::test]
async fn sessions_end_by_logout_and_by_time() {
    let (server, admin) = Server::started().await;
    let out = server.post("/api/logout", &admin, json!({})).await;
    assert!(out.set_cookie.contains("Max-Age=0"));
    assert_eq!(
        server.get("/api/companies", &admin).await.status,
        StatusCode::UNAUTHORIZED
    );

    let login = json!({ "name": "admin", "password": PASSWORD });
    let again = server.post("/api/login", "", login).await;
    assert_eq!(again.status, StatusCode::OK);
    assert_ne!(again.cookie, admin);
    server.auth.age(Duration::from_secs(59 * 60));
    assert_eq!(
        server.get("/api/companies", &again.cookie).await.status,
        StatusCode::OK
    );
    server.auth.age(Duration::from_secs(61 * 60));
    let expired = server.get("/api/companies", &again.cookie).await;
    assert_eq!(expired.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn wrong_passwords_are_slowed_down() {
    let (server, _) = Server::started().await;
    for name in ["ADMIN", "nimeni"] {
        let wrong = json!({ "name": name, "password": "gresit-gresit" });
        for _ in 0..3 {
            let reply = server.post("/api/login", "", wrong.clone()).await;
            assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
            assert_eq!(reply.body["error"], "Utilizator sau parolă greșită");
        }
        // Now even the right password has to wait.
        let right = json!({ "name": name, "password": PASSWORD });
        let reply = server.post("/api/login", "", right).await;
        assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS, "{name}");
    }
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let right = json!({ "name": "ADMIN", "password": PASSWORD });
    assert_eq!(
        server.post("/api/login", "", right).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_user_without_password_cannot_log_in() {
    let (server, admin) = Server::started().await;
    let made = server
        .post("/api/users", &admin, json!({ "name": "nou" }))
        .await;
    assert_eq!(made.body["name"], "NOU");
    assert_eq!(made.body["has_password"], false);
    for password in ["", "no such user here"] {
        let login = json!({ "name": "nou", "password": password });
        assert_eq!(
            server.post("/api/login", "", login).await.status,
            StatusCode::UNAUTHORIZED
        );
    }
}

#[tokio::test]
async fn admin_routes_refuse_a_normal_user() {
    let (server, admin) = Server::started().await;
    server.records(&admin).await;
    let (_, user) = server
        .user(&admin, json!({ "name": "UTIL", "rights": all_rights() }))
        .await;
    let company = ADMIN_COMPANY_ROUTES
        .iter()
        .map(|(m, p, b)| (*m, company_path("0001", p), *b));
    let global = ADMIN_ROUTES
        .iter()
        .map(|(m, p, b)| (*m, (*p).to_owned(), *b));
    for (method, path, body) in company.chain(global) {
        let reply = server.send(method, &path, &user, body, &[]).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {path}");
    }
    assert_eq!(
        server.get("/api/users", &admin).await.body["users"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

const STATEMENT_ROUTES: &[&str] = &[
    "/totals",
    "/page",
    "/overdue",
    "/advances",
    "/advance-totals",
    "/notes",
    "/broken-links",
    "/matching",
];

/// The routes are read from the source, so a new one cannot stay out of the lists above.
#[test]
fn every_route_is_in_the_lists() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/api");
    let mut sources = vec![folder.with_extension("rs")];
    for folder in [folder.join("v1"), folder] {
        let files = std::fs::read_dir(folder).unwrap();
        sources.extend(files.map(|f| f.unwrap().path()));
    }
    sources.retain(|s| s.extension().is_some_and(|e| e == "rs"));
    let listed: Vec<Vec<&str>> = COMPANY_ROUTES
        .iter()
        .chain(ADMIN_COMPANY_ROUTES)
        .chain(ADMIN_ROUTES)
        .map(|(_, path, _)| path.split(['?']).next().unwrap().split('/').collect())
        .collect();
    let elsewhere = [
        "/",
        "/{script}",
        "/style.css",
        "/caen.tsv",
        "/api/companies",
        "/api/session",
        "/api/setup",
        "/api/login",
        "/api/logout",
        "/api/window",
        "/api/window/file",
        "/api/password",
        "/api/second-step",
        "/api/approvals",
        "/api/approvals/waiting",
        "/api/approvals/{id}",
        "/api/v1",
        "/api/v1/openapi.json",
        "/api/v1/docs",
        "/api/v1/{*rest}",
        "/mcp",
    ];
    let mut missing = Vec::new();
    for source in sources.iter().filter(|s| !s.ends_with("security_tests.rs")) {
        let text = std::fs::read_to_string(source).unwrap();
        for start in [".route(", "resource("] {
            for rest in text.split(start).skip(1) {
                let Some(route) = rest.trim_start().strip_prefix('"') else {
                    continue;
                };
                let route = route.split('"').next().unwrap();
                let parts: Vec<&str> = route.split('/').collect();
                // The routes of both partner statements are written once, without their prefix.
                let known = elsewhere.contains(&route)
                    || STATEMENT_ROUTES.contains(&route)
                    || listed.iter().any(|path| {
                        path.len() == parts.len()
                            && path
                                .iter()
                                .zip(&parts)
                                .all(|(p, r)| r.starts_with('{') || p == r)
                    });
                if !known {
                    missing.push(route.to_owned());
                }
            }
        }
    }
    assert!(missing.is_empty(), "not in the lists: {missing:?}");
}

/// The methods and sample addresses of one company: those of every user, and those of an Admin.
/// The addresses that belong to no company, with a body that fits.
pub(super) fn admin_routes() -> &'static [(&'static str, &'static str, &'static str)] {
    ADMIN_ROUTES
}

pub(super) fn company_routes() -> [Vec<(&'static str, &'static str)>; 2] {
    let named = |list: &[(&'static str, &'static str, &str)]| {
        list.iter()
            .map(|(m, p, _)| (*m, p.split('?').next().unwrap_or(p)))
            .collect()
    };
    [named(COMPANY_ROUTES), named(ADMIN_COMPANY_ROUTES)]
}

/// The same with the queries and the bodies.
pub(super) fn company_requests() -> &'static [(&'static str, &'static str, &'static str)] {
    COMPANY_ROUTES
}

#[tokio::test]
async fn every_route_has_its_rights() {
    let (server, admin) = Server::started().await;
    server.records(&admin).await;
    // With every right, only the Admin routes are closed: a route that is missing from
    // the table would be refused here.
    let (_, able) = server
        .user(&admin, json!({ "name": "TOT", "rights": all_rights() }))
        .await;
    for (method, route, body) in COMPANY_ROUTES.iter().filter(|r| r.0 == "GET") {
        let reply = server
            .send(method, &company_path("0001", route), &able, body, &[])
            .await;
        assert_ne!(reply.status, StatusCode::FORBIDDEN, "{method} {route}");
    }
    // Without rights nothing changes anything.
    let (_, unable) = server.user(&admin, json!({ "name": "NIMIC" })).await;
    for (method, route, body) in COMPANY_ROUTES.iter().filter(|r| r.0 != "GET") {
        // These compute or preview, and save nothing.
        let saves_nothing = [
            "/payroll-simulation",
            "/imports/preview",
            "/imports/columns",
            "/goods/serials",
            "/d100/xml",
            "/declaration-check",
            "/declaration-sign",
            "/d300/2026-01/form",
            "/d301/2026-01/form",
            "/d394/2026-01/form",
            "/d398/2026-01/form",
            "/payrolls/1/declaration/form",
            "/d100/form",
            "/d101/form",
            "/d710/form",
            "/d205/form",
            "/d107/form",
            "/d177/form",
            "/tax/yearly/form",
            "/tax/yearly/form-700",
            "/fiscal-changes/1/d700/form",
            "/statements/form",
            "/d390/2026-01/form",
            "/form-open/D300/Ianuarie2026",
            "/fiscal-changes/1/d700",
            "/dividends/split",
            "/per-diem/amounts",
            "/payrolls/1/lines/1/item-value",
            "/documents/1/discount-preview",
            "/fx/revaluation/preview",
            "/d205/xml",
            "/d101/xml",
            "/d710/xml",
            "/payrolls/1/lines/1/mail",
            "/mail-drafts/out",
            "/d107/xml",
            "/d177/xml",
            "/payment-orders/chosen",
            "/payrolls/1/mails",
            "/payrolls/1/declaration/xml",
            // They look at a folder and at SPV, and open a folder.
            "/filings/scan",
            "/filings/messages",
            "/filings/1/show",
        ];
        if saves_nothing.iter().any(|s| route.starts_with(s)) {
            continue;
        }
        let reply = server
            .send(method, &company_path("0001", route), &unable, body, &[])
            .await;
        let missing = reply.status == StatusCode::NOT_FOUND;
        assert!(
            reply.status == StatusCode::FORBIDDEN || missing,
            "{method} {route}: {} {}",
            reply.status,
            reply.body
        );
        let reply = server
            .send(method, &company_path("0001", route), &able, body, &[])
            .await;
        // The books themselves keep the reopening of the opening balances for the Admin.
        if (*method, *route) != ("DELETE", "/opening/validation") {
            assert_ne!(
                reply.status,
                StatusCode::FORBIDDEN,
                "{method} {route}: {}",
                reply.body
            );
        }
    }
}

#[tokio::test]
async fn each_right_counts_on_its_own() {
    let (server, admin) = Server::started().await;
    server.records(&admin).await;
    let rights = json!({ "add": true, "devalidate": true });
    let (id, user) = server
        .user(&admin, json!({ "name": "UTIL", "rights": rights }))
        .await;
    let book = |route: &str| company_path("0001", route);
    let supplier = json!({ "name": "Alt furnizor" });
    let added = server
        .post(&book("/suppliers"), &user, supplier.clone())
        .await;
    assert_eq!(added.status, StatusCode::OK);
    let changed = server.put(&book("/suppliers/1"), &user, supplier).await;
    assert_eq!(changed.status, StatusCode::FORBIDDEN);
    assert_eq!(changed.body["error"], "Nu aveți dreptul de modificare");
    let validated = server
        .post(&book("/documents/validation"), &user, json!({ "ids": [1] }))
        .await;
    assert_eq!(validated.status, StatusCode::FORBIDDEN);
    // Keeping the payments needs no more than devalidation; deleting them does.
    for (body, expected) in [
        (r#"{}"#, StatusCode::UNPROCESSABLE_ENTITY),
        (
            r#"{"delete_payments":false}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (r#"{"delete_payments":true}"#, StatusCode::FORBIDDEN),
        (r#"[true]"#, StatusCode::FORBIDDEN),
    ] {
        let reply = server
            .send("POST", &book("/documents/1/devalidation"), &user, body, &[])
            .await;
        assert_eq!(reply.status, expected, "{body}");
    }
    // A change of rights counts on the next request.
    let user_change = json!({ "name": "UTIL", "rights": { "validate": true } });
    server
        .put(&format!("/api/users/{id}"), &admin, user_change)
        .await;
    let validated = server
        .post(&book("/documents/validation"), &user, json!({ "ids": [1] }))
        .await;
    assert_eq!(validated.status, StatusCode::OK, "{}", validated.body);
}

#[tokio::test]
async fn a_closed_menu_option_is_closed_on_the_server() {
    let (server, admin) = Server::started().await;
    server.records(&admin).await;
    let user = json!({
        "name": "UTIL", "rights": all_rights(),
        "denied_screens": ["purchases", "payroll", "employees", "reges", "cash"],
    });
    let (_, user) = server.user(&admin, user).await;
    let book = |route: &str| company_path("0001", route);
    for path in [
        "/documents?direction=in",
        "/documents/1",
        "/employees",
        "/payrolls",
        "/treasury?account=5311&from=2026-01-01&to=2026-01-31",
    ] {
        let reply = server.get(&book(path), &user).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{path}");
    }
    let sales = server.get(&book("/documents?direction=out"), &user).await;
    assert_eq!(sales.status, StatusCode::OK);
    // Neither a purchase turned into a sale nor an unusual shape of the body gets through.
    for (method, path, body) in [
        (
            "PUT",
            "/documents/1",
            r#"{"direction":"out","number":"F1","partner":1,"date":"2026-01-05"}"#,
        ),
        ("DELETE", "/documents/1", ""),
        (
            "POST",
            "/documents",
            r#"["in","","F2",1,false,"2026-01-05"]"#,
        ),
        (
            "POST",
            "/documents",
            r#"{"direction":{"in":null},"number":"F2","partner":1,"date":"2026-01-05"}"#,
        ),
        (
            "POST",
            "/documents",
            r#"{"direction":"out","direction":"in","number":"F2","partner":1,"date":"2026-01-05"}"#,
        ),
        ("POST", "/documents/validation", r#"{"ids":[1]}"#),
    ] {
        let reply = server.send(method, &book(path), &user, body, &[]).await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{method} {path} {body}"
        );
    }
    // The handler itself refuses a repeated field.
    let twice =
        r#"{"direction":"in","direction":"out","number":"F2","partner":1,"date":"2026-01-05"}"#;
    let reply = server
        .send("POST", &book("/documents"), &user, twice, &[])
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
}

#[tokio::test]
async fn a_closed_company_stays_closed() {
    let (server, admin) = Server::started().await;
    let user = json!({ "name": "UTIL", "rights": all_rights(), "denied_companies": ["0002"] });
    let (_, user) = server.user(&admin, user).await;
    let list = server.get("/api/companies", &user).await;
    let codes: Vec<&str> = list
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["0001"]);
    assert_eq!(
        server
            .get(&company_path("0001", "/state"), &user)
            .await
            .status,
        StatusCode::OK
    );
    for (method, route, body) in COMPANY_ROUTES {
        let reply = server
            .send(method, &company_path("0002", route), &user, body, &[])
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {route}");
    }
    // Nor can the data of a closed company be taken into an open one.
    let taken = server
        .post(
            &company_path("0001", "/opening/take-over"),
            &user,
            json!({ "source": "0002", "month": "2027-01" }),
        )
        .await;
    assert_eq!(taken.status, StatusCode::FORBIDDEN);
    // A later part of the path that looks like an open company changes nothing.
    for (method, route) in [
        ("GET", "/asset-classes/0001"),
        ("DELETE", "/asset-classes/0001"),
    ] {
        let reply = server
            .send(method, &company_path("0002", route), &user, "", &[])
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {route}");
    }
    let taken_over = json!({ "code": "0002", "name": "Altă firmă", "tax_code": "1235" });
    let reply = server
        .put("/api/companies", &user, taken_over.clone())
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let unclear = server
        .send(
            "PUT",
            "/api/companies",
            &user,
            r#"["0002","Altă firmă","1235"]"#,
            &[],
        )
        .await;
    assert_eq!(unclear.status, StatusCode::FORBIDDEN);

    // A blocked company is closed to all, except from its configuration.
    let blocked =
        json!({ "code": "0002", "name": "A Doua SRL", "tax_code": "1235", "blocked": true });
    assert_eq!(
        server.put("/api/companies", &admin, blocked).await.status,
        StatusCode::OK
    );
    let reply = server.get(&company_path("0002", "/state"), &admin).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        server
            .put("/api/companies", &admin, taken_over)
            .await
            .status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn closed_months_are_for_the_admin() {
    let (server, admin) = Server::started().await;
    server.records(&admin).await;
    let book = |route: &str| company_path("0001", route);
    for step in ["stock", "vat", "depreciation", "result", "month"] {
        let path = book(&format!("/closing/{step}"));
        let body = r#"{}"#;
        let reply = server
            .send("POST", &path, &admin, body, &[("confirmed", "1")])
            .await;
        assert!(reply.status.is_success(), "{step}: {}", reply.body);
    }
    let (_, user) = server
        .user(&admin, json!({ "name": "UTIL", "rights": all_rights() }))
        .await;
    let entry = json!({ "date": "2026-01-09", "debit": "628", "credit": "401", "amount": "1.00" });
    let late = server.post(&book("/entries"), &user, entry.clone()).await;
    assert_eq!(
        late.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        late.body
    );
    // The Admin is asked first.
    let asked = server.post(&book("/entries"), &admin, entry.clone()).await;
    assert_eq!(asked.status, StatusCode::CONFLICT);
    let path = book("/entries");
    let yes = [("confirmed", "1")];
    let agreed = server
        .send("POST", &path, &admin, &entry.to_string(), &yes)
        .await;
    assert_eq!(agreed.status, StatusCode::OK, "{}", agreed.body);
    let reopen = server
        .send("DELETE", &book("/closing/month"), &user, "", &[])
        .await;
    assert_eq!(reopen.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn passwords_change_with_the_current_one() {
    let (server, admin) = Server::started().await;
    let (id, first) = server.user(&admin, json!({ "name": "UTIL" })).await;
    let login = json!({ "name": "UTIL", "password": PASSWORD });
    let second = server.post("/api/login", "", login).await.cookie;
    let wrong = json!({ "current": "altceva-altceva", "password": "parola-noua-1" });
    let refused = server.put("/api/password", &first, wrong).await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    let right = json!({ "current": PASSWORD, "password": "parola-noua-1" });
    assert_eq!(
        server.put("/api/password", &first, right).await.status,
        StatusCode::OK
    );
    assert_eq!(
        server.get("/api/companies", &first).await.status,
        StatusCode::OK
    );
    let other = server.get("/api/companies", &second).await;
    assert_eq!(other.status, StatusCode::UNAUTHORIZED, "other sessions end");
    let gone = server
        .send("DELETE", &format!("/api/users/{id}"), &admin, "", &[])
        .await;
    assert_eq!(gone.status, StatusCode::OK);
    assert_eq!(
        server.get("/api/companies", &first).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn an_admin_always_remains_and_logs_name_the_user() {
    let (server, admin) = Server::started().await;
    let demoted = server
        .put(
            "/api/users/1",
            &admin,
            json!({ "name": "ADMIN", "admin": false }),
        )
        .await;
    assert_eq!(demoted.status, StatusCode::UNPROCESSABLE_ENTITY);
    let removed = server.send("DELETE", "/api/users/1", &admin, "", &[]).await;
    assert_eq!(removed.status, StatusCode::UNPROCESSABLE_ENTITY);
    let unknown = json!({ "name": "UTIL", "denied_screens": ["nu-exista"] });
    let reply = server.post("/api/users", &admin, unknown).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);

    let user = json!({ "name": "ana pop", "rights": all_rights() });
    let (_, user) = server.user(&admin, user).await;
    let book = |route: &str| company_path("0001", route);
    server
        .post(&book("/suppliers"), &user, json!({ "name": "Furnizor" }))
        .await;
    let log = server.get(&book("/log?user=ANA%20POP"), &admin).await;
    assert!(!log.body.as_array().unwrap().is_empty());
    assert!(
        log.body
            .as_array()
            .unwrap()
            .iter()
            .all(|line| line["user"] == "ANA POP")
    );
    let future = server.get(&book("/log?from=2999-01-01"), &admin).await;
    assert_eq!(future.body, json!([]));
    let journal = server.get("/api/access-log?user=ANA%20POP", &admin).await;
    assert_eq!(journal.body[0]["action"], "autentificare");
}

#[tokio::test]
async fn personal_data_follows_the_menu() {
    let (server, admin) = Server::started().await;
    server.records(&admin).await;
    let book = |route: &str| company_path("0001", route);
    let agent = json!({ "name": "Agent Unu", "id_series": "XX", "id_number": "123456" });
    server.post(&book("/agents"), &admin, agent).await;
    let reminder = json!({ "text": "Secret", "due": "2000-01-01", "warn_days": 0 });
    server.post(&book("/reminders"), &admin, reminder).await;
    assert_eq!(
        server.get(&book("/alerts"), &admin).await.body[0]["text"],
        "Secret"
    );

    let user = json!({
        "name": "UTIL",
        "denied_screens": ["agents", "suppliers", "customers", "purchases", "sales",
            "supplierStatement", "customerStatement", "reminders", "employees", "payroll", "reges"],
    });
    let (_, user) = server.user(&admin, user).await;
    for route in ["/agents", "/employees", "/reminders", "/employee-branches"] {
        let reply = server.get(&book(route), &user).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{route}");
    }
    assert_eq!(server.get(&book("/alerts"), &user).await.body, json!([]));
    // The screens that only choose a person see the names and nothing else.
    let company =
        json!({ "code": "0001", "name": "Exemplu", "tax_code": "1234", "county": "CLUJ" });
    let sent = [("content-type", "application/json"), ("confirmed", "1")];
    let saved = server
        .send("PUT", "/api/companies", &admin, &company.to_string(), &sent)
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    let person = json!({ "name": "POPESCU", "first_name": "ION", "cnp": "1960101410019", "salary": "5000", "hired": "2026-01-05", "contract_number": "1" });
    let made = server.post(&book("/employees"), &admin, person).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    let names = server.get(&book("/employee-names"), &user).await.body;
    assert!(!names.as_array().unwrap().is_empty());
    for person in names.as_array().unwrap() {
        let mut fields: Vec<&String> = person.as_object().unwrap().keys().collect();
        fields.sort();
        assert_eq!(fields, ["code", "contract", "id", "name"]);
    }
}

#[tokio::test]
async fn an_upload_needs_an_admin_and_a_sound_file() {
    let (server, admin) = Server::started().await;
    server.records(&admin).await;
    let (_, user) = server
        .user(&admin, json!({ "name": "UTIL", "rights": all_rights() }))
        .await;
    let path = "/api/maintenance/0001/restore-file";
    let kind = [("content-type", "application/octet-stream")];
    let raw = |cookie: &str| {
        let cookie = cookie.to_owned();
        let server = &server;
        async move {
            let mut request = Request::builder()
                .method("POST")
                .uri(path)
                .header("host", HOST)
                .header(kind[0].0, kind[0].1)
                .header("confirmed", "1");
            if let Some((cookie, proof)) = cookie.split_once('|') {
                request = request.header("cookie", cookie).header("x-session", proof);
            }
            let request = request.body(Body::from("nu sunt o arhiva")).unwrap();
            server.app.clone().oneshot(request).await.unwrap().status()
        }
    };
    assert_eq!(raw("").await, StatusCode::UNAUTHORIZED);
    assert_eq!(raw(&user).await, StatusCode::FORBIDDEN);
    assert_eq!(raw(&admin).await, StatusCode::UNPROCESSABLE_ENTITY);
    // A form of another site cannot send the upload.
    let form = server.send("POST", path, &admin, "x", &[]).await;
    assert_eq!(form.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let entries = server
        .get(
            &company_path("0001", "/entries?from=2026-01-01&to=2026-12-31"),
            &admin,
        )
        .await;
    assert_eq!(
        entries.body.as_array().unwrap().len(),
        1,
        "the books are untouched"
    );
}

#[tokio::test]
async fn an_encoded_path_is_read_as_the_route_reads_it() {
    let (server, admin) = Server::started().await;
    let user = json!({ "name": "UTIL", "rights": all_rights(), "denied_companies": ["0002"] });
    let (_, user) = server.user(&admin, user).await;
    let closed = server.get("/api/companies/%30%30%30%32/state", &user).await;
    assert_eq!(closed.status, StatusCode::FORBIDDEN);
    let month = server
        .send(
            "DELETE",
            "/api/companies/0001/closing/mont%68",
            &user,
            "",
            &[],
        )
        .await;
    assert_eq!(month.status, StatusCode::FORBIDDEN);
    let head = server.send("HEAD", "/api/users", &user, "", &[]).await;
    assert_eq!(head.status, StatusCode::FORBIDDEN);
    let head = server
        .send("HEAD", "/api/companies/0001/log", "", "", &[])
        .await;
    assert_eq!(head.status, StatusCode::UNAUTHORIZED);
}

#[cfg(unix)]
#[tokio::test]
async fn the_users_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let (server, _) = Server::started().await;
    for name in ["utilizatori.db", "utilizatori.db-wal"] {
        let file = std::fs::metadata(server._folder.path().join(name)).unwrap();
        assert_eq!(file.permissions().mode() & 0o077, 0, "{name}");
    }
}

/// The browser gives the cookie to every port of the computer, so it is not enough.
#[tokio::test]
async fn the_cookie_alone_opens_nothing() {
    let (server, admin) = Server::started().await;
    let (cookie, _) = admin.split_once('|').unwrap();
    let alone = server.get("/api/companies", cookie).await;
    assert_eq!(alone.status, StatusCode::UNAUTHORIZED);
    let wrong = format!("{cookie}|{}", "0".repeat(64));
    let wrong = server.get("/api/companies", &wrong).await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        server.get("/api/companies", &admin).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn the_first_start_needs_the_code_of_the_console() {
    let server = Server::new();
    let stranger = json!({ "code": "GHICIT", "password": PASSWORD });
    let refused = server.post("/api/setup", "", stranger).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let made = server
        .post("/api/setup", "", server.first_start(PASSWORD))
        .await;
    assert_eq!(made.status, StatusCode::OK);
}

#[tokio::test]
async fn a_new_company_stays_closed_to_users_with_closed_companies() {
    let (server, admin) = Server::started().await;
    let limited = json!({ "name": "UTIL", "rights": all_rights(), "denied_companies": ["0001"] });
    let (_, limited) = server.user(&admin, limited).await;
    let (_, open) = server
        .user(&admin, json!({ "name": "TOT", "rights": all_rights() }))
        .await;
    let copy = json!({ "name": "Copie" });
    for source in ["0001", "0002"] {
        let path = format!("/api/maintenance/{source}/copy");
        let made = server.post(&path, &admin, copy.clone()).await;
        assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    }
    let new = json!({ "name": "A Cincea SRL", "tax_code": "1243" });
    let made = server.post("/api/companies", &admin, new).await;
    assert_eq!(made.body["code"], "0005");
    let status = |code: &str, user: &str| {
        let (path, user) = (company_path(code, "/state"), user.to_owned());
        let server = &server;
        async move { server.get(&path, &user).await.status }
    };
    assert_eq!(status("0003", &limited).await, StatusCode::FORBIDDEN);
    assert_eq!(status("0004", &limited).await, StatusCode::OK);
    assert_eq!(status("0005", &limited).await, StatusCode::FORBIDDEN);
    assert_eq!(status("0003", &open).await, StatusCode::OK);

    // The code of a deleted company is not given again: old rights and archives keep it.
    let gone = server
        .send(
            "POST",
            "/api/maintenance/0005/delete",
            &admin,
            "{}",
            &[("confirmed", "1")],
        )
        .await;
    assert_eq!(gone.status, StatusCode::OK, "{}", gone.body);
    let next = json!({ "name": "A Sasea SRL", "tax_code": "1251" });
    let made = server
        .send(
            "POST",
            "/api/companies",
            &admin,
            &next.to_string(),
            &[("confirmed", "1")],
        )
        .await;
    assert_eq!(made.body["code"], "0006");
}

#[tokio::test]
async fn huge_amounts_cannot_close_a_company() {
    let (server, admin) = Server::started().await;
    server.records(&admin).await;
    let entry = json!({ "date": "2026-01-05", "debit": "628", "credit": "401",
        "amount": "92233720368547758.07" });
    let refused = server
        .post(&company_path("0001", "/entries"), &admin, entry)
        .await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    let state = server.get(&company_path("0001", "/state"), &admin).await;
    assert_eq!(state.status, StatusCode::OK);
}

#[tokio::test]
async fn pay_needs_the_payroll_screen() {
    let (server, admin) = Server::started().await;
    server.records(&admin).await;
    let user = json!({ "name": "UTIL", "rights": all_rights(), "denied_screens": ["payroll"] });
    let (_, user) = server.user(&admin, user).await;
    let months = server
        .get(&company_path("0001", "/employees/1/months"), &user)
        .await;
    assert_eq!(months.status, StatusCode::FORBIDDEN);
}

/// The payroll books the statement of the other persons of its month with it.
#[tokio::test]
async fn a_payroll_with_a_statement_needs_the_screen_of_the_statement() {
    let (server, admin) = Server::started().await;
    let book = |route: &str| company_path("0001", route);
    for (route, body) in [
        ("/opening/validation", json!({ "month": "2026-01" })),
        ("/payrolls", json!({ "month": "2026-02" })),
    ] {
        let reply = server.post(&book(route), &admin, body).await;
        assert_eq!(reply.status, StatusCode::OK, "{route}: {}", reply.body);
    }
    let user = json!({ "name": "UTIL", "rights": all_rights(), "denied_screens": ["incomes"] });
    let (_, user) = server.user(&admin, user).await;
    let validation = book("/payrolls/1/validation");
    let alone = server.post(&validation, &user, json!({})).await;
    assert_ne!(alone.status, StatusCode::FORBIDDEN, "{}", alone.body);

    let statement = json!({ "month": "2026-02" });
    let made = server
        .post(&book("/income-payrolls"), &admin, statement)
        .await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    for route in ["validation", "devalidation"] {
        let path = book(&format!("/payrolls/1/{route}"));
        let refused = server.post(&path, &user, json!({})).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{route}");
    }
}

#[tokio::test]
async fn wrong_passwords_of_strangers_do_not_lock_the_admin_out() {
    let (server, admin) = Server::started().await;
    for _ in 0..4 {
        let guess = json!({ "name": "ADMIN", "password": "gresita-1" });
        server.post("/api/login", "", guess).await;
    }
    // The own password can still be changed from the open session.
    let change = json!({ "current": PASSWORD, "password": "alta-parola-1" });
    let changed = server.put("/api/password", &admin, change).await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.body);
    // A few wrong ones there end that session.
    for _ in 0..5 {
        let wrong = json!({ "current": "gresita-2", "password": "alta-parola-2" });
        server.put("/api/password", &admin, wrong).await;
    }
    let ended = server.get("/api/companies", &admin).await;
    assert_eq!(ended.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn one_user_does_not_push_out_the_sessions_of_another() {
    let (server, admin) = Server::started().await;
    let (_, user) = server
        .user(&admin, json!({ "name": "UTIL", "rights": all_rights() }))
        .await;
    for _ in 0..12 {
        let login = json!({ "name": "UTIL", "password": PASSWORD });
        assert_eq!(
            server.post("/api/login", "", login).await.status,
            StatusCode::OK
        );
    }
    assert_eq!(
        server.get("/api/companies", &admin).await.status,
        StatusCode::OK
    );
    assert_eq!(
        server.get("/api/companies", &user).await.status,
        StatusCode::UNAUTHORIZED,
        "the oldest session of the same user is gone"
    );
}

#[tokio::test]
async fn only_one_name_and_no_service_worker() {
    let (server, admin) = Server::started().await;
    let elsewhere = [("host", "localhost:7340")];
    let refused = server
        .send("GET", "/api/companies", &admin, "", &elsewhere)
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let start = server.send("GET", "/", "", "", &elsewhere).await;
    assert_eq!(start.status, StatusCode::TEMPORARY_REDIRECT);
    // A worker that another program left on this port gets one that removes itself.
    let request = Request::builder()
        .uri("/sw.js")
        .header("host", HOST)
        .header("service-worker", "script");
    let request = request.body(Body::empty()).unwrap();
    let response = server.app.clone().oneshot(request).await.unwrap();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains("unregister"));
    // Its files in the cache go too.
    for (path, cleared) in [("/", true), ("/api/session", true), ("/ui.js", false)] {
        let request = Request::builder().uri(path).header("host", HOST);
        let request = request.body(Body::empty()).unwrap();
        let response = server.app.clone().oneshot(request).await.unwrap();
        let header = response.headers().get("clear-site-data");
        assert_eq!(header.is_some(), cleared, "{path}");
    }
}

#[tokio::test]
async fn strangers_do_not_delay_a_known_browser() {
    let (server, _) = Server::started().await;
    let login = |password: &str, device: &Value| json!({ "name": "ADMIN", "password": password, "device": device });
    let first = server
        .post("/api/login", "", login(PASSWORD, &Value::Null))
        .await;
    let device = first.body["device"].clone();
    assert!(device.is_string());
    for _ in 0..5 {
        server
            .post("/api/login", "", login("gresita-1", &Value::Null))
            .await;
    }
    let stranger = server
        .post("/api/login", "", login(PASSWORD, &json!("inventat")))
        .await;
    assert_eq!(stranger.status, StatusCode::TOO_MANY_REQUESTS);
    let known = server
        .post("/api/login", "", login(PASSWORD, &device))
        .await;
    assert_eq!(known.status, StatusCode::OK, "{}", known.body);
    assert_eq!(known.body["device"], Value::Null, "it keeps its secret");
}

#[tokio::test]
async fn two_users_share_a_known_browser() {
    let (server, admin) = Server::started().await;
    let user = json!({ "name": "UTIL", "rights": all_rights() });
    server.user(&admin, user).await;
    let login = |name: &str, password: &str, device: &Value| json!({ "name": name, "password": password, "device": device });
    let first = server
        .post("/api/login", "", login("ADMIN", PASSWORD, &Value::Null))
        .await;
    let device = first.body["device"].clone();
    let second = server
        .post("/api/login", "", login("UTIL", PASSWORD, &device))
        .await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.body);
    assert_eq!(second.body["device"], Value::Null, "the browser keeps it");
    for _ in 0..5 {
        for name in ["ADMIN", "UTIL"] {
            let wrong = login(name, "gresita-1", &Value::Null);
            server.post("/api/login", "", wrong).await;
        }
    }
    for name in ["ADMIN", "UTIL"] {
        let known = server
            .post("/api/login", "", login(name, PASSWORD, &device))
            .await;
        assert_eq!(known.status, StatusCode::OK, "{name}: {}", known.body);
    }
}

#[tokio::test]
async fn a_cookie_without_its_proof_ends_no_session() {
    let (server, admin) = Server::started().await;
    let (cookie, _) = admin.split_once('|').unwrap();
    server.post("/api/logout", cookie, json!({})).await;
    assert_eq!(
        server.get("/api/companies", &admin).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn an_old_user_form_does_not_open_a_company_again() {
    let (server, admin) = Server::started().await;
    let user = json!({ "name": "UTIL", "rights": all_rights(), "denied_companies": ["0001"] });
    let (id, _) = server.user(&admin, user.clone()).await;
    let copy = json!({ "name": "Copie" });
    server
        .post("/api/maintenance/0001/copy", &admin, copy)
        .await;
    let mut form = user;
    form["admin"] = json!(false);
    form["denied_before"] = json!(["0001"]);
    let path = format!("/api/users/{id}");
    let late = server.put(&path, &admin, form.clone()).await;
    assert_eq!(late.status, StatusCode::UNPROCESSABLE_ENTITY);
    form["denied_before"] = json!(["0001", "0003"]);
    form["denied_companies"] = json!(["0001", "0003"]);
    let saved = server.put(&path, &admin, form).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
}

/// A consumption in the warehouse 1, a supplier's purchase into it and a bank account.
async fn refused(server: &Server, user: &str, method: &str, path: &str, body: Value) {
    let text = if body.is_null() {
        String::new()
    } else {
        body.to_string()
    };
    let reply = server
        .send(method, &company_path("0001", path), user, &text, &[])
        .await;
    assert_eq!(
        reply.status,
        StatusCode::FORBIDDEN,
        "{method} {path}: {}",
        reply.body
    );
}

#[tokio::test]
async fn a_guest_reads_and_changes_nothing() {
    let (server, admin) = Server::started().await;
    server.records(&admin).await;
    let guest = json!({ "name": "OASPETE", "kind": "oaspete", "rights": all_rights() });
    let (_, guest) = server.user(&admin, guest).await;
    let listed = server
        .get(&company_path("0001", "/documents?direction=in"), &guest)
        .await;
    assert_eq!(listed.status, StatusCode::OK);
    refused(
        &server,
        &guest,
        "POST",
        "/suppliers",
        json!({ "name": "X" }),
    )
    .await;
    refused(&server, &guest, "DELETE", "/documents/1", Value::Null).await;
    refused(
        &server,
        &guest,
        "POST",
        "/documents/validation",
        json!({ "ids": [1] }),
    )
    .await;
    // The history is for the Admin.
    refused(&server, &guest, "GET", "/history/document/1", Value::Null).await;
    let history = server
        .get(&company_path("0001", "/history/document/1"), &admin)
        .await;
    assert_eq!(history.body[0]["user"], "ADMIN", "{}", history.body);
    assert_eq!(history.body[0]["change"], "add");
}

#[tokio::test]
async fn closed_accounts_and_warehouses_are_refused_by_the_books() {
    let (server, admin) = Server::started().await;
    server.records(&admin).await;
    let user = json!({
        "name": "CASIER", "rights": all_rights(),
        "denied_accounts": ["0001:5121"], "denied_warehouses": ["0001:1"],
    });
    let (id, user) = server.user(&admin, user).await;
    let day = "2026-01-10";
    // The register, a line of it, and the same money through the journal entries.
    refused(
        &server,
        &user,
        "GET",
        &format!("/treasury?account=5121&from={day}&to={day}"),
        Value::Null,
    )
    .await;
    let line = json!({ "account": "5121", "date": day, "number": "1", "debit": "5121",
        "credit": "4111", "amount": "5.00" });
    refused(&server, &user, "POST", "/treasury/lines", line).await;
    let entry = json!({ "date": day, "debit": "5121", "credit": "4111", "amount": "5.00" });
    refused(&server, &user, "POST", "/entries", entry.clone()).await;
    let analytic = server
        .post(
            &company_path("0001", "/accounts"),
            &admin,
            json!({ "symbol": "5121.1", "name": "Banca", "function": "A" }),
        )
        .await;
    assert_eq!(analytic.status, StatusCode::OK, "{}", analytic.body);
    let under = json!({ "date": day, "debit": "4111", "credit": "5121.1", "amount": "5.00" });
    refused(&server, &user, "POST", "/entries", under).await;
    // Another account stays open.
    let cash = json!({ "date": day, "debit": "5311", "credit": "4111", "amount": "5.00" });
    let made = server
        .post(&company_path("0001", "/entries"), &user, cash)
        .await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    // The closed warehouse is not offered, and nothing is written into it.
    let warehouses = server
        .get(&company_path("0001", "/warehouses"), &user)
        .await;
    assert_eq!(warehouses.body, json!([]));
    let stock = json!({ "kind": "consumption", "date": day, "warehouse": 1, "quantity": "0",
        "price": "0" });
    refused(&server, &user, "POST", "/stock-documents", stock.clone()).await;
    refused(&server, &user, "DELETE", "/stock-documents/1", Value::Null).await;
    // The same user in the other company has no such restriction.
    let second = company_path("0002", "/warehouses");
    let made = server
        .post(&second, &admin, json!({ "name": "Alt depozit" }))
        .await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    let other = server.get(&second, &user).await;
    assert_eq!(other.body[0]["id"], 1, "{}", other.body);
    // Without the restriction the same requests pass.
    let open = json!({ "name": "CASIER", "rights": all_rights() });
    server.put(&format!("/api/users/{id}"), &admin, open).await;
    let made = server
        .post(&company_path("0001", "/entries"), &user, entry)
        .await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    // A malformed scope is refused.
    let bad = json!({ "name": "CASIER", "denied_accounts": ["5121"] });
    let reply = server.put(&format!("/api/users/{id}"), &admin, bad).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn a_salesman_keeps_the_prices_and_prints_only_validated_invoices() {
    let (server, admin) = Server::started().await;
    server.records(&admin).await;
    let book = |route: &str| company_path("0001", route);
    let steps = [
        ("/customers", json!({ "name": "Client" })),
        (
            "/items",
            json!({ "name": "Marfă", "item_type": "01", "unit": "BUC", "price": "10" }),
        ),
        (
            "/documents",
            json!({ "direction": "out", "number": "V1", "partner": 2, "date": "2026-01-06" }),
        ),
    ];
    for (path, body) in steps {
        let reply = server.post(&book(path), &admin, body).await;
        assert_eq!(reply.status, StatusCode::OK, "{path}: {}", reply.body);
    }
    let user = json!({ "name": "VANZATOR", "kind": "vanzare", "rights": all_rights() });
    let (_, user) = server.user(&admin, user).await;
    let line = |price: &str| {
        json!({ "item_type": "01", "item": 1, "warehouse": 1, "name": "", "unit": "",
            "quantity": "1", "price": price })
    };
    refused(&server, &user, "POST", "/documents/2/lines", line("9")).await;
    let mut typed = line("10");
    typed["value"] = json!("1.00");
    refused(&server, &user, "POST", "/documents/2/lines", typed).await;
    let added = server
        .post(&book("/documents/2/lines"), &user, line("10"))
        .await;
    assert_eq!(added.status, StatusCode::OK, "{}", added.body);
    refused(&server, &user, "POST", "/sale-prices", json!({})).await;
    refused(&server, &user, "POST", "/documents/2/duplicate", json!({})).await;
    // A copy of the purchase changes no sale price.
    let copied = server
        .post(&book("/documents/1/duplicate"), &user, json!({}))
        .await;
    assert_eq!(copied.status, StatusCode::OK, "{}", copied.body);
    refused(
        &server,
        &user,
        "PUT",
        "/items/1",
        json!({ "name": "Marfă", "item_type": "01", "unit": "BUC", "price": "1" }),
    )
    .await;
    refused(
        &server,
        &user,
        "POST",
        "/documents/2/discount",
        json!({ "kind": "lines", "percent": "50" }),
    )
    .await;
    // An invoice is printed only after validation, and its markup is not sent.
    refused(&server, &user, "GET", "/print/invoice/2", Value::Null).await;
    let validated = server
        .post(&book("/documents/validation"), &user, json!({ "ids": [2] }))
        .await;
    assert_eq!(validated.status, StatusCode::OK, "{}", validated.body);
    let full = server.get(&book("/documents?direction=out"), &admin).await;
    assert_ne!(full.body[0]["markup"], Value::Null, "{}", full.body);
    let listed = server.get(&book("/documents?direction=out"), &user).await;
    assert_eq!(listed.body[0]["markup"], Value::Null);
    let printed = server.get(&book("/print/invoice/2"), &user).await;
    assert_eq!(printed.status, StatusCode::OK, "{}", printed.body);
}

#[tokio::test]
async fn an_agent_sees_and_touches_only_what_it_entered() {
    let (server, admin) = Server::started().await;
    server.records(&admin).await;
    let book = |route: &str| company_path("0001", route);
    let theirs = json!({ "name": "Clientul altcuiva" });
    let made = server.post(&book("/customers"), &admin, theirs).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    let user = json!({ "name": "AGENT", "kind": "agent", "identity": "rx 123456",
        "rights": all_rights() });
    let (_, user) = server.user(&admin, user).await;
    // Without an agent record of the same identity card there is nothing to see.
    let early = server.get(&book("/customers"), &user).await;
    assert_eq!(
        early.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        early.body
    );
    let agent = json!({ "name": "Agent", "id_series": "RX", "id_number": "123456" });
    let made = server.post(&book("/agents"), &admin, agent).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);

    let empty = server.get(&book("/customers"), &user).await;
    assert_eq!(empty.body, json!([]), "{}", empty.status);
    let own = json!({ "name": "Clientul meu" });
    let added = server.post(&book("/customers"), &user, own).await;
    assert_eq!(added.status, StatusCode::OK, "{}", added.body);
    let mine = added.body["id"].as_i64().unwrap();
    let listed = server.get(&book("/customers"), &user).await;
    assert_eq!(listed.body.as_array().unwrap().len(), 1);
    let documents = server.get(&book("/documents?direction=in"), &user).await;
    assert_eq!(documents.body, json!([]));
    refused(&server, &user, "GET", "/documents/1", Value::Null).await;
    refused(
        &server,
        &user,
        "PUT",
        "/customers/2",
        json!({ "name": "Al meu" }),
    )
    .await;
    let on_theirs = json!({ "direction": "out", "number": "A1", "partner": 2,
        "date": "2026-01-06" });
    refused(&server, &user, "POST", "/documents", on_theirs).await;
    let on_mine = json!({ "direction": "out", "number": "A1", "partner": mine,
        "date": "2026-01-06" });
    let invoice = server.post(&book("/documents"), &user, on_mine).await;
    assert_eq!(invoice.status, StatusCode::OK, "{}", invoice.body);
    let id = invoice.body["id"].as_i64().unwrap();
    let detail = server.get(&book(&format!("/documents/{id}")), &user).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    // Reports, registers and the rest of the program are closed.
    for path in [
        "/entries?from=2026-01-01&to=2026-01-31",
        "/statements/out?date=2026-01-31",
        "/alerts",
        "/treasury?account=5311&from=2026-01-01&to=2026-01-31",
    ] {
        refused(&server, &user, "GET", path, Value::Null).await;
    }
    let others = server.get(&book("/agents"), &user).await;
    assert_eq!(others.body.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn attached_files_follow_the_screen_of_their_record() {
    let (server, admin) = Server::started().await;
    server.records(&admin).await;
    let upload = |cookie: &str, name: &str| {
        let path = company_path("0001", &format!("/attachments/document/1?name={name}"));
        let cookie = cookie.to_owned();
        let server = &server;
        async move {
            let kind = [("content-type", "application/octet-stream")];
            server.send("POST", &path, &cookie, "", &kind).await
        }
    };
    // An empty body is refused, a form type too.
    assert_eq!(
        upload(&admin, "a.txt").await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let path = company_path("0001", "/attachments/document/1?name=..%2F..%2Fx%22.html");
    let made = server
        .send(
            "POST",
            &path,
            &admin,
            "<script>",
            &[("content-type", "application/octet-stream")],
        )
        .await;
    // `send` adds a JSON type for a body; the upload takes bytes only.
    assert_eq!(made.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let (cookie, proof) = admin.split_once('|').unwrap();
    let request = Request::builder()
        .method("POST")
        .uri(&path)
        .header("host", HOST)
        .header("cookie", cookie)
        .header("x-session", proof)
        .header("content-type", "application/octet-stream")
        .body(Body::from("<script>"))
        .unwrap();
    let response = server.app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let listed = server
        .get(&company_path("0001", "/attachments/document/1"), &admin)
        .await;
    assert_eq!(listed.body[0]["name"], "x.html", "{}", listed.body);
    let id = listed.body[0]["id"].as_i64().unwrap();
    // The file comes back only as a download.
    let request = Request::builder()
        .uri(company_path(
            "0001",
            &format!("/attachments/document/1/{id}"),
        ))
        .header("host", HOST)
        .header("cookie", cookie)
        .header("x-session", proof)
        .body(Body::empty())
        .unwrap();
    let response = server.app.clone().oneshot(request).await.unwrap();
    let header = |name: &str| response.headers()[name].to_str().unwrap().to_owned();
    assert_eq!(header("content-type"), "application/octet-stream");
    assert_eq!(header("x-content-type-options"), "nosniff");
    assert!(header("content-disposition").starts_with("attachment;"));
    // The screen of the record decides, and reading is not enough to add or delete.
    let user = json!({ "name": "CITITOR", "rights": {}, "denied_screens": ["sales"] });
    let (_, reader) = server.user(&admin, user).await;
    let path = company_path("0001", "/attachments/document/1");
    assert_eq!(server.get(&path, &reader).await.status, StatusCode::OK);
    refused(
        &server,
        &reader,
        "DELETE",
        &format!("/attachments/document/1/{id}"),
        Value::Null,
    )
    .await;
    let user = json!({ "name": "STRAIN", "rights": all_rights(),
        "denied_screens": ["purchases", "entries"] });
    let (_, closed) = server.user(&admin, user).await;
    refused(
        &server,
        &closed,
        "GET",
        "/attachments/document/1",
        Value::Null,
    )
    .await;
    refused(
        &server,
        &closed,
        "POST",
        "/documents/1/duplicate",
        json!({}),
    )
    .await;
    refused(&server, &closed, "GET", "/entry-source/1", Value::Null).await;
    // A file of another record is not reachable through this one.
    let other = server
        .get(
            &company_path("0001", &format!("/attachments/partner/1/{id}")),
            &admin,
        )
        .await;
    assert_eq!(other.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_yes_counts_only_for_the_question_that_was_shown() {
    let (server, admin) = Server::started().await;
    let path = company_path("0001", "/opening/validation");
    server
        .post(&path, &admin, json!({ "month": "2026-03" }))
        .await;
    let path = company_path("0001", "/closing/result");
    let first = server.post(&path, &admin, json!({})).await;
    assert_eq!(first.status, StatusCode::CONFLICT, "{}", first.body);
    let key = first.body["key"].as_str().unwrap().to_owned();
    let with = |keys: String| {
        let (server, path, admin) = (&server, &path, &admin);
        async move {
            let header = [("confirmed", keys.as_str())];
            server.send("POST", path, admin, "{}", &header).await
        }
    };
    // The key of another question is no answer to this one.
    let other = with("0000000000000000".to_owned()).await;
    assert_eq!(other.status, StatusCode::CONFLICT);
    let done = with(format!("0000000000000000,{key}")).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
}

#[tokio::test]
async fn payment_files_are_made_from_what_the_browser_sends() {
    let (server, admin) = Server::started().await;
    server.records(&admin).await;
    let book = "/api/companies/0001";
    let account = "RO49AAAA1B31007593840000";
    let company = json!({ "code": "0001", "name": "Prima SRL", "tax_code": "1235", "county": "CJ", "iban_1": account });
    let steps = [
        ("PUT", "/api/companies".to_owned(), company),
        (
            "PUT",
            format!("{book}/suppliers/1"),
            json!({ "name": "Furnizor", "iban": account, "tax_code": "RO1243", "address": "Str. Lungă 1" }),
        ),
        (
            "POST",
            format!("{book}/entries"),
            json!({ "date": "2026-01-06", "debit": "401.00001", "credit": "5121", "amount": "5.00" }),
        ),
        (
            "POST",
            format!("{book}/employees"),
            json!({ "name": "POPESCU", "first_name": "ION", "cnp": "1960101410019", "hired": "2026-01-05", "salary": "5000", "contract_number": "1" }),
        ),
        (
            "PUT",
            format!("{book}/employees/1/detail"),
            json!({ "employee": 1, "iban": account }),
        ),
        (
            "POST",
            format!("{book}/payrolls"),
            json!({ "month": "2026-01" }),
        ),
        ("POST", format!("{book}/payrolls/1/validation"), json!({})),
        (
            "PUT",
            format!("{book}/treasury-accounts"),
            json!({ "name": "Trezorerie", "single_account": account, "cam_account": account, "vat_account": "" }),
        ),
        // What the three screens send.
        (
            "POST",
            format!("{book}/treasury/lines/2/payment-file"),
            json!({ "format": "arb", "own": "1", "details": "Factura F1", "evidence": "", "urgent": false, "number": "" }),
        ),
        (
            "POST",
            format!("{book}/payrolls/1/card"),
            json!({ "what": "rest", "format": "xml", "date": "2026-02-05", "bank": "", "number": "7", "urgent": true, "convention": "" }),
        ),
        (
            "POST",
            format!("{book}/payment-orders/xml"),
            json!({ "source": "112", "month": "2026-01", "date": "2026-02-05", "format": "ing", "number": "", "urgent": false }),
        ),
    ];
    for (method, path, body) in steps {
        let reply = server
            .send(method, &path, &admin, &body.to_string(), &[])
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{path}: {}", reply.body);
    }
}
