//! Routes of the other contracts, the yearly declarations, the payment orders, REGES and
//! the employee file.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Router};
use chrono::{Local, NaiveDate};
use libreconta_core::bank_payments::{PaymentBatch, PaymentChoices, PaymentFile, payment_file};
use libreconta_core::credit_transfer::Transfer;
use libreconta_core::d101::{PAYERS, declaration_101_xml};
use libreconta_core::d205::{D205_KINDS, D205Row, d205_xml_of};
use libreconta_core::d710::{Correction, declaration_710_xml};
use libreconta_core::employee::Contract;
use libreconta_core::hr::{
    CardAmount, DocumentOptions, EmployeeDetail, Raise, RaiseBy, search_occupations,
};
use libreconta_core::import_file::FILE_LIMIT;
use libreconta_core::ledger::Ledger;
use libreconta_core::money::Money;
use libreconta_core::other_income::IncomeAccounts;
use libreconta_core::payment_order::{OrderSource, Treasury};
use libreconta_core::payroll::PayrollPayment;
use libreconta_core::period::Month;
use libreconta_core::reges::{
    CHOICES, NewOperation, OPERATIONS, RegesRecord, suspension_grounds, termination_grounds,
};
use libreconta_core::reges_online::RegesOnline;
use libreconta_core::reges_store::RegesStore;
use serde::Deserialize;
use serde_json::json;

use libreconta_core::users::Operation;

use super::access::Identity;
use super::documents::Nothing;
use super::forms::{Desk, fill};
use super::trade::resource;
use super::{Answer, Input, Shared, User, ok, with_company, with_ledger};

#[derive(Deserialize)]
struct Year {
    year: i32,
}

#[derive(Deserialize)]
struct D205File {
    year: i32,
    #[serde(default)]
    rectifying: bool,
    /// The positions of a rectifying return. Without it: all of the year.
    #[serde(default)]
    rows: Option<Vec<i64>>,
}

#[derive(Deserialize)]
struct On {
    date: NaiveDate,
}

#[derive(Deserialize)]
struct NewStatement {
    month: Month,
    #[serde(default)]
    payment_date: Option<NaiveDate>,
}

#[derive(Deserialize)]
struct Search {
    q: String,
}

#[derive(Deserialize)]
struct Orders {
    source: OrderSource,
    month: Month,
    date: NaiveDate,
}

#[derive(Deserialize)]
struct Card {
    what: CardAmount,
    /// Only the employees paid through this bank (`Tip plată`).
    #[serde(default)]
    bank: String,
    date: NaiveDate,
    #[serde(flatten)]
    choices: PaymentChoices,
}

#[derive(Deserialize)]
struct OrdersFile {
    source: OrderSource,
    month: Month,
    date: NaiveDate,
    #[serde(flatten)]
    choices: PaymentChoices,
}

#[derive(Deserialize)]
struct Corrections {
    month: Month,
    rows: Vec<Correction>,
}

#[derive(Deserialize)]
struct Lines {
    ids: Vec<i64>,
}

#[derive(Deserialize)]
struct FileText {
    content: String,
}

#[derive(Deserialize)]
struct TemplateText {
    body: String,
}

#[derive(Deserialize)]
struct DocumentQuery {
    key: String,
    date: NaiveDate,
    #[serde(default)]
    from: Option<Month>,
    #[serde(default)]
    to: Option<Month>,
    #[serde(default)]
    purpose: String,
}

#[derive(Deserialize)]
struct PaymentQuery {
    date: Option<NaiveDate>,
}

/// A payment file. It holds bank accounts, so it goes only to the browser.
pub(super) fn bank_file(made: PaymentFile) -> Answer {
    file(made.content_type, made.name, made.content)
}

/// A file for the user to save.
fn file(kind: &str, name: String, body: Vec<u8>) -> Answer {
    Ok((
        [
            (header::CONTENT_TYPE, kind.to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\""),
            ),
        ],
        body,
    )
        .into_response())
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .merge(resource(
            "/awards",
            Ledger::awards,
            Ledger::save_award,
            Ledger::delete_award,
        ))
        .merge(resource(
            "/award-kinds",
            Ledger::award_kinds,
            Ledger::save_award_kind,
            Ledger::delete_award_kind,
        ))
        .merge(resource(
            "/work-points",
            Ledger::work_points,
            Ledger::save_work_point,
            Ledger::delete_work_point,
        ))
        .merge(resource(
            "/income-records",
            Ledger::income_records,
            Ledger::save_income_record,
            Ledger::delete_income_record,
        ))
        .merge(income_routes())
        .merge(declaration_routes())
        .merge(reges_routes())
        .merge(employee_routes())
}

