mod access;
mod assets;
mod commerce;
mod currency;
mod declaration_files;
mod documents;
#[cfg(test)]
mod doors_tests;
mod einvoice;
mod filings;
mod fiscal;
mod forms;
mod goods;
mod import;
mod limits;
#[cfg(test)]
mod limits_tests;
mod mail;
mod maintenance;
mod online;
mod payroll;
mod people;
mod printing;
mod records;
mod reminders;
mod rest_tax;
mod resttrade;
mod route;
mod saga;
#[cfg(test)]
mod saga_tests;
mod saga_web;
#[cfg(test)]
mod saga_web_tests;
mod sales;
mod second;
#[cfg(test)]
mod security_tests;
mod setup;
mod small;
mod stations;
mod stock;
mod tax;
mod trade;
mod v1;
mod window;

mod operations;
mod saft;
mod shareholders;
mod staff;
mod statements;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::Bytes;
use axum::extract::{ConnectInfo, FromRequest, FromRequestParts, Path, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use chrono::NaiveDate;
use libreconta_core::Error;
use libreconta_core::account::{Account, Symbol};
use libreconta_core::automation::Automation;
use libreconta_core::closing::Step;
use libreconta_core::company::{Companies, Company};
use libreconta_core::ledger::{Actor, Ledger, NewCompound, NewEntry, Opening, Settings, check_day};
use libreconta_core::money::Money;
use libreconta_core::period::Month;
use libreconta_core::reges_store::RegesStore;
use libreconta_core::report::{Activities, Level, SheetOptions, TrialBalanceOptions};
use libreconta_core::users::{LogFilter, Operation};
use libreconta_core::{guard, question};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use tokio::sync::Notify;

use crate::anaf_forms::Shelf;
use crate::anaf_tool::AnafTool;
use crate::folder::Near;
use crate::net::doors::{Peer, Work};
use crate::net::{self, Door, Network};

pub(crate) use window::Window;

type Shared = Arc<Mutex<Companies>>;
type Answer = Result<Response, Failure>;

struct Failure(Error);

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Failure(error)
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            Error::Database(_) | Error::Io(_) => {
                eprintln!("{}", self.0);
                StatusCode::INTERNAL_SERVER_ERROR
            }
            Error::UnknownCompany(_)
            | Error::UnknownEntry(_)
            | Error::UnknownAccount(_)
            | Error::UnknownRecord(_) => StatusCode::NOT_FOUND,
            Error::Forbidden(_) | Error::AdminOnly | Error::SetupCode => StatusCode::FORBIDDEN,
            Error::Login => StatusCode::UNAUTHORIZED,
            Error::Throttled(_) => StatusCode::TOO_MANY_REQUESTS,
            Error::Confirm(question) => {
                let key = libreconta_core::question::key(question);
                let yes = libreconta_core::question::expects_yes(question);
                let body = Json(json!({ "question": question, "key": key, "yes": yes }));
                return (StatusCode::CONFLICT, body).into_response();
            }
            _ => StatusCode::UNPROCESSABLE_ENTITY,
        };
        let said = match &self.0 {
            Error::Io(error) if error.kind() == std::io::ErrorKind::StorageFull => {
                "Nu mai este loc pe disc. Faceți loc pe el și reluați".to_owned()
            }
            error => error.to_string(),
        };
        let mut body = json!({ "error": said });
        if let Error::Halts(_) = self.0 {
            // The next one would end the same way.
            body["halts"] = true.into();
        }
        (status, Json(body)).into_response()
    }
}

/// A JSON body whose errors read as plain messages for the accountant.
struct Input<T>(T);

impl<T: DeserializeOwned, S: Send + Sync> FromRequest<S> for Input<T> {
    type Rejection = Response;

    async fn from_request(request: Request, state: &S) -> Result<Self, Response> {
        let kind = request.headers().get(header::CONTENT_TYPE);
        if kind.is_none_or(|k| k != "application/json") {
            return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response());
        }
        let body = Bytes::from_request(request, state)
            .await
            .map_err(IntoResponse::into_response)?;
        let refused = |text: &str| {
            let body = Json(json!({ "error": text }));
            (StatusCode::UNPROCESSABLE_ENTITY, body).into_response()
        };
        let mut reader = serde_json::Deserializer::from_slice(&body);
        let input = serde_path_to_error::deserialize(&mut reader).map_err(|error| {
            let place = error.path().to_string();
            let text = error.inner().to_string();
            let text = in_words(text.split(" at line ").next().unwrap_or_default());
            let body = Json(json!({ "error": text, "field": place }));
            (StatusCode::UNPROCESSABLE_ENTITY, body).into_response()
        })?;
        reader
            .end()
            .map_err(|_| refused("Cererea are ceva în plus la sfârșit"))?;
        if let Ok(value) = serde_json::from_slice(&body) {
            check_days(&value).map_err(|error| refused(&error.to_string()))?;
        }
        Ok(Input(input))
    }
}

/// What the readers of dates and of JSON say, for the accountant.
fn in_words(error: &str) -> String {
    const DATE: [&str; 5] = [
        "input is out of range",
        "input contains invalid characters",
        "premature end of input",
        "trailing input",
        "no possible date and time matching input",
    ];
    if DATE.contains(&error) {
        return "Data nu există în calendar sau nu este scrisă corect".to_owned();
    }
    match error.strip_prefix("missing field ") {
        Some(field) => format!("Lipsește câmpul {}", field.trim_matches('`')),
        None => error.to_owned(),
    }
}

