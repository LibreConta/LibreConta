//! Declarations and the tool of ANAF: the check, the official PDF, and the signature.

use std::path::PathBuf;

use axum::extract::{DefaultBodyLimit, Path, State};
use axum::response::Response;
use axum::routing::post;
use axum::{Extension, Router};
use libreconta_core::{Error, base64};
use serde::Deserialize;
use serde_json::json;

use super::{Input, Shared, blocking, ok, with_ledger};
use crate::anaf_tool::{AnafTool, Wish, has_screen};
use crate::folder::Near;

/// A SAF-T file can be large.
const LIMIT: usize = 256 * 1024 * 1024;

#[derive(Deserialize)]
struct Wanted {
    name: String,
    xml: String,
    #[serde(default)]
    pdf: bool,
    /// A ZIP to put in the PDF, in base64. The yearly statements need one.
    #[serde(default)]
    archive: String,
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/declaration-check", post(check))
        .route("/declaration-sign", post(sign))
        .layer(DefaultBodyLimit::max(LIMIT))
}

/// Where the company keeps its declarations.
pub(super) fn folder(shared: &Shared, code: &str) -> Result<PathBuf, Error> {
    let companies = shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // The company is looked up first, so the code is one the program gave.
    let company = companies.get(code)?;
    Ok(companies.folder().join(company.code).join("declaratii"))
}

impl Wanted {
    fn archive(&self) -> Result<Option<Vec<u8>>, Error> {
        match self.archive.as_str() {
            "" => Ok(None),
            text => base64::decode(text)
                .map(Some)
                .ok_or(Error::Refused("Arhiva nu este bună")),
        }
    }
}

async fn check(
    State(shared): State<Shared>,
    Extension(tool): Extension<AnafTool>,
    Extension(Near(near)): Extension<Near>,
    Path(code): Path<String>,
    Input(wanted): Input<Wanted>,
) -> Response {
    // Without the tool the file is simply not checked, and there is no PDF.
    if tool.folder().is_none() {
        return with_ledger(shared, code, |_| ok(json!({ "tool": false }))).await;
    }
    blocking(move || {
        let archive = wanted.archive()?;
        let wish = if wanted.pdf {
            Wish::Pdf(archive.as_deref())
        } else {
            Wish::Check(archive.as_deref())
        };
        let verdict = tool.check(&folder(&shared, &code)?, &wanted.name, &wanted.xml, wish)?;
        ok(json!({
            "tool": true,
            "accepted": verdict.accepted,
            "remarks": verdict.remarks,
            "validator": verdict.validator,
            "newer": verdict.newer,
            "looked": tool.own().then(|| tool.kit.looked()).flatten(),
            // Whether the window of the tool can open before the eyes of the user.
            "window": near && has_screen(),
            "pdf": verdict.pdf.as_deref().map(base64::encode),
        }))
    })
    .await
}

async fn sign(
    State(shared): State<Shared>,
    Extension(tool): Extension<AnafTool>,
    Extension(Near(near)): Extension<Near>,
    Path(code): Path<String>,
    Input(wanted): Input<Wanted>,
) -> Response {
    blocking(move || {
        if !near || !has_screen() {
            return Err(Error::Refused(
                "Fereastra DUKIntegrator se deschide numai pe calculatorul programului. Semnați fișierul descărcat cu DUKIntegrator de pe calculatorul dvs.",
            )
            .into());
        }
        let archive = wanted.archive()?;
        let folder = folder(&shared, &code)?;
        let place = tool.sign(&folder, &wanted.name, &wanted.xml, archive.as_deref())?;
        // The signed PDF appears there, and the user needs it for SPV.
        let _ = crate::folder::show(&place, Near(near));
        ok(json!({ "folder": place }))
    })
    .await
}
