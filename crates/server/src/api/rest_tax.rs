//! Routes of what the tax, payroll and report screens have beyond their first routes:
//! the pages of the month closing, the screen of declaration 112, the yellow cells of the
//! payroll, the activities and the rates of the bank.

use std::collections::BTreeMap;

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{Method, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use chrono::{Datelike, NaiveDate};
use libreconta_core::Error;
use libreconta_core::bnr_fetch::bnr_rates;
use libreconta_core::payment_order::{Chosen, OrderSource, TaxOrder};
use libreconta_core::period::Month;
use libreconta_core::rest_payroll::LineOverride;
use libreconta_core::rest_tax::BonusInput;
use libreconta_core::rest_tax_forms::{
    Request177, Sponsored, declaration_107_xml, declaration_177_xml,
};
use libreconta_core::saft::ACCOUNTING_BASES;
use libreconta_core::tax::Regime;
use serde::Deserialize;
use serde_json::json;

use super::documents::Nothing;
use super::forms::{Desk, fill};
use super::{Input, Period, Shared, User, ok, with_company, with_ledger};

#[derive(Deserialize)]
struct Applied {
    applied: bool,
}

#[derive(Deserialize)]
struct Values {
    #[serde(default)]
    year: Option<i32>,
    values: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Sponsorships {
    #[serde(default)]
    year: Option<i32>,
    lines: Vec<Sponsored>,
}

#[derive(Deserialize)]
struct Orders {
    source: OrderSource,
    month: Month,
    date: NaiveDate,
    lines: Vec<Chosen>,
}

#[derive(Deserialize)]
struct On {
    date: NaiveDate,
}

#[derive(Deserialize)]
struct JournalQuery {
    from: NaiveDate,
    to: NaiveDate,
    activity: i64,
}

#[derive(Deserialize)]
struct Activity {
    activity: Option<i64>,
}

#[derive(Deserialize)]
struct Basis {
    basis: String,
}

#[derive(Deserialize)]
struct Download {
    /// A whole year; empty for the last ten days.
    #[serde(default)]
    year: Option<i32>,
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/tax/extras", get(extras))
        .route("/tax/nondeductible", put(apply_non_deductible))
        .route("/tax/bonus", get(bonus).put(save_bonus))
        .route("/tax/register", get(register))
        .route("/tax/yearly", get(yearly).put(save_yearly))
        .route("/tax/yearly/refresh", post(refresh_yearly))
        .route("/tax/yearly/xml", get(yearly_file))
        .route("/tax/yearly/form", post(yearly_form))
        .route("/tax/yearly/form-700", post(quarter_form))
        .route("/d107", get(sponsorships).put(save_sponsorships))
        .route("/d107/xml", post(sponsorship_file))
        .route("/d107/form", post(sponsorship_form))
        .route("/d177", get(redirection).put(save_redirection))
        .route("/d177/xml", post(redirection_file))
        .route("/d177/form", post(redirection_form))
        .route("/vat-adjustments", get(vat_adjustments))
        .route("/payment-orders/chosen", post(orders))
        .route(
            "/tax-orders",
            get(tax_orders).post(save_tax_order).put(save_tax_order),
        )
        .route("/tax-orders/removal", post(delete_tax_orders))
        .route(
            "/payrolls/{id}/d112-screen",
            get(screen).put(save_screen).delete(reset_screen),
        )
        .route(
            "/payrolls/{id}/lines/{employee}/override",
            get(line_override).put(save_override),
        )
        .route("/mobility-clause", post(mobility))
        .route("/employee-activities", get(employee_activities))
        .route("/payrolls/{id}/mails", post(mails))
        .route("/leaves/{id}/declaration", get(parental))
        .route("/d300/{month}/information", get(information))
        .route("/activity-journal", get(activity_journal))
        .route("/entry-activities", get(entry_activities))
        .route("/entry-projects", get(entry_projects))
        .route("/entries/{id}/activity", put(save_entry_activity))
        .route("/saft/basis", get(basis).put(save_basis))
        .route("/rates/bnr", post(download_rates))
}

fn xml_file(name: String, body: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/xml".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\""),
            ),
        ],
        body,
    )
        .into_response()
}

/// What the tax page asks beside the calculation.
async fn extras(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| {
        let month = l.current_month()?;
        let regime = l.tax_settings()?.regime;
        let quarter = month.is_quarter_end();
        let non_deductible = (quarter && regime == Regime::Profit)
            .then(|| l.non_deductible())
            .transpose()?;
        let advice = (quarter && regime == Regime::Micro)
            .then(|| l.micro_advice())
            .transpose()?;
        ok(json!({ "non_deductible": non_deductible, "advice": advice }))
    })
    .await
}

