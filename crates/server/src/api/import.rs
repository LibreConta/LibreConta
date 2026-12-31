//! Routes of "Import date" and of the XML export. A file travels as the body of the
//! request, and its name is used only for its format.

use std::collections::BTreeMap;
use std::sync::PoisonError;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use chrono::NaiveDate;
use libreconta_core::Error;
use libreconta_core::import::{ImportKind, ImportOptions};
use libreconta_core::import_file::{FILE_LIMIT, field_name, read_laid};
use libreconta_core::users::{Operation, User as Account};
use serde::Deserialize;
use serde_json::json;

use super::access::Identity;

use super::documents::Nothing;
use super::{Input, Shared, User, blocking, ok, with_company, with_ledger};

#[derive(Deserialize)]
struct FileQuery {
    file: String,
    kind: Option<ImportKind>,
    /// `ImportOptions` as JSON.
    #[serde(default)]
    options: String,
}

#[derive(Deserialize)]
struct Range {
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    /// One invoice or order only.
    id: Option<i64>,
}

/// The screens that a row could reach and the user may not add to.
pub(super) fn closed_screens(user: &Account, code: &str) -> Vec<&'static str> {
    let may = |screens: &[&str], operation| user.check(Some(code), screens, operation).is_ok();
    let mut closed: Vec<&'static str> = ["purchasesFx", "salesFx", "cashFx", "bankFx"]
        .into_iter()
        .filter(|screen| !may(&[screen], Operation::Add))
        .collect();
    // A file of invoices updates the partners only for who may change them.
    closed.extend(
        ["suppliers", "customers"]
            .into_iter()
            .filter(|screen| !may(&[screen], Operation::Modify)),
    );
    if !may(&["cash", "bank"], Operation::Pay) {
        closed.push("pay");
    }
    closed
}

pub fn routes() -> Router<Shared> {
    let files = Router::new()
        .route("/imports", post(import))
        .route("/imports/preview", post(preview))
        .route("/imports/columns", post(columns))
        .layer(DefaultBodyLimit::max(FILE_LIMIT + 1));
    Router::new()
        .route("/imports", get(batches))
        .route("/imports/{id}", delete(undo))
        .route("/imports/{id}/validation", post(validate))
        .route("/exports/{kind}", get(export))
        .merge(files)
}

/// A form of another web site cannot send this type.
fn not_a_file(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .is_none_or(|k| k != "application/octet-stream")
}

async fn batches(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.import_batches()?)).await
}

/// The columns of a DBF or CSV file and the fields they can go to.
async fn columns(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<FileQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if not_a_file(&headers) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    with_ledger(shared, code, move |_| {
        let layout = options(&q.options)?.layout();
        let data = read_laid(&q.file, &body, layout)?;
        let fields = q.kind.map_or(&[][..], ImportKind::fields);
        // A column named like a field is proposed for it.
        let proposed: BTreeMap<&str, String> = data
            .columns
            .iter()
            .map(|c| {
                let own = q.kind.map_or_else(|| field_name(c), |k| k.field_for(c));
                (c.as_str(), own)
            })
            .filter(|(_, own)| fields.contains(&own.as_str()))
            .collect();
        ok(json!({
            "columns": data.columns,
            "fields": fields,
            "proposed": proposed,
            "records": data.records.len(),
        }))
    })
    .await
}

struct Request {
    kind: ImportKind,
    file: String,
    options: ImportOptions,
}

fn options(sent: &str) -> Result<ImportOptions, Error> {
    if sent.is_empty() {
        return Ok(ImportOptions::default());
    }
    serde_json::from_str(sent)
        .map_err(|_| Error::Invalid("Opțiunile importului nu sunt valide".to_owned()))
}

fn request(q: FileQuery) -> Result<Request, Error> {
    Ok(Request {
        kind: q.kind.ok_or(Error::MissingField("Destinația"))?,
        options: options(&q.options)?,
        file: q.file,
    })
}

async fn run(
    shared: Shared,
    code: String,
    user: User,
    who: Identity,
    q: FileQuery,
    body: Bytes,
    preview: bool,
) -> Response {
    blocking(move || {
        let Request {
            kind,
            file,
            mut options,
        } = request(q)?;
        // The lock of the company list is not held while the file is worked through.
        let (tax_code, mut ledger) = {
            let companies = shared.lock().unwrap_or_else(PoisonError::into_inner);
            (companies.get(&code)?.tax_code, companies.ledger(&code)?)
        };
        options.company_tax_code = tax_code;
        options.closed_screens = closed_screens(&who.0, &code);
        let data = read_laid(&file, &body, options.layout())?;
        if preview {
            ok(ledger.preview_import(&user.0, kind, &file, &data, &options)?)
        } else {
            ok(ledger.import(&user.0, kind, &file, &data, &options)?)
        }
    })
    .await
}

async fn preview(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    user: User,
    Extension(who): Extension<Identity>,
    Query(q): Query<FileQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if not_a_file(&headers) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    run(shared, code, user, who, q, body, true).await
}

async fn import(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    user: User,
    Extension(who): Extension<Identity>,
    Query(q): Query<FileQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if not_a_file(&headers) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    run(shared, code, user, who, q, body, false).await
}

async fn undo(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.undo_import(&user, id)?)).await
}

async fn validate(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.validate_import(&user, id)?)).await
}

async fn export(
    State(shared): State<Shared>,
    Path((code, kind)): Path<(String, ImportKind)>,
    Query(range): Query<Range>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        let today = chrono::Local::now().date_naive();
        let (name, xml) =
            ledger.export_file(kind, company, range.from, range.to, range.id, today)?;
        Ok((
            [
                (
                    header::CONTENT_TYPE,
                    "application/xml; charset=utf-8".to_owned(),
                ),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{name}\""),
                ),
            ],
            xml,
        )
            .into_response())
    })
    .await
}
