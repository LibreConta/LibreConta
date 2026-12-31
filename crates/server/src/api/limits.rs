//! What a user is kept from besides the rights of the screens: the type of the user and the
//! cash, bank and warehouse rights. The books refuse the writes on their own (see
//! `libreconta_core::guard`); this decides what a request asks for and what an answer shows.

use std::collections::HashSet;

use axum::body::{Body, to_bytes};
use axum::http::{Method, header};
use axum::response::Response;
use libreconta_core::Error;
use libreconta_core::account::Symbol;
use libreconta_core::document::Direction;
use libreconta_core::ledger::Ledger;
use libreconta_core::users::User as Account;
use serde_json::Value;

use super::access::Asked;

/// The largest answer that is rewritten for a restricted user.
const ANSWER: usize = 64 * 1024 * 1024;

/// What an Agent may ask for, by any method the screen rights allow. Everything else is
/// refused to that type, so a new route is closed to it until it is named here.
const AGENT_ROUTES: &[&str] = &[
    "/suppliers",
    "/suppliers/{id}",
    "/customers",
    "/customers/{id}",
    "/documents",
    "/documents/{id}",
    "/documents/{id}/lines",
    "/documents/{id}/lines/{line}",
    "/documents/{id}/lines/{line}/stock-choice",
    "/documents/validation",
    "/documents/devalidation",
    "/documents/{id}/devalidation",
    "/documents/{id}/payment",
    "/documents/{id}/storno",
    "/documents/{id}/settlement",
    "/documents/{id}/print-account",
    "/documents/{id}/duplicate",
    "/documents/{id}/mail",
];

/// What an Agent may only read.
const AGENT_READS: &[&str] = &[
    "/state",
    "/units",
    "/accounts",
    "/company-options",
    "/next-code/{list}",
    "/line-amounts",
    "/item-price",
    "/barcode",
    "/warehouses",
    "/items",
    "/item-types",
    "/agents",
    "/items/{id}/offer",
    "/stock/current",
    "/rates/of",
    "/trade-options",
    "/fiscal-settings",
    "/screen-settings",
    // The lists of the client data typed for one print.
    "/counties",
    "/localities",
    "/fiscal-codes",
    "/open-documents",
    "/partner-defaults",
    "/sale-number",
    "/documents/{id}/entries",
    "/documents/{id}/extras",
    "/print/invoice/{id}",
    "/print-settings",
    // What a print of an invoice reads: the stored forms and the pictures.
    "/print-forms",
    "/goods/images/{name}",
    "/document-marks",
    "/line-names",
    "/documents/{id}/extra",
    "/documents/{id}/goods",
    "/documents/{id}/open-discharges",
    "/documents/{id}/lines/{line}/discharge",
    "/goods/lots",
    "/goods/available",
    "/mail",
];

/// Routes whose body decides whether a user who keeps the prices may send it. The lines
/// and the price lists are checked where the books write them (`libreconta_core::guard`).
const PRICE_BODIES: &[&str] = &["/stock-documents"];

/// Writes that change sale prices by their nature.
const PRICE_ROUTES: &[&str] = &[
    // A copy would sell at the old prices.
    "/documents/{id}/duplicate",
    "/documents/{id}/line-import",
    "/order-files",
    "/sale-prices",
    "/price-change-generation",
    "/items/{id}/extras",
    "/items/vat",
    "/documents/{id}/discount",
    "/fx/documents/{id}/lines",
    "/fx/documents/{id}/lines/{line}",
    // The file says at what price the goods were sold.
    "/efactura/issued/accept",
    // So does the order of a shop.
    "/online/orders",
    "/fx/documents/{id}/lines/{line}/lei",
];

/// Routes whose body decides a restriction, and is otherwise not read for the rights.
pub(super) fn needs_body(user: &Account, method: &Method, route: &str) -> bool {
    let route = route.strip_prefix("/api/companies/{code}").unwrap_or(route);
    let limits = user.effective_limits();
    let writes = matches!(*method, Method::POST | Method::PUT);
    writes
        && ((limits.no_price_change && PRICE_BODIES.contains(&route))
            || (limits.own_only && route == "/documents")
            || (!user.denied_accounts.is_empty() && route == "/documents/{id}/payment"))
}

fn price_banned() -> Error {
    Error::Forbidden("a modifica prețurile de vânzare")
}

