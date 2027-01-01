//! Routes of "Întreținere BD". All are outside `/api/companies`, so only an Admin may
//! use them (see `access`).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path as FilePath, PathBuf};
use std::sync::{Arc, PoisonError};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Router};
use libreconta_core::Error;
use libreconta_core::checks::DataCheck;
use libreconta_core::ledger::Actor;
use libreconta_core::maintenance::check_archive;
use libreconta_core::partner::PartnerKind;
use libreconta_core::recode::Recoded;
use libreconta_core::reges_store::RegesStore;
use libreconta_core::saga::archive;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::Notify;

use super::access::{Auth, Identity};
use super::documents::Nothing;
use super::filings::Filings;
use super::mail::Mail;
use super::saga::Turn;
use super::{Answer, Failure, Input, Shared, User, blocking, ok, with_companies, with_ledger};
use crate::anaf_tool::{AnafTool, usual_places};
use crate::folder::Near;
use crate::net::{self, Network, Settings};

/// The largest archive that can be uploaded.
const UPLOAD: usize = 512 * 1024 * 1024;

#[derive(Deserialize)]
struct BackupRequest {
    /// Every company when empty.
    #[serde(default)]
    code: String,
    #[serde(default)]
    second: String,
}

#[derive(Deserialize)]
struct Chosen {
    archive: String,
}

#[derive(Deserialize)]
struct NewName {
    name: String,
}

#[derive(Deserialize)]
struct Recode {
    what: Recoded,
    from: String,
    to: String,
}

#[derive(Deserialize)]
struct Cleaning {
    what: Recoded,
}

#[derive(Deserialize)]
struct DueQuery {
    days: i64,
}

#[derive(Deserialize)]
struct Kind {
    kind: String,
}

pub fn routes(auth: Arc<Auth>) -> Router<Shared> {
    Router::new()
        .route("/api/maintenance/backup", post(backup))
        .route("/api/maintenance/network", get(network).put(choose_network))
        .route("/api/maintenance/network/look", post(look))
        .route("/api/maintenance/network/again", post(ask_again))
        .route(
            "/api/maintenance/network/certificate",
            post(own_certificate),
        )
        .route("/api/maintenance/service", get(service).put(choose_service))
        .route("/api/maintenance/stop", post(stop))
        .route(
            "/api/maintenance/anaf-tool",
            get(anaf_tool).put(choose_anaf_tool),
        )
        .route(
            "/api/maintenance/anaf-tool/prepare",
            post(prepare_anaf_tool),
        )
        .route(
            "/api/maintenance/filings-folder",
            get(filings_folder).put(choose_filings_folder),
        )
        .route("/api/maintenance/{code}/archives", get(archives))
        .route("/api/maintenance/{code}/folder", post(archive_folder))
        .route("/api/maintenance/{code}/archives/{name}", get(download))
        .route("/api/maintenance/{code}/restore", post(restore))
        .route(
            "/api/maintenance/{code}/restore-file",
            post(restore_file).layer(DefaultBodyLimit::max(UPLOAD)),
        )
        .route("/api/maintenance/{code}/copy", post(copy))
        .route("/api/maintenance/{code}/delete", post(delete))
        .route("/api/maintenance/{code}/verify", get(verify))
        .route("/api/maintenance/{code}/repair", post(repair))
        .route("/api/maintenance/{code}/check", get(data_check))
        .route("/api/maintenance/{code}/force-repair", post(force_repair))
        .route("/api/maintenance/{code}/query", post(query))
        .route("/api/maintenance/{code}/diacritics", post(diacritics))
        .route("/api/maintenance/{code}/compact", post(compact))
        .route("/api/maintenance/{code}/recode", post(recode))
        .route("/api/maintenance/{code}/cleanup", post(cleanup))
        .route("/api/maintenance/{code}/duplicates", get(duplicates))
        .route("/api/maintenance/{code}/due", get(due))
        .layer(Extension(auth))
}