/// Every date of a request is in the years that the books work with, in whatever field it
/// comes: one saved value must not stop a page for everybody. A text counts as a date when
/// its year has four digits or a sign, so that a number like `1-2-3` stays a number; what a
/// page walks day by day is checked again where it is saved.
fn check_days(value: &Value) -> libreconta_core::Result<()> {
    match value {
        Value::String(text) => {
            let text = text.trim_start();
            let dated = text.starts_with(['+', '-']) || text.find('-').is_some_and(|at| at >= 4);
            match text.parse() {
                Ok(day) if dated => check_day(day),
                _ => Ok(()),
            }
        }
        Value::Array(list) => list.iter().try_for_each(check_days),
        Value::Object(fields) => fields.values().try_for_each(check_days),
        _ => Ok(()),
    }
}

fn ok<T: Serialize>(value: T) -> Answer {
    Ok(Json(value).into_response())
}

/// The user, with the `Confirmed` header as the answer to the program's question.
struct User(Actor);

impl<S: Send + Sync> FromRequestParts<S> for User {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, StatusCode> {
        let access::Identity(user) = parts.extensions.get().ok_or(StatusCode::UNAUTHORIZED)?;
        Ok(User(Actor {
            name: user.name.clone(),
            admin: user.admin,
            confirmed: parts.headers.contains_key("confirmed"),
        }))
    }
}

