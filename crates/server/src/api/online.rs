//! The routes of the online services: the register of VAT payers, VIES, the source of the
//! exchange rates, the online shops, the payment links and the statement of the courier.
//! Every service is off until an Admin turns it on. No lock of the companies and no
//! transaction is held while a service is called.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Router};
use chrono::{Local, NaiveDate, Utc};
use libreconta_core::Error;
use libreconta_core::account::Symbol;
use libreconta_core::anaf_register::{Checked, register_code};
use libreconta_core::company::Company;
use libreconta_core::ledger::VatMode;
use libreconta_core::online_store::{Connection, OnlineStore, Service};
use libreconta_core::partner::PartnerKind;
use libreconta_core::rate_source::RateSettings;
use libreconta_core::shop::{ExportReport, ShopImport, StockLine};
use libreconta_core::spv::{Http, REGISTER_BATCH, Request, Response as Answered, register_many};
use libreconta_core::vies;
use serde::Deserialize;
use serde_json::{Value, json};

use super::access::Identity;
use super::documents::Nothing;
use super::einvoice::Spv;
use super::import::closed_screens;
use super::{Answer, Input, Shared, User, ok, with_company, with_ledger};

/// The register of ANAF takes one request a second.
const REGISTER_PAUSE: Duration = Duration::from_millis(1_100);

pub(crate) struct Online {
    http: Arc<dyn Http>,
    store: OnlineStore,
    /// One run of a shop, or one new payment link, at a time.
    lock: Mutex<()>,
    /// One change of the file of the connections at a time. Never held over the network.
    files: Mutex<()>,
    register: Mutex<Option<Instant>>,
}

impl Online {
    pub fn new(http: Arc<dyn Http>, folder: &std::path::Path) -> Self {
        Online {
            http,
            store: OnlineStore::new(folder),
            lock: Mutex::new(()),
            files: Mutex::new(()),
            register: Mutex::new(None),
        }
    }

    fn one(&self) -> std::sync::MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn file(&self) -> std::sync::MutexGuard<'_, ()> {
        self.files.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sends the stock in one run. Removing or changing the connection stops what has not
    /// left yet.
    pub(super) fn send_stock(
        &self,
        company: &Company,
        service: Service,
        connection: &Connection,
        lines: &[StockLine],
    ) -> Result<ExportReport, Error> {
        let http = WhileConnected {
            online: self,
            company,
            service,
            connection,
        };
        if service != Service::Stockxml {
            return libreconta_core::shop::send_stock(service, connection, &http, lines);
        }
        let xml = libreconta_core::shop::stock_xml(company, Local::now().date_naive(), lines);
        libreconta_core::shop::upload_stock_xml(connection, &http, xml)?;
        Ok(ExportReport {
            updated: lines.len(),
            ..ExportReport::default()
        })
    }

    /// Removes the connections of a company that is deleted.
    pub(super) fn forget(&self, code: &str) -> Result<(), Error> {
        let _file = self.file();
        self.store.forget(code)
    }

    /// One request of the register, a second after the last one. The connection of the company
    /// can go off during that wait, so it is looked at just before the request.
    fn ask_register(
        &self,
        spv: &Spv,
        company: &Company,
        codes: &[u64],
        today: NaiveDate,
    ) -> Result<std::collections::HashMap<u64, libreconta_core::spv::PartnerData>, Error> {
        let mut last = self.register.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(wait) = last.and_then(|at| REGISTER_PAUSE.checked_sub(at.elapsed())) {
            std::thread::sleep(wait);
        }
        spv.store().require(company)?;
        let found = register_many(spv.http(), codes, today);
        *last = Some(Instant::now());
        found
    }
}

/// The way to a service for one run, closed once its connection is gone or changed.
struct WhileConnected<'a> {
    online: &'a Online,
    company: &'a Company,
    service: Service,
    connection: &'a Connection,
}

