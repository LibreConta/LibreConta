//! Routes of the employee details, the further payroll windows, its setup and the
//! REGES-ONLINE connection.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Router};
use chrono::{Local, NaiveDate};
use libreconta_core::award::LineAward;
use libreconta_core::bonus::{Assignment, BonusRule, bonus_types};
use libreconta_core::d112::INSURED_TYPES;
use libreconta_core::employee_setup::{EXEMPTIONS, EmployeeSetup};
use libreconta_core::ledger::Ledger;
use libreconta_core::localities::{county_list, localities, nationalities};
use libreconta_core::payroll_extra::{LineHour, Redirect, Ticket};
use libreconta_core::payroll_setup::{MinimumWage, PayrollOptions, hour_wage};
use libreconta_core::period::Month;
use libreconta_core::reges_online::{RegesConnection, RegesOnline, reges_lists};
use libreconta_core::reges_store::RegesStore;
use libreconta_core::salary::{self, Income};
use libreconta_core::sick::SickPercent;
use serde::Deserialize;
use serde_json::json;

use super::documents::Nothing;
use super::trade::resource;
use super::{Answer, Input, Shared, User, ok, with_company, with_ledger};

#[derive(Deserialize)]
struct On {
    date: NaiveDate,
}

#[derive(Deserialize)]
struct InMonth {
    month: Month,
}

#[derive(Deserialize)]
struct County {
    county: String,
}

#[derive(Deserialize)]
struct BaseQuery {
    employee: i64,
    from: NaiveDate,
}

#[derive(Deserialize)]
struct Files {
    files: Vec<String>,
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .merge(resource(
            "/hour-kinds",
            Ledger::hour_kinds,
            Ledger::save_hour_kind,
            Ledger::delete_hour_kind,
        ))
        .route("/counties", get(counties))
        .route("/localities", get(places))
        .route("/nationalities", get(countries))
        .route("/employees/{id}/setup", get(setup).put(save_setup))
        .route("/employees/{id}/bonuses", put(assign))
        .route("/employee-bonuses", get(assignments))
        .route("/employees/{id}/evolution", get(evolution))
        .route("/bonus-types", get(types))
        .route("/bonus-rules", get(rules).put(save_rule))
        .route(
            "/payrolls/{id}/lines/{employee}/hours",
            get(hours).put(save_hours),
        )
        .route(
            "/payrolls/{id}/lines/{employee}/awards",
            get(awards).put(save_awards),
        )
        .route(
            "/payrolls/{id}/lines/{employee}/tickets",
            get(tickets).put(save_tickets),
        )
        .route("/payrolls/{id}/lines/{employee}/mail", post(mail))
        .route("/payrolls/{id}/tickets", get(all_tickets))
        .route("/payrolls/{id}/ticket-copy", post(copy_tickets))
        .route("/payrolls/{id}/parts", get(parts))
        .route("/tax-redirects", get(redirects).put(save_redirect))
        .route("/payroll-options", get(options).put(save_options))
        .route("/average-wages", get(wages).put(save_wage))
        .route("/deduction-table", get(deductions))
        .route("/sick-percents", get(percents).put(save_percent))
        .route("/sick-base", get(base_preview))
        .route("/sick-table", get(sick_table))
        .route("/leave-days", get(leave_days))
        .route("/leaves/{id}/document", get(leave_document))
        .route(
            "/reges/connection",
            get(connection)
                .put(save_connection)
                .delete(delete_connection),
        )
        .route("/reges/lists", get(lists))
        .route("/reges/log", get(messages))
        .route("/reges/import", post(import))
        .route("/reges/push", post(push))
        .route("/reges/messages/all", post(all_messages))
        .route("/reges/operations/{id}/document", get(line_document))
}

fn download(kind: &str, name: &str, body: Vec<u8>) -> Answer {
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

async fn counties() -> Response {
    axum::Json(county_list()).into_response()
}

async fn places(Query(q): Query<County>) -> Response {
    axum::Json(localities(&q.county)).into_response()
}

async fn countries() -> Response {
    axum::Json(nationalities()).into_response()
}

async fn setup(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| {
        ok(json!({
            "setup": l.employee_setup(id)?,
            "exemptions": EXEMPTIONS,
            "insured_types": INSURED_TYPES,
        }))
    })
    .await
}

async fn save_setup(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(setup): Input<EmployeeSetup>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_employee_setup(
            &user,
            &EmployeeSetup {
                employee: id,
                ..setup
            },
        )?)
    })
    .await
}

async fn assignments(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.bonus_assignments()?)).await
}

async fn assign(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(assignments): Input<Vec<Assignment>>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.assign_bonuses(&user, id, &assignments)?)
    })
    .await
}

async fn evolution(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Query(q): Query<On>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.contract_evolution(id, q.date)?)).await
}

async fn types() -> Response {
    axum::Json(bonus_types()).into_response()
}

async fn rules(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.bonus_rules()?)).await
}

async fn save_rule(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(rule): Input<BonusRule>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.save_bonus_rule(&user, &rule)?)).await
}

async fn hours(
    State(shared): State<Shared>,
    Path((code, id, employee)): Path<(String, i64, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.line_hours(id, employee)?)).await
}

async fn save_hours(
    State(shared): State<Shared>,
    Path((code, id, employee)): Path<(String, i64, i64)>,
    User(user): User,
    Input(hours): Input<Vec<LineHour>>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_line_hours(&user, id, employee, &hours)?)
    })
    .await
}

