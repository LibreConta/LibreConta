//! Routes of the printed documents, the bank statement import, the settlements, the line
//! import, the order files and the daily files of cash registers. A file travels as the
//! body of the request, and its name is used only for its format.

use std::collections::BTreeMap;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::{Local, NaiveDate};
use libreconta_core::account::Symbol;
use libreconta_core::bank_import::Posted;
use libreconta_core::bank_payments::{PaymentBatch, PaymentChoices, payment_file};
use libreconta_core::currency::Rate;
use libreconta_core::detail_import::DetailOptions;
use libreconta_core::document::Direction;
use libreconta_core::document_extra::Mark;
use libreconta_core::fx_treasury::FxPayment;
use libreconta_core::import_file::FILE_LIMIT;
use libreconta_core::mail_draft::{Draft, mail_drafts};
use libreconta_core::money::Money;
use libreconta_core::partner_report::ReportQuery;
use libreconta_core::purchase_tools::FreeVoucher;
use libreconta_core::treasury::Allocation;
use libreconta_core::z_file::read_z_file;
use libreconta_core::{Error, Result};
use serde::Deserialize;

use super::people::bank_file;
use super::route::{add, add_to, change, read, read_of, remove};
use super::{Input, Shared, User, ok, with_company, with_ledger};

#[derive(Deserialize)]
struct NoQuery {}

#[derive(Deserialize)]
struct Objects {
    #[serde(default)]
    use_of_objects: bool,
}

#[derive(Deserialize)]
struct Side {
    direction: Direction,
}

#[derive(Deserialize)]
struct Extra {
    #[serde(default)]
    receipts: i64,
    #[serde(default)]
    ref_rate: Option<Rate>,
}

#[derive(Deserialize)]
struct Marking {
    mark: Mark,
}

#[derive(Deserialize)]
struct Unpaid {
    unpaid: Money,
}

#[derive(Deserialize)]
struct Posting {
    account: Symbol,
    /// The currency of the statement of an account in currency.
    #[serde(default)]
    currency: String,
    lines: Vec<Posted>,
}

#[derive(Deserialize)]
struct StatementFile {
    account: Symbol,
    file: String,
    /// The columns of a CSV file, as JSON from field to column.
    #[serde(default)]
    columns: String,
}

#[derive(Deserialize)]
struct LineFile {
    file: String,
    /// `DetailOptions` as JSON.
    #[serde(default)]
    options: String,
    #[serde(default)]
    preview: bool,
}

#[derive(Deserialize)]
struct Drafts {
    drafts: Vec<Draft>,
}

/// A form of another web site cannot send this type.
fn not_a_file(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .is_none_or(|k| k != "application/octet-stream")
}

fn json<T: for<'a> Deserialize<'a> + Default>(text: &str) -> Result<T> {
    if text.is_empty() {
        return Ok(T::default());
    }
    serde_json::from_str(text)
        .map_err(|_| Error::Invalid("Opțiunile importului nu sunt valide".to_owned()))
}

async fn invoice(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_company(shared, code, move |company, ledger| {
        ok(ledger.print_invoice(company, id)?)
    })
    .await
}

async fn cash_paper(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        ok(ledger.cash_paper(company, id)?)
    })
    .await
}

#[derive(Deserialize)]
struct PaymentOfLine {
    /// `2` pays from the second account of the company.
    #[serde(default)]
    own: String,
    /// What the order is for, as the user wrote it.
    #[serde(default)]
    details: String,
    #[serde(default)]
    evidence: String,
    #[serde(flatten)]
    choices: PaymentChoices,
}

/// The payment order of one line of the bank register, as a file for the bank.
async fn payment_of_line(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Input(q): Input<PaymentOfLine>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        let (transfer, day) = ledger.line_transfer(company, id, &q.details, &q.evidence)?;
        let now = Local::now().naive_local();
        let batch = PaymentBatch {
            company,
            from: if q.own == "2" {
                &company.iban_2
            } else {
                &company.iban_1
            },
            transfers: &[transfer],
            stem: &format!("OP_{id}"),
            message: &format!("OP-{id}"),
            // A bank takes no day of the past.
            date: day.max(now.date()),
            now,
            salary: false,
        };
        bank_file(payment_file(&batch, &q.choices)?)
    })
    .await
}

async fn report(
    State(shared): State<Shared>,
    Path((code, direction)): Path<(String, Direction)>,
    Query(query): Query<ReportQuery>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        ok(ledger.partner_report(company, direction, &query)?)
    })
    .await
}

