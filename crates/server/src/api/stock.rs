//! Routes of the stock documents, recipes and stock reports.

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::routing::{get, post, put};
use chrono::NaiveDate;
use libreconta_core::stock::StockKind;
use libreconta_core::stock_doc::{NewStockLine, RecipeLine, StockHeader};
use libreconta_core::stock_report::{CardFilter, Report, StockFilter};
use serde::Deserialize;
use serde_json::json;

use super::documents::Nothing;
use super::{Input, Period, Shared, User, ok, with_ledger};

#[derive(Deserialize)]
struct ListQuery {
    kind: StockKind,
    from: NaiveDate,
    to: NaiveDate,
}

#[derive(Deserialize)]
struct CurrentQuery {
    /// Also what had movements and has nothing left.
    #[serde(default)]
    moved: bool,
    /// The objects in use instead of what the warehouses hold.
    #[serde(default)]
    in_use: bool,
}

#[derive(Deserialize)]
struct StatusQuery {
    from: NaiveDate,
    to: NaiveDate,
    warehouse: Option<i64>,
    item: Option<i64>,
    item_type: Option<String>,
    group: Option<i64>,
    supplier: Option<i64>,
    #[serde(default)]
    by_date: bool,
    #[serde(default)]
    below_min: bool,
    #[serde(default)]
    sale_price: bool,
    #[serde(default)]
    by_lot: bool,
}

#[derive(Deserialize)]
struct CardQuery {
    from: NaiveDate,
    to: NaiveDate,
    item: i64,
    warehouse: Option<i64>,
    activity: Option<i64>,
    lot: Option<String>,
}

#[derive(Deserialize)]
struct ManagementQuery {
    from: NaiveDate,
    to: NaiveDate,
    /// All warehouses together when empty.
    warehouse: Option<i64>,
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/stock-documents", get(documents).post(add_document))
        .route(
            "/stock-documents/{id}",
            get(document).put(update_document).delete(delete_document),
        )
        .route("/stock-documents/{id}/lines", post(add_line))
        .route(
            "/stock-documents/{id}/lines/{line}",
            put(update_line).delete(delete_line),
        )
        .route("/stock-documents/{id}/validation", post(validate))
        .route("/stock-documents/{id}/devalidation", post(devalidate))
        .route("/stock-documents/{id}/entries", get(entries))
        .route("/stock-documents/{id}/fill", post(fill))
        .route("/stock-adjustments", post(adjust_all))
        .route("/items/{id}/recipe", get(recipe).put(save_recipe))
        .route("/stock/current", get(current))
        .route("/stock/status", get(status))
        .route("/stock/card", get(card))
        .route("/stock/management", get(management))
        .route("/stock/reports/{report}", get(report))
        .route("/closing/discharge/calculation", get(calculation))
}

async fn documents(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<ListQuery>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.stock_documents(q.kind, q.from, q.to)?)
    })
    .await
}

async fn add_document(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(header): Input<StockHeader>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_stock_document(&user, None, &header)?)
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OnDay {
    date: NaiveDate,
}

async fn adjust_all(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(on): Input<OnDay>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let (documents, lines) = l.adjust_every_warehouse(&user, on.date)?;
        ok(json!({ "documents": documents, "lines": lines }))
    })
    .await
}

async fn document(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| {
        let (document, lines) = l.stock_document(id)?;
        ok(json!({ "document": document, "lines": lines }))
    })
    .await
}

async fn update_document(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(header): Input<StockHeader>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_stock_document(&user, Some(id), &header)?)
    })
    .await
}

async fn delete_document(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.delete_stock_document(&user, id)?)
    })
    .await
}

async fn add_line(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(line): Input<NewStockLine>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_stock_line(&user, id, None, &line)?)
    })
    .await
}

async fn update_line(
    State(shared): State<Shared>,
    Path((code, id, line_id)): Path<(String, i64, i64)>,
    User(user): User,
    Input(line): Input<NewStockLine>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_stock_line(&user, id, Some(line_id), &line)?)
    })
    .await
}

async fn delete_line(
    State(shared): State<Shared>,
    Path((code, id, line)): Path<(String, i64, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.delete_stock_line(&user, id, line)?)
    })
    .await
}

async fn validate(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.validate_stock_document(&user, id)?)
    })
    .await
}

async fn devalidate(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.devalidate_stock_document(&user, id)?)
    })
    .await
}

async fn entries(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| ok(l.stock_document_entries(id)?)).await
}

async fn fill(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.fill_stock_document(&user, id)?)).await
}

async fn recipe(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| ok(l.recipe(id)?)).await
}

async fn save_recipe(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(lines): Input<Vec<RecipeLine>>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.save_recipe(&user, id, &lines)?)).await
}

async fn current(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<CurrentQuery>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(if q.in_use {
            l.objects_in_use()?
        } else {
            l.stock_levels(q.moved)?
        })
    })
    .await
}

async fn status(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<StatusQuery>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let filter = StockFilter {
            from: q.from,
            to: q.to,
            warehouse: q.warehouse,
            item: q.item,
            item_type: q.item_type,
            group: q.group,
            supplier: q.supplier,
            by_date: q.by_date,
            below_min: q.below_min,
            sale_price: q.sale_price,
            by_lot: q.by_lot,
        };
        ok(l.stock_report(&filter)?)
    })
    .await
}

async fn card(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<CardQuery>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let filter = CardFilter {
            item: q.item,
            warehouse: q.warehouse,
            from: q.from,
            to: q.to,
            activity: q.activity,
            lot: q.lot,
        };
        ok(l.item_ledger(&filter)?)
    })
    .await
}

async fn management(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<ManagementQuery>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(match q.warehouse {
            Some(warehouse) => l.management_report(warehouse, q.from, q.to)?,
            None => l.management_total(q.from, q.to)?,
        })
    })
    .await
}

async fn report(
    State(shared): State<Shared>,
    Path((code, report)): Path<(String, Report)>,
    Query(p): Query<Period>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.commercial_report(report, p.from, p.to)?)
    })
    .await
}

async fn calculation(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.discharge_calculation()?)).await
}