/// SQLite calls block, so they run outside the async worker threads.
async fn blocking<F>(work: F) -> Response
where
    F: FnOnce() -> Answer + Send + 'static,
{
    // The restrictions and the answers of the user go with the work to its thread.
    let restriction = access::RESTRICTION.try_with(Clone::clone).ok().flatten();
    let answers = access::ANSWERS.try_with(Clone::clone).ok().flatten();
    let program = access::PROGRAM.try_with(Clone::clone).ok().flatten();
    let (program, trial) = program.map_or((None, false), |(name, trial)| (Some(name), trial));
    let work = move || {
        let answer = guard::tried(trial, || {
            guard::through(program, || {
                question::agreed(answers, || guard::restricted(restriction, work))
            })
        });
        match answer {
            // The trial got to the end: only its last step was refused, as it should be.
            Err(Failure(error)) if trial && guard::would_be_kept(&error) => ok(()),
            answer => answer,
        }
    };
    match tokio::task::spawn_blocking(work).await {
        Ok(answer) => answer.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The list of the companies and what changes it. Everybody waits meanwhile.
async fn with_companies<F>(shared: Shared, work: F) -> Response
where
    F: FnOnce(&mut Companies) -> Answer + Send + 'static,
{
    blocking(move || work(&mut shared.lock().unwrap_or_else(PoisonError::into_inner))).await
}

async fn with_ledger<F>(shared: Shared, code: String, work: F) -> Response
where
    F: FnOnce(&mut Ledger) -> Answer + Send + 'static,
{
    blocking(move || {
        let mut ledger = shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ledger(&code)?;
        work(&mut ledger)
    })
    .await
}

/// What needs the company as well as its books. The other companies do not wait for it.
async fn with_company<F>(shared: Shared, code: String, work: F) -> Response
where
    F: FnOnce(&Company, &mut Ledger) -> Answer + Send + 'static,
{
    blocking(move || {
        let (company, mut ledger) = {
            let companies = shared.lock().unwrap_or_else(PoisonError::into_inner);
            (companies.get(&code)?, companies.ledger(&code)?)
        };
        work(&company, &mut ledger)
    })
    .await
}

#[derive(Deserialize)]
struct Period {
    from: NaiveDate,
    to: NaiveDate,
}

#[derive(Deserialize)]
struct BalanceQuery {
    from: NaiveDate,
    to: NaiveDate,
    #[serde(default)]
    level: Level,
    #[serde(default)]
    with: String,
    #[serde(default)]
    without: String,
    #[serde(default)]
    off_balance: bool,
    #[serde(default)]
    currency: String,
    #[serde(default)]
    activity: Option<i64>,
    #[serde(default)]
    by_activity: bool,
}

#[derive(Deserialize)]
struct SheetQuery {
    from: NaiveDate,
    to: NaiveDate,
    account: Symbol,
    #[serde(default)]
    counterpart: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    per_document: bool,
}

#[derive(Deserialize)]
struct JournalQuery {
    from: NaiveDate,
    to: NaiveDate,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    off_balance: bool,
}

#[derive(Deserialize)]
struct GeneralLedgerQuery {
    from: NaiveDate,
    to: NaiveDate,
    #[serde(default)]
    account: String,
    #[serde(default)]
    synthetic: bool,
}

#[derive(Deserialize)]
struct Year {
    year: i32,
}

#[derive(Deserialize)]
struct InventoryCount {
    year: i32,
    account: Symbol,
    counted: Money,
    #[serde(default)]
    reason: String,
}

#[derive(Deserialize)]
struct StartMonth {
    month: Month,
}

#[derive(Deserialize)]
struct Closing {
    /// Sets payable VAT against recoverable VAT. Only for the VAT step.
    #[serde(default)]
    offset: bool,
    /// Books the differences of the deferred VAT accounts first. Only for the VAT step.
    #[serde(default)]
    adjust: bool,
}

fn some(text: String) -> Option<String> {
    Some(text).filter(|t| !t.trim().is_empty())
}

fn some_symbol(text: String) -> Result<Option<Symbol>, Error> {
    some(text).map(|t| t.parse()).transpose()
}

fn prefixes(text: &str) -> Vec<String> {
    text.split([',', ' '])
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The modules of the user interface.
const SCRIPTS: &[(&str, &str)] = &[
    ("saving.js", include_str!("../ui/saving.js")),
    ("account.js", include_str!("../ui/account.js")),
    ("automation.js", include_str!("../ui/automation.js")),
    ("api-docs.js", include_str!("../ui/api-docs.js")),
    ("anaf.js", include_str!("../ui/anaf.js")),
    ("server.js", include_str!("../ui/server.js")),
    ("filings.js", include_str!("../ui/filings.js")),
    ("anaf-links.js", include_str!("../ui/anaf-links.js")),
    ("anaf-return.js", include_str!("../ui/anaf-return.js")),
    ("sayings.js", include_str!("../ui/sayings.js")),
    ("theme.js", include_str!("../ui/theme.js")),
    ("shell.js", include_str!("../ui/shell.js")),
    ("fleet.js", include_str!("../ui/fleet.js")),
    ("code128.js", include_str!("../ui/code128.js")),
    ("expense-report.js", include_str!("../ui/expense-report.js")),
    (
        "intrastat-print.js",
        include_str!("../ui/intrastat-print.js"),
    ),
    ("invoice-print.js", include_str!("../ui/invoice-print.js")),
    ("holders.js", include_str!("../ui/holders.js")),
    ("hover.js", include_str!("../ui/hover.js")),
    ("chart.js", include_str!("../ui/chart.js")),
    ("beneficial.js", include_str!("../ui/beneficial.js")),
    ("windows.js", include_str!("../ui/windows.js")),
    ("frame.js", include_str!("../ui/frame.js")),
    ("layouts.js", include_str!("../ui/layouts.js")),
    ("widths.js", include_str!("../ui/widths.js")),
    ("combo.js", include_str!("../ui/combo.js")),
    ("dates.js", include_str!("../ui/dates.js")),
    ("file-field.js", include_str!("../ui/file-field.js")),
    ("icons.js", include_str!("../ui/icons.js")),
    ("start.js", include_str!("../ui/start.js")),
    ("saga.js", include_str!("../ui/saga.js")),
    ("saga-web.js", include_str!("../ui/saga-web.js")),
    ("saft.js", include_str!("../ui/saft.js")),
    ("sales-print.js", include_str!("../ui/sales-print.js")),
    ("sales-tools.js", include_str!("../ui/sales-tools.js")),
    (
        "statement-notes.js",
        include_str!("../ui/statement-notes.js"),
    ),
    (
        "statement-table.js",
        include_str!("../ui/statement-table.js"),
    ),
    ("statements.js", include_str!("../ui/statements.js")),
    ("app.js", include_str!("../ui/app.js")),
    ("assets.js", include_str!("../ui/assets.js")),
    ("auth.js", include_str!("../ui/auth.js")),
    ("books.js", include_str!("../ui/books.js")),
    ("commerce.js", include_str!("../ui/commerce.js")),
    ("common.js", include_str!("../ui/common.js")),
    ("company.js", include_str!("../ui/company.js")),
    ("currency.js", include_str!("../ui/currency.js")),
    ("closing-extra.js", include_str!("../ui/closing-extra.js")),
    ("d112-screen.js", include_str!("../ui/d112-screen.js")),
    ("d112.js", include_str!("../ui/d112.js")),
    ("declarations.js", include_str!("../ui/declarations.js")),
    ("documents.js", include_str!("../ui/documents.js")),
    ("efactura.js", include_str!("../ui/efactura.js")),
    ("etransport.js", include_str!("../ui/etransport.js")),
    ("export.js", include_str!("../ui/export.js")),
    ("files.js", include_str!("../ui/files.js")),
    ("general.js", include_str!("../ui/general.js")),
    ("online.js", include_str!("../ui/online.js")),
    ("help.js", include_str!("../ui/help.js")),
    ("importing.js", include_str!("../ui/importing.js")),
    ("logistics.js", include_str!("../ui/logistics.js")),
    ("mail.js", include_str!("../ui/mail.js")),
    ("maintenance.js", include_str!("../ui/maintenance.js")),
    ("master.js", include_str!("../ui/master.js")),
    ("office.js", include_str!("../ui/office.js")),
    ("leaves.js", include_str!("../ui/leaves.js")),
    ("ledgers.js", include_str!("../ui/ledgers.js")),
    ("panel.js", include_str!("../ui/panel.js")),
    ("pay-kinds.js", include_str!("../ui/pay-kinds.js")),
    ("payroll.js", include_str!("../ui/payroll.js")),
    ("retail.js", include_str!("../ui/retail.js")),
    ("simulation.js", include_str!("../ui/simulation.js")),
    ("stock-tools.js", include_str!("../ui/stock-tools.js")),
    ("people.js", include_str!("../ui/people.js")),
    ("printing.js", include_str!("../ui/printing.js")),
    ("records.js", include_str!("../ui/records.js")),
    ("report.js", include_str!("../ui/report.js")),
    ("goods.js", include_str!("../ui/goods.js")),
    ("lots.js", include_str!("../ui/lots.js")),
    ("stock-reports.js", include_str!("../ui/stock-reports.js")),
    ("recipes.js", include_str!("../ui/recipes.js")),
    ("serials.js", include_str!("../ui/serials.js")),
    ("opening-stock.js", include_str!("../ui/opening-stock.js")),
    (
        "production-orders.js",
        include_str!("../ui/production-orders.js"),
    ),
    ("prices.js", include_str!("../ui/prices.js")),
    ("stock.js", include_str!("../ui/stock.js")),
    ("d100.js", include_str!("../ui/d100.js")),
    ("d101.js", include_str!("../ui/d101.js")),
    ("tax.js", include_str!("../ui/tax.js")),
    ("tax-orders.js", include_str!("../ui/tax-orders.js")),
    ("trade-tools.js", include_str!("../ui/trade-tools.js")),
    ("treasury.js", include_str!("../ui/treasury.js")),
    ("staff.js", include_str!("../ui/staff.js")),
    ("timesheet.js", include_str!("../ui/timesheet.js")),
    ("ui.js", include_str!("../ui/ui.js")),
    ("vat-journal.js", include_str!("../ui/vat-journal.js")),
    ("vat.js", include_str!("../ui/vat.js")),
];

/// The logo, and the letters for computers without those of Windows (Selawik, OFL 1.1).
const PICTURES: &[(&str, &str, &[u8])] = &[
    (
        "logo.svg",
        "image/svg+xml",
        include_bytes!("../ui/logo.svg"),
    ),
    (
        "logo-dark.svg",
        "image/svg+xml",
        include_bytes!("../ui/logo-dark.svg"),
    ),
    (
        "mark.svg",
        "image/svg+xml",
        include_bytes!("../ui/mark.svg"),
    ),
    (
        "mark-dark.svg",
        "image/svg+xml",
        include_bytes!("../ui/mark-dark.svg"),
    ),
    (
        "selawk.woff2",
        "font/woff2",
        include_bytes!("../ui/fonts/selawk.woff2"),
    ),
    (
        "selawksb.woff2",
        "font/woff2",
        include_bytes!("../ui/fonts/selawksb.woff2"),
    ),
    (
        "selawkb.woff2",
        "font/woff2",
        include_bytes!("../ui/fonts/selawkb.woff2"),
    ),
];

/// The program, and the code that the first visitor needs when there is no user yet.
pub(crate) fn router(
    companies: Companies,
    network: Network,
    stop: Arc<Notify>,
    window: Option<Arc<Window>>,
) -> libreconta_core::Result<(Router, Option<String>)> {
    let auth = access::Auth::open(companies.folder())?;
    let code = auth.setup_code().map(str::to_owned);
    let (mut app, _) = whole(companies, auth, network, stop)?;
    if let Some(window) = window {
        app = app.layer(Extension(window));
    }
    Ok((app, code))
}

/// How often the automatic sending looks whether the run of the day is due.
#[cfg_attr(test, allow(dead_code))]
const AUTOMATIC_EVERY: std::time::Duration = std::time::Duration::from_secs(15 * 60);

#[cfg(test)]
fn app(
    companies: Companies,
    auth: Arc<access::Auth>,
    network: Network,
    stop: Arc<Notify>,
) -> libreconta_core::Result<Router> {
    Ok(whole(companies, auth, network, stop)?.0)
}

/// The screens and what is behind them, and the gateway of the programs outside.
fn whole(
    companies: Companies,
    auth: Arc<access::Auth>,
    network: Network,
    stop: Arc<Notify>,
) -> libreconta_core::Result<(Router, Arc<v1::Gateway>)> {
    let automation = Automation::open(companies.folder())?;
    let session_users = auth.clone();
    let companies_folder = companies.folder().to_owned();
    let companies = Arc::new(Mutex::new(companies));
    let gate = access::Gate {
        auth: auth.clone(),
        companies: companies.clone(),
    };
    let gateway = v1::Gateway::new(automation, auth.clone(), companies.clone(), network.clone());
    let books = Router::new()
        .route("/state", get(state))
        .route("/settings", put(save_settings))
        .route(
            "/accounts",
            get(accounts).post(add_account).put(update_account),
        )
        .route("/accounts/{symbol}", delete(delete_account))
        .route("/opening", get(opening).put(set_opening))
        .route(
            "/opening/validation",
            post(validate_opening).delete(reopen_opening),
        )
        .route("/entries", get(entries).post(add_entry))
        .route("/entries/{id}", put(update_entry).delete(delete_entry))
        .route("/compounds", post(add_compound))
        .route("/trial-balance", get(trial_balance))
        .route("/account-sheet", get(account_sheet))
        .route("/account-note", get(account_note))
        .route("/journal", get(journal))
        .route("/general-ledger", get(general_ledger))
        .route("/inventory", get(inventory).put(save_inventory_count))
        .route("/opening/entries", get(opening_entries))
        .route(
            "/closing/{step}",
            get(step_entries).post(close_step).delete(undo_step),
        )
        .route("/log", get(operation_log))
        .route("/log/activity", get(activity))
        .merge(trade::routes())
        .merge(documents::routes())
        .merge(stock::routes())
        .merge(payroll::routes())
        .merge(assets::routes())
        .merge(tax::routes())
        .merge(statements::routes())
        .merge(saft::routes())
        .merge(shareholders::routes())
        .merge(operations::routes())
        .merge(setup::routes())
        .merge(import::routes())
        .merge(reminders::routes())
        .merge(commerce::routes())
        .merge(currency::routes())
        .merge(fiscal::routes())
        .merge(declaration_files::routes())
        .merge(forms::routes())
        .merge(filings::routes())
        .merge(einvoice::routes())
        .merge(people::routes())
        .merge(staff::routes())
        .merge(sales::routes())
        .merge(records::routes())
        .merge(printing::routes())
        .merge(goods::routes())
        .merge(resttrade::routes())
        .merge(online::routes())
        .merge(rest_tax::routes())
        .merge(mail::routes())
        .merge(small::routes());
    let spv = Arc::new(einvoice::Spv::new(
        crate::spv_http::way(),
        &companies_folder,
    ));
    let reges = Arc::new(RegesStore::new(&companies_folder));
    let online = Arc::new(online::Online::new(
        crate::online_http::way(),
        &companies_folder,
    ));
    let mail = Arc::new(mail::Mail::new(crate::mail_smtp::way(), &companies_folder));
    // Not in the tests: they call the job themselves. A thread of its own, because a run
    // waits for ANAF.
    #[cfg(not(test))]
    {
        let (companies, spv, mail) = (companies.clone(), spv.clone(), mail.clone());
        std::thread::spawn(move || {
            loop {
                einvoice::send_automatically(&companies, &spv, &mail);
                std::thread::sleep(AUTOMATIC_EVERY);
            }
        });
    }
    #[cfg(not(test))]
    gateway
        .clone()
        .send_messages(crate::hooks::way(network.clone()));
    let inner = Router::new()
        .route(
            "/",
            get(|| asset("text/html; charset=utf-8", include_str!("../ui/index.html"))),
        )
        .route(
            "/{script}",
            get(|Path(script): Path<String>| async move {
                if let Some((_, body)) = SCRIPTS.iter().find(|(name, _)| *name == script) {
                    return asset("text/javascript; charset=utf-8", body).await;
                }
                match PICTURES.iter().find(|(name, ..)| *name == script) {
                    Some((_, kind, body)) => {
                        ([(header::CONTENT_TYPE, *kind)], *body).into_response()
                    }
                    None => StatusCode::NOT_FOUND.into_response(),
                }
            }),
        )
        // Where ANAF sends the browser back. The page hands the address to the assistant, which
        // waits in another tab with the session of its user.
        .route(
            net::ANAF_RETURN,
            get(|| {
                asset(
                    "text/html; charset=utf-8",
                    include_str!("../ui/anaf-return.html"),
                )
            }),
        )
        .route(
            "/caen.tsv",
            get(|| {
                asset(
                    "text/tab-separated-values; charset=utf-8",
                    libreconta_core::company::CAEN_CODES,
                )
            }),
        )
        .route(
            "/style.css",
            get(|| asset("text/css; charset=utf-8", include_str!("../ui/style.css"))),
        )
        .route(
            "/api/companies",
            get(list_companies).post(create_company).put(update_company),
        )
        .nest("/api/companies/{code}", learned(books))
        .merge(access::routes(auth.clone()))
        .merge(second::routes(auth.clone()))
        .merge(v1::admin_routes(gateway.clone()))
        .merge(saga::routes(auth.clone()))
        .merge(saga_web::routes())
        .merge(maintenance::routes(auth))
        .merge(mail::admin_routes())
        .merge(window::routes())
        .layer(Extension(session_users))
        .layer(Extension(saga::Turn::default()))
        .layer(middleware::from_fn_with_state(
            stations::Stations::new(),
            stations::watch,
        ))
        .layer(middleware::from_fn_with_state(gate, access::enforce))
        .layer(Extension(spv))
        .layer(Extension(reges))
        .layer(Extension(online))
        .layer(Extension(mail))
        .layer(Extension(network.clone()))
        .layer(Extension(stop))
        .layer(Extension(AnafTool::open(&companies_folder)))
        .layer(Extension(Shelf::open(&companies_folder)))
        .layer(Extension(Arc::new(filings::Filings::new(
            &companies_folder,
        ))))
        .with_state(companies);
    gateway.stands_before(inner.clone());
    let app = v1::routes(gateway.clone())
        .layer(middleware::from_fn_with_state(gateway.clone(), keyed))
        .merge(inner)
        .layer(middleware::from_fn_with_state(network, guard));
    Ok((app, gateway))
}

#[cfg(any(test, debug_assertions))]
fn learned(books: Router<Shared>) -> Router<Shared> {
    books.layer(middleware::from_fn(v1::shapes::learning::learn))
}

#[cfg(not(any(test, debug_assertions)))]
fn learned(books: Router<Shared>) -> Router<Shared> {
    books
}

async fn asset(kind: &'static str, body: &'static str) -> Response {
    ([(header::CONTENT_TYPE, kind)], body).into_response()
}

/// The program has no service worker. This one removes itself and what it kept.
const GOODBYE: &str = "self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (event) => event.waitUntil(self.registration.unregister()));
";

/// Refuses requests that other web sites could send through the user's browser.
async fn guard(
    State(network): State<Network>,
    headers: HeaderMap,
    mut request: Request,
    next: Next,
) -> Response {
    let text = |name| {
        headers
            .get(name)
            .and_then(|v: &HeaderValue| v.to_str().ok())
    };
    let host = text(header::HOST).unwrap_or_default();
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    let peer = request
        .extensions()
        .get::<ConnectInfo<Peer>>()
        .map(|ConnectInfo(peer)| peer.clone());
    let _working = peer.as_ref().map(|peer| peer.work.begins());
    if let Some(peer) = &peer {
        request = request.map(|body| peer.work.follows(body));
    }
    let door = match &peer {
        Some(peer) => network.door_at(peer.at, peer.door),
        None => Some(network.main_door().1),
    };
    let Some(door) = door else {
        // The browser then looks for the program again, and finds the doors of today.
        let gone = [(header::CONNECTION, "close")];
        return (StatusCode::FORBIDDEN, gone, CLOSED_DOOR).into_response();
    };
    if door == Door::Forward {
        return forward(&network, name, request.uri());
    }
    let secure = matches!(door, Door::Secure | Door::Proxy);
    let scheme = if secure { "https://" } else { "http://" };
    let same_origin = text(header::ORIGIN).is_none_or(|o| o.strip_prefix(scheme) == Some(host));
    // Another port of this computer counts as the same site for the cookie, not as the same origin.
    let fetched = text(header::HeaderName::from_static("sec-fetch-site"));
    let foreign = request.uri().path().starts_with("/api/")
        && fetched.is_some_and(|site| !matches!(site, "same-origin" | "none"));
    // `localhost` can also mean `::1`, where another program of this computer can listen.
    if !secure && name == "localhost" && request.uri().path() == "/" {
        let place = format!("http://{}/", host.replacen("localhost", "127.0.0.1", 1));
        return Redirect::temporary(&place).into_response();
    }
    let (from, inside) = match (door, &peer) {
        // The door looks at each new connection; one from before can be of a proxy that the
        // settings do not name any more.
        (Door::Proxy, Some(peer)) if !network.proxies(peer.from.ip()) => {
            return StatusCode::FORBIDDEN.into_response();
        }
        (Door::Proxy, Some(peer)) => match behind_proxy(&headers) {
            Ok((from, inside)) => (from.unwrap_or(peer.from.ip()), inside),
            Err(text) => return (StatusCode::FORBIDDEN, text).into_response(),
        },
        (_, peer) => {
            let here = Ipv4Addr::LOCALHOST.into();
            let from = peer.as_ref().map_or(here, |peer| peer.from.ip());
            (from, net::inside(from))
        }
    };
    // Whoever comes through a proxy of this computer looks as if he sat at it.
    if !secure && from.is_loopback() && headers.iter().any(|(name, value)| says_proxy(name, value))
    {
        return (StatusCode::FORBIDDEN, WRONG_DOOR).into_response();
    }
    if door == Door::Office && !inside {
        return (StatusCode::FORBIDDEN, NOT_HERE).into_response();
    }
    if !network.answers(door, name) {
        let here = name.is_empty()
            || name == "localhost"
            || name
                .trim_matches(['[', ']'])
                .parse::<IpAddr>()
                .is_ok_and(|a| a.is_loopback());
        let said = match door {
            Door::Own if here => "",
            // Only a proxy brings another name to the door of this computer.
            Door::Own => WRONG_DOOR,
            _ => UNKNOWN_NAME,
        };
        return (StatusCode::FORBIDDEN, said).into_response();
    }
    if !same_origin || foreign {
        return StatusCode::FORBIDDEN.into_response();
    }
    // A page that used this port before can have left a worker that changes our files.
    if headers.contains_key("service-worker") {
        return asset("text/javascript; charset=utf-8", GOODBYE).await;
    }
    let near = !secure && from.is_loopback();
    request.extensions_mut().insert(Near(near));
    let agent = text(header::USER_AGENT).unwrap_or_default();
    request.extensions_mut().insert(access::Client {
        from,
        inside,
        secure,
        agent: agent.chars().take(300).collect(),
    });
    let start = matches!(request.uri().path(), "/" | "/api/session");
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    if start {
        // The same page can also have left its own files in the cache, for a year.
        headers.insert(
            header::HeaderName::from_static("clear-site-data"),
            HeaderValue::from_static("\"cache\""),
        );
    }
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'self'; img-src 'self' blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if secure {
        // A month, so that a firm can still go back to a network without a certificate.
        headers.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=2592000"),
        );
    }
    response
}

/// Does this header say that somebody else asks through a proxy? A filter against viruses on the
/// computer of the user also writes `Via`, and names him himself in `X-Real-IP`.
fn says_proxy(name: &header::HeaderName, value: &header::HeaderValue) -> bool {
    let name = name.as_str();
    let another = || {
        let address = value.to_str().ok().and_then(|v| v.trim().parse().ok());
        !address.is_some_and(|a: IpAddr| a.to_canonical().is_loopback())
    };
    name.starts_with("x-forwarded-") || name == "forwarded" || name == "x-real-ip" && another()
}

const FORWARDED_FOR: &str = "x-forwarded-for";
const CLOSED_DOOR: &str = "LibreConta nu mai răspunde la această adresă. Un Admin a schimbat-o în Administrare, Întreținere BD, Client-Server.";
const WRONG_DOOR: &str = "Proxy-ul trebuie să trimită la portul ales pentru el în LibreConta: Administrare, Întreținere BD, Client-Server.";
const NOT_HERE: &str = "LibreConta nu răspunde din internet fără HTTPS. Un Admin pornește HTTPS din rețeaua firmei: Administrare, Întreținere BD, Client-Server.";
const UNKNOWN_NAME: &str = "LibreConta nu este pornit sub acest nume. Un Admin îl adaugă în Administrare, Întreținere BD, Client-Server.";
const OPEN_PROXY: &str = "Proxy-ul nu spune că legătura cu browserul este HTTPS. El trebuie să trimită X-Forwarded-Proto și X-Forwarded-For, ca în exemplul din LibreConta.";

/// What the proxy says about who asks: the address, and whether it is inside. The last address is
/// written by our proxy, and can be the private one of another proxy before it. Those before come
/// from there or from the browser, who can only make itself a stranger with them.
fn behind_proxy(headers: &HeaderMap) -> Result<(Option<IpAddr>, bool), &'static str> {
    let lines = |name: &str| -> Vec<String> {
        let lines = headers.get_all(name).iter();
        lines
            .flat_map(|line| line.to_str().unwrap_or_default().split(','))
            .map(|part| part.trim().to_owned())
            .collect()
    };
    if lines("x-forwarded-proto").last().map(String::as_str) != Some("https") {
        return Err(OPEN_PROXY);
    }
    let named: Vec<Option<IpAddr>> = lines(FORWARDED_FOR)
        .iter()
        .map(|part| {
            let with_port = || part.parse().map(|place: SocketAddr| place.ip());
            part.parse().or_else(|_| with_port()).ok()
        })
        .collect();
    if named.is_empty() {
        return Err(OPEN_PROXY);
    }
    let mut read = named.iter().flatten().map(IpAddr::to_canonical);
    let stranger = read.clone().rfind(|address| !net::inside(*address));
    let inside = stranger.is_none() && named.iter().all(Option::is_some);
    Ok((stranger.or(read.next_back()), inside))
}

/// A connection by which a program asks with a good key is not one of a stranger.
async fn keyed(State(gateway): State<Arc<v1::Gateway>>, request: Request, next: Next) -> Response {
    let work = work_of(request.extensions()).filter(|work| !work.known());
    let headers = request.headers().clone();
    let response = next.run(request).await;
    if let Some(work) = work
        && headers.contains_key(header::AUTHORIZATION)
        && response.status() != StatusCode::UNAUTHORIZED
    {
        let good = tokio::task::spawn_blocking(move || gateway.key(&headers).is_ok());
        if good.await.unwrap_or(false) {
            work.is_of_a_user();
        }
    }
    response
}

/// The connection of a request, when it came by one.
fn work_of(extensions: &axum::http::Extensions) -> Option<Work> {
    let ConnectInfo(peer) = extensions.get::<ConnectInfo<Peer>>()?;
    Some(peer.work.clone())
}

/// The port without encryption beside a secure one: the answers for Let's Encrypt, and the
/// way to the secure address for everybody else.
fn forward(network: &Network, name: &str, asked: &Uri) -> Response {
    let token = asked.path().strip_prefix("/.well-known/acme-challenge/");
    if let Some(answer) = token.and_then(|token| network.answers.of(token)) {
        return ([(header::CONTENT_TYPE, "application/octet-stream")], answer).into_response();
    }
    if !network.answers(Door::Forward, name) || token.is_some() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let port = match network.settings().https_port {
        443 => String::new(),
        port => format!(":{port}"),
    };
    let rest = asked.path_and_query().map_or("/", |rest| rest.as_str());
    Redirect::permanent(&format!("https://{name}{port}{rest}")).into_response()
}

async fn list_companies(
    State(shared): State<Shared>,
    Extension(access::Identity(user)): Extension<access::Identity>,
) -> Response {
    with_companies(shared, move |c| {
        let mut companies = c.list()?;
        companies.retain(|company| {
            user.check(Some(&company.code), &[], Operation::Read)
                .is_ok()
        });
        ok(companies)
    })
    .await
}

async fn create_company(
    State(shared): State<Shared>,
    Extension(auth): Extension<Arc<access::Auth>>,
    User(user): User,
    Input(company): Input<Company>,
) -> Response {
    with_companies(shared, move |c| {
        let made = c.create(&user, &company)?;
        if let Err(error) = auth.close_new_company(None, &made.code) {
            c.discard(&made.code)?;
            return Err(error.into());
        }
        ok(made)
    })
    .await
}

async fn update_company(
    State(shared): State<Shared>,
    User(user): User,
    Input(company): Input<Company>,
) -> Response {
    with_companies(shared, move |c| ok(c.update(&user, &company)?)).await
}

async fn state(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| {
        let start = l.start_month()?;
        let closing = start.map(|_| l.closing_state()).transpose()?;
        let sale_prices = l.warehouses()?.iter().any(|w| w.at_sale_price);
        ok(
            json!({ "start": start, "closing": closing, "settings": l.settings()?,
            "sale_prices": sale_prices, "waiting": l.efactura_waiting()? }),
        )
    })
    .await
}

