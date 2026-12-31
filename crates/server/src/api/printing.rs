//! Print settings and the bank account of a printed invoice.

use axum::Router;
use axum::extract::{Extension, Path, State};
use axum::response::Response;
use axum::routing::{get, put};
use libreconta_core::printing::PrintSettings;
use libreconta_core::users::Operation;
use serde::Deserialize;

use super::access::Identity;
use super::{Input, Shared, User, ok, with_company, with_ledger};

#[derive(Deserialize)]
struct Account {
    account: String,
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/print-settings", get(settings).put(save_settings))
        .route("/documents/{id}/print-account", put(account))
}

async fn settings(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.print_settings()?)).await
}

async fn save_settings(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(settings): Input<PrintSettings>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_print_settings(&user, &settings)?)
    })
    .await
}

async fn account(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Extension(who): Extension<Identity>,
    Input(chosen): Input<Account>,
) -> Response {
    // The same right as `PUT /print-settings`.
    let may_add = who
        .0
        .check(Some(&code), &["settings", "companyInfo"], Operation::Modify)
        .is_ok();
    with_company(shared, code, move |company, ledger| {
        ok(ledger.set_invoice_account(&user, company, id, &chosen.account, may_add)?)
    })
    .await
}