/// The drafts are built from what the browser shows; nothing is sent from here.
async fn drafts(
    State(shared): State<Shared>,
    Path((code, _)): Path<(String, Direction)>,
    Input(body): Input<Drafts>,
) -> Response {
    with_ledger(shared, code, move |_| {
        let archive = mail_drafts(&body.drafts)?;
        Ok((
            [
                (header::CONTENT_TYPE, "application/zip"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"mesaje.zip\"",
                ),
            ],
            archive,
        )
            .into_response())
    })
    .await
}

async fn statement_preview(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<StatementFile>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if not_a_file(&headers) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    with_ledger(shared, code, move |l| {
        let columns: BTreeMap<String, String> = json(&q.columns)?;
        ok(l.preview_statement(&q.account, &q.file, &body, &columns)?)
    })
    .await
}

async fn line_import(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Query(q): Query<LineFile>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if not_a_file(&headers) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    with_ledger(shared, code, move |l| {
        let options: DetailOptions = json(&q.options)?;
        ok(l.import_lines(&user, id, &q.file, &body, &options, q.preview)?)
    })
    .await
}

async fn order_xml(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        let xml = ledger.order_xml(company, id, today())?;
        Ok((
            [
                (
                    header::CONTENT_TYPE,
                    "application/xml; charset=utf-8".to_owned(),
                ),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"comanda-{id}.xml\""),
                ),
            ],
            xml,
        )
            .into_response())
    })
    .await
}

fn today() -> NaiveDate {
    Local::now().date_naive()
}

async fn order_file(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if not_a_file(&headers) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    with_company(shared, code, move |company, ledger| {
        ok(ledger.import_order_xml(&user, company, &body)?)
    })
    .await
}

async fn z_file(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if not_a_file(&headers) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    with_ledger(shared, code, move |_| ok(read_z_file(&body)?)).await
}

/// The account of an advance over a period.
#[derive(Deserialize)]
struct AdvancePeriod {
    account: Symbol,
    from: NaiveDate,
    to: NaiveDate,
}

pub fn routes() -> Router<Shared> {
    let files = Router::new()
        .route("/bank-import/preview", post(statement_preview))
        .route("/documents/{id}/line-import", post(line_import))
        .route("/order-files", post(order_file))
        .route("/z-files", post(z_file))
        .layer(DefaultBodyLimit::max(FILE_LIMIT + 1));
    Router::new()
        .route("/print/invoice/{id}", get(invoice))
        .route(
            "/print/expense-report",
            read(|l, q: AdvancePeriod| l.expense_report(&q.account, q.from, q.to)),
        )
        .route("/print/cash/{id}", get(cash_paper))
        .route("/treasury/lines/{id}/payment-file", post(payment_of_line))
        .route("/print/statement/{direction}", get(report))
        .route("/mail-drafts/{direction}", post(drafts))
        .route("/orders/{id}/xml", get(order_xml))
        .route(
            "/bank-import",
            add(|l, user, p: Posting| l.post_statement(user, &p.account, &p.currency, &p.lines)),
        )
        .route(
            "/documents/{id}/extra",
            read_of(|l, id, _: NoQuery| l.document_extra(id)).merge(change(
                |l, user, id, e: Extra| l.save_document_extra(user, id, e.receipts, e.ref_rate),
            )),
        )
        .route(
            "/documents/{id}/mark",
            add_to(|l, user, id, m: Marking| l.mark_document(user, id, m.mark)),
        )
        .route(
            "/document-marks",
            read(|l, q: Side| l.document_marks(q.direction)),
        )
        .route("/line-names", read(|l, q: Side| l.line_names(q.direction)))
        .route(
            "/documents/{id}/storno-targets",
            read_of(|l, id, _: NoQuery| l.storno_targets(id)),
        )
        .route(
            "/documents/{id}/storno-links",
            change(|l, user, id, lines: Vec<Allocation>| l.link_storno(user, id, &lines)),
        )
        .route(
            "/documents/{id}/currency-payment",
            add_to(|l, user, id, p: FxPayment| l.pay_from_currency(user, id, &p)),
        )
        .route(
            "/documents/{id}/free-consumption",
            read_of(|l, id, q: Objects| l.free_consumption(id, q.use_of_objects)).merge(add_to(
                |l, user, id, v: FreeVoucher| l.book_free_consumption(user, id, &v),
            )),
        )
        .route(
            "/documents/{id}/unpaid",
            change(|l, user, id, u: Unpaid| l.set_unpaid(user, id, u.unpaid)),
        )
        .route(
            "/payment-links/entry/{id}",
            remove(|l, user, id| l.unlink_entry(user, id).map(|_| ())),
        )
        .merge(files)
}