fn income_routes() -> Router<Shared> {
    Router::new()
        .route("/income-register", get(income_register))
        .route("/income-payrolls", get(statements).post(add_statement))
        .route(
            "/income-payrolls/{id}",
            get(statement).delete(delete_statement),
        )
        .route("/income-payrolls/{id}/refresh", post(refresh_statement))
        .route("/income-payrolls/{id}/validation", post(validate_statement))
        .route(
            "/income-payrolls/{id}/devalidation",
            post(devalidate_statement),
        )
        .route("/income-payrolls/{id}/entries", get(statement_entries))
        .route("/income-payrolls/{id}/payment", get(due).post(pay))
        .route("/income-accounts/{kind}", get(accounts).put(save_accounts))
}

#[derive(Deserialize)]
struct OfEmployee {
    employee: Option<i64>,
}

async fn income_register(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<OfEmployee>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.income_register(q.employee)?)).await
}

async fn statements(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.income_payrolls()?)).await
}

async fn add_statement(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(new): Input<NewStatement>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.create_income_payroll(&user, new.month, new.payment_date)?)
    })
    .await
}

async fn statement(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let payroll = l.income_payroll(id)?;
        let obligations = l.income_obligations(payroll.month)?;
        ok(json!({ "payroll": payroll, "lines": l.income_lines(id)?, "obligations": obligations }))
    })
    .await
}

async fn delete_statement(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.delete_income_payroll(&user, id)?)
    })
    .await
}

async fn refresh_statement(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.refresh_income_payroll(&user, id)?)
    })
    .await
}

async fn validate_statement(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.validate_income_payroll(&user, id)?)
    })
    .await
}

async fn devalidate_statement(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.devalidate_income_payroll(&user, id)?)
    })
    .await
}

async fn statement_entries(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.income_entries(id)?)).await
}

async fn due(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Query(q): Query<PaymentQuery>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.income_due(id, q.date)?)).await
}

async fn pay(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(payment): Input<PayrollPayment>,
) -> Response {
    with_ledger(
        shared,
        code,
        move |l| ok(l.pay_income(&user, id, &payment)?),
    )
    .await
}

async fn accounts(
    State(shared): State<Shared>,
    Path((code, kind)): Path<(String, Contract)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.income_accounts(kind)?)).await
}

async fn save_accounts(
    State(shared): State<Shared>,
    Path((code, kind)): Path<(String, Contract)>,
    User(user): User,
    Input(accounts): Input<IncomeAccounts>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_income_accounts(&user, kind, &accounts)?)
    })
    .await
}

fn declaration_routes() -> Router<Shared> {
    Router::new()
        .route("/d205", get(d205).post(add_d205))
        .route("/d205/refresh", post(refresh_d205))
        .route("/d205/xml", post(export_d205))
        .route("/d205/form", post(form_d205))
        .route("/d205/{id}", put(update_d205).delete(delete_d205))
        .route("/d101", get(d101).put(save_d101))
        .route("/d101/xml", post(export_d101))
        .route("/d101/form", post(form_d101))
        .route("/d101/formula", put(save_formula))
        .route("/d101/formulas/reset", post(reset_formulas))
        .route("/d101/payer", put(save_payer))
        .route("/d710/xml", post(export_d710))
        .route("/d710/form", post(form_d710))
        .route("/treasury-accounts", get(treasury).put(save_treasury))
        .route("/payment-orders", get(payment_orders))
        .route("/payment-orders/xml", post(export_orders))
}

async fn d205(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Year>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(json!({ "rows": l.d205_rows(q.year)?, "kinds": D205_KINDS }))
    })
    .await
}

async fn add_d205(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(row): Input<D205Row>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_d205_row(&user, None, &row)?)
    })
    .await
}

async fn update_d205(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(row): Input<D205Row>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_d205_row(&user, Some(id), &row)?)
    })
    .await
}

async fn delete_d205(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_d205_row(&user, id)?)).await
}

async fn refresh_d205(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(q): Input<Year>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.refresh_d205(&user, q.year)?)).await
}

async fn form_d205(desk: Desk, Path(code): Path<String>, Input(q): Input<D205File>) -> Response {
    fill(desk, code, move |company, l| {
        l.form_205(company, q.year, q.rectifying, q.rows.as_deref())
    })
    .await
}

async fn form_d101(desk: Desk, Path(code): Path<String>, Input(q): Input<D101File>) -> Response {
    fill(desk, code, move |company, l| {
        l.form_101(company, q.year, q.rectifying)
    })
    .await
}

async fn form_d710(desk: Desk, Path(code): Path<String>, Input(q): Input<Corrections>) -> Response {
    fill(desk, code, move |company, l| {
        l.form_710(company, q.month, &q.rows)
    })
    .await
}

