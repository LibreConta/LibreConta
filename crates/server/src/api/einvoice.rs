//! Routes of e-Facturi beyond the files, and of the connection to ANAF. Without the
//! connection of a company nothing leaves this computer.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Router};
use chrono::Local;
use libreconta_core::Error;
use libreconta_core::company::Company;
use libreconta_core::declaration::XmlFile;
use libreconta_core::document::Direction;
use libreconta_core::efactura_settings::{EfacturaSettings, Place};
use libreconta_core::ledger::Ledger;
use libreconta_core::spv::{Http, NotConnected, SpvClient, SpvStore};
use libreconta_core::transport::VehicleChange;
use serde::Deserialize;
use serde_json::{Value, json};

use super::documents::Nothing;
use super::mail::Mail;
use super::{Answer, Failure, Input, Shared, User, ok, with_ledger};
use super::{with_companies, with_company};
use crate::folder::Near;
use crate::net::Network;

/// What the report of a day says when the job itself failed.
const FAULT: &str = "Transmiterea automată s-a oprit dintr-o eroare a programului. Verificați \
    facturile în e-Facturi și în SPV";

/// An attached file and a little more.
const ATTACHMENT_LIMIT: usize = 4 * 1024 * 1024;

/// The way to ANAF and the access to it.
pub(crate) struct Spv {
    http: Arc<dyn Http>,
    store: SpvStore,
}

impl Spv {
    pub fn new(http: Arc<dyn Http>, folder: &std::path::Path) -> Self {
        Spv {
            http,
            store: SpvStore::new(folder),
        }
    }

    /// The way to ANAF, for the public register (online.rs).
    pub(super) fn http(&self) -> &dyn Http {
        self.http.as_ref()
    }

    /// The switch of each company, which also turns the register on.
    pub(super) fn store(&self) -> &SpvStore {
        &self.store
    }

    fn now() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_secs()).ok())
            .unwrap_or_default()
    }

    /// Runs `work` with the client of the company: the one of ANAF when its connection is
    /// on, else one that refuses every call.
    fn call<T>(
        &self,
        company: &Company,
        work: impl FnOnce(&mut dyn SpvClient) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let _turn = self.store.turn();
        if !self.store.enabled(company)? {
            return work(&mut NotConnected);
        }
        let mut client = self
            .store
            .client(company, self.http.as_ref(), Self::now())?;
        work(&mut client)
    }

    /// The connection is on and there is an access code, so files go to SPV. Else they
    /// are uploaded by hand.
    fn ready(&self, company: &Company) -> Result<bool, Error> {
        let status = self.store.status(company)?;
        Ok(status.enabled && status.connected)
    }
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/spv/status", get(status))
        .route("/spv/switch", put(switch))
        .route("/spv/account", put(account))
        .route("/spv/check", post(check))
        .route("/spv/companies", get(connected).put(connect_companies))
        .route("/spv/application", put(application))
        .route("/spv/authorization", post(authorization))
        .route("/spv/code", post(connect))
        .route("/spv/access", delete(reset))
        .route("/efactura/settings", get(settings).put(save_settings))
        .route("/efactura/auto-reports", get(auto_reports))
        .route("/efactura/send", post(send))
        .route("/efactura/refresh", post(refresh))
        .route("/efactura/messages", get(messages))
        .route("/efactura/messages/{id}", put(message_read))
        .route("/efactura/messages/{id}/file", get(message_file))
        .route("/efactura/history/{id}", get(history))
        .route(
            "/efactura/documents/{id}/attachments",
            get(attachments)
                .post(attach)
                .layer(DefaultBodyLimit::max(ATTACHMENT_LIMIT)),
        )
        .route(
            "/efactura/documents/{id}/attachments/{attachment}",
            delete(detach),
        )
        .route("/efactura/documents/{id}/pdf", get(document_pdf))
        .route("/efactura/documents/{id}/folder", post(document_folder))
        .route("/efactura/received/accept", post(accept_received))
        .route("/efactura/issued", get(issued).post(receive_issued))
        .route("/efactura/issued/accept", post(accept_issued))
        .route("/efactura/received/{id}/link", post(link))
        .route("/efactura/received/{id}/message", post(message_issuer))
        .route("/efactura/received/{id}/pdf", get(received_pdf))
        .route("/efactura/received/{id}/folder", post(received_folder))
        .route("/efactura/received/{id}/attachments/{at}", get(embedded))
        .route("/efactura/links", get(links).delete(unlink))
        .route(
            "/efactura/partners/{id}",
            get(identifier).put(save_identifier),
        )
        .route("/places", get(places).put(save_place))
        .route("/places/{id}", delete(delete_place))
        .route("/transports/messages", get(transport_messages))
        .route("/transports/{id}/send", post(transport_send))
        .route("/transports/{id}/check", post(transport_check))
        .route("/transports/{id}/correction", post(transport_correction))
        .route("/transports/{id}/deletion", post(transport_deletion))
        .route("/transports/{id}/vehicle", post(transport_vehicle))
}

