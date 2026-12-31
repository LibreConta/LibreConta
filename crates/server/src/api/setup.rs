//! Routes of the company settings, the automatic accounts and the parts of the master
//! screens that came with them.

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::routing::{get, post, put};
use chrono::NaiveDate;
use libreconta_core::ledger::Ledger;
use libreconta_core::numbering::NumberKind;
use libreconta_core::options::{AutoAccounts, CompanyOptions};
use libreconta_core::period::Month;
use libreconta_core::rules::{ItemExtras, VatChange};
use serde::Deserialize;
use serde_json::json;

use super::trade::resource;
use super::{Input, Shared, User, ok, with_companies, with_ledger};

#[derive(Deserialize)]
struct OfferQuery {
    partner: Option<i64>,
    /// The date of the document; without it the last sale of all counts.
    date: Option<NaiveDate>,
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/company-options", get(options).put(save_options))
        .route("/auto-accounts", put(save_accounts))
        .route("/items/{id}/extras", get(extras).put(save_extras))
        .route("/items/{id}/offer", get(offer))
        .route("/items/vat", post(change_vat))
        .merge(resource(
            "/number-ranges",
            Ledger::number_ranges,
            Ledger::save_number_range,
            Ledger::delete_number_range,
        ))
        .route("/number-ranges/generate", post(generate_ranges))
        .route("/number-kinds", get(number_kinds).put(mark_kinds))
        .route("/opening/partner-balances", post(partner_balances))
        .route("/opening/take-over", post(take_over))
}

#[derive(Deserialize)]
struct KindMarks {
    kinds: Vec<NumberKind>,
    marked: bool,
}

async fn number_kinds(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.marked_number_kinds()?)).await
}

async fn mark_kinds(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(marks): Input<KindMarks>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.mark_number_kinds(&user, &marks.kinds, marks.marked)?)
    })
    .await
}

async fn options(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| {
        ok(json!({ "options": l.options()?, "accounts": l.auto_accounts()? }))
    })
    .await
}

async fn save_options(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(options): Input<CompanyOptions>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.save_options(&user, &options)?)).await
}

async fn save_accounts(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(accounts): Input<AutoAccounts>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_auto_accounts(&user, &accounts)?)
    })
    .await
}

async fn extras(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| {
        let mut shown = serde_json::json!(l.item_extras(id)?);
        // The form of the item greys its type when it can no longer change.
        shown["moved"] = l.item_moved(id)?.into();
        ok(shown)
    })
    .await
}

async fn save_extras(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(extras): Input<ItemExtras>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_item_extras(&user, id, &extras)?)
    })
    .await
}

async fn offer(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Query(q): Query<OfferQuery>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.offer(id, q.partner, q.date)?)).await
}

async fn change_vat(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(change): Input<VatChange>,
) -> Response {
    with_ledger(
        shared,
        code,
        move |l| ok(l.change_item_vat(&user, &change)?),
    )
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OfYear {
    year: i32,
}

async fn generate_ranges(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(of): Input<OfYear>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.generate_number_ranges(&user, of.year)?)
    })
    .await
}

#[derive(Deserialize)]
struct Start {
    month: Month,
}

#[derive(Deserialize)]
struct Source {
    source: String,
    month: Month,
}

async fn partner_balances(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(start): Input<Start>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.take_partner_balances(&user, start.month)?)
    })
    .await
}

async fn take_over(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(from): Input<Source>,
) -> Response {
    with_companies(shared, move |c| {
        ok(c.take_over(&user, &code, &from.source, from.month)?)
    })
    .await
}