async fn apply_non_deductible(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(answer): Input<Applied>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.apply_non_deductible(&user, answer.applied)?)
    })
    .await
}

async fn bonus(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.bonus()?)).await
}

async fn save_bonus(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(input): Input<BonusInput>,
) -> Response {
    with_ledger(
        shared,
        code,
        move |l| ok(l.save_bonus_input(&user, &input)?),
    )
    .await
}

/// A year that is over, or the one that is being closed when empty.
#[derive(Deserialize)]
struct OfYear {
    #[serde(default)]
    year: Option<i32>,
}

/// A quarter that is over, or the current one when empty.
#[derive(Deserialize)]
pub(super) struct OfMonth {
    #[serde(default)]
    pub month: Option<Month>,
}

async fn register(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<OfMonth>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let month = q.month.map_or_else(|| l.current_month(), Ok)?;
        ok(l.tax_report(month)?)
    })
    .await
}

async fn yearly(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<OfYear>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.year_values(q.year)?)).await
}

async fn save_yearly(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(values): Input<Values>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_year_values(&user, values.year, &values.values)?)
    })
    .await
}

async fn refresh_yearly(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(q): Input<OfYear>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.refresh_year_values(&user, q.year)?)
    })
    .await
}

async fn sponsorships(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<OfYear>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.declaration_107(q.year)?)).await
}

async fn save_sponsorships(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(lines): Input<Sponsorships>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_declaration_107(&user, lines.year, &lines.lines)?)
    })
    .await
}

async fn yearly_form(desk: Desk, Path(code): Path<String>, Input(q): Input<OfYear>) -> Response {
    fill(desk, code, move |company, l| l.form_392(company, q.year)).await
}

async fn quarter_form(desk: Desk, Path(code): Path<String>, Input(q): Input<OfYear>) -> Response {
    let today = chrono::Local::now().date_naive();
    fill(desk, code, move |company, l| {
        l.form_700_of_year(company, q.year, today)
    })
    .await
}

async fn sponsorship_form(
    desk: Desk,
    Path(code): Path<String>,
    Input(q): Input<OfYear>,
) -> Response {
    fill(desk, code, move |company, l| l.form_107(company, q.year)).await
}

async fn redirection_form(
    desk: Desk,
    Path(code): Path<String>,
    Input(q): Input<OfYear>,
) -> Response {
    fill(desk, code, move |company, l| l.form_177(company, q.year)).await
}

async fn yearly_file(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<OfYear>,
) -> Response {
    with_company(shared, code, move |company, l| {
        ok(l.declaration_392_xml(company, q.year)?)
    })
    .await
}

async fn sponsorship_file(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Input(q): Input<OfYear>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let signer = l.payroll_settings()?.representative;
        let data = l.declaration_107(q.year)?;
        let xml = declaration_107_xml(company, &signer, &data)?;
        Ok(xml_file(format!("D107_{}.xml", data.year), xml))
    })
    .await
}

async fn redirection(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<OfYear>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.declaration_177(q.year)?)).await
}

#[derive(Deserialize)]
struct Redirection {
    #[serde(default)]
    year: Option<i32>,
    #[serde(flatten)]
    request: Request177,
}

async fn save_redirection(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(q): Input<Redirection>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_declaration_177(&user, q.year, &q.request)?)
    })
    .await
}

async fn redirection_file(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Input(q): Input<OfYear>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let signer = l.payroll_settings()?.representative;
        let data = l.declaration_177(q.year)?;
        let xml = declaration_177_xml(company, &signer, &data)?;
        Ok(xml_file(format!("D177_{}.xml", data.year), xml))
    })
    .await
}

async fn vat_adjustments(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.vat_adjustments()?)).await
}

async fn orders(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Input(q): Input<Orders>,
) -> Response {
    with_company(shared, code, move |company, l| {
        ok(l.payment_orders_chosen(company, q.source, q.month, q.date, &q.lines)?)
    })
    .await
}

#[derive(Deserialize)]
struct TaxOrders {
    from: NaiveDate,
    to: NaiveDate,
    /// The declaration whose screen asks. The right to see them follows it.
    #[serde(default)]
    source: String,
}

