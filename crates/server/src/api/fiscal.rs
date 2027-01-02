//! Routes of the tax files: e-Factura, the VAT declarations, D112, e-Transport, Intrastat
//! and SGR packaging. Nothing here talks to ANAF.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Router};
use chrono::NaiveDate;
use libreconta_core::Error;
use libreconta_core::d112::{CONDITION_CODES, INSURED_TYPES};
use libreconta_core::d394::{PERSON_CODES, REVERSE_CODES};
use libreconta_core::declaration::{Fields, XmlFile};
use libreconta_core::efactura::{EXEMPTIONS, Extra};
use libreconta_core::efactura_import::ImportChoice;
use libreconta_core::employee_setup::EXEMPTIONS as SALARY_EXEMPTIONS;
use libreconta_core::fiscal::Declarant;
use libreconta_core::guard;
use libreconta_core::intrastat::{Flow, VERSION_FIELDS, intrastat_codes};
use libreconta_core::period::Month;
use libreconta_core::sgr::SgrItem;
use libreconta_core::transport::{
    DOCUMENT_TYPES, OPERATIONS, PURPOSES, TransportLine, operation_rules, transport_points,
};
use libreconta_core::users::Operation;
use serde::Deserialize;
use serde_json::json;

use super::access::Identity;
use super::documents::Nothing;
use super::einvoice::{Spv, confirm_transport};
use super::forms::{Desk, fill};
use super::{Input, Shared, User, ok, with_company, with_ledger};

/// SPV files are at most 10 MB; a ZIP holds the invoice and its signature.
const UPLOAD_LIMIT: usize = 20 * 1024 * 1024;

/// The declarations whose typed fields can be changed.
const FORMS: [&str; 11] = [
    "statements",
    "300",
    "301",
    "390",
    "394",
    "398",
    "112",
    "intrastat",
    "intrastat-arrivals",
    "intrastat-dispatches",
    "saft",
];

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/declarant", get(declarant).put(save_declarant))
        .route(
            "/declarations/{form}/{period}",
            get(declaration_fields).put(save_declaration_fields),
        )
        .route("/fiscal-codes", get(codes))
        .route("/efactura/documents", get(candidates))
        .route("/efactura/documents/{id}", get(checks))
        .route("/efactura/documents/{id}/extra", put(save_extra))
        .route("/efactura/generation", post(generate))
        .route("/efactura/files", get(files))
        .route("/efactura/files/{id}", get(file).put(file_state))
        .route(
            "/efactura/received",
            get(received)
                .post(receive)
                .layer(DefaultBodyLimit::max(UPLOAD_LIMIT)),
        )
        .route("/efactura/received/{id}", get(detail).put(cancel))
        .route("/efactura/received/{id}/original", get(original))
        .route("/efactura/received/{id}/import", post(import))
        .route("/d300/{month}", get(return_300))
        .route(
            "/d300/{month}/saved",
            post(save_return).delete(delete_return),
        )
        .route("/d300/{month}/xml", get(return_xml))
        .route("/d394/{month}", get(d394))
        .route("/d394/{month}/xml", get(d394_xml))
        .route("/d390/{month}", get(d390))
        .route("/d390/{month}/xml", get(d390_xml))
        .route("/d301/{month}", get(d301))
        .route("/d301/{month}/xml", get(d301_xml))
        .route("/d398/{month}", get(d398))
        .route("/d398/{month}/xml", get(d398_xml))
        .route("/vat-offers", get(vat_offers))
        .route("/payrolls/{id}/declaration/xml", post(d112_xml))
        .route("/payrolls/{id}/declaration/form", post(d112_form))
        .route("/transports", get(transports).post(add_transport))
        .route(
            "/transports/{id}",
            put(change_transport).delete(delete_transport),
        )
        .route("/transports/{id}/file", post(transport_file))
        .route("/transports/{id}/uit", put(transport_uit))
        .route("/transports/{id}/confirmation", post(confirmation))
        .route("/transports/from-document/{id}", post(from_document))
        .route("/transports/from-transfer/{id}", post(from_transfer))
        .route("/intrastat/{month}/{flow}", get(intrastat))
        .route("/intrastat/{month}/{flow}/xml", get(intrastat_xml))
        .route("/sgr/items", get(sgr_items).put(save_sgr_item))
        .route("/sgr/report", get(sgr_report))
}