async fn awards(
    State(shared): State<Shared>,
    Path((code, id, employee)): Path<(String, i64, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.line_awards(id, employee)?)).await
}

async fn save_awards(
    State(shared): State<Shared>,
    Path((code, id, employee)): Path<(String, i64, i64)>,
    User(user): User,
    Input(awards): Input<Vec<LineAward>>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_line_awards(&user, id, employee, &awards)?)
    })
    .await
}

async fn tickets(
    State(shared): State<Shared>,
    Path((code, id, employee)): Path<(String, i64, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.tickets(id, employee)?)).await
}

async fn save_tickets(
    State(shared): State<Shared>,
    Path((code, id, employee)): Path<(String, i64, i64)>,
    User(user): User,
    Input(tickets): Input<Vec<Ticket>>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_tickets(&user, id, employee, &tickets)?)
    })
    .await
}

async fn all_tickets(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.payroll_tickets(id)?)).await
}

async fn copy_tickets(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.copy_meal_tickets(&user, id)?)).await
}

async fn parts(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| {
        ok(json!({ "parts": l.payroll_parts(id)?, "withheld": l.payroll_withheld(id)? }))
    })
    .await
}

/// The draft holds the pay of one person, so it goes only to the browser.
async fn mail(
    State(shared): State<Shared>,
    Path((code, id, employee)): Path<(String, i64, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let made = l.payslip_mail(&user, company, id, employee)?;
        download("message/rfc822", &made.name, made.content)
    })
    .await
}

async fn redirects(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.tax_redirects()?)).await
}

async fn save_redirect(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(redirect): Input<Redirect>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_tax_redirect(&user, &redirect)?)
    })
    .await
}

async fn options(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.payroll_options()?)).await
}

async fn save_options(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(options): Input<PayrollOptions>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_payroll_options(&user, &options)?)
    })
    .await
}

async fn wages(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.average_wages()?)).await
}

async fn save_wage(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(wage): Input<MinimumWage>,
) -> Response {
    with_ledger(
        shared,
        code,
        move |l| ok(l.save_average_wage(&user, &wage)?),
    )
    .await
}

/// The personal deduction of art. 77 for the incomes of the band, by dependants.
async fn deductions(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<InMonth>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let minimum = l.minimum_wage(q.month)?;
        let mut rows = Vec::new();
        // One row for each 50 lei above the minimum wage, up to 2 000 lei above it.
        for step in 0..=40_i64 {
            let above = libreconta_core::money::Money::from_bani(step * 5_000);
            let gross = minimum + above;
            let mut values = Vec::new();
            for dependants in 0..=4 {
                values.push(salary::deduction(&Income {
                    gross,
                    minimum,
                    main_job: true,
                    dependants,
                    ..Income::default()
                })?);
            }
            rows.push(json!({ "gross": gross, "deductions": values }));
        }
        ok(json!({ "minimum": minimum, "hour": hour_wage(q.month)?, "rows": rows }))
    })
    .await
}

async fn percents(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.sick_percents()?)).await
}

async fn save_percent(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(percent): Input<SickPercent>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_sick_percent(&user, &percent)?)
    })
    .await
}

async fn base_preview(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<BaseQuery>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.sick_base_preview(q.employee, q.from)?)
    })
    .await
}

#[derive(Deserialize)]
struct TableQuery {
    employee: i64,
}

async fn sick_table(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<TableQuery>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.sick_table(q.employee)?)).await
}

async fn leave_days(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.leave_days()?)).await
}

async fn leave_document(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Query(q): Query<On>,
) -> Response {
    with_company(shared, code, move |company, l| {
        ok(l.leave_document(company, id, q.date)?)
    })
    .await
}

async fn connection(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(reges): Extension<Arc<RegesStore>>,
) -> Response {
    with_company(shared, code, move |company, _| ok(reges.setup(company)?)).await
}

async fn save_connection(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(reges): Extension<Arc<RegesStore>>,
    User(user): User,
    Input(connection): Input<RegesConnection>,
) -> Response {
    with_company(shared, code, move |company, l| {
        ok(reges.save(l, &user, company, &connection)?)
    })
    .await
}

async fn delete_connection(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(reges): Extension<Arc<RegesStore>>,
    User(user): User,
) -> Response {
    with_company(shared, code, move |company, l| {
        ok(reges.delete(l, &user, company)?)
    })
    .await
}

async fn lists() -> Response {
    let mut lists: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for entry in reges_lists() {
        lists
            .entry(entry.list)
            .or_default()
            .push((entry.code, entry.name));
    }
    axum::Json(lists).into_response()
}

async fn messages(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.reges_messages_kept()?)).await
}

async fn import(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(files): Input<Files>,
) -> Response {
    with_company(shared, code, move |company, l| {
        ok(l.import_reges(&user, &company.county, &files.files)?)
    })
    .await
}

async fn push(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_company(shared, code, move |company, l| {
        ok(l.push_reges_history(
            &user,
            &company.county,
            &company.city,
            Local::now().date_naive(),
        )?)
    })
    .await
}

async fn all_messages(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(reges): Extension<Arc<RegesStore>>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let http = crate::rest_http::reges();
        let service = RegesOnline::new(http.as_ref(), reges.in_use(company)?);
        ok(l.take_reges_results(&user, &service, true)?)
    })
    .await
}

async fn line_document(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Query(q): Query<On>,
) -> Response {
    with_company(shared, code, move |company, l| {
        ok(l.reges_document(company, id, q.date)?)
    })
    .await
}
