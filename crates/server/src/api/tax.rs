//! Routes of the profit and micro taxes and of declaration 100.

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use libreconta_core::d100::{Obligation, declaration_100_xml};
use libreconta_core::period::Month;
use libreconta_core::tax::{TaxInput, TaxSettings};
use serde::Deserialize;

use super::forms::{Desk, fill};
use super::rest_tax::OfMonth;
use super::{Input, Shared, User, ok, with_company, with_ledger};

#[derive(Deserialize)]
struct Quarter {
    month: Month,
}

#[derive(Deserialize)]
struct Export {
    month: Month,
    rows: Vec<Obligation>,
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/tax", get(statement))
        .route("/tax/settings", get(settings).put(save_settings))
        .route("/tax/regime", get(regime))
        .route("/tax/input", put(save_input))
        .route("/closing-turnover", get(turnover))
        .route("/closed-month", get(closed))
        .route("/d100", get(declaration).put(save_declaration))
        .route("/d100/refresh", post(refresh_declaration))
        .route("/d100/xml", post(export))
        .route("/d100/form", post(form))
}

async fn statement(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<OfMonth>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let month = q.month.map_or_else(|| l.current_month(), Ok)?;
        ok(l.tax_statement_of(month)?)
    })
    .await
}

/// The steps of a month that is over.
async fn closed(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Quarter>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.closed_month(q.month)?)).await
}

async fn settings(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.tax_settings()?)).await
}

/// Which of the two tax pages a month has.
async fn regime(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Quarter>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.regime_booked(q.month)?)).await
}

async fn save_settings(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(settings): Input<TaxSettings>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_tax_settings(&user, &settings)?)
    })
    .await
}

async fn turnover(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.closing_turnover()?)).await
}

async fn save_input(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(input): Input<TaxInput>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.save_tax_input(&user, &input)?)).await
}

async fn declaration(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Quarter>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.declaration_100(q.month)?)).await
}

async fn save_declaration(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(typed): Input<Export>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_declaration_100(&user, typed.month, &typed.rows)?)
    })
    .await
}

async fn refresh_declaration(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(q): Input<Quarter>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.refresh_declaration_100(&user, q.month)?)
    })
    .await
}

/// The XML file. The declarant is the representative of the payroll settings.
async fn form(desk: Desk, Path(code): Path<String>, Input(request): Input<Export>) -> Response {
    fill(desk, code, move |company, l| {
        l.form_100(company, request.month, &request.rows)
    })
    .await
}

async fn export(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Input(request): Input<Export>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        let signer = ledger.payroll_settings()?.representative;
        let xml = declaration_100_xml(company, &signer, request.month, &request.rows)?;
        let name = format!("attachment; filename=\"D100_{}.xml\"", request.month);
        Ok((
            [
                (header::CONTENT_TYPE, "application/xml".to_owned()),
                (header::CONTENT_DISPOSITION, name),
            ],
            xml,
        )
            .into_response())
    })
    .await
}