async fn backup(
    State(shared): State<Shared>,
    Extension(auth): Extension<Arc<Auth>>,
    User(user): User,
    Input(request): Input<BackupRequest>,
) -> Response {
    with_companies(shared, move |c| {
        let second = Some(request.second.trim())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let codes = if request.code.is_empty() {
            c.list()?.into_iter().map(|company| company.code).collect()
        } else {
            vec![request.code.clone()]
        };
        let mut made = Vec::new();
        for code in codes {
            let archive = c.backup(&code, second.as_deref())?;
            auth.record(
                &user.name,
                "salvare date",
                &format!("{code} {}", archive.name),
            );
            made.push(json!({ "code": code, "archive": archive }));
        }
        ok(made)
    })
    .await
}

async fn archives(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_companies(shared, move |c| ok(c.archives(&code)?)).await
}

fn network_state(network: &Network) -> Answer {
    ok(json!({
        "settings": network.settings(), "address": network.address(), "status": network.status(),
        "own": network.own(), "callback": network.anaf_callback(),
    }))
}

async fn network(Extension(network): Extension<Network>) -> Answer {
    network_state(&network)
}

async fn choose_network(
    Extension(network): Extension<Network>,
    Extension(auth): Extension<Arc<Auth>>,
    User(user): User,
    Input(choice): Input<Settings>,
) -> Answer {
    network.choose(choice).await?;
    let place = network.address();
    let what = place.as_deref().unwrap_or("numai acest calculator");
    auth.record(&user.name, "setările serverului", what);
    network_state(&network)
}

/// Tries the way to this computer and says what is missing.
async fn look(
    Extension(network): Extension<Network>,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    blocking(move || ok(net::look(&network)?)).await
}

/// Asks for the certificate now, although the last answer was a no.
async fn ask_again(
    Extension(network): Extension<Network>,
    Input(Nothing {}): Input<Nothing>,
) -> Answer {
    let settings = network.settings();
    // A door that was taken by another program may be free now.
    network.choose(settings).await?;
    network.wake(true);
    network_state(&network)
}

#[derive(Deserialize)]
struct Files {
    chain: String,
    key: String,
}

/// The certificate of the firm, sent from the computer of the Admin.
async fn own_certificate(
    Extension(network): Extension<Network>,
    Input(files): Input<Files>,
) -> Response {
    blocking(move || {
        let (chain, key) = network.take_files(&files.chain, &files.key)?;
        ok(json!({ "chain": chain, "key": key }))
    })
    .await
}

async fn service(State(shared): State<Shared>) -> Response {
    with_companies(shared, |c| ok(crate::service::state(c.folder()))).await
}

#[derive(Deserialize)]
struct ServiceChoice {
    on: bool,
}

/// Asks Windows to make or remove the service; it shows its own question to an administrator.
/// On the other systems the page gives the command.
async fn choose_service(
    State(shared): State<Shared>,
    Extension(near): Extension<Near>,
    Extension(stop): Extension<Arc<Notify>>,
    Extension(auth): Extension<Arc<Auth>>,
    User(user): User,
    Input(choice): Input<ServiceChoice>,
) -> Response {
    if !near.0 {
        return Failure(Error::Refused(
            "Serviciul se face numai de la calculatorul pe care este instalat programul",
        ))
        .into_response();
    }
    blocking(move || {
        let folder = {
            let companies = shared.lock().unwrap_or_else(PoisonError::into_inner);
            companies.folder().to_owned()
        };
        // A service has no screen on which Windows could ask the administrator.
        if cfg!(windows) && crate::service::runs() {
            let service = crate::service::state(&folder);
            let command = if choice.on { service.make } else { service.remove };
            return Err(Failure(Error::Invalid(format!(
                "Programul merge acum ca serviciu și nu poate cere acordul unui administrator. Deschideți Command Prompt ca administrator și scrieți: {command}"
            ))));
        }
        user.confirm(if choice.on {
            "Programul se închide acum și pornește din nou ca serviciu. Windows cere acordul unui administrator. Continuați?".to_owned()
        } else {
            "Programul nu va mai porni odată cu calculatorul și se oprește acum pentru toți. Continuați?".to_owned()
        })?;
        change_service(choice.on.then_some(folder.as_path()))?;
        let what = if choice.on { "da" } else { "nu" };
        auth.record(&user.name, "pornire cu calculatorul", what);
        // The service waits for the books that this program has.
        stop.notify_one();
        ok(())
    })
    .await
}