/// Runs the automatic sending of every company that asked for it. No lock of the list of
/// companies is held while ANAF is called.
#[cfg_attr(test, allow(dead_code))]
pub(super) fn send_automatically(shared: &Shared, spv: &Spv, mail: &Mail) {
    let companies = shared.lock().unwrap_or_else(PoisonError::into_inner).list();
    let companies = match companies {
        Ok(companies) => companies,
        Err(error) => return eprintln!("transmitere automată: {error}"),
    };
    let today = Local::now().date_naive();
    let books = |code: &str| {
        shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ledger(code)
    };
    for company in companies.into_iter().filter(|c| !c.blocked) {
        // A fault of the program with the books of one company must end neither the sending
        // of the others nor the thread of the job.
        let run = catch_unwind(AssertUnwindSafe(|| {
            let mut ledger = books(&company.code)?;
            let http = spv.http.as_ref();
            match ledger.efactura_auto_send(&company, &spv.store, http, today, Spv::now())? {
                Some(report) => mail.daily_report(&company, &mut ledger, &report),
                None => Ok(()),
            }
        }));
        // The Admin finds a fault in the report of the day. That report goes the same way, so
        // it has a net of its own.
        let done = run.or_else(|_| {
            catch_unwind(AssertUnwindSafe(|| {
                let mut ledger = books(&company.code)?;
                let report = ledger.efactura_auto_failed(today, FAULT)?;
                mail.daily_report(&company, &mut ledger, &report)
            }))
        });
        let fault = match done {
            Ok(Ok(())) => continue,
            Ok(Err(error)) => error.to_string(),
            Err(_) => "eroare a programului și la raport".to_owned(),
        };
        eprintln!("transmitere automată, societatea {}: {fault}", company.code);
    }
}

/// Bytes that the browser may only save.
fn saved(name: &str, content: Vec<u8>) -> Response {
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
    (headers, content).into_response()
}

pub(super) fn octets(headers: &HeaderMap) -> bool {
    // This content type cannot be sent by another site without a preflight.
    headers
        .get(header::CONTENT_TYPE)
        .is_some_and(|kind| kind == "application/octet-stream")
}

async fn status(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(spv): Extension<Arc<Spv>>,
    Extension(network): Extension<Network>,
    User(user): User,
) -> Response {
    with_company(shared, code, move |company, _| {
        let mut status = serde_json::to_value(spv.store.status(company)?)
            .map_err(|_| Error::Refused("Starea conexiunii nu poate fi citită"))?;
        // Where ANAF sends the user back: this server when it has a name of its own, else an
        // address of the user's computer that only our window or the user reads.
        status["callback"] = json!(network.anaf_callback());
        // The application is the business of an Admin.
        if !user.admin {
            status["client_id"] = json!("");
            status["redirect_uri"] = json!("");
        }
        ok(status)
    })
    .await
}

#[derive(Deserialize)]
struct Switch {
    on: bool,
}

async fn switch(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(spv): Extension<Arc<Spv>>,
    User(user): User,
    Input(wanted): Input<Switch>,
) -> Response {
    with_company(shared, code, move |company, l| {
        // No wait for a call to ANAF that is on its way: off counts at once.
        spv.store.switch(&user, company, wanted.on)?;
        let what = if wanted.on { "pornită" } else { "oprită" };
        l.note(&user, "conexiune ANAF", what)?;
        ok(spv.store.status(company)?)
    })
    .await
}