async fn save_settings(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(settings): Input<Settings>,
) -> Response {
    with_ledger(
        shared,
        code,
        move |l| ok(l.save_settings(&user, &settings)?),
    )
    .await
}

async fn accounts(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.accounts()?)).await
}

#[derive(Deserialize)]
struct NoteQuery {
    account: Symbol,
}

async fn account_note(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<NoteQuery>,
) -> Response {
    let today = chrono::Local::now().date_naive();
    with_ledger(
        shared,
        code,
        move |l| ok(l.account_note(&q.account, today)?),
    )
    .await
}

async fn add_account(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(account): Input<Account>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.add_account(&user, &account)?)).await
}

async fn update_account(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(change): Input<AccountChange>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let AccountChange { account, was } = change;
        match was.filter(|was| *was != account.symbol) {
            Some(was) => l.rename_account(&user, &was, &account)?,
            None => l.update_account(&user, &account)?,
        }
        ok(())
    })
    .await
}

#[derive(Deserialize)]
struct AccountChange {
    #[serde(flatten)]
    account: Account,
    /// The symbol it had, when an unused account gets another.
    was: Option<Symbol>,
}

async fn delete_account(
    State(shared): State<Shared>,
    Path((code, symbol)): Path<(String, String)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.delete_account(&user, &symbol.parse()?)?)
    })
    .await
}