impl Http for WhileConnected<'_> {
    fn send(&self, request: Request) -> libreconta_core::Result<Answered> {
        let now = self.online.store.connection(self.company, self.service);
        if now.ok().as_ref() != Some(self.connection) {
            return Err(Error::Refused(
                "Conexiunea a fost ștearsă sau schimbată în timpul trimiterii. O parte din date \
                 poate să fi ajuns deja",
            ));
        }
        self.online.http.send(request)
    }
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/online/services", get(services))
        .route(
            "/online/services/{service}",
            put(connect).delete(disconnect),
        )
        .route("/partner-verification/{kind}/{id}", post(verify))
        .route("/partner-checks/{kind}", get(checks).post(verify_all))
        .route("/partner-lookup", post(lookup))
        .route("/partner-warning", get(warning))
        .route("/rates/source", get(rate_source).put(save_rate_source))
        .route("/rates/fetch", post(fetch_rates))
        .route("/vies", get(vies_switch).put(save_vies_switch))
        .route("/vies/check", post(vies_check))
        .route("/online/stock", post(export_stock))
        .route("/online/orders", post(fetch_orders))
        .route("/online/statement", post(courier_statement))
        .route(
            "/documents/{id}/payment-link",
            get(payment_link).post(make_link).delete(delete_link),
        )
}

/* Connections */

async fn services(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(online): Extension<Arc<Online>>,
) -> Response {
    with_company(shared, code, move |company, _| {
        ok(online.store.status(company)?)
    })
    .await
}

async fn connect(
    State(shared): State<Shared>,
    Path((code, service)): Path<(String, Service)>,
    Extension(online): Extension<Arc<Online>>,
    User(user): User,
    Input(typed): Input<Connection>,
) -> Response {
    with_company(shared, code, move |company, l| {
        {
            let _file = online.file();
            online.store.set(&user, company, service, &typed)?;
        }
        l.note(
            &user,
            "conexiune online",
            &format!("{} salvată", service.title()),
        )?;
        ok(online.store.status(company)?)
    })
    .await
}

async fn disconnect(
    State(shared): State<Shared>,
    Path((code, service)): Path<(String, Service)>,
    Extension(online): Extension<Arc<Online>>,
    User(user): User,
) -> Response {
    with_company(shared, code, move |company, l| {
        {
            let _file = online.file();
            online.store.remove(&user, company, service)?;
        }
        l.note(
            &user,
            "conexiune online",
            &format!("{} ștearsă", service.title()),
        )?;
        ok(online.store.status(company)?)
    })
    .await
}

/* The register of VAT payers. It is on with the connection of the company with ANAF. */

fn partner_kind(name: &str) -> Option<PartnerKind> {
    match name {
        "suppliers" => Some(PartnerKind::Supplier),
        "customers" => Some(PartnerKind::Customer),
        _ => None,
    }
}

/// Asks the register about one partner and records what it says.
async fn verify(
    State(shared): State<Shared>,
    Path((code, kind, id)): Path<(String, String, i64)>,
    Extension(spv): Extension<Arc<Spv>>,
    Extension(online): Extension<Arc<Online>>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    let Some(kind) = partner_kind(&kind) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    with_company(shared, code, move |company, l| {
        spv.store().require(company)?;
        let partner = l.partner_to_check(kind, id)?;
        let cui = partner.register_code.ok_or(Error::Refused(
            "Partenerul nu are un cod fiscal românesc de verificat",
        ))?;
        let today = Local::now().date_naive();
        let mut found = online.ask_register(&spv, company, &[cui], today)?;
        let data = found.remove(&cui);
        let checked = l.apply_check(&user, kind, id, cui, today, data.as_ref())?;
        let saved = l.partners(kind)?.into_iter().find(|p| p.id == id);
        ok(json!({ "partner": saved, "register": data, "checked": checked }))
    })
    .await
}

#[derive(Deserialize)]
struct After {
    #[serde(default)]
    after: i64,
}

