//! What belongs to a single record: its history, its attached files, a copy of a whole
//! document, and the screen that made a journal entry.

use std::fmt::Write;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use libreconta_core::Error;
use libreconta_core::attachment::ATTACHMENT_LIMIT;
use libreconta_core::fiscal_change::FiscalChange;
use libreconta_core::tax_files::{Request700, reasons};
use serde::Deserialize;
use serde_json::json;

use super::documents::Nothing;
use super::forms::{Desk, fill};
use super::{Input, Shared, User, ok, with_company, with_ledger};

#[derive(Deserialize)]
struct Named {
    name: String,
}

pub fn routes() -> Router<Shared> {
    let upload = Router::new()
        .route("/attachments/{what}/{id}", post(attach))
        .layer(DefaultBodyLimit::max(ATTACHMENT_LIMIT + 1));
    Router::new()
        .route("/history/{what}/{id}", get(history))
        .route("/changes", get(all_changes))
        .route("/attachments/{what}/{id}", get(attachments))
        .route(
            "/attachments/{what}/{id}/{file}",
            get(download).delete(remove),
        )
        .route("/documents/{id}/duplicate", post(duplicate))
        .route("/stock-documents/{id}/duplicate", post(duplicate_stock))
        .route("/entry-source/{id}", get(source))
        .route("/document-source/{id}", get(source_of_document))
        .route("/per-diem/{id}/travel", get(travel))
        .route("/fiscal-changes", get(changes).post(change))
        .route(
            "/fiscal-changes/{id}",
            axum::routing::put(modify_change).delete(delete_change),
        )
        .route("/fiscal-changes/{id}/d700", get(offer_700).post(file_700))
        .route("/fiscal-changes/{id}/d700/form", post(form_700))
        .merge(upload)
}

async fn history(
    State(shared): State<Shared>,
    Path((code, what, id)): Path<(String, String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.record_history(&what, id)?)).await
}

#[derive(Deserialize)]
struct After {
    #[serde(default)]
    after: i64,
}

/// What changed after a number, in the order in which it happened.
async fn all_changes(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<After>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.changes(q.after, 1000)?)).await
}

async fn attachments(
    State(shared): State<Shared>,
    Path((code, what, id)): Path<(String, String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.attachments(&what, id)?)).await
}

async fn attach(
    State(shared): State<Shared>,
    Path((code, what, id)): Path<(String, String, i64)>,
    User(user): User,
    Query(q): Query<Named>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    // A form of another web site cannot send this type.
    let kind = headers.get(header::CONTENT_TYPE);
    if kind.is_none_or(|k| k != "application/octet-stream") {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    with_ledger(shared, code, move |l| {
        ok(l.attach(&user, &what, id, &q.name, &body)?)
    })
    .await
}

/// A file name in a header, with every byte outside letters, digits, dot and dash escaped.
fn encoded(name: &str) -> String {
    let mut out = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b".-_".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Always a download of unknown type, so a browser never shows the content as a page.
async fn download(
    State(shared): State<Shared>,
    Path((code, what, id, file)): Path<(String, String, i64, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let (name, content) = l.attachment(&what, id, file)?;
        let disposition = format!("attachment; filename*=UTF-8''{}", encoded(&name));
        Ok((
            [
                (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
                (header::CONTENT_DISPOSITION, disposition),
            ],
            content,
        )
            .into_response())
    })
    .await
}

async fn remove(
    State(shared): State<Shared>,
    Path((code, what, id, file)): Path<(String, String, i64, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.delete_attachment(&user, &what, id, file)?)
    })
    .await
}

async fn duplicate(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    let today = chrono::Local::now().date_naive();
    with_ledger(shared, code, move |l| {
        ok(l.duplicate_document(&user, id, today)?)
    })
    .await
}

async fn duplicate_stock(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    let today = chrono::Local::now().date_naive();
    with_ledger(shared, code, move |l| {
        ok(l.duplicate_stock_document(&user, id, today)?)
    })
    .await
}

async fn source(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| ok(l.entry_source(id)?)).await
}

async fn source_of_document(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.document_source(id)?)).await
}

async fn changes(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.fiscal_changes()?)).await
}

async fn change(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(change): Input<FiscalChange>,
) -> Response {
    let today = chrono::Local::now().date_naive();
    with_ledger(shared, code, move |l| {
        ok(l.save_fiscal_change(&user, None, &change, today)?)
    })
    .await
}

async fn modify_change(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(change): Input<FiscalChange>,
) -> Response {
    let today = chrono::Local::now().date_naive();
    with_ledger(shared, code, move |l| {
        ok(l.save_fiscal_change(&user, Some(id), &change, today)?)
    })
    .await
}

#[derive(Deserialize)]
struct TurnoverPeriod {
    from: Option<chrono::NaiveDate>,
    to: Option<chrono::NaiveDate>,
}

/// The reasons that declaration 700 has for the change, and the turnover of a period.
async fn offer_700(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Query(q): Query<TurnoverPeriod>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let changes = l.fiscal_changes()?;
        let change = changes.iter().find(|c| c.id == id);
        let change = change.ok_or(Error::UnknownRecord("Modificarea"))?;
        let turnover = match (q.from, q.to) {
            (Some(from), Some(to)) => Some(l.vat_turnover(from, to)?),
            _ => None,
        };
        ok(json!({ "reasons": reasons(&change.kind, &change.value), "turnover": turnover }))
    })
    .await
}

async fn form_700(
    desk: Desk,
    Path((code, id)): Path<(String, i64)>,
    Input(request): Input<Request700>,
) -> Response {
    let request = Request700 {
        change: id,
        ..request
    };
    fill(desk, code, move |company, l| l.form_700(company, &request)).await
}

async fn file_700(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Input(request): Input<Request700>,
) -> Response {
    let request = Request700 {
        change: id,
        ..request
    };
    with_company(shared, code, move |company, l| {
        ok(l.declaration_700_xml(company, &request)?)
    })
    .await
}

async fn delete_change(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(
        shared,
        code,
        move |l| ok(l.delete_fiscal_change(&user, id)?),
    )
    .await
}

async fn travel(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| ok(l.travel_amounts(id)?)).await
}