async fn opening(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.opening()?)).await
}

async fn set_opening(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(line): Input<Opening>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.set_opening(&user, &line)?)).await
}

async fn validate_opening(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(start): Input<StartMonth>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.validate_opening(&user, start.month)?)
    })
    .await
}

async fn reopen_opening(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.reopen_opening(&user)?)).await
}

async fn entries(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(p): Query<Period>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.entries(p.from, p.to)?)).await
}

async fn add_entry(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(entry): Input<NewEntry>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.post(&user, &entry)?)).await
}

async fn update_entry(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(entry): Input<NewEntry>,
) -> Response {
    with_ledger(
        shared,
        code,
        move |l| ok(l.update_entry(&user, id, &entry)?),
    )
    .await
}

async fn delete_entry(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_entry(&user, id)?)).await
}

async fn add_compound(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(entry): Input<NewCompound>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.post_compound(&user, &entry)?)).await
}

async fn trial_balance(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<BalanceQuery>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let options = TrialBalanceOptions {
            level: q.level,
            with_analytics: prefixes(&q.with),
            without_analytics: prefixes(&q.without),
            off_balance: q.off_balance,
            currency: (!q.currency.is_empty()).then_some(q.currency),
            activities: match q.activity {
                Some(id) => Activities::One(id),
                None if q.by_activity => Activities::Split,
                None => Activities::All,
            },
        };
        ok(l.trial_balance(q.from, q.to, &options)?)
    })
    .await
}