#[derive(Deserialize)]
struct Account {
    there: bool,
}

/// The first step of the assistant: the user has an account at ANAF.
async fn account(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(spv): Extension<Arc<Spv>>,
    User(user): User,
    Input(new): Input<Account>,
) -> Response {
    with_company(shared, code, move |company, _| {
        spv.store.set_account(&user, new.there)?;
        ok(spv.store.status(company)?)
    })
    .await
}

#[derive(Deserialize)]
struct Codes {
    client_id: String,
    #[serde(default)]
    client_secret: String,
}

/// Asks ANAF whether the two codes are those of an application, before they are kept.
async fn check(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(spv): Extension<Arc<Spv>>,
    User(user): User,
    Input(typed): Input<Codes>,
) -> Response {
    with_company(shared, code, move |_, _| {
        let found = spv.store.check(
            &user,
            &typed.client_id,
            &typed.client_secret,
            spv.http.as_ref(),
        )?;
        ok(json!({ "found": found }))
    })
    .await
}

async fn connected(State(shared): State<Shared>, Extension(spv): Extension<Arc<Spv>>) -> Response {
    with_companies(shared, move |c| {
        ok(spv.store.connected_companies(&c.list()?)?)
    })
    .await
}

#[derive(Deserialize)]
struct ChosenCompanies {
    codes: Vec<String>,
}

async fn connect_companies(
    State(shared): State<Shared>,
    Extension(spv): Extension<Arc<Spv>>,
    User(user): User,
    Input(chosen): Input<ChosenCompanies>,
) -> Response {
    with_companies(shared, move |c| {
        let all = c.list()?;
        spv.store.connect_companies(&user, &all, &chosen.codes)?;
        ok(spv.store.connected_companies(&all)?)
    })
    .await
}

#[derive(Deserialize)]
struct Application {
    client_id: String,
    #[serde(default)]
    client_secret: String,
    redirect_uri: String,
}

async fn application(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(spv): Extension<Arc<Spv>>,
    User(user): User,
    Input(new): Input<Application>,
) -> Response {
    with_company(shared, code, move |company, l| {
        spv.store
            .set_application(&user, &new.client_id, &new.client_secret, &new.redirect_uri)?;
        l.note(&user, "aplicația ANAF", "salvată")?;
        ok(spv.store.status(company)?)
    })
    .await
}

async fn authorization(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(spv): Extension<Arc<Spv>>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_company(shared, code, move |company, _| {
        let state = super::access::secret()?;
        let url = spv
            .store
            .authorization_url(&user, company, &state, Spv::now())?;
        ok(json!({ "url": url }))
    })
    .await
}

#[derive(Deserialize)]
struct Code {
    code: String,
}

async fn connect(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(spv): Extension<Arc<Spv>>,
    User(user): User,
    Input(typed): Input<Code>,
) -> Response {
    with_company(shared, code, move |company, l| {
        {
            let _turn = spv.store.turn();
            spv.store
                .connect(&user, company, &typed.code, spv.http.as_ref(), Spv::now())?;
        }
        l.note(&user, "cod de acces SPV", "generat")?;
        let mut status = serde_json::to_value(spv.store.status(company)?)
            .map_err(|_| Error::Refused("Starea conexiunii nu poate fi citită"))?;
        // The access is there already; a service that does not answer now changes nothing of it.
        status["tested"] = json!(spv.store.test(spv.http.as_ref()).is_ok());
        ok(status)
    })
    .await
}