/// The declarations whose orders a screen shows. Those of the payroll and of the month
/// closing have rights of their own; the declarations screen shows all.
fn sources_of(source: &str) -> &'static [&'static str] {
    match source {
        "100" => &["100"],
        "112" => &["112"],
        _ => &[],
    }
}

async fn tax_orders(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<TaxOrders>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(json!({
            "orders": l.tax_orders(q.from, q.to, sources_of(&q.source))?,
            "next": l.next_tax_order(q.to.year())?,
        }))
    })
    .await
}

/// Keeps a new order, or with its `id` one that was made before.
async fn save_tax_order(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    method: Method,
    User(user): User,
    Input(order): Input<TaxOrder>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let id = if method == Method::PUT { order.id } else { 0 };
        ok(l.save_tax_order(&user, &TaxOrder { id, ..order })?)
    })
    .await
}

#[derive(Deserialize)]
struct Removal {
    source: String,
    ids: Vec<i64>,
}

async fn delete_tax_orders(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(chosen): Input<Removal>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.delete_tax_orders(&user, &chosen.source, &chosen.ids)?)
    })
    .await
}

async fn screen(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_company(shared, code, move |company, l| {
        ok(l.declaration_112_screen(company, id)?)
    })
    .await
}

async fn save_screen(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(changes): Input<Values>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_declaration_112(&user, id, &changes.values)?)
    })
    .await
}

async fn reset_screen(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.reset_declaration_112(&user, id)?)
    })
    .await
}

async fn line_override(
    State(shared): State<Shared>,
    Path((code, payroll, employee)): Path<(String, i64, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.line_override(payroll, employee)?)
    })
    .await
}

async fn save_override(
    State(shared): State<Shared>,
    Path((code, payroll, employee)): Path<(String, i64, i64)>,
    User(user): User,
    Input(over): Input<LineOverride>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_line_override(&user, payroll, employee, &over)?)
    })
    .await
}

async fn mobility(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.add_mobility_clause(&user)?)).await
}

async fn employee_activities(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.employee_activities()?)).await
}

/// Drafts for the mail program of the user; the program sends nothing.
async fn mails(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let mail = l.payslip_mails(&user, company, id)?;
        Ok((
            [
                (header::CONTENT_TYPE, "application/zip".to_owned()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{}\"", mail.name),
                ),
            ],
            mail.content,
        )
            .into_response())
    })
    .await
}

async fn parental(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Query(q): Query<On>,
) -> Response {
    with_company(shared, code, move |company, l| {
        ok(l.parental_declaration(company, id, q.date)?)
    })
    .await
}

async fn information(
    State(shared): State<Shared>,
    Path((code, month)): Path<(String, String)>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.return_information(month.parse::<Month>()?)?)
    })
    .await
}

async fn activity_journal(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<JournalQuery>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.activity_journal(q.from, q.to, q.activity)?)
    })
    .await
}

async fn entry_projects(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(p): Query<Period>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.entry_projects(&l.entries(p.from, p.to)?)?)
    })
    .await
}

async fn entry_activities(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(p): Query<Period>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let entries = l.entries(p.from, p.to)?;
        let mut chosen = l.entry_activities()?;
        chosen.retain(|(entry, _)| entries.iter().any(|e| e.id == *entry));
        ok(chosen)
    })
    .await
}

async fn save_entry_activity(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(chosen): Input<Activity>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_entry_activity(&user, id, chosen.activity)?)
    })
    .await
}

async fn basis(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| {
        ok(json!({
            "basis": l.saft_basis()?,
            "bases": ACCOUNTING_BASES,
            "vat_status": l.saft_vat_status()?,
            "contact": l.saft_contact()?,
        }))
    })
    .await
}

async fn save_basis(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(chosen): Input<Basis>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_saft_basis(&user, &chosen.basis)?)
    })
    .await
}

/// `Preluare curs valutar: bnr.ro`. The file is public; nothing of the company is sent.
async fn download_rates(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(wanted): Input<Download>,
) -> Response {
    let file = tokio::task::spawn_blocking(move || {
        bnr_rates(crate::spv_http::way().as_ref(), wanted.year)
    })
    .await;
    let file = match file {
        Ok(Ok(file)) => file,
        Ok(Err(error)) => return super::Failure(error).into_response(),
        Err(_) => return super::Failure(Error::Unanswered(String::new())).into_response(),
    };
    with_ledger(shared, code, move |l| ok(l.import_bnr_rates(&user, &file)?)).await
}