/// The next partners of "all": one request of the register. The browser asks again from
/// `next` until there is none, so it can show how far it got.
async fn verify_all(
    State(shared): State<Shared>,
    Path((code, kind)): Path<(String, String)>,
    Extension(spv): Extension<Arc<Spv>>,
    Extension(online): Extension<Arc<Online>>,
    User(user): User,
    Input(from): Input<After>,
) -> Response {
    let Some(kind) = partner_kind(&kind) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    with_company(shared, code, move |company, l| {
        spv.store().require(company)?;
        let (partners, left) = l.partners_to_check(kind, from.after, REGISTER_BATCH)?;
        let mut codes: Vec<u64> = partners.iter().filter_map(|p| p.register_code).collect();
        codes.sort_unstable();
        codes.dedup();
        let today = Local::now().date_naive();
        let found = if codes.is_empty() {
            Default::default()
        } else {
            online.ask_register(&spv, company, &codes, today)?
        };
        let mut results = Vec::new();
        for partner in &partners {
            let Some(cui) = partner.register_code else {
                results.push(Checked::without_answer(
                    partner,
                    "skipped",
                    "fără cod fiscal românesc; nu se trimite nimic".to_owned(),
                ));
                continue;
            };
            match l.apply_check(&user, kind, partner.id, cui, today, found.get(&cui)) {
                Ok(checked) => results.push(checked),
                Err(error @ (Error::Database(_) | Error::Io(_))) => return Err(error.into()),
                Err(error) => results.push(Checked::without_answer(
                    partner,
                    "failed",
                    error.to_string(),
                )),
            }
        }
        let left = left.saturating_sub(partners.len());
        let next = partners.last().map(|p| p.id).filter(|_| left > 0);
        ok(json!({ "results": results, "next": next, "left": left }))
    })
    .await
}

async fn checks(
    State(shared): State<Shared>,
    Path((code, kind)): Path<(String, String)>,
) -> Response {
    let Some(kind) = partner_kind(&kind) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    with_ledger(shared, code, move |l| ok(l.partner_checks(kind)?)).await
}

#[derive(Deserialize)]
struct Typed {
    tax_code: String,
}

/// The data of a fiscal code that is typed for a new partner. `null` when the company is not
/// connected, so nothing left the computer.
async fn lookup(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(spv): Extension<Arc<Spv>>,
    Extension(online): Extension<Arc<Online>>,
    Input(typed): Input<Typed>,
) -> Response {
    with_company(shared, code, move |company, _| {
        let cui = register_code("RO", &typed.tax_code);
        let Some(cui) = cui.filter(|_| spv.store().enabled(company).unwrap_or(false)) else {
            return ok(Value::Null);
        };
        let mut found = online.ask_register(&spv, company, &[cui], Local::now().date_naive())?;
        ok(match found.remove(&cui) {
            Some(data) => {
                let tax_code = if data.vat {
                    format!("RO{cui}")
                } else {
                    cui.to_string()
                };
                json!({ "tax_code": tax_code, "register": data })
            }
            None => json!({ "tax_code": cui.to_string(), "register": null }),
        })
    })
    .await
}

#[derive(Deserialize)]
struct Partnered {
    partner: i64,
}

/// What a purchase says when its supplier was never checked.
async fn warning(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Partnered>,
    Extension(spv): Extension<Arc<Spv>>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let warning = match spv.store().enabled(company)? {
            true => l.unchecked_supplier(q.partner)?,
            false => None,
        };
        ok(json!({ "warning": warning }))
    })
    .await
}

/* Exchange rates */

async fn rate_source(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.rate_settings()?)).await
}

async fn save_rate_source(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(new): Input<RateSettings>,
) -> Response {
    with_ledger(
        shared,
        code,
        move |l| ok(l.save_rate_settings(&user, &new)?),
    )
    .await
}

async fn fetch_rates(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(online): Extension<Arc<Online>>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.fetch_rates(&user, online.http.as_ref())?)
    })
    .await
}

/* VIES */

#[derive(Deserialize)]
struct Switch {
    on: bool,
}

#[derive(Deserialize)]
struct VatNumber {
    country: String,
    code: String,
}

async fn vies_switch(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| {
        ok(json!({ "enabled": l.vies_enabled()? }))
    })
    .await
}

async fn save_vies_switch(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(switch): Input<Switch>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.set_vies(&user, switch.on)?)).await
}

/// One number. The lock of the company list is not held while VIES answers.
async fn vies_check(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(online): Extension<Arc<Online>>,
    User(user): User,
    Input(asked): Input<VatNumber>,
) -> Response {
    with_company(shared, code, move |company, l| {
        if !l.vies_enabled()? {
            return Err(Error::Refused("Verificarea VIES este oprită: o pornește un Admin").into());
        }
        // A VAT payer gets the number of the consultation, which proves the check.
        let own: String = company
            .tax_code
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        let payer = l.settings()?.vat != VatMode::None;
        let requester = Some(own.as_str()).filter(|own| payer && !own.is_empty());
        let answer = vies::check(online.http.as_ref(), &asked.country, &asked.code, requester)?;
        let detail = format!(
            "{}{}: {} {}",
            answer.country,
            answer.number,
            if answer.valid { "valid" } else { "nevalid" },
            answer.consultation
        );
        l.note(&user, "verificare VIES", &detail)?;
        ok(answer)
    })
    .await
}