fn check_prices(route: &str, asked: &Asked, ledger: &Ledger) -> Result<(), Error> {
    if asked.method == Method::GET {
        return Ok(());
    }
    if PRICE_ROUTES.contains(&route) {
        // A discount, a copy or a currency line changes no sale price on a purchase.
        let purchase = (route.starts_with("/documents/{id}") || route.starts_with("/fx/"))
            && asked.id("id").is_some_and(|id| {
                ledger
                    .document(id)
                    .is_ok_and(|d| d.header.direction == Direction::In)
            });
        return if purchase {
            Ok(())
        } else {
            Err(price_banned())
        };
    }
    if route == "/imports" {
        let brings_prices = asked
            .query
            .get("kind")
            .is_some_and(|k| k == "items" || k == "invoices" || k == "orders");
        return if brings_prices {
            Err(price_banned())
        } else {
            Ok(())
        };
    }
    if route.starts_with("/stock-documents/{id}") {
        if let Some(id) = asked.id("id") {
            let (document, _) = ledger.stock_document(id)?;
            let kind = serde_json::to_value(document.header.kind).ok();
            if kind.as_ref().and_then(Value::as_str) == Some("price") {
                return Err(price_banned());
            }
        }
        return Ok(());
    }
    if route == "/stock-documents" && asked.body_text("kind") == Some("price") {
        return Err(price_banned());
    }
    Ok(())
}

fn not_own() -> Error {
    Error::Forbidden("a lucra cu înregistrările altui utilizator")
}