async fn export_d205(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Input(q): Input<D205File>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        let signer = ledger.payroll_settings()?.representative;
        let mut rows = ledger.d205_rows(q.year)?;
        if let Some(chosen) = q.rows.as_ref().filter(|_| q.rectifying) {
            rows.retain(|r| chosen.contains(&r.id));
        }
        let xml = d205_xml_of(company, &signer, q.year, &rows, q.rectifying)?;
        file("application/xml", format!("D205_{}.xml", q.year), xml)
    })
    .await
}

async fn d101(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<D101Query>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let mut answer = json!(l.declaration_101_of(q.year)?);
        answer["payers"] = json!(PAYERS);
        ok(answer)
    })
    .await
}

#[derive(Deserialize)]
struct D101Query {
    /// The year of the working month, or the last one that is over, when empty.
    #[serde(default)]
    year: Option<i32>,
}

#[derive(Deserialize)]
struct D101Values {
    #[serde(default)]
    year: Option<i32>,
    #[serde(default)]
    values: BTreeMap<String, Money>,
}

#[derive(Deserialize)]
struct Formula {
    key: String,
    /// Empty gives the standard formula back.
    formula: String,
}

#[derive(Deserialize)]
struct Payer {
    payer: u32,
}

async fn save_d101(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(q): Input<D101Values>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_d101_of(&user, q.year, &q.values)?)
    })
    .await
}

async fn save_formula(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(new): Input<Formula>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_d101_formula(&user, &new.key, &new.formula)?)
    })
    .await
}

async fn reset_formulas(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.reset_d101_formulas(&user)?)).await
}

async fn save_payer(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(chosen): Input<Payer>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_profit_payer(&user, chosen.payer)?)
    })
    .await
}

#[derive(Deserialize)]
struct D101File {
    #[serde(default)]
    year: Option<i32>,
    #[serde(default)]
    rectifying: bool,
}

async fn export_d101(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Input(request): Input<D101File>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        let signer = ledger.payroll_settings()?.representative;
        let mut declaration = ledger.declaration_101_of(request.year)?;
        declaration.rectifying = request.rectifying;
        let xml = declaration_101_xml(company, &signer, &declaration)?;
        file(
            "application/xml",
            format!("D101_{}.xml", declaration.year),
            xml,
        )
    })
    .await
}

async fn export_d710(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Input(request): Input<Corrections>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        let signer = ledger.payroll_settings()?.representative;
        let xml = declaration_710_xml(company, &signer, request.month, &request.rows)?;
        file(
            "application/xml",
            format!("D710_{}.xml", request.month),
            xml,
        )
    })
    .await
}

async fn treasury(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.treasury_accounts()?)).await
}

async fn save_treasury(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(treasury): Input<Treasury>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_treasury_accounts(&user, &treasury)?)
    })
    .await
}

async fn payment_orders(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Orders>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        ok(ledger.payment_orders(company, q.source, q.month, q.date)?)
    })
    .await
}

async fn export_orders(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Input(q): Input<OrdersFile>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        let orders = ledger.payment_orders(company, q.source, q.month, q.date)?;
        let transfers: Vec<Transfer> = orders.iter().map(|o| o.transfer()).collect();
        let batch = PaymentBatch {
            company,
            from: &company.iban_1,
            transfers: &transfers,
            stem: &format!("OP_{}", q.month),
            message: &format!("OP-{}", q.month),
            date: q.date,
            now: Local::now().naive_local(),
            salary: false,
        };
        bank_file(payment_file(&batch, &q.choices)?)
    })
    .await
}

fn reges_routes() -> Router<Shared> {
    Router::new()
        .route("/reges", get(register).post(add_operation))
        .route("/reges/operations/{id}", delete(delete_operation))
        .route("/reges/records/{employee}", get(record).put(save_record))
        .route("/reges/file", post(message_file))
        .route("/reges/send", post(send))
        .route("/reges/messages", post(poll))
        .route("/reges/suspensions", post(suspensions))
}

async fn register(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(reges): Extension<Arc<RegesStore>>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let choices: BTreeMap<&str, &[&str]> = CHOICES.into_iter().collect();
        ok(json!({
            "operations": l.reges_operations()?,
            "kinds": OPERATIONS,
            "choices": choices,
            "suspension_grounds": suspension_grounds(),
            "termination_grounds": termination_grounds(),
            "connected": reges.setup(company)?.enabled,
        }))
    })
    .await
}

async fn add_operation(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(new): Input<NewOperation>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        ok(ledger.add_reges_operation(&user, &company.county, &company.city, &new)?)
    })
    .await
}

async fn delete_operation(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.delete_reges_operation(&user, id)?)
    })
    .await
}

async fn record(
    State(shared): State<Shared>,
    Path((code, employee)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.reges_record(employee)?)).await
}

async fn save_record(
    State(shared): State<Shared>,
    Path((code, employee)): Path<(String, i64)>,
    User(user): User,
    Input(record): Input<RegesRecord>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_reges_record(&user, &RegesRecord { employee, ..record })?)
    })
    .await
}