#[cfg(windows)]
fn change_service(data: Option<&FilePath>) -> Result<(), Error> {
    let data = data.map(std::path::absolute).transpose()?;
    if crate::service::ask_the_system(data.as_deref())? {
        return Ok(());
    }
    Err(Error::Refused(
        "Windows nu a făcut schimbarea: este nevoie de acordul unui administrator",
    ))
}

#[cfg(not(windows))]
fn change_service(_: Option<&FilePath>) -> Result<(), Error> {
    Err(Error::Refused(
        "Pe acest sistem schimbarea se face cu comanda din pagină",
    ))
}

/// Ends the program for everybody. Only from the computer where it runs: nobody else could
/// start it again.
async fn stop(
    Extension(stop): Extension<Arc<Notify>>,
    Extension(auth): Extension<Arc<Auth>>,
    Extension(near): Extension<Near>,
    User(user): User,
    Input(_): Input<serde_json::Value>,
) -> Answer {
    if !near.0 {
        return Err(Error::Refused(
            "Programul se oprește numai de la calculatorul pe care este instalat",
        )
        .into());
    }
    user.confirm(
        "Opriți programul? Se oprește și pentru cei care lucrează de pe alte calculatoare."
            .to_owned(),
    )?;
    auth.record(&user.name, "oprirea programului", "");
    stop.notify_one();
    ok(())
}

#[derive(Deserialize)]
struct ToolChoice {
    folder: String,
}

fn tool_state(tool: &AnafTool) -> Answer {
    let own = tool.own();
    ok(json!({
        "folder": tool.folder(),
        "found": usual_places(),
        "own": own,
        "progress": tool.kit.progress(),
        "validators": if own { tool.kit.kinds() } else { BTreeMap::new() },
        "looked": tool.kit.looked(),
    }))
}

#[derive(Deserialize)]
struct Preparation {
    /// The declaration that waits for it.
    #[serde(default)]
    kind: Option<String>,
}

/// Any Admin may ask for it, also from another computer: what comes, and from where, is fixed.
async fn prepare_anaf_tool(
    Extension(tool): Extension<AnafTool>,
    Extension(auth): Extension<Arc<Auth>>,
    User(user): User,
    Input(asked): Input<Preparation>,
) -> Response {
    blocking(move || {
        auth.record(&user.name, "pregătire DUKIntegrator", "");
        tool.prepare(asked.kind);
        tool_state(&tool)
    })
    .await
}

async fn anaf_tool(Extension(tool): Extension<AnafTool>) -> Response {
    blocking(move || tool_state(&tool)).await
}

async fn choose_anaf_tool(
    Extension(tool): Extension<AnafTool>,
    Extension(auth): Extension<Arc<Auth>>,
    Extension(Near(near)): Extension<Near>,
    User(user): User,
    Input(choice): Input<ToolChoice>,
) -> Response {
    blocking(move || {
        // The program starts what lies there, so only somebody in front of this computer
        // may say where.
        if !near {
            return Err(Error::Refused(
                "Dosarul se alege numai de pe calculatorul care rulează programul",
            )
            .into());
        }
        tool.choose(&choice.folder)?;
        auth.record(&user.name, "dosar DUKIntegrator", choice.folder.trim());
        tool_state(&tool)
    })
    .await
}