fn check_own(user: &Account, route: &str, asked: &Asked, ledger: &Ledger) -> Result<(), Error> {
    let allowed = AGENT_ROUTES.contains(&route)
        || (asked.method == Method::GET
            && (AGENT_READS.contains(&route) || route.starts_with("/groups/")));
    if !allowed {
        return Err(Error::Forbidden(
            "a folosi această operație: utilizatorul este de tip Agent",
        ));
    }
    if ledger.agent_by_identity(&user.identity)?.is_none() {
        return Err(Error::Refused(
            "Utilizatorul de tip Agent are nevoie, în Agenți, de un agent cu aceeași serie și număr de CI",
        ));
    }
    let own = |what: &str, id: i64| -> Result<(), Error> {
        if ledger.added_by(what, id, &user.name)? {
            Ok(())
        } else {
            Err(not_own())
        }
    };
    if route.starts_with("/suppliers/") || route.starts_with("/customers/") {
        own("partner", asked.id("id").ok_or_else(not_own)?)?;
    }
    if route.starts_with("/documents/{id}") || route == "/print/invoice/{id}" {
        own("document", asked.id("id").ok_or_else(not_own)?)?;
    }
    if let Some(partner) = asked.query.get("partner").filter(|p| !p.is_empty()) {
        own("partner", partner.parse().map_err(|_| not_own())?)?;
    }
    if asked.method != Method::GET {
        match route {
            "/documents" => {
                let partner = asked
                    .body
                    .as_ref()
                    .and_then(|b| b.get("partner")?.as_i64())
                    .ok_or_else(not_own)?;
                own("partner", partner)?;
            }
            "/documents/validation" | "/documents/devalidation" => {
                let ids = asked
                    .body
                    .as_ref()
                    .and_then(|b| b.get("ids")?.as_array())
                    .ok_or_else(not_own)?;
                for id in ids {
                    own("document", id.as_i64().ok_or_else(not_own)?)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn denied_account(user: &Account, company: &str, account: &str) -> bool {
    let Ok(account) = account.parse::<Symbol>() else {
        return false;
    };
    user.restriction(company)
        .is_some_and(|r| r.accounts.iter().any(|own| account.belongs_to(own)))
}

/// A journal entry, a stock document or a line that a route reaches by its number, when it
/// touches an account or a warehouse that is closed to the user.
fn check_records(user: &Account, route: &str, asked: &Asked, ledger: &Ledger) -> Result<(), Error> {
    let Some(closed) = user.restriction(&asked.company) else {
        return Ok(());
    };
    let Some(id) = asked.id("id") else {
        return Ok(());
    };
    let attached = route.starts_with("/attachments/{what}/{id}");
    let what = asked.params.get("what").map(String::as_str);
    let entry = matches!(
        route,
        "/print/cash/{id}"
            | "/treasury/lines/{id}/payment-file"
            | "/entries/{id}/currency"
            | "/entries/{id}/activity"
            | "/entry-source/{id}"
            | "/payment-links/entry/{id}"
    ) || attached && what == Some("entry");
    if entry && !closed.accounts.is_empty() {
        let found = ledger.entry(id)?;
        if [found.debit, found.credit]
            .iter()
            .any(|a| denied_account(user, &asked.company, a.as_str()))
        {
            return Err(Error::Forbidden("a opera pe acest cont de casă sau bancă"));
        }
    }
    if closed.warehouses.is_empty() {
        return Ok(());
    }
    let stock = route.starts_with("/stock-documents/{id}")
        || route == "/transports/from-transfer/{id}"
        || attached && what == Some("stock");
    let places = if stock {
        ledger.stock_document_warehouses(id)?
    } else if route.starts_with("/documents/{id}/lines/{line}/") {
        let line = asked.id("line");
        ledger
            .lines(id)?
            .into_iter()
            .filter(|l| Some(l.id) == line)
            .filter_map(|l| l.warehouse)
            .collect()
    } else if route.starts_with("/documents/{id}/associated") && asked.method != Method::GET
        || route.starts_with("/documents/{id}/receipt")
    {
        // A typed invoice changes the cost of all the goods of the purchase. A fiscal
        // receipt, also the one that is only saved as a file, sells them.
        ledger
            .lines(id)?
            .into_iter()
            .filter_map(|l| l.warehouse)
            .collect()
    } else {
        Vec::new()
    };
    if places.iter().any(|w| closed.warehouses.contains(w)) {
        return Err(Error::Forbidden("a opera pe această gestiune"));
    }
    Ok(())
}

/// Reading the register or the stock of one account or warehouse that is closed to the user.
fn check_reads(user: &Account, route: &str, asked: &Asked) -> Result<(), Error> {
    let account = asked.query.get("account").filter(|_| {
        asked.method == Method::GET
            && matches!(
                route,
                "/treasury" | "/fx/register" | "/print/expense-report"
            )
            || route == "/bank-import/preview"
    });
    let body = asked.body_text("account").filter(|_| {
        matches!(
            route,
            "/treasury/lines"
                | "/treasury/lines/{id}"
                | "/treasury/day/delete"
                | "/treasury/day/move"
                | "/fx/register"
                | "/documents/{id}/payment"
                | "/online/statement"
        )
    });
    if account
        .map(String::as_str)
        .into_iter()
        .chain(body)
        .any(|a| denied_account(user, &asked.company, a))
    {
        return Err(Error::Forbidden("a opera pe acest cont de casă sau bancă"));
    }
    // A stock without the closed warehouses would tell the shop less than there is.
    if route == "/online/stock"
        && user
            .restriction(&asked.company)
            .is_some_and(|r| !r.warehouses.is_empty())
    {
        return Err(Error::Forbidden("a opera pe această gestiune"));
    }
    let warehouse = asked
        .query
        .get("warehouse")
        .and_then(|w| w.parse::<i64>().ok());
    if let Some(warehouse) = warehouse
        && user
            .restriction(&asked.company)
            .is_some_and(|r| r.warehouses.contains(&warehouse))
    {
        return Err(Error::Forbidden("a opera pe această gestiune"));
    }
    Ok(())
}

pub(super) fn check(
    user: &Account,
    route: &str,
    asked: &Asked,
    ledger: &Ledger,
) -> Result<(), Error> {
    if user.admin {
        return Ok(());
    }
    let limits = user.effective_limits();
    if limits.own_only {
        check_own(user, route, asked, ledger)?;
    }
    if limits.no_price_change {
        check_prices(route, asked, ledger)?;
    }
    if limits.no_draft_print
        && matches!(
            route,
            "/print/invoice/{id}"
                | "/documents/{id}/receipt-file"
                | "/documents/{id}/receipt"
                | "/documents/{id}/mail"
        )
        && let Some(id) = asked.id("id")
    {
        let document = ledger.document(id)?;
        if !document.validated && document.header.direction == Direction::Out {
            return Err(Error::Forbidden("a tipări facturi nevalidate"));
        }
    }
    // A price proposed for a percent is the cost plus that percent.
    if limits.no_markup
        && route == "/documents/{id}/sale-prices"
        && asked.query.contains_key("percent")
    {
        return Err(Error::Forbidden("a vedea adaosul comercial"));
    }
    check_records(user, route, asked, ledger)?;
    check_reads(user, route, asked)
}

/// What else gives the markup away on a screen that shows it: the percent over the cost, and
/// the cost beside the sale price.
fn also_markup(route: &str) -> &'static [&'static str] {
    match route {
        "/documents/{id}/sale-prices" => &["percent", "cost"],
        "/items/{id}/price-panel" => &["min", "average", "max"],
        "/stock/reports/{report}" => &["percent"],
        _ => &[],
    }
}

/// Takes the commercial markup out of an answer.
fn hide_markup(value: &mut Value, also: &[&str]) {
    match value {
        Value::Object(fields) => {
            for (key, field) in fields.iter_mut() {
                match key.as_str() {
                    "markup" => *field = Value::Null,
                    "markups" => *field = Value::Array(Vec::new()),
                    key if also.contains(&key) => *field = Value::Null,
                    _ => hide_markup(field, also),
                }
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|v| hide_markup(v, also)),
        _ => {}
    }
}

/// The ids that a list answer may show to this user, when the list is restricted.
fn shown(
    user: &Account,
    company: &str,
    route: &str,
    ledger: &Ledger,
) -> Result<Option<(HashSet<i64>, bool)>, Error> {
    let own = user.effective_limits().own_only;
    let set = |ids: Vec<i64>| Some((ids.into_iter().collect(), true));
    Ok(match route {
        "/suppliers" | "/customers" if own => set(ledger.records_of("partner", &user.name)?),
        // The texts of the lines of other users are not shown at all.
        "/line-names" if own => set(Vec::new()),
        "/documents" | "/open-documents" | "/document-marks" if own => {
            set(ledger.records_of("document", &user.name)?)
        }
        "/agents" if own => set(ledger
            .agent_by_identity(&user.identity)?
            .into_iter()
            .collect()),
        // The closed warehouses are the ones not to show.
        "/warehouses" => user
            .restriction(company)
            .filter(|r| !r.warehouses.is_empty())
            .map(|r| (r.warehouses.into_iter().collect(), false)),
        _ => None,
    })
}

/// Rewrites the JSON answer of a route for a restricted user. `open` gives the books, which
/// are read only when a list has to be cut.
pub(super) async fn filter(
    user: &Account,
    company: &str,
    route: &str,
    open: impl FnOnce() -> Result<Ledger, Error>,
    response: Response,
) -> Result<Response, Error> {
    let limits = user.effective_limits();
    let closed = user
        .restriction(company)
        .is_some_and(|r| !r.warehouses.is_empty());
    let cut = limits.own_only || (route == "/warehouses" && closed);
    if !(limits.no_markup || cut) || !response.status().is_success() {
        return Ok(response);
    }
    let json = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|k| k.to_str().ok())
        .is_some_and(|k| k.starts_with("application/json"));
    if !json {
        return Ok(response);
    }
    let kept = if cut {
        shown(user, company, route, &open()?)?
    } else {
        None
    };
    let (mut parts, body) = response.into_parts();
    let unreadable = || Error::Refused("Răspunsul nu poate fi filtrat");
    let bytes = to_bytes(body, ANSWER).await.map_err(|_| unreadable())?;
    let mut value: Value = serde_json::from_slice(&bytes).map_err(|_| unreadable())?;
    if limits.no_markup {
        hide_markup(&mut value, also_markup(route));
    }
    match (kept, &mut value) {
        (Some((ids, keep)), Value::Array(list)) => list.retain(|row| {
            row.get("id")
                .and_then(Value::as_i64)
                .is_some_and(|id| ids.contains(&id) == keep)
        }),
        // The marks are a map from the document to its marks.
        (Some((ids, keep)), Value::Object(fields)) if route == "/document-marks" => {
            fields.retain(|id, _| id.parse().is_ok_and(|id| ids.contains(&id) == keep));
        }
        _ => {}
    }
    let bytes = serde_json::to_vec(&value).map_err(|_| unreadable())?;
    parts.headers.remove(header::CONTENT_LENGTH);
    Ok(Response::from_parts(parts, Body::from(bytes)))
}