async fn message_file(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(lines): Input<Lines>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        let xml = ledger.reges_file(&user, &company.county, &lines.ids)?;
        file("application/xml", "REGES_mesaje.xml".to_owned(), xml)
    })
    .await
}

async fn send(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(reges): Extension<Arc<RegesStore>>,
    User(user): User,
    Input(lines): Input<Lines>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        let http = crate::rest_http::reges();
        let connection = reges.in_use(company)?;
        let since = connection.since;
        let service = RegesOnline::new(http.as_ref(), connection);
        ok(ledger.send_reges(&user, &company.county, &service, since, &lines.ids)?)
    })
    .await
}

async fn poll(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(reges): Extension<Arc<RegesStore>>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let http = crate::rest_http::reges();
        let service = RegesOnline::new(http.as_ref(), reges.in_use(company)?);
        ok(l.poll_reges(&user, &service)?)
    })
    .await
}

async fn suspensions(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(reges): Extension<Arc<RegesStore>>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let since = reges.setup(company)?.since;
        ok(l.take_reges_suspensions(&user, Local::now().date_naive(), since)?)
    })
    .await
}

fn employee_routes() -> Router<Shared> {
    Router::new()
        .route("/occupations", get(occupations))
        .route("/employees/{id}/detail", get(detail).put(save_detail))
        .route("/employees/{id}/history", get(history))
        .route("/employees/{id}/document", get(document))
        .route("/salary-history/{id}", delete(delete_history))
        .route("/salary-raise", get(raise_proposal).post(raise))
        .route("/seniority", get(seniority))
        .route("/templates", get(templates))
        .route("/templates/{key}", put(save_template))
        // A register exported from Revisal is larger than the usual requests.
        .route(
            "/employees/import",
            post(import_employees).layer(DefaultBodyLimit::max(2 * FILE_LIMIT)),
        )
        .route("/assets/import", post(import_assets))
        .route("/payrolls/{id}/card", post(card))
}

async fn occupations(Query(q): Query<Search>) -> Response {
    axum::Json(search_occupations(&q.q)).into_response()
}

async fn detail(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| ok(l.employee_detail(id)?)).await
}

async fn save_detail(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(detail): Input<EmployeeDetail>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_employee_detail(
            &user,
            &EmployeeDetail {
                employee: id,
                ..detail
            },
        )?)
    })
    .await
}

async fn history(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| ok(l.salary_history(id)?)).await
}

async fn delete_history(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(
        shared,
        code,
        move |l| ok(l.delete_salary_change(&user, id)?),
    )
    .await
}

async fn raise(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(raise): Input<Raise>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.raise_salaries(&user, &raise)?)).await
}

#[derive(Deserialize)]
struct Proposal {
    since: NaiveDate,
    by: RaiseBy,
    #[serde(default)]
    value: Money,
}

async fn raise_proposal(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Proposal>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.raise_proposal(q.by, q.value, q.since)?)
    })
    .await
}

async fn seniority(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<On>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.seniority(q.date)?)).await
}

async fn templates(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.templates()?)).await
}

async fn save_template(
    State(shared): State<Shared>,
    Path((code, key)): Path<(String, String)>,
    User(user): User,
    Input(text): Input<TemplateText>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_template(&user, &key, &text.body)?)
    })
    .await
}

async fn document(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Extension(Identity(who)): Extension<Identity>,
    Query(q): Query<DocumentQuery>,
) -> Response {
    let payroll = who.check(Some(&code), &["payroll"], Operation::Read);
    with_company(shared, code, move |company, ledger| {
        let options = DocumentOptions {
            date: q.date,
            from: q.from,
            to: q.to,
            purpose: q.purpose,
        };
        ok(ledger.document_text(company, id, &q.key, &options, payroll.is_ok())?)
    })
    .await
}

async fn import_employees(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(text): Input<FileText>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        ok(ledger.import_employees(&user, &company.county, &text.content)?)
    })
    .await
}

async fn import_assets(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(text): Input<FileText>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.import_assets(&user, &text.content)?)
    })
    .await
}

/// The card file of a payroll.
async fn card(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(q): Input<Card>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        let transfers = ledger.salary_transfers_of(id, q.what, &q.bank)?;
        let number = ledger.payroll(id)?.number;
        let batch = PaymentBatch {
            company,
            from: &company.iban_1,
            transfers: &transfers,
            stem: &format!("card_{number}"),
            message: &format!("PS{number}"),
            date: q.date,
            now: Local::now().naive_local(),
            salary: true,
        };
        let file = payment_file(&batch, &q.choices)?;
        ledger.log_card_file(&user, id, &q.bank)?;
        bank_file(file)
    })
    .await
}