async fn filings_folder(Extension(filings): Extension<Arc<Filings>>) -> Response {
    blocking(move || ok(json!({ "folder": filings.extra() }))).await
}

/// The other folder in which declarations are looked for.
async fn choose_filings_folder(
    Extension(filings): Extension<Arc<Filings>>,
    Extension(auth): Extension<Arc<Auth>>,
    User(user): User,
    Input(choice): Input<ToolChoice>,
) -> Response {
    blocking(move || {
        filings.choose_extra(&choice.folder)?;
        auth.record(&user.name, "dosar declarații", choice.folder.trim());
        ok(json!({ "folder": filings.extra() }))
    })
    .await
}

async fn archive_folder(
    State(shared): State<Shared>,
    Extension(near): Extension<Near>,
    Path(code): Path<String>,
) -> Response {
    with_companies(shared, move |c| {
        let folder = c.archive_folder(&code)?;
        fs::create_dir_all(&folder).map_err(Error::from)?;
        ok(crate::folder::show(&folder, near)?)
    })
    .await
}

async fn download(
    State(shared): State<Shared>,
    Path((code, name)): Path<(String, String)>,
    Extension(auth): Extension<Arc<Auth>>,
    Extension(Identity(user)): Extension<Identity>,
) -> Response {
    with_companies(shared, move |c| {
        let bytes = fs::read(c.archive_path(&code, &name)?).map_err(Error::from)?;
        auth.record(&user.name, "descărcare arhivă", &format!("{code} {name}"));
        Ok(archive_answer(&format!("{code}-{name}"), bytes))
    })
    .await
}

/// The name is one from the list the program wrote, so it is safe in the header.
pub(super) fn archive_answer(name: &str, bytes: Vec<u8>) -> Response {
    let disposition = format!("attachment; filename=\"{name}\"");
    (
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        bytes,
    )
        .into_response()
}

/// The books of another company stay closed to the users that it is closed to. When the
/// archive does not say whose books they are, they can be of any closed company.
fn close_to_the_same(
    auth: &Auth,
    user: &Actor,
    archive: &FilePath,
    code: &str,
) -> Result<(), Error> {
    let origin = check_archive(archive)?.code;
    if user.confirmed && origin != code {
        let origin = Some(origin.as_str()).filter(|o| !o.is_empty());
        auth.close_new_company(origin, code)?;
    }
    Ok(())
}

async fn restore(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(auth): Extension<Arc<Auth>>,
    User(user): User,
    Input(chosen): Input<Chosen>,
) -> Response {
    with_companies(shared, move |c| {
        let source = c.archive_path(&code, &chosen.archive)?;
        close_to_the_same(&auth, &user, &source, &code)?;
        let safety = c.restore(&user, &code, &source)?;
        auth.record(
            &user.name,
            "restaurare",
            &format!("{code} {}", chosen.archive),
        );
        ok(safety)
    })
    .await
}

