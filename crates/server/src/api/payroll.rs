//! Routes of the payroll: its settings, the employees and the payrolls of the months.

use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use axum::{Extension, Router};
use chrono::NaiveDate;
use libreconta_core::employee::Employee;
use libreconta_core::ledger::Ledger;
use libreconta_core::money::Money;
use libreconta_core::payroll::{ItemRequest, LineInput, Payroll, PayrollPayment, Simulation};
use libreconta_core::payroll_setup::{Holiday, MinimumWage, PayrollSettings};
use libreconta_core::period::Month;
use libreconta_core::sick::sick_codes;
use libreconta_core::timesheet::{SHEET_CODES, SheetRow};
use libreconta_core::users::Operation;
use serde::Deserialize;
use serde_json::json;

use super::access::Identity;
use super::documents::Nothing;
use super::trade::resource;
use super::{Input, Shared, User, ok, with_companies, with_company, with_ledger};

#[derive(Deserialize)]
struct NewPayroll {
    month: Month,
    #[serde(default)]
    payment_date: Option<NaiveDate>,
}

#[derive(Deserialize)]
struct PaymentDate {
    payment_date: NaiveDate,
}

#[derive(Deserialize)]
struct PaymentQuery {
    date: Option<NaiveDate>,
}

#[derive(Deserialize)]
struct Months {
    from: Month,
    to: Month,
}

/// A pay item from a percentage, a net value or its gross value.
#[derive(Deserialize)]
struct ItemQuery {
    #[serde(flatten)]
    request: ItemRequest,
    #[serde(default)]
    gross: Option<Money>,
}

#[derive(Deserialize)]
struct Year {
    year: i32,
}

#[derive(Deserialize)]
struct On {
    date: NaiveDate,
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .merge(resource(
            "/bonuses",
            Ledger::bonuses,
            Ledger::save_bonus,
            Ledger::delete_bonus,
        ))
        .merge(resource(
            "/leaves",
            Ledger::leaves,
            Ledger::save_leave,
            Ledger::delete_leave,
        ))
        .merge(resource(
            "/retentions",
            Ledger::retentions,
            Ledger::save_retention,
            Ledger::delete_retention,
        ))
        .merge(resource(
            "/sick-leaves",
            Ledger::sick_leaves,
            Ledger::save_sick_leave,
            Ledger::delete_sick_leave,
        ))
        .route("/sick-leaves/{id}/base", get(sick_base))
        .route("/sick-codes", get(codes))
        .route("/payrolls/{id}/sick", get(payroll_sick))
        .route(
            "/payrolls/{id}/timesheet",
            get(timesheet).post(add_sheet_row),
        )
        .route(
            "/payrolls/{id}/timesheet/{row}",
            put(update_sheet_row).delete(delete_sheet_row),
        )
        .route("/payrolls/{id}/timesheet-refresh", post(refresh_sheet))
        .route(
            "/payrolls/{id}/lines/{employee}/item-value",
            post(item_value),
        )
        .route("/employees", get(employees).post(add_employee))
        .route("/employee-names", get(employee_names))
        .route(
            "/employees/{id}",
            put(update_employee).delete(delete_employee),
        )
        .route("/employees/{id}/months", get(employee_months))
        .route("/leave-status", get(leave_status))
        .route("/payroll-settings", get(settings).put(save_settings))
        .route("/minimum-wages", get(wages).put(save_wage))
        .route("/minimum-wages/{month}", delete(delete_wage))
        .route("/holidays", get(holidays).put(save_holiday))
        .route("/holidays/{date}", delete(delete_holiday))
        .route("/payroll-simulation", post(simulate))
        .route("/payrolls", get(payrolls).post(add_payroll))
        .route(
            "/payrolls/{id}",
            get(payroll).put(update_payroll).delete(delete_payroll),
        )
        .route("/payrolls/{id}/refresh", post(refresh))
        .route("/payrolls/{id}/lines/{employee}", put(save_line))
        .route("/payrolls/{id}/validation", post(validate))
        .route("/payrolls/{id}/devalidation", post(devalidate))
        .route("/payrolls/{id}/entries", get(entries))
        .route("/payrolls/{id}/payment", get(due).post(pay))
        .route("/payrolls/{id}/d112", get(declaration))
}

async fn employees(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.employees()?)).await
}

/// Only the names, for the screens that choose a person and must not see personal data.
async fn employee_names(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| {
        let names = l.employees()?.into_iter().map(|e| {
            let name = format!("{} {}", e.name, e.first_name);
            json!({ "id": e.id, "code": e.code, "name": name, "contract": e.contract })
        });
        ok(names.collect::<Vec<_>>())
    })
    .await
}

/// The county of the company goes with the employee.
async fn save(
    shared: Shared,
    code: String,
    user: User,
    id: Option<i64>,
    employee: Employee,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        ledger.confirm_employee(&user.0, id, &employee)?;
        ok(ledger.save_employee(&user.0, &company.county, id, &employee)?)
    })
    .await
}

async fn add_employee(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    user: User,
    Input(employee): Input<Employee>,
) -> Response {
    save(shared, code, user, None, employee).await
}

async fn update_employee(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    user: User,
    Input(employee): Input<Employee>,
) -> Response {
    save(shared, code, user, Some(id), employee).await
}

async fn delete_employee(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_employee(&user, id)?)).await
}

async fn employee_months(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Query(q): Query<Months>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.employee_months(id, q.from, q.to)?)
    })
    .await
}

async fn leave_status(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Year>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.leave_status(q.year)?)).await
}

