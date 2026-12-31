//! Routes of the vehicles, per diem and work norms.

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use chrono::NaiveDate;
use libreconta_core::account::Symbol;
use libreconta_core::currency::Rate;
use libreconta_core::money::Money;
use libreconta_core::per_diem::{NewPerDiem, legal_rates};
use libreconta_core::vehicle::{Paper, Trip, Vehicle};
use libreconta_core::work_norm::{NewRecord, Norm};
use serde::Deserialize;
use serde_json::json;

use super::{Input, Period, Shared, User, ok, with_ledger};

#[derive(Deserialize)]
struct PaperReport {
    #[serde(default)]
    vehicle: Option<i64>,
    from: NaiveDate,
    to: NaiveDate,
}

#[derive(Deserialize)]
struct Payment {
    date: NaiveDate,
    account: Symbol,
    #[serde(default)]
    amount: Option<Money>,
    /// For a payment from a currency account.
    #[serde(default)]
    rate: Option<Rate>,
}

#[derive(Deserialize)]
struct Nothing {}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/vehicles", get(vehicles).post(add_vehicle))
        .route("/vehicles/{id}", put(update_vehicle).delete(remove_vehicle))
        .route("/vehicles/{id}/papers", get(papers))
        .route("/vehicles/{id}/trips", get(trips))
        .route("/vehicle-papers", get(paper_report).post(save_paper))
        .route(
            "/vehicle-papers/{id}",
            put(update_paper).delete(remove_paper),
        )
        .route("/trips", post(save_trip))
        .route("/trips/{id}", delete(remove_trip))
        .route("/per-diem", get(per_diems).post(add_per_diem))
        .route("/per-diem/rates", get(rates))
        .route("/per-diem/amounts", post(amounts))
        .route(
            "/per-diem/{id}",
            put(update_per_diem).delete(remove_per_diem),
        )
        .route("/per-diem/{id}/payment", post(pay_per_diem))
        .route("/per-diem/{id}/payroll", post(to_payroll))
        .route("/norms", get(norms).post(add_norm))
        .route("/norms/{id}", put(update_norm).delete(remove_norm))
        .route("/work-records", get(records).post(add_record))
        .route(
            "/work-records/{id}",
            put(update_record).delete(remove_record),
        )
}

async fn vehicles(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    let today = chrono::Local::now().date_naive();
    with_ledger(shared, code, move |l| ok(l.vehicles(today)?)).await
}

async fn add_vehicle(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(vehicle): Input<Vehicle>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_vehicle(&user, None, &vehicle)?)
    })
    .await
}

async fn update_vehicle(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(vehicle): Input<Vehicle>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_vehicle(&user, Some(id), &vehicle)?)
    })
    .await
}

async fn remove_vehicle(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_vehicle(&user, id)?)).await
}

async fn papers(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| ok(l.vehicle_papers(id)?)).await
}

async fn paper_report(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<PaperReport>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let rows: Vec<_> = l
            .paper_report(q.vehicle, q.from, q.to)?
            .into_iter()
            .map(|(registration, paper)| json!({ "registration": registration, "paper": paper }))
            .collect();
        ok(rows)
    })
    .await
}

async fn save_paper(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(mut paper): Input<Paper>,
) -> Response {
    // A new paper; a change goes through its own route, with the right to change.
    paper.id = 0;
    with_ledger(shared, code, move |l| {
        ok(l.save_vehicle_paper(&user, &paper)?)
    })
    .await
}

async fn update_paper(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(mut paper): Input<Paper>,
) -> Response {
    paper.id = id;
    with_ledger(shared, code, move |l| {
        ok(l.save_vehicle_paper(&user, &paper)?)
    })
    .await
}

async fn remove_paper(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(
        shared,
        code,
        move |l| ok(l.delete_vehicle_paper(&user, id)?),
    )
    .await
}

async fn trips(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Query(p): Query<Period>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.trips(id, p.from, p.to)?)).await
}

async fn save_trip(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(trip): Input<Trip>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.save_trip(&user, &trip)?)).await
}

async fn remove_trip(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_trip(&user, id)?)).await
}

async fn rates() -> Response {
    super::blocking(|| ok(legal_rates())).await
}

async fn per_diems(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(p): Query<Period>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.per_diems(p.from, p.to)?)).await
}

async fn amounts(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Input(new): Input<NewPerDiem>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let (amounts, currency, rate) = l.per_diem_amounts(&new)?;
        ok(json!({ "amounts": amounts, "currency": currency, "rate": rate }))
    })
    .await
}

async fn add_per_diem(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(new): Input<NewPerDiem>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_per_diem(&user, None, &new)?)
    })
    .await
}

async fn update_per_diem(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(new): Input<NewPerDiem>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_per_diem(&user, Some(id), &new)?)
    })
    .await
}

async fn remove_per_diem(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_per_diem(&user, id)?)).await
}

async fn pay_per_diem(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(payment): Input<Payment>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.pay_per_diem_at(
            &user,
            id,
            payment.date,
            &payment.account,
            payment.amount,
            payment.rate,
        )?)
    })
    .await
}

async fn to_payroll(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.per_diem_to_payroll(&user, id)?)).await
}

async fn norms(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.norms()?)).await
}

async fn add_norm(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(norm): Input<Norm>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.save_norm(&user, None, &norm)?)).await
}

async fn update_norm(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(norm): Input<Norm>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_norm(&user, Some(id), &norm)?)
    })
    .await
}

async fn remove_norm(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_norm(&user, id)?)).await
}

async fn records(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(p): Query<Period>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.work_records(p.from, p.to)?)).await
}

async fn add_record(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(record): Input<NewRecord>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_work_record(&user, None, &record)?)
    })
    .await
}

async fn update_record(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(record): Input<NewRecord>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_work_record(&user, Some(id), &record)?)
    })
    .await
}

async fn remove_record(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_work_record(&user, id)?)).await
}
