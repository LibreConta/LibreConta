//! Routes of the setup, maintenance and printing functions of the third round.

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::get;
use chrono::NaiveDate;
use libreconta_core::beneficial::DeclarationInput;
use libreconta_core::cash_register::Tender;
use libreconta_core::money::Money;
use libreconta_core::opening_currency::OpeningCurrency;
use libreconta_core::print_form::PrintForm;

use super::route::{add, add_to, read, replace};
use super::{Input, Shared, User, ok, with_company};

#[derive(serde::Deserialize)]
struct NoQuery {}

#[derive(serde::Deserialize)]
struct Paid {
    #[serde(default)]
    tender: Tender,
    /// Instead of one way for the whole receipt, an amount for each.
    #[serde(default)]
    payments: Vec<Part>,
}

#[derive(serde::Deserialize)]
struct Part {
    tender: Tender,
    amount: Money,
}

impl From<Paid> for libreconta_core::cash_register::Paid {
    fn from(paid: Paid) -> Self {
        if paid.payments.is_empty() {
            return Self::Whole(paid.tender);
        }
        Self::Parts(
            paid.payments
                .into_iter()
                .map(|p| (p.tender, p.amount))
                .collect(),
        )
    }
}

#[derive(serde::Deserialize)]
struct InCurrency {
    currency: String,
}

#[derive(serde::Deserialize)]
struct Interval {
    from: NaiveDate,
    to: NaiveDate,
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route(
            "/accounts/chart",
            add(|l, user, _: NoQuery| l.update_chart(user)),
        )
        .route(
            "/opening-currencies",
            read(|l, _: NoQuery| l.opening_currencies()),
        )
        .route(
            "/opening-currency",
            read(|l, q: InCurrency| l.opening_in_currency(&q.currency)).merge(replace(
                |l, user, line: OpeningCurrency| l.set_opening_currency(user, &line),
            )),
        )
        .route(
            "/documents/{id}/receipt",
            add_to(|l, user, id, body: Paid| l.send_receipt(user, id, body)),
        )
        .route(
            "/documents/{id}/receipt-answer",
            add_to(|l, user, id, _: NoQuery| l.receipt_answer(user, id)),
        )
        .route(
            "/print-forms",
            read(|l, _: NoQuery| l.print_forms()).merge(replace(|l, user, form: PrintForm| {
                l.save_print_form(user, &form)
            })),
        )
        .route(
            "/beneficial-declaration",
            get(beneficial).put(save_beneficial),
        )
        .route(
            "/entry-marks",
            read(|l, q: Interval| l.entry_marks(q.from, q.to)),
        )
}

/// The declaration names the company, so it needs more than its books.
async fn beneficial(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_company(shared, code, |company, l| {
        ok(l.beneficial_declaration(company)?)
    })
    .await
}

async fn save_beneficial(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(input): Input<DeclarationInput>,
) -> Response {
    with_company(shared, code, move |_, l| {
        ok(l.save_beneficial_declaration(&user, &input)?)
    })
    .await
}
