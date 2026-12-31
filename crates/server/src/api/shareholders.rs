//! Routes of the shareholders, the dividends and the management situations.

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use chrono::NaiveDate;
use libreconta_core::dashboard::Weight;
use libreconta_core::shareholder::{NewDividend, Shareholder};
use serde::Deserialize;

use super::{Input, Period, Shared, User, ok, with_ledger};

#[derive(Deserialize)]
struct Activities {
    from: NaiveDate,
    to: NaiveDate,
    #[serde(default)]
    weight: Weight,
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/shareholders", get(shareholders).post(add))
        .route("/shareholders/{id}", put(update).delete(remove))
        .route(
            "/shareholders/{id}/supplier",
            get(lacks_supplier).post(add_supplier),
        )
        .route("/beneficial-owners", get(owners))
        .route("/dividends", get(dividends).post(distribute))
        .route("/dividends/split", post(split))
        .route("/dividends/{id}", delete(remove_dividend))
        .route("/management", get(series))
        .route("/management/activities", get(activities))
}

async fn shareholders(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.shareholders()?)).await
}

async fn owners(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.beneficial_owners()?)).await
}

async fn add(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(data): Input<Shareholder>,
) -> Response {
    with_ledger(shared, code, move |l| {
        data.check_typed()?;
        ok(l.save_shareholder(&user, None, &data)?)
    })
    .await
}

async fn update(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(data): Input<Shareholder>,
) -> Response {
    with_ledger(shared, code, move |l| {
        data.check_typed()?;
        ok(l.save_shareholder(&user, Some(id), &data)?)
    })
    .await
}

async fn remove(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_shareholder(&user, id)?)).await
}

async fn lacks_supplier(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.lacks_supplier(id)?)).await
}

async fn add_supplier(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.add_shareholder_supplier(&user, id)?)
    })
    .await
}

async fn dividends(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.dividends()?)).await
}

async fn split(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Input(new): Input<NewDividend>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.split_dividend(&new)?)).await
}

async fn distribute(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(new): Input<NewDividend>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.distribute_dividend(&user, &new)?)
    })
    .await
}

async fn remove_dividend(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_dividend(&user, id)?)).await
}

async fn series(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(p): Query<Period>,
) -> Response {
    with_ledger(
        shared,
        code,
        move |l| ok(l.management_series(p.from, p.to)?),
    )
    .await
}

async fn activities(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Activities>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.activity_profit(q.from, q.to, q.weight)?)
    })
    .await
}
