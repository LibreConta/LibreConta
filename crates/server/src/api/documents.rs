//! Routes of purchases, sales, treasury and the VAT reports.

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::routing::{get, post, put};
use chrono::{Local, NaiveDate};
use libreconta_core::Error;
use libreconta_core::account::Symbol;
use libreconta_core::decimal::{Percent, Price, Quantity};
use libreconta_core::document::{Direction, DocumentFilter, DocumentHeader, NewLine, line_amounts};
use libreconta_core::ledger::Ledger;
use libreconta_core::money::Money;
use libreconta_core::options::gross_total;
use libreconta_core::stock::Markups;
use libreconta_core::treasury::{Allocation, CashLine, NewPayment};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Input, Period, Shared, User, ok, with_ledger};

fn today() -> NaiveDate {
    Local::now().date_naive()
}

#[derive(Deserialize)]
struct ListQuery {
    direction: Direction,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    partner: Option<i64>,
    validated: Option<bool>,
}

#[derive(Deserialize)]
struct Chosen {
    ids: Vec<i64>,
}

#[derive(Deserialize)]
struct Devalidation {
    #[serde(default)]
    delete_payments: bool,
}

/// A body with nothing to say. It keeps other web sites from sending the request.
#[derive(Deserialize)]
pub(super) struct Nothing {}

#[derive(Deserialize)]
struct OpenQuery {
    direction: Direction,
    partner: i64,
}

/// Text, so that a typing mistake gets the program's own message.
#[derive(Deserialize)]
struct AmountQuery {
    quantity: String,
    price: String,
    rate: String,
    value: Option<String>,
    vat: Option<String>,
    total: Option<String>,
    #[serde(default)]
    untaxed: bool,
    /// The amounts of a sale start from the price with VAT.
    #[serde(default)]
    gross: bool,
    #[serde(default)]
    keep_total: bool,
}

#[derive(Deserialize)]
struct RegisterQuery {
    account: Symbol,
    from: NaiveDate,
    to: NaiveDate,
}

#[derive(Deserialize)]
struct At {
    date: NaiveDate,
}

/// A sale or a sale line with its markup.
#[derive(Serialize)]
struct Marked<T> {
    #[serde(flatten)]
    record: T,
    markup: Option<Money>,
}

fn markups(ledger: &Ledger, direction: Direction) -> libreconta_core::Result<Markups> {
    match direction {
        Direction::In => Ok(Markups::default()),
        Direction::Out => ledger.sale_markups(),
    }
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/documents", get(documents).post(add_document))
        .route("/documents/validation", post(validate))
        .route(
            "/documents/{id}",
            get(document).put(update_document).delete(delete_document),
        )
        .route("/documents/{id}/lines", post(add_line))
        .route(
            "/documents/{id}/lines/{line}",
            put(update_line).delete(delete_line),
        )
        .route("/documents/{id}/devalidation", post(devalidate))
        .route("/documents/{id}/entries", get(document_entries))
        .route("/documents/{id}/storno", post(storno))
        .route("/documents/{id}/payment", get(payment_defaults).post(pay))
        .route("/documents/{id}/settlement", post(settle))
        .route("/open-documents", get(open_documents))
        .route("/sale-number", get(sale_number))
        .route("/line-amounts", get(amounts))
        .route("/units", get(units))
        .route("/treasury", get(register))
        .route("/treasury/lines", post(add_cash_line))
        .route("/treasury/day/delete", post(delete_cash_day))
        .route("/treasury/day/move", post(move_cash_day))
        .route(
            "/treasury/lines/{id}",
            get(cash_line)
                .put(change_cash_line)
                .delete(delete_cash_line),
        )
        .route("/vat-journal/{direction}", get(vat_journal))
        .route("/vat-return", get(vat_return))
        .route("/statements/{direction}", get(statements))
}

#[derive(Deserialize)]
struct NumberQuery {
    #[serde(rename = "type", default)]
    kind: String,
    date: NaiveDate,
}

/// The number that the form of a new sale proposes; saving without one gives the same.
async fn sale_number(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Query(q): Query<NumberQuery>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.proposed_sale_number(&user, &q.kind, q.date)?)
    })
    .await
}

async fn documents(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<ListQuery>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let filter = DocumentFilter {
            from: q.from,
            to: q.to,
            partner: q.partner,
            validated: q.validated,
        };
        let mut documents = l.documents(q.direction, &filter)?;
        // The transport invoices typed inside a purchase show only there.
        let inside = l.associated_documents()?;
        documents.retain(|d| !inside.contains(&d.id));
        // Documents in currency have their own screens.
        let currency: Vec<i64> = l
            .fx_documents(q.direction, &filter)?
            .iter()
            .map(|d| d.document.id)
            .collect();
        documents.retain(|d| !currency.contains(&d.id));
        let markups = markups(l, q.direction)?.documents;
        let marked: Vec<_> = documents
            .into_iter()
            .map(|record| Marked {
                markup: markups.get(&record.id).copied(),
                record,
            })
            .collect();
        ok(marked)
    })
    .await
}

/// What the reference program says to a typed due date before that of the document. A purchase that comes in
/// late is due from the date on the document. An imported invoice keeps its own due date.
fn due_after(header: &DocumentHeader) -> Result<(), Error> {
    match header.due {
        Some(due) if due < header.document_date.unwrap_or(header.date) => Err(Error::Refused(
            "Data scadentă este anterioară datei documentului",
        )),
        _ => Ok(()),
    }
}

async fn add_document(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(header): Input<DocumentHeader>,
) -> Response {
    with_ledger(shared, code, move |l| {
        due_after(&header)?;
        ok(l.save_document(&user, None, &header)?)
    })
    .await
}