async fn account_sheet(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<SheetQuery>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let options = SheetOptions {
            counterpart: some_symbol(q.counterpart)?,
            kind: some(q.kind),
            per_document: q.per_document,
        };
        ok(l.account_sheet(&q.account, q.from, q.to, &options)?)
    })
    .await
}

async fn journal(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<JournalQuery>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.journal_register(q.from, q.to, some(q.kind).as_deref(), q.off_balance)?)
    })
    .await
}

async fn general_ledger(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<GeneralLedgerQuery>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let account = some_symbol(q.account)?;
        ok(l.general_ledger(account.as_ref(), q.from, q.to, q.synthetic)?)
    })
    .await
}

async fn inventory(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Year>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.inventory_register(q.year)?)).await
}

async fn save_inventory_count(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(count): Input<InventoryCount>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_inventory_count(
            &user,
            count.year,
            &count.account,
            count.counted,
            &count.reason,
        )?)
    })
    .await
}

async fn opening_entries(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.opening_entries()?)).await
}

async fn step_entries(
    State(shared): State<Shared>,
    Path((code, step)): Path<(String, Step)>,
    Query(q): Query<rest_tax::OfMonth>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let month = q.month.map_or_else(|| l.current_month(), Ok)?;
        ok(l.step_entries_of(month, step)?)
    })
    .await
}

async fn close_step(
    State(shared): State<Shared>,
    Path((code, step)): Path<(String, Step)>,
    User(user): User,
    Input(closing): Input<Closing>,
) -> Response {
    with_ledger(shared, code, move |l| match step {
        Step::Stock => ok(l.close_stock(&user)?),
        Step::Discharge => ok(l.close_discharge(&user)?),
        Step::Vat => ok(l.close_vat_with(&user, closing.offset, closing.adjust)?),
        Step::Depreciation => ok(l.close_depreciation(&user)?),
        Step::Tax => ok(l.close_tax(&user)?),
        Step::Result => ok(l.close_result(&user)?),
        Step::Month => ok(l.close_month(&user)?),
    })
    .await
}

async fn undo_step(
    State(shared): State<Shared>,
    Path((code, step)): Path<(String, Step)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.undo_step(&user, step)?)).await
}

async fn activity(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(filter): Query<LogFilter>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.activity_days(&filter)?)).await
}

async fn operation_log(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(filter): Query<LogFilter>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.operations(&filter, 1000)?)).await
}
