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
use crate::anaf_tool::{AnafTool, Wish};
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
fn folder(shared: &Shared, code: &str) -> Result<PathBuf, Error> {
    let companies = shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // The company is looked up first, so the code is one the program gave.
    let company = companies.get(code)?;
    Ok(companies.folder().join(company.code).join("declaratii"))
}

async fn check(
    State(shared): State<Shared>,
    Extension(tool): Extension<AnafTool>,
    Path(code): Path<String>,
    Input(wanted): Input<Wanted>,
) -> Response {
    // Without the tool the file is simply not checked, but a PDF cannot be made.
    if tool.folder().is_none() && !wanted.pdf {
        return with_ledger(shared, code, |_| ok(json!({ "tool": false }))).await;
    }
    blocking(move || {
        let archive = match wanted.archive.as_str() {
            "" => None,
            text => Some(base64::decode(text).ok_or(Error::Refused("Arhiva nu este bună"))?),
        };
        let wish = if wanted.pdf {
            Wish::Pdf(archive.as_deref())
        } else {
            Wish::Check
        };
        let verdict = tool.check(&folder(&shared, &code)?, &wanted.name, &wanted.xml, wish)?;
        let pdf = verdict.pdf.as_ref().map(std::fs::read).transpose();
        let pdf = pdf.map_err(Error::from)?;
        ok(json!({
            "tool": true,
            "accepted": verdict.accepted,
            "remarks": verdict.remarks,
            "pdf": pdf.map(|bytes| base64::encode(&bytes)),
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
        if !near {
            return Err(Error::Refused(
                "Fereastra DUKIntegrator se deschide numai pe calculatorul programului. Semnați fișierul descărcat cu DUKIntegrator de pe calculatorul dvs.",
            )
            .into());
        }
        ok(tool.sign(&folder(&shared, &code)?, &wanted.name, &wanted.xml)?)
    })
    .await
}