async fn reset(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(spv): Extension<Arc<Spv>>,
    User(user): User,
) -> Response {
    with_company(shared, code, move |company, l| {
        // It is gone here first, whatever ANAF says about it.
        let forgotten = spv.store.reset(&user)?;
        l.note(&user, "cod de acces SPV", "șters")?;
        let cancelled = forgotten.as_ref().map(|access| {
            let _turn = spv.store.turn();
            access.cancel(spv.http.as_ref())
        });
        match cancelled {
            Some(true) => l.note(&user, "cod de acces SPV", "anulat la ANAF")?,
            Some(false) => l.note(&user, "cod de acces SPV", "ANAF nu a confirmat anularea")?,
            None => {}
        }
        let mut status = serde_json::to_value(spv.store.status(company)?)
            .map_err(|_| Error::Refused("Starea conexiunii nu poate fi citită"))?;
        status["cancelled"] = json!(cancelled);
        status["lasted"] = json!(forgotten.map(|access| access.lasts));
        ok(status)
    })
    .await
}

async fn settings(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.efactura_settings()?)).await
}

async fn auto_reports(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.efactura_auto_reports()?)).await
}

async fn save_settings(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(new): Input<EfacturaSettings>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_efactura_settings(&user, &new)?)
    })
    .await
}

#[derive(Deserialize)]
struct Chosen {
    ids: Vec<i64>,
}

/// "Accept": makes the file of each chosen document, and sends it when the company is
/// connected. Without the connection the file is given back to be uploaded by hand.
async fn send(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(spv): Extension<Arc<Spv>>,
    User(user): User,
    Input(chosen): Input<Chosen>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let connected = spv.ready(company)?;
        let ids: Vec<i64> = chosen.ids.into_iter().take(500).collect();
        let questions = l.efactura_questions(&ids)?;
        if !questions.is_empty() {
            user.confirm(format!("{}. Continuați?", questions.join(". ")))?;
        }
        let send_all = || {
            let mut results = Vec::new();
            for id in ids {
                let number = l.document(id)?.header.number;
                let made = l.efactura_generate(&user, company, id).and_then(|file| {
                    if !connected {
                        let (name, xml) = l.efactura_file(file.id)?;
                        return Ok(json!({ "number": number, "name": name, "xml": xml }));
                    }
                    let upload = spv.call(company, |client| {
                        l.efactura_send(&user, company, file.id, client)
                    })?;
                    Ok(json!({ "number": number, "name": file.name, "upload_id": upload }))
                });
                match made {
                    Ok(result) => results.push(result),
                    // A question after an upload would send it twice when answered.
                    Err(error @ Error::Confirm(_)) if results.is_empty() => {
                        return Err(error.into());
                    }
                    Err(error @ (Error::Database(_) | Error::Io(_))) => return Err(error.into()),
                    Err(error) => {
                        results.push(json!({ "number": number, "error": error.to_string() }));
                    }
                }
            }
            ok(results)
        };
        // The one question above holds what each file would ask.
        if questions.is_empty() {
            send_all()
        } else {
            libreconta_core::question::agreed(None, send_all)
        }
    })
    .await
}

/// Reads the answers, messages and invoices of SPV.
async fn refresh(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(spv): Extension<Arc<Spv>>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_company(shared, code, move |company, l| {
        ok(spv.call(company, |client| l.spv_sync(&user, company, client))?)
    })
    .await
}

#[derive(Deserialize)]
struct History {
    #[serde(default)]
    history: bool,
}

async fn messages(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<History>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.spv_messages(q.history)?)).await
}

#[derive(Deserialize)]
struct Read {
    read: bool,
}

async fn message_read(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, String)>,
    User(user): User,
    Input(new): Input<Read>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.spv_message_read(&user, &id, new.read)?)
    })
    .await
}

async fn message_file(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, String)>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let (name, content) = l.spv_message_file(&id)?;
        Ok(saved(&name, content))
    })
    .await
}

async fn history(State(shared): State<Shared>, Path((code, id)): Path<(String, i64)>) -> Response {
    with_ledger(shared, code, move |l| ok(l.efactura_history(id)?)).await
}

async fn attachments(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.efactura_attachments(id)?)).await
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

async fn attach(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Query(file): Query<Named>,
    User(user): User,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !octets(&headers) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    with_ledger(shared, code, move |l| {
        ok(l.add_efactura_attachment(&user, id, &file.name, &body)?)
    })
    .await
}