async fn declarant(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.declarant()?)).await
}

async fn save_declarant(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(declarant): Input<Declarant>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_declarant(&user, &declarant)?)
    })
    .await
}

/// `-` stands for the fields that hold for every period.
fn scope(form: &str, period: &str) -> Result<String, Error> {
    if !FORMS.contains(&form) {
        return Err(Error::OutOfRange("Declarație"));
    }
    match period {
        "-" => Ok(String::new()),
        // The yearly statements keep their fields by year.
        year if form == "statements" => {
            let year = year.parse().map_err(|_| Error::InvalidPeriod)?;
            Ok(Month::new(year, 12)?.year().to_string())
        }
        month => Ok(month.parse::<Month>()?.to_string()),
    }
}

async fn declaration_fields(
    State(shared): State<Shared>,
    Path((code, form, period)): Path<(String, String, String)>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.declaration_fields(&form, &scope(&form, &period)?)?)
    })
    .await
}

async fn save_declaration_fields(
    State(shared): State<Shared>,
    Path((code, form, period)): Path<(String, String, String)>,
    User(user): User,
    Input(fields): Input<Fields>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let period = scope(&form, &period)?;
        ok(l.save_declaration_fields(&user, &form, &period, &fields)?)
    })
    .await
}

/// The code lists that the screens offer.
async fn codes(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |_| {
        ok(json!({
            "exemptions": EXEMPTIONS,
            "reverse": REVERSE_CODES,
            "person": PERSON_CODES,
            "insured": INSURED_TYPES,
            "conditions": CONDITION_CODES,
            "salaryExemptions": SALARY_EXEMPTIONS,
            "operations": OPERATIONS,
            "purposes": PURPOSES,
            "documentTypes": DOCUMENT_TYPES,
            "operationRules": operation_rules(),
            "borderPoints": transport_points("ptf"),
            "customsOffices": transport_points("bvi"),
            "versions": VERSION_FIELDS,
            "intrastat": {
                "nature_a": intrastat_codes("nature_a"),
                "nature_b": intrastat_codes("nature_b"),
                "terms": intrastat_codes("terms"),
                "mode": intrastat_codes("mode"),
            },
        }))
    })
    .await
}

#[derive(Deserialize)]
struct Candidates {
    from: NaiveDate,
    to: NaiveDate,
    #[serde(default)]
    all: bool,
}

async fn candidates(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Candidates>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.efactura_candidates(q.from, q.to, q.all)?)
    })
    .await
}

async fn checks(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_company(shared, code, move |company, l| {
        ok(json!({
            "checks": l.efactura_checks(company, id)?,
            "extra": l.efactura_extra(id)?,
        }))
    })
    .await
}

async fn save_extra(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(extra): Input<Extra>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_efactura_extra(&user, id, &extra)?)
    })
    .await
}

#[derive(Deserialize)]
struct Chosen {
    ids: Vec<i64>,
}

/// Makes the files of the chosen documents. Each one that cannot be made says why.
async fn generate(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(chosen): Input<Chosen>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let mut results = Vec::new();
        for id in chosen.ids {
            let number = l.document(id)?.header.number;
            match l.efactura_generate(&user, company, id) {
                Ok(file) => {
                    let (name, xml) = l.efactura_file(file.id)?;
                    results.push(json!({ "number": number, "name": name, "xml": xml }));
                }
                Err(error @ (Error::Confirm(_) | Error::Database(_) | Error::Io(_))) => {
                    return Err(error.into());
                }
                Err(error) => {
                    results.push(json!({ "number": number, "error": error.to_string() }));
                }
            }
        }
        ok(results)
    })
    .await
}

async fn files(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.efactura_files()?)).await
}

