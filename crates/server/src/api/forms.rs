//! The editable forms of ANAF: a declaration is written into the form, and the form opens.

use std::io::{Cursor, Write};

use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::post;
use axum::{Extension, Router};
use libreconta_core::anaf_form::Filled;
use libreconta_core::company::Company;
use libreconta_core::ledger::Ledger;
use libreconta_core::period::Month;
use libreconta_core::{Error, Result, base64};
use serde_json::json;
use zip::write::SimpleFileOptions;

use super::declaration_files::folder;
use super::{Shared, blocking, ok};
use crate::anaf_forms::{LaidOut, Shelf, packet_of};
use crate::folder::{Near, open_file};

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/d300/{month}/form", post(form_300))
        .route("/d301/{month}/form", post(form_301))
        .route("/d390/{month}/form", post(form_390))
        .route("/d394/{month}/form", post(form_394))
        .route("/d398/{month}/form", post(form_398))
        .route("/form-open/{kind}/{period}", post(open))
}

/// What every form needs besides its declaration.
pub(super) type Desk = (State<Shared>, Extension<Shelf>, Extension<Near>);

/// Fills the form of a company and says where it stands. Somebody at another computer gets both
/// files, because nothing can open there by itself.
pub(super) async fn fill<F>(desk: Desk, code: String, make: F) -> Response
where
    F: FnOnce(&Company, &Ledger) -> Result<Filled> + Send + 'static,
{
    let (State(shared), Extension(shelf), Extension(Near(near))) = desk;
    blocking(move || {
        let (company, ledger) = {
            let companies = shared
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (companies.get(&code)?, companies.ledger(&code)?)
        };
        let place = folder(&shared, &code)?;
        let made = make(&company, &ledger).and_then(|filled| {
            let laid = shelf.lay_out(&place, &filled)?;
            Ok((filled, laid))
        });
        let (filled, laid) = match made {
            // The page then offers the official XML, which needs no form.
            Err(Error::NoForm(why)) => return ok(json!({ "missing": why })),
            made => made?,
        };
        let here = near && !crate::service::runs();
        ok(json!({
            "place": laid.place,
            "open": filled.open,
            "near": here,
            "folder": here.then(|| laid.folder.clone()),
            "name": format!("{}.zip", filled.form_name.trim_end_matches(".pdf")),
            "zip": if here { None } else { Some(base64::encode(&packed(&laid)?)) },
        }))
    })
    .await
}

fn packed(laid: &LaidOut) -> Result<Vec<u8>> {
    let bad = |_| Error::Refused("Arhiva cu formularul nu a putut fi făcută");
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for file in [&laid.packet, &laid.form] {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        zip.start_file(name, SimpleFileOptions::default())
            .map_err(bad)?;
        zip.write_all(&std::fs::read(file)?)?;
    }
    Ok(zip.finish().map_err(bad)?.into_inner())
}

async fn form_300(desk: Desk, Path((code, month)): Path<(String, Month)>) -> Response {
    fill(desk, code, move |c, l| l.form_300(c, month)).await
}

async fn form_301(desk: Desk, Path((code, month)): Path<(String, Month)>) -> Response {
    fill(desk, code, move |c, l| l.form_301(c, month)).await
}

async fn form_394(desk: Desk, Path((code, month)): Path<(String, Month)>) -> Response {
    fill(desk, code, move |c, l| l.form_394(c, month)).await
}

async fn form_398(desk: Desk, Path((code, month)): Path<(String, Month)>) -> Response {
    fill(desk, code, move |c, l| l.form_398(c, month)).await
}

async fn form_390(desk: Desk, Path((code, month)): Path<(String, Month)>) -> Response {
    fill(desk, code, move |c, l| l.form_390(c, month)).await
}

async fn open(
    State(shared): State<Shared>,
    Extension(near): Extension<Near>,
    Path((code, kind, period)): Path<(String, String, String)>,
) -> Response {
    blocking(move || {
        let folder = folder(&shared, &code)?;
        open_file(&packet_of(&folder, &kind, &period)?, near)?;
        ok(json!({}))
    })
    .await
}