async fn detach(
    State(shared): State<Shared>,
    Path((code, id, attachment)): Path<(String, i64, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.delete_efactura_attachment(&user, id, attachment)?)
    })
    .await
}

/// The PDF of ANAF's service for an XML of the books.
fn pdf(spv: &Spv, company: &Company, name: &str, xml: &str) -> Answer {
    let credit = xml.contains("<CreditNote ");
    let content = spv.call(company, |client| client.pdf(xml, credit))?;
    Ok(saved(&format!("{name}.pdf"), content))
}

/// Writes files of e-invoices into a folder of the company and shows the folder.
async fn show_files(
    shared: Shared,
    near: Near,
    code: String,
    read: impl FnOnce(&Ledger) -> Result<Vec<(String, Vec<u8>)>, Error> + Send + 'static,
) -> Response {
    let base = shared
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .folder()
        .to_owned();
    with_ledger(shared, code.clone(), move |l| {
        let files = read(l)?;
        if files.is_empty() {
            return Err(Error::Refused("Factura nu are fișiere de e-Factura").into());
        }
        // The ledger has opened, so the code is that of a company.
        let folder = base.join(&code).join("e-facturi");
        std::fs::create_dir_all(&folder).map_err(Error::from)?;
        for (name, content) in files {
            std::fs::write(folder.join(name), content).map_err(Error::from)?;
        }
        ok(crate::folder::show(&folder, near)?)
    })
    .await
}

async fn document_folder(
    State(shared): State<Shared>,
    Extension(near): Extension<Near>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    show_files(shared, near, code, move |l| l.efactura_folder_files(id)).await
}

async fn received_folder(
    State(shared): State<Shared>,
    Extension(near): Extension<Near>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    show_files(shared, near, code, move |l| l.received_folder_files(id)).await
}

async fn document_pdf(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Extension(spv): Extension<Arc<Spv>>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let file = l
            .efactura_files()?
            .into_iter()
            .find(|f| f.document == id)
            .ok_or(Error::Refused("Generați întâi fișierul XML al facturii"))?;
        let (name, xml) = l.efactura_file(file.id)?;
        pdf(&spv, company, name.trim_end_matches(".xml"), &xml)
    })
    .await
}

async fn received_pdf(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Extension(spv): Extension<Arc<Spv>>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let xml = l.efactura_received_xml(id)?;
        pdf(&spv, company, &format!("factura-{id}"), &xml)
    })
    .await
}

fn accept(
    l: &mut Ledger,
    user: &libreconta_core::ledger::Actor,
    ids: &[i64],
    side: Direction,
) -> Answer {
    // The rights of the route are those of this side.
    for &id in ids {
        if l.efactura_direction(id)? != side {
            return Err(Failure(Error::UnknownRecord("Factura")));
        }
    }
    ok(l.efactura_accept(user, ids)?)
}

async fn accept_received(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(chosen): Input<Chosen>,
) -> Response {
    with_ledger(shared, code, move |l| {
        accept(l, &user, &chosen.ids, Direction::In)
    })
    .await
}

async fn accept_issued(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(chosen): Input<Chosen>,
) -> Response {
    with_ledger(shared, code, move |l| {
        accept(l, &user, &chosen.ids, Direction::Out)
    })
    .await
}

async fn issued(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.efactura_issued()?)).await
}

#[derive(Deserialize)]
struct Upload {
    name: String,
    #[serde(default)]
    upload_id: String,
}

async fn receive_issued(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(upload): Query<Upload>,
    User(user): User,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !octets(&headers) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    with_company(shared, code, move |company, l| {
        ok(
            l.efactura_receive_issued(
                &user,
                company,
                &upload.name,
                &body,
                Some(&upload.upload_id),
            )?,
        )
    })
    .await
}

#[derive(Deserialize)]
struct Link {
    document: i64,
}

async fn link(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(new): Input<Link>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.efactura_link(&user, id, new.document)?)
    })
    .await
}

#[derive(Deserialize)]
struct Text {
    text: String,
}

async fn message_issuer(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Extension(spv): Extension<Arc<Spv>>,
    User(user): User,
    Input(message): Input<Text>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let sent = spv.call(company, |client| {
            l.efactura_message_issuer(&user, company, id, &message.text, client)
        })?;
        ok(json!({ "upload_id": sent }))
    })
    .await
}