async fn file(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Extension(Identity(account)): Extension<Identity>,
    User(user): User,
) -> Response {
    let may_send = account
        .check(Some(&code), &["efactura"], Operation::Modify)
        .is_ok();
    with_ledger(shared, code, move |l| {
        let (name, xml) = l.efactura_file(id)?;
        // Who can send it may upload it by hand: the job must not send it too. A program that
        // reads the file only reads it.
        if may_send && !guard::by_program() {
            l.efactura_taken(&user, id)?;
        }
        ok(XmlFile { name, xml })
    })
    .await
}

#[derive(Deserialize)]
struct FileState {
    state: String,
    #[serde(default)]
    upload_id: String,
    #[serde(default)]
    message: String,
}

async fn file_state(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(new): Input<FileState>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.efactura_state(&user, id, &new.state, &new.upload_id, &new.message)?)
    })
    .await
}

async fn received(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.efactura_received()?)).await
}

#[derive(Deserialize)]
struct Upload {
    name: String,
    #[serde(default)]
    upload_id: String,
}

/// The body is the file itself. Its content type cannot be sent by another site without a
/// preflight, which the server does not answer.
async fn receive(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(upload): Query<Upload>,
    User(user): User,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let kind = headers.get(header::CONTENT_TYPE);
    if kind.is_none_or(|k| k != "application/octet-stream") {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    with_company(shared, code, move |company, l| {
        ok(l.efactura_receive(&user, company, &upload.name, &body, Some(&upload.upload_id))?)
    })
    .await
}

async fn detail(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| ok(l.efactura_detail(id)?)).await
}

#[derive(Deserialize)]
struct Cancel {
    cancelled: bool,
}

async fn cancel(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(change): Input<Cancel>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.efactura_cancel(&user, id, change.cancelled)?)
    })
    .await
}

/// The file as it arrived. It is only ever offered for saving.
async fn original(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| {
        let (name, content) = l.efactura_original(id)?;
        let safe: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let headers = [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{safe}\""),
            ),
        ];
        Ok((headers, content).into_response())
    })
    .await
}

async fn import(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(choice): Input<ImportChoice>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(json!({ "document": l.efactura_import(&user, id, &choice)? }))
    })
    .await
}

async fn return_300(
    State(shared): State<Shared>,
    Path((code, month)): Path<(String, Month)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.return_300(month)?)).await
}

async fn save_return(
    State(shared): State<Shared>,
    Path((code, month)): Path<(String, Month)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.save_return_300(&user, month)?)).await
}

async fn delete_return(
    State(shared): State<Shared>,
    Path((code, month)): Path<(String, Month)>,
    User(user): User,
) -> Response {
    with_ledger(
        shared,
        code,
        move |l| ok(l.delete_return_300(&user, month)?),
    )
    .await
}

async fn return_xml(
    State(shared): State<Shared>,
    Path((code, month)): Path<(String, Month)>,
) -> Response {
    with_company(shared, code, move |c, l| ok(l.return_300_xml(c, month)?)).await
}

async fn d394(
    State(shared): State<Shared>,
    Path((code, month)): Path<(String, Month)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.declaration_394(month)?)).await
}

async fn d394_xml(
    State(shared): State<Shared>,
    Path((code, month)): Path<(String, Month)>,
) -> Response {
    with_company(shared, code, move |c, l| {
        ok(l.declaration_394_xml(c, month)?)
    })
    .await
}

async fn d390(
    State(shared): State<Shared>,
    Path((code, month)): Path<(String, Month)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.declaration_390(month)?)).await
}

async fn d390_xml(
    State(shared): State<Shared>,
    Path((code, month)): Path<(String, Month)>,
) -> Response {
    with_company(shared, code, move |c, l| {
        ok(l.declaration_390_xml(c, month)?)
    })
    .await
}

async fn d301(
    State(shared): State<Shared>,
    Path((code, month)): Path<(String, Month)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.declaration_301(month)?)).await
}

async fn d301_xml(
    State(shared): State<Shared>,
    Path((code, month)): Path<(String, Month)>,
) -> Response {
    with_company(shared, code, move |c, l| {
        ok(l.declaration_301_xml(c, month)?)
    })
    .await
}

