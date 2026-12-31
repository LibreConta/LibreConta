//! Routes of the fixed assets, their classes, plans and register.

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use chrono::{Datelike, NaiveDate};
use libreconta_core::Result;
use libreconta_core::asset::{Asset, AssetClass, AssetEvent};
use libreconta_core::ledger::{Actor, Ledger};
use serde::{Deserialize, Serialize};

use super::documents::Nothing;
use super::{Input, Shared, User, ok, with_ledger};

/// The asset with its `Necorp.` box, which is left as it is when not said.
#[derive(Deserialize)]
struct AssetBody {
    #[serde(flatten)]
    asset: Asset,
    #[serde(default)]
    intangible: Option<bool>,
}

fn save(l: &mut Ledger, user: &Actor, id: Option<i64>, body: &AssetBody) -> Result<Asset> {
    l.confirm_hand_value(user, id, &body.asset)?;
    match body.intangible {
        Some(intangible) => l.save_asset_flagged(user, id, &body.asset, intangible),
        None => l.save_asset(user, id, &body.asset),
    }
}

#[derive(Deserialize)]
struct At {
    date: NaiveDate,
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/assets", get(assets).post(add))
        .route("/asset-number", get(next_number))
        .route("/assets/{id}", put(update).delete(remove))
        .route("/assets/{id}/events", get(events).post(add_event))
        .route("/assets/{id}/events/{event}", delete(remove_event))
        .route(
            "/assets/{id}/events/{event}/validation",
            post(validate_event).delete(devalidate_event),
        )
        .route("/assets/{id}/events/{event}/entries", post(book_disposal))
        .route("/assets/{id}/plan", get(plan))
        .route("/depreciation-plan", get(company_plan))
        .route("/asset-register", get(register))
        .route("/asset-purchases", get(purchases))
        .route("/asset-classes", get(classes).put(save_class))
        .route("/asset-classes/{code}", get(defaults).delete(remove_class))
}

async fn assets(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.assets()?)).await
}

async fn add(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(body): Input<AssetBody>,
) -> Response {
    with_ledger(shared, code, move |l| ok(save(l, &user, None, &body)?)).await
}

/// The inventory number that the form of a new asset proposes.
async fn next_number(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Query(q): Query<At>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.next_asset_number(&user, Some(q.date.year()))?)
    })
    .await
}

async fn update(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(body): Input<AssetBody>,
) -> Response {
    with_ledger(shared, code, move |l| ok(save(l, &user, Some(id), &body)?)).await
}

async fn remove(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_asset(&user, id)?)).await
}

/// An operation with its lock: whether it is validated.
#[derive(Serialize)]
struct Recorded {
    #[serde(flatten)]
    event: AssetEvent,
    validated: bool,
}

async fn events(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| {
        let validated = l.validated_asset_events(id)?;
        let listed = l.asset_events(id)?.into_iter().map(|event| Recorded {
            validated: validated.contains(&event.id),
            event,
        });
        ok(listed.collect::<Vec<_>>())
    })
    .await
}

async fn validate_event(
    State(shared): State<Shared>,
    Path((code, id, event)): Path<(String, i64, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.validate_asset_event(&user, id, event)?)
    })
    .await
}

async fn devalidate_event(
    State(shared): State<Shared>,
    Path((code, id, event)): Path<(String, i64, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.devalidate_asset_event(&user, id, event)?)
    })
    .await
}

async fn add_event(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(event): Input<AssetEvent>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.add_asset_event(&user, &AssetEvent { asset: id, ..event })?)
    })
    .await
}

async fn remove_event(
    State(shared): State<Shared>,
    Path((code, id, event)): Path<(String, i64, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.delete_asset_event(&user, id, event)?)
    })
    .await
}

async fn plan(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| ok(l.asset_plan(id)?)).await
}

async fn company_plan(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.company_plan()?)).await
}

async fn register(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<At>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.asset_register_all(q.date)?)).await
}

/// The invoices that a modernization can name.
async fn purchases(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.purchase_numbers()?)).await
}

async fn classes(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.asset_classes()?)).await
}

async fn save_class(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(class): Input<AssetClass>,
) -> Response {
    with_ledger(
        shared,
        code,
        move |l| ok(l.save_asset_class(&user, &class)?),
    )
    .await
}

async fn defaults(
    State(shared): State<Shared>,
    Path((code, class)): Path<(String, String)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.class_defaults(&class)?)).await
}

async fn remove_class(
    State(shared): State<Shared>,
    Path((code, class)): Path<(String, String)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.delete_asset_class(&user, &class)?)
    })
    .await
}

async fn book_disposal(
    State(shared): State<Shared>,
    Path((code, id, event)): Path<(String, i64, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(
        shared,
        code,
        move |l| ok(l.book_disposal(&user, id, event)?),
    )
    .await
}
