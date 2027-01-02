//! Routes of the financial statements, their typed values, versions and general data.

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use chrono::NaiveDate;
use libreconta_core::statement_documents::Paper;
use libreconta_core::statements::{Edit, EntityType, FormulaEdit, GeneralData};
use serde::Deserialize;
use serde_json::json;

use super::forms::{Desk, fill};
use super::{Input, Shared, User, ok, with_company, with_ledger};

#[derive(Deserialize)]
struct Choice {
    end: NaiveDate,
    #[serde(default)]
    entity: Option<EntityType>,
}

#[derive(Deserialize)]
struct NewVersion {
    end: NaiveDate,
    entity: EntityType,
    #[serde(default)]
    note: String,
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/statements", get(statement))
        .route("/statements/value", put(save_value).delete(clear_values))
        .route("/statements/formula", put(save_formula))
        .route("/statements/formulas", delete(restore_formulas))
        .route("/statements/data", get(general).put(save_general))
        .route("/statements/paper", get(paper))
        .route("/statements/notes", get(notes).put(save_note))
        .route("/statements/xml", get(file))
        .route("/statements/form", post(form))
        .route("/statements/versions", get(versions).post(save_version))
        .route(
            "/statements/versions/{id}",
            get(version).delete(remove_version),
        )
}

#[derive(Deserialize)]
struct PaperChoice {
    paper: Paper,
    end: NaiveDate,
    #[serde(default)]
    entity: Option<EntityType>,
}

async fn paper(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<PaperChoice>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        ok(ledger.statement_paper(company, q.paper, q.end, q.entity)?)
    })
    .await
}

/// The explanatory notes: tables and texts.
async fn notes(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Choice>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        ok(ledger.statement_notes(company, q.end, q.entity)?)
    })
    .await
}

#[derive(Deserialize)]
struct NoteText {
    end: NaiveDate,
    note: u8,
    /// Empty to go back to the text of the program.
    text: Option<String>,
}

async fn save_note(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(note): Input<NoteText>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_statement_note(&user, note.end, note.note, note.text.as_deref())?)
    })
    .await
}

/// The file for ANAF.
async fn form(desk: Desk, Path(code): Path<String>, Input(q): Input<Choice>) -> Response {
    fill(desk, code, move |company, l| {
        l.form_statements(company, q.end, q.entity)
    })
    .await
}

async fn file(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Choice>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        ok(ledger.statement_xml(company, q.end, q.entity)?)
    })
    .await
}

/// The forms with the identification of the company that they carry.
async fn statement(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Choice>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        let statement = ledger.statement(q.end, q.entity)?;
        ok(json!({ "statement": statement, "company": company }))
    })
    .await
}

async fn save_value(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(edit): Input<Edit>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_statement_value(&user, &edit)?)
    })
    .await
}

async fn save_formula(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(edit): Input<FormulaEdit>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_statement_formula(&user, &edit)?)
    })
    .await
}

/// The entity whose changes go, at a date.
#[derive(Deserialize)]
struct Changed {
    end: NaiveDate,
    entity: EntityType,
}

async fn clear_values(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Query(q): Query<Changed>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.clear_statement_values(&user, q.end, q.entity)?)
    })
    .await
}

async fn restore_formulas(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Query(q): Query<Changed>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.restore_statement_formulas(&user, q.entity, q.end)?)
    })
    .await
}

async fn general(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.general_data()?)).await
}

async fn save_general(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(data): Input<GeneralData>,
) -> Response {
    with_ledger(
        shared,
        code,
        move |l| ok(l.save_general_data(&user, &data)?),
    )
    .await
}

async fn versions(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.statement_versions()?)).await
}

async fn save_version(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(new): Input<NewVersion>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_statement_version(&user, new.end, new.entity, &new.note)?)
    })
    .await
}

async fn version(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| ok(l.statement_version_values(id)?)).await
}

async fn remove_version(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.delete_statement_version(&user, id)?)
    })
    .await
}
