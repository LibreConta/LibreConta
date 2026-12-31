//! Routes of "Memento", the alerts and the branches.

use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, put};
use axum::{Extension, Json};
use chrono::{DateTime, Local, NaiveDate};
use libreconta_core::Error;
use libreconta_core::company::Company;
use libreconta_core::ledger::Ledger;
use libreconta_core::reminder::{Alert, AlertSettings};
use libreconta_core::users::Operation;
use serde::Deserialize;

use super::access::Identity;
use super::documents::Nothing;
use super::einvoice::Spv;
use super::trade::resource;
use super::{Input, Shared, User, ok, with_company, with_ledger};

#[derive(Deserialize)]
struct Assignment {
    branch: Option<i64>,
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .merge(resource(
            "/reminders",
            Ledger::reminders,
            Ledger::save_reminder,
            Ledger::delete_reminder,
        ))
        .merge(resource(
            "/branches",
            Ledger::branches,
            Ledger::save_branch,
            Ledger::delete_branch,
        ))
        .route("/alert-settings", get(settings).put(save_settings))
        .route("/alerts", get(alerts))
        .route("/alerts/{id}/done", put(done))
        .route("/employee-branches", get(assignments))
        .route("/employees/{id}/branch", put(assign))
}

async fn settings(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.alert_settings()?)).await
}

async fn save_settings(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(settings): Input<AlertSettings>,
) -> Response {
    with_ledger(shared, code, move |l| {
        l.save_alert_settings(&user, &settings)?;
        ok(l.start_invoice_alerts(Local::now().date_naive())?)
    })
    .await
}

async fn done(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.clear_alert(&user, id)?)).await
}

/// How long before its end the access to ANAF asks for the certificate.
const CERTIFICATE_DAYS: i64 = 30;

/// About once a year ANAF wants the certificate again; then the access stops by itself.
fn certificate_alert(
    spv: &Spv,
    company: &Company,
    today: NaiveDate,
) -> Result<Option<Alert>, Error> {
    let now = Local::now().timestamp();
    let due = spv
        .store()
        .certificate_due(company, now, CERTIFICATE_DAYS * 86_400)?;
    Ok(due
        .and_then(|at| DateTime::from_timestamp(at, 0))
        .map(|at| {
            let date = at.with_timezone(&Local).date_naive();
            Alert {
                kind: "anaf",
                date,
                text: "Accesul la ANAF cere din nou certificatul digital: e-Facturi, Configurare, \
                       „Conectez din nou”"
                    .to_owned(),
                days_left: (date - today).num_days(),
                document: None,
            }
        }))
}

/// Each alert is shown only to those who may see where it comes from.
async fn alerts(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(Identity(user)): Extension<Identity>,
    Extension(spv): Extension<Arc<Spv>>,
) -> Response {
    let company = code.clone();
    let response = with_company(shared, code, move |of, l| {
        let may = |screen| {
            user.check(Some(&company), &[screen], Operation::Read)
                .is_ok()
        };
        let today = Local::now().date_naive();
        let mut alerts = l.alerts(today)?;
        if user.admin {
            alerts.extend(certificate_alert(&spv, of, today)?);
        }
        alerts.retain(|a| match a.kind {
            "sale" => may("sales"),
            "purchase" => may("purchases"),
            _ => may("reminders"),
        });
        Ok(axum::response::IntoResponse::into_response(Json(alerts)))
    });
    response.await
}

async fn assignments(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.employee_branches()?)).await
}

async fn assign(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(to): Input<Assignment>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.set_employee_branch(&user, id, to.branch)?)
    })
    .await
}