async fn d398(
    State(shared): State<Shared>,
    Path((code, month)): Path<(String, Month)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.declaration_398(month)?)).await
}

async fn d398_xml(
    State(shared): State<Shared>,
    Path((code, month)): Path<(String, Month)>,
) -> Response {
    with_company(shared, code, move |c, l| {
        ok(l.declaration_398_xml(c, month)?)
    })
    .await
}

async fn vat_offers(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.vat_offers()?)).await
}

/// With what was typed on the screen of the declaration. It keeps the day of the initial
/// declaration, so it is not a GET. Only who may modify the payroll writes that day.
async fn d112_form(desk: Desk, Path((code, id)): Path<(String, i64)>) -> Response {
    fill(desk, code, move |c, l| l.form_112(c, id)).await
}

async fn d112_xml(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Extension(Identity(account)): Extension<Identity>,
    User(user): User,
) -> Response {
    let keeps = account
        .check(Some(&code), &["payroll"], Operation::Modify)
        .is_ok();
    with_company(shared, code, move |c, l| {
        if !keeps {
            return ok(l.declaration_112_copy(c, id)?.0);
        }
        let today = chrono::Local::now().date_naive();
        ok(l.declaration_112_file(&user, c, id, today)?)
    })
    .await
}

#[derive(Deserialize)]
struct Notification {
    #[serde(default)]
    fields: Fields,
    #[serde(default)]
    lines: Vec<TransportLine>,
}

async fn transports(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.transports()?)).await
}

async fn add_transport(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(new): Input<Notification>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_transport(&user, None, &new.fields, &new.lines)?)
    })
    .await
}

async fn change_transport(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(new): Input<Notification>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_transport(&user, Some(id), &new.fields, &new.lines)?)
    })
    .await
}

async fn delete_transport(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_transport(&user, id)?)).await
}

async fn transport_file(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    let today = chrono::Local::now().date_naive();
    with_company(shared, code, move |c, l| {
        ok(l.transport_xml(&user, c, id, today)?)
    })
    .await
}

#[derive(Deserialize)]
struct Uit {
    uit: String,
}

async fn transport_uit(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(new): Input<Uit>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.set_transport_uit(&user, id, &new.uit)?)
    })
    .await
}

#[derive(Deserialize)]
struct Confirmation {
    kind: String,
    #[serde(default)]
    notes: String,
}

async fn confirmation(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Extension(spv): Extension<Arc<Spv>>,
    User(user): User,
    Input(new): Input<Confirmation>,
) -> Response {
    with_company(shared, code, move |c, l| {
        confirm_transport(&spv, l, &user, c, id, &new.kind, &new.notes)
    })
    .await
}

async fn from_document(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_company(shared, code, move |c, l| {
        ok(l.transport_from_document(&user, c, id)?)
    })
    .await
}

async fn from_transfer(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_company(shared, code, move |c, l| {
        ok(l.transport_from_transfer(&user, c, id)?)
    })
    .await
}

async fn intrastat(
    State(shared): State<Shared>,
    Path((code, month, flow)): Path<(String, Month, Flow)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.intrastat(month, flow)?)).await
}

#[derive(Deserialize)]
struct Nil {
    #[serde(default)]
    nil: bool,
}

async fn intrastat_xml(
    State(shared): State<Shared>,
    Path((code, month, flow)): Path<(String, Month, Flow)>,
    Query(q): Query<Nil>,
) -> Response {
    with_company(shared, code, move |c, l| {
        ok(l.intrastat_xml(c, month, flow, q.nil)?)
    })
    .await
}

async fn sgr_items(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.sgr_items()?)).await
}

async fn save_sgr_item(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(item): Input<SgrItem>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.save_sgr_item(&user, &item)?)).await
}

async fn sgr_report(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Packages>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.sgr_report(q.from, q.to, q.warehouse, q.partner)?)
    })
    .await
}

#[derive(Deserialize)]
struct Packages {
    from: NaiveDate,
    to: NaiveDate,
    warehouse: Option<i64>,
    partner: Option<i64>,
}