/// An archive from another place, sent as the body of the request.
async fn restore_file(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(auth): Extension<Arc<Auth>>,
    Extension(turn): Extension<Turn>,
    User(user): User,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    // A form of another web site cannot send this type.
    let kind = headers.get(header::CONTENT_TYPE);
    if kind.is_none_or(|k| k != "application/octet-stream") {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    blocking(move || {
        let _turn = turn.wait();
        let c = &mut *shared.lock().unwrap_or_else(PoisonError::into_inner);
        let path = c.upload_path(&code)?;
        let restored = fs::write(&path, &body).map_err(Error::from).and_then(|()| {
            if archive::is_archive(&path) {
                let report = c.restore_from_saga(&user, &code, &path)?;
                return Ok(json!({ "report": report }));
            }
            close_to_the_same(&auth, &user, &path, &code)?;
            Ok(json!(c.restore(&user, &code, &path)?))
        });
        // SQLite can leave its journal files beside an archive that was written with them.
        for suffix in ["", "-wal", "-shm"] {
            let mut leftover = path.clone().into_os_string();
            leftover.push(suffix);
            let _ = fs::remove_file(leftover);
        }
        let safety = restored?;
        auth.record(&user.name, "restaurare din fișier", &code);
        ok(safety)
    })
    .await
}

async fn copy(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(auth): Extension<Arc<Auth>>,
    User(user): User,
    Input(new): Input<NewName>,
) -> Response {
    with_companies(shared, move |c| {
        let made = c.copy(&user, &code, &new.name)?;
        if let Err(error) = auth.close_new_company(Some(&code), &made.code) {
            c.discard(&made.code)?;
            return Err(error.into());
        }
        auth.record(
            &user.name,
            "copiere societate",
            &format!("{code} în {}", made.code),
        );
        ok(made)
    })
    .await
}

/// Everything that keeps a secret or a switch of a company outside its books.
type Connections = (
    Extension<Arc<RegesStore>>,
    Extension<Arc<super::einvoice::Spv>>,
    Extension<Arc<super::online::Online>>,
    Extension<Arc<Mail>>,
);

async fn delete(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(auth): Extension<Arc<Auth>>,
    (Extension(reges), Extension(spv), Extension(online), Extension(mail)): Connections,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_companies(shared, move |c| {
        c.delete(&user, &code)?;
        // The letters that have not left yet stay here.
        mail.stop(&code, None);
        auth.record(&user.name, "ștergere societate", &code);
        reges.forget(&code)?;
        spv.store().forget(&code)?;
        online.forget(&code)?;
        mail.store.forget(&code)?;
        ok(())
    })
    .await
}

async fn verify(State(shared): State<Shared>, Path(code): Path<String>) -> Response {
    with_ledger(shared, code, |l| ok(l.verify()?)).await
}

async fn repair(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.repair_identifiers(&user)?)).await
}

#[derive(Deserialize)]
struct Which {
    which: DataCheck,
}

#[derive(Deserialize)]
struct Command {
    sql: String,
}

async fn data_check(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Which>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.data_check(q.which)?)).await
}

/// The users of this company are kept out meanwhile (see `repair`); the others go on.
async fn force_repair(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    blocking(move || {
        let companies = shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .beside()?;
        ok(companies.force_repair(&user, &code)?)
    })
    .await
}

async fn query(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(command): Input<Command>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.advanced_query(&user, &command.sql)?)
    })
    .await
}

/// "Curățare". What it removes cannot be brought back, so the data are saved first.
async fn cleanup(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(cleaning): Input<Cleaning>,
) -> Response {
    blocking(move || {
        let (safety, mut ledger) = {
            let companies = shared.lock().unwrap_or_else(PoisonError::into_inner);
            (companies.backup(&code, None)?, companies.ledger(&code)?)
        };
        let removed = ledger.delete_unused(&user, cleaning.what)?;
        ok(json!({ "removed": removed, "safety": safety }))
    })
    .await
}

async fn diacritics(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.remove_diacritics(&user)?)).await
}

async fn compact(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.compact(&user)?)).await
}

async fn recode(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(change): Input<Recode>,
) -> Response {
    let actor: Actor = user;
    with_ledger(shared, code, move |l| {
        ok(l.recode(&actor, change.what, &change.from, &change.to)?)
    })
    .await
}

async fn duplicates(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<Kind>,
) -> Response {
    with_ledger(shared, code, move |l| {
        let kind = if q.kind == "customer" {
            PartnerKind::Customer
        } else {
            PartnerKind::Supplier
        };
        ok(l.duplicate_partners(kind)?)
    })
    .await
}

async fn due(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(q): Query<DueQuery>,
) -> Response {
    with_companies(shared, move |c| ok(c.backup_due(&code, q.days)?)).await
}