/* Online shops */

#[derive(Deserialize)]
struct Export {
    service: Service,
    #[serde(default)]
    warehouses: Vec<i64>,
}

async fn export_stock(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(online): Extension<Arc<Online>>,
    User(user): User,
    Input(wanted): Input<Export>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let service = wanted.service;
        let connection = online.store.connection(company, service)?;
        let lines = l.shop_stock(&wanted.warehouses)?;
        if lines.is_empty() {
            return Err(Error::Refused("Nu există articole de vânzare cu cod").into());
        }
        user.confirm(format!(
            "Trimiteți stocul a {} articole la {}? Cantitățile de acolo se înlocuiesc.",
            lines.len(),
            service.title()
        ))?;
        let _one = online.one();
        let report = online.send_stock(company, service, &connection, &lines)?;
        l.note(
            &user,
            "export stoc în magazin",
            &format!(
                "{}: {} actualizate, {} lipsă, {} refuzate",
                service.title(),
                report.updated,
                report.missing,
                report.failed.len()
            ),
        )?;
        ok(report)
    })
    .await
}

#[derive(Deserialize)]
struct OrdersWanted {
    service: Service,
    from: NaiveDate,
    to: NaiveDate,
    #[serde(default)]
    warehouse: Option<i64>,
    #[serde(default)]
    own_numbers: bool,
}

/// Fetches the orders of a shop and makes a draft sale of each new one.
async fn fetch_orders(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(online): Extension<Arc<Online>>,
    Extension(who): Extension<Identity>,
    User(user): User,
    Input(wanted): Input<OrdersWanted>,
) -> Response {
    let closed_screens = closed_screens(&who.0, &code);
    with_company(shared, code, move |company, l| {
        let service = wanted.service;
        let connection = online.store.connection(company, service)?;
        // Held to the end, so that two runs cannot take one order twice.
        let _one = online.one();
        let orders = libreconta_core::shop::fetch_orders(
            service,
            &connection,
            online.http.as_ref(),
            wanted.from,
            wanted.to,
        )?;
        let import = ShopImport {
            warehouse: wanted.warehouse,
            own_numbers: wanted.own_numbers,
            closed_screens,
        };
        let report = l.import_shop_orders(&user, company, service, &orders, &import)?;
        ok(json!({ "found": orders.len(), "report": report }))
    })
    .await
}

/* The statement of the courier */

#[derive(Deserialize)]
struct Payouts {
    account: Symbol,
    from: NaiveDate,
    to: NaiveDate,
}

/// The payouts of DPD as a statement to check. Nothing is recorded here: the lines go
/// through the route of the bank statement.
async fn courier_statement(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(online): Extension<Arc<Online>>,
    Input(wanted): Input<Payouts>,
) -> Response {
    with_company(shared, code, move |company, l| -> Answer {
        let connection = online.store.connection(company, Service::Dpd)?;
        ok(l.dpd_preview(
            &wanted.account,
            &connection,
            online.http.as_ref(),
            wanted.from,
            wanted.to,
        )?)
    })
    .await
}

/* Payment links */

async fn payment_link(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Extension(online): Extension<Arc<Online>>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let services: Vec<Value> = online
            .store
            .status(company)?
            .into_iter()
            .filter(|s| s.configured && matches!(s.service, Service::Euplatesc | Service::Netopia))
            .map(|s| json!({ "service": s.service, "title": s.title }))
            .collect();
        ok(json!({ "link": l.payment_link(id)?, "services": services }))
    })
    .await
}

#[derive(Deserialize)]
struct Chosen {
    service: Service,
}

async fn make_link(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Extension(online): Extension<Arc<Online>>,
    User(user): User,
    Input(chosen): Input<Chosen>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let connection = online.store.connection(company, chosen.service)?;
        let random = super::access::secret()?;
        let _one = online.one();
        ok(l.make_payment_link(
            &user,
            company,
            chosen.service,
            &connection,
            online.http.as_ref(),
            id,
            Utc::now().naive_utc(),
            random.get(..32).unwrap_or(&random),
        )?)
    })
    .await
}

async fn delete_link(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_payment_link(&user, id)?)).await
}