async fn settings(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| {
        let settings = l.payroll_settings()?;
        let kinds = settings.kinds.iter().flat_map(|k| &k.items);
        let names: Vec<&str> = kinds.map(|k| k.name.as_str()).collect();
        ok(json!({ "settings": settings, "item_names": names }))
    })
    .await
}

async fn save_settings(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(settings): Input<PayrollSettings>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_payroll_settings(&user, &settings)?)
    })
    .await
}

async fn wages(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.minimum_wages()?)).await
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
        move |l| ok(l.save_minimum_wage(&user, &wage)?),
    )
    .await
}

async fn delete_wage(
    State(shared): State<Shared>,
    Path((code, month)): Path<(String, Month)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.delete_minimum_wage(&user, month)?)
    })
    .await
}

async fn holidays(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Year>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.holidays(q.year)?)).await
}

async fn save_holiday(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(holiday): Input<Holiday>,
) -> Response {
    // An Admin changes the calendar of the program; others only that of their company.
    if user.admin {
        with_companies(shared, move |companies| {
            ok(companies.save_holiday_everywhere(&user, &holiday)?)
        })
        .await
    } else {
        with_ledger(shared, code, move |l| ok(l.save_holiday(&user, &holiday)?)).await
    }
}

async fn delete_holiday(
    State(shared): State<Shared>,
    Path((code, date)): Path<(String, NaiveDate)>,
    User(user): User,
) -> Response {
    if user.admin {
        with_companies(shared, move |companies| {
            ok(companies.delete_holiday_everywhere(&user, date)?)
        })
        .await
    } else {
        with_ledger(shared, code, move |l| ok(l.delete_holiday(&user, date)?)).await
    }
}

async fn simulate(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Input(request): Input<Simulation>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.simulate_salary(&request)?)).await
}

/// The head counts the other persons of the month, whose sum is the income of one when there is
/// only one. So it does that only for who may open their statement.
fn shown(Identity(user): &Identity, code: &str, payroll: Payroll) -> Payroll {
    match user.check(Some(code), &["incomes"], Operation::Read) {
        Ok(()) => payroll,
        Err(_) => payroll.of_employees(),
    }
}

async fn payrolls(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(who): Extension<Identity>,
) -> Response {
    with_ledger(shared, code.clone(), move |l| {
        let all = l.payrolls()?.into_iter();
        ok(all.map(|p| shown(&who, &code, p)).collect::<Vec<_>>())
    })
    .await
}

async fn add_payroll(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(who): Extension<Identity>,
    User(user): User,
    Input(new): Input<NewPayroll>,
) -> Response {
    with_ledger(shared, code.clone(), move |l| {
        let made = l.create_payroll(&user, new.month, new.payment_date)?;
        ok(shown(&who, &code, made))
    })
    .await
}

async fn payroll(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Extension(who): Extension<Identity>,
) -> Response {
    with_ledger(shared, code.clone(), move |l| {
        let head = shown(&who, &code, l.payroll(id)?);
        ok(json!({ "payroll": head, "lines": l.payroll_lines(id)?, "people": l.payroll_people(id)? }))
    })
    .await
}

async fn update_payroll(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(new): Input<PaymentDate>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.set_payment_date(&user, id, new.payment_date)?)
    })
    .await
}

async fn delete_payroll(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_payroll(&user, id)?)).await
}

async fn refresh(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Extension(who): Extension<Identity>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code.clone(), move |l| {
        ok(shown(&who, &code, l.refresh_payroll(&user, id)?))
    })
    .await
}

async fn save_line(
    State(shared): State<Shared>,
    Path((code, id, employee)): Path<(String, i64, i64)>,
    User(user): User,
    Input(input): Input<LineInput>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_payroll_line(&user, id, employee, &input)?)
    })
    .await
}

async fn validate(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.validate_payroll(&user, id)?)).await
}

async fn devalidate(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.devalidate_payroll(&user, id)?)).await
}

async fn entries(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| ok(l.payroll_note(id)?)).await
}

async fn due(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Query(q): Query<PaymentQuery>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.payroll_due(id, q.date)?)).await
}

async fn pay(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(payment): Input<PayrollPayment>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.pay_payroll(&user, id, &payment)?)
    })
    .await
}

async fn declaration(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.declaration_112(id)?)).await
}

async fn codes(Query(q): Query<On>) -> Response {
    axum::response::IntoResponse::into_response(axum::Json(sick_codes(q.date)))
}

async fn sick_base(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.sick_base_summary(id)?)).await
}

async fn payroll_sick(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.payroll_sick(id)?)).await
}

async fn timesheet(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(json!({ "sheet": l.timesheet(id)?, "codes": SHEET_CODES }))
    })
    .await
}

async fn add_sheet_row(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(row): Input<SheetRow>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_timesheet_row(&user, id, None, &row)?)
    })
    .await
}

async fn update_sheet_row(
    State(shared): State<Shared>,
    Path((code, id, at)): Path<(String, i64, i64)>,
    User(user): User,
    Input(row): Input<SheetRow>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_timesheet_row(&user, id, Some(at), &row)?)
    })
    .await
}

async fn delete_sheet_row(
    State(shared): State<Shared>,
    Path((code, id, at)): Path<(String, i64, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.delete_timesheet_row(&user, id, at)?)
    })
    .await
}

async fn refresh_sheet(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.refresh_timesheet(&user, id)?)).await
}

async fn item_value(
    State(shared): State<Shared>,
    Path((code, id, employee)): Path<(String, i64, i64)>,
    Input(query): Input<ItemQuery>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.pay_item(id, employee, &query.request, query.gross)?)
    })
    .await
}