async fn document(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| {
        let document = l.document(id)?;
        let markups = markups(l, document.header.direction)?;
        let lines: Vec<_> = l
            .lines(id)?
            .into_iter()
            .map(|record| Marked {
                markup: markups.lines.get(&record.id).copied(),
                record,
            })
            .collect();
        ok(json!({
            "document": document,
            "lines": lines,
            "payments": l.payments(id)?,
        }))
    })
    .await
}

async fn update_document(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(header): Input<DocumentHeader>,
) -> Response {
    with_ledger(shared, code, move |l| {
        due_after(&header)?;
        ok(l.save_document(&user, Some(id), &header)?)
    })
    .await
}

async fn delete_document(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_document(&user, id)?)).await
}

async fn add_line(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(line): Input<NewLine>,
) -> Response {
    with_ledger(shared, code, move |l| {
        l.confirm_line(&user, id, &line)?;
        ok(l.save_line(&user, id, None, &line)?)
    })
    .await
}

async fn update_line(
    State(shared): State<Shared>,
    Path((code, id, line_id)): Path<(String, i64, i64)>,
    User(user): User,
    Input(line): Input<NewLine>,
) -> Response {
    with_ledger(shared, code, move |l| {
        l.confirm_line(&user, id, &line)?;
        ok(l.save_line(&user, id, Some(line_id), &line)?)
    })
    .await
}

async fn delete_line(
    State(shared): State<Shared>,
    Path((code, id, line)): Path<(String, i64, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_line(&user, id, line)?)).await
}

async fn validate(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(chosen): Input<Chosen>,
) -> Response {
    with_ledger(shared, code, move |l| {
        l.require_within_balance_limits(&chosen.ids)?;
        l.confirm_free_lines(&user, &chosen.ids)?;
        ok(l.validate_documents(&user, &chosen.ids)?)
    })
    .await
}

async fn devalidate(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(how): Input<Devalidation>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.devalidate_document(&user, id, how.delete_payments)?)
    })
    .await
}

async fn document_entries(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.document_note(id)?)).await
}

async fn storno(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.storno_document(&user, id, today())?)
    })
    .await
}

async fn payment_defaults(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.payment_defaults(id, today())?)).await
}

async fn pay(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(payment): Input<NewPayment>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.pay(&user, id, &payment)?)).await
}

async fn settle(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(lines): Input<Vec<Allocation>>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.settle_storno(&user, id, &lines)?)
    })
    .await
}

async fn open_documents(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<OpenQuery>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.open_documents(q.direction, q.partner)?)
    })
    .await
}

async fn amounts(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<AmountQuery>,
) -> Response {
    with_ledger(shared, code, move |_| {
        let quantity: Quantity = q.quantity.parse()?;
        let price: Price = q.price.parse()?;
        let rate: Percent = q.rate.parse()?;
        let money = |text: &Option<String>| text.as_deref().map(str::parse::<Money>).transpose();
        let mut typed = [money(&q.value)?, money(&q.vat)?, money(&q.total)?];
        let gross = q.gross && !q.untaxed && typed[0].or(typed[2]).is_none();
        if gross && (q.keep_total || typed[1].is_none()) {
            typed[2] = Some(gross_total(quantity, price, rate)?);
        }
        // A VAT typed over the computed one moves the value, not the total.
        if q.keep_total && !q.untaxed && typed[2].is_none() {
            let before = line_amounts(quantity, price, rate, [typed[0], None, None], true)?;
            typed = [None, typed[1], Some(before.2)];
        }
        let (value, vat, total) = line_amounts(quantity, price, rate, typed, !q.untaxed)?;
        ok(json!({ "value": value, "vat": vat, "total": total }))
    })
    .await
}

async fn units(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.units()?)).await
}

async fn register(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<RegisterQuery>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.cash_register(&q.account, q.from, q.to)?)
    })
    .await
}

async fn add_cash_line(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(line): Input<CashLine>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.add_cash_line(&user, &line)?)).await
}

#[derive(Deserialize)]
struct Day {
    account: Symbol,
    date: NaiveDate,
}

#[derive(Deserialize)]
struct Moved {
    account: Symbol,
    date: NaiveDate,
    to: NaiveDate,
}

async fn delete_cash_day(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(day): Input<Day>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.delete_cash_day(&user, &day.account, day.date)?)
    })
    .await
}

async fn move_cash_day(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(day): Input<Moved>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.move_cash_day(&user, &day.account, day.date, day.to)?)
    })
    .await
}

async fn cash_line(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let settled = l.cash_line_settlement(id)?;
        let partner = settled.first().map(|(d, _)| d.header.partner);
        let documents: Vec<Value> = settled
            .into_iter()
            .map(|(document, amount)| json!({ "document": document, "amount": amount }))
            .collect();
        ok(json!({ "partner": partner, "settled": documents }))
    })
    .await
}

async fn change_cash_line(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(line): Input<CashLine>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.change_cash_line(&user, id, &line)?)
    })
    .await
}

async fn delete_cash_line(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_cash_line(&user, id)?)).await
}

async fn vat_journal(
    State(shared): State<Shared>,
    Path((code, direction)): Path<(String, Direction)>,
    Query(p): Query<Period>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.vat_journal(direction, p.from, p.to)?)
    })
    .await
}

async fn vat_return(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(p): Query<Period>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.vat_return(p.from, p.to)?)).await
}

async fn statements(
    State(shared): State<Shared>,
    Path((code, direction)): Path<(String, Direction)>,
    Query(q): Query<At>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.partner_statement(direction, q.date)?)
    })
    .await
}