async fn embedded(
    State(shared): State<Shared>,
    Path((code, id, at)): Path<(String, i64, usize)>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let (name, content) = l.efactura_attachment(id, at)?;
        Ok(saved(&name, content))
    })
    .await
}

async fn links(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.efactura_item_links()?)).await
}

#[derive(Deserialize)]
struct Linked {
    partner: i64,
    key: String,
}

async fn unlink(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(link): Query<Linked>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.delete_efactura_item_link(&user, link.partner, &link.key)?)
    })
    .await
}

async fn identifier(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(json!({ "identifier": l.buyer_identifier(id)? }))
    })
    .await
}

#[derive(Deserialize)]
struct Identifier {
    identifier: String,
}

async fn save_identifier(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(new): Input<Identifier>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_buyer_identifier(&user, id, &new.identifier)?)
    })
    .await
}

#[derive(Deserialize)]
struct PlacesOf {
    #[serde(default)]
    partner: Option<i64>,
}

async fn places(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<PlacesOf>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.places(q.partner)?)).await
}

async fn save_place(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(place): Input<Place>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.save_place(&user, &place)?)).await
}

async fn delete_place(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.delete_place(&user, id)?)).await
}

#[derive(Deserialize)]
struct Days {
    days: u32,
}

async fn transport_messages(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Days>,
    Extension(spv): Extension<Arc<Spv>>,
) -> Response {
    with_company(shared, code, move |company, _| {
        let cui: String = company
            .tax_code
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        ok(spv.call(company, |client| client.transport_messages(&cui, q.days))?)
    })
    .await
}

async fn transport_send(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Extension(spv): Extension<Arc<Spv>>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_company(shared, code, move |company, l| {
        let uit = spv.call(company, |client| {
            l.transport_send(&user, company, id, Local::now().date_naive(), client)
        })?;
        ok(json!({ "uit": uit }))
    })
    .await
}

async fn transport_check(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Extension(spv): Extension<Arc<Spv>>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_company(shared, code, move |company, l| {
        ok(spv.call(company, |client| l.transport_check(&user, id, client))?)
    })
    .await
}

async fn transport_correction(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.correct_transport(&user, id)?)).await
}

/// What a step gives: the file to upload by hand, or that it went to SPV.
fn step(file: Option<XmlFile>) -> Value {
    match file {
        Some(file) => json!({ "name": file.name, "xml": file.xml }),
        None => json!({ "sent": true }),
    }
}

/// The confirmation at the end of a transport: sent when connected, else a file.
pub(super) fn confirm_transport(
    spv: &Spv,
    l: &mut Ledger,
    user: &libreconta_core::ledger::Actor,
    company: &Company,
    id: i64,
    kind: &str,
    notes: &str,
) -> Answer {
    if !spv.ready(company)? {
        let file = l.transport_confirmation(user, company, id, kind, notes)?;
        return ok(step(Some(file)));
    }
    spv.call(company, |client| {
        l.transport_send_confirmation(user, company, id, kind, notes, client)
    })?;
    ok(step(None))
}

async fn transport_deletion(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Extension(spv): Extension<Arc<Spv>>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_company(shared, code, move |company, l| {
        if !spv.ready(company)? {
            let file = l.transport_deletion(&user, company, id)?;
            return ok(step(Some(file)));
        }
        spv.call(company, |client| {
            l.transport_send_deletion(&user, company, id, client)
        })?;
        ok(step(None))
    })
    .await
}

async fn transport_vehicle(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Extension(spv): Extension<Arc<Spv>>,
    User(user): User,
    Input(change): Input<VehicleChange>,
) -> Response {
    with_company(shared, code, move |company, l| {
        if !spv.ready(company)? {
            let file = l.transport_vehicle(&user, company, id, &change)?;
            return ok(step(Some(file)));
        }
        spv.call(company, |client| {
            l.transport_send_vehicle(&user, company, id, &change, client)
        })?;
        ok(step(None))
    })
    .await
}
