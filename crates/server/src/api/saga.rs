//! Taking companies over from SAGA C and the link with it, for an Admin.

use std::collections::HashMap;
use std::path::{Path as FilePath, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError};

use super::{Answer, Shared, User, access, blocking, ok, with_companies};
use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router};
use libreconta_core::Error;
use libreconta_core::company::Companies;
use libreconta_core::ledger::Actor;
use libreconta_core::saga::{Firebird, Keep, LinkMode, archive};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

use super::Input;
use crate::firebird_tool::{Finder, Tool};
use crate::folder::Near;
use crate::saga_places;

#[derive(Deserialize)]
struct Place {
    place: String,
}

#[derive(Deserialize)]
struct Take {
    place: String,
    /// The number of the company in SAGA C.
    code: String,
    /// The code of the company here whose place it takes.
    #[serde(default)]
    instead: Option<String>,
    /// The name of a company that SAGA C does not name.
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct Browse {
    /// Nothing for the drives.
    #[serde(default)]
    at: String,
}

#[derive(Deserialize)]
struct Link {
    mode: LinkMode,
    /// A folder of SAGA C, that of one company or its database. Nothing for the one known.
    #[serde(default)]
    file: String,
}

#[derive(Deserialize)]
struct Sync {
    /// Only says what would go over.
    #[serde(default)]
    look: bool,
    /// Whose record stays, for each one that both sides changed.
    #[serde(default)]
    keep: HashMap<String, Keep>,
}

#[derive(Deserialize)]
struct Export {
    /// The database of a new company of SAGA C, or its folder.
    empty: String,
}

/// One piece of work with SAGA C at a time: each clears away what an earlier one left
/// unfinished, so it would take the files of another one that still runs. It is taken before
/// the lock of the companies, never after it.
#[derive(Clone, Default)]
pub(super) struct Turn(Arc<Mutex<()>>);

impl Turn {
    /// Waits until the work before is done.
    pub(super) fn wait(&self) -> MutexGuard<'_, ()> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn now(&self) -> Result<MutexGuard<'_, ()>, Error> {
        match self.0.try_lock() {
            Ok(turn) => Ok(turn),
            Err(TryLockError::Poisoned(turn)) => Ok(turn.into_inner()),
            Err(TryLockError::WouldBlock) => Err(Error::Refused(
                "O altă sincronizare sau preluare din SAGA C lucrează acum. Așteptați să se \
                 termine și reluați",
            )),
        }
    }
}

pub fn routes(auth: Arc<access::Auth>) -> Router<Shared> {
    Router::new()
        .route("/api/saga", get(companies).post(take))
        .route("/api/saga/places", get(places))
        .route("/api/saga/folders", get(folders))
        .route("/api/saga/reports/{code}", get(report))
        .route("/api/saga/link/{code}", get(link).post(set_link))
        .route("/api/saga/link/{code}/sync", post(sync))
        .route("/api/saga/link/{code}/export", post(export))
        .route("/api/saga/link/{code}/export/{name}", get(exported))
        .layer(Extension(auth))
}

pub(super) fn admin(user: &Actor) -> Result<(), Error> {
    if user.admin {
        Ok(())
    } else {
        Err(Error::AdminOnly)
    }
}

async fn places(User(user): User) -> Response {
    super::blocking(move || -> Answer {
        admin(&user)?;
        let shown: Vec<String> = saga_places::find()
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        ok(shown)
    })
    .await
}

/// The folders inside a folder, for choosing one with the mouse. Only on the computer of the
/// program: the names of its folders are nobody else's business.
async fn folders(
    User(user): User,
    Extension(near): Extension<Near>,
    Query(browse): Query<Browse>,
) -> Response {
    super::blocking(move || -> Answer {
        admin(&user)?;
        if !near.0 {
            return Err(Error::Refused(
                "Dosarele se aleg numai pe calculatorul pe care este instalat programul. De aici \
                 scrieți calea lor",
            )
            .into());
        }
        let at = FilePath::new(browse.at.trim());
        let (place, inside) = if browse.at.trim().is_empty() {
            let drives = saga_places::tops();
            (None, drives.into_iter().filter(|d| d.is_dir()).collect())
        } else {
            let entries = std::fs::read_dir(at)
                .map_err(|_| Error::Refused("Dosarul nu există sau nu poate fi citit"))?;
            let folders: Vec<PathBuf> = entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|kind| kind.is_dir()))
                .map(|e| e.path())
                .collect();
            (Some(at), folders)
        };
        let mut inside: Vec<_> = inside
            .into_iter()
            .map(|path| {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                );
                json!({ "name": name, "path": path.display().to_string(),
                    "saga": saga_places::is_saga(&path),
                    "archives": archive::list(&path).len() })
            })
            .collect();
        inside.sort_by_key(|f| f["name"].as_str().unwrap_or_default().to_lowercase());
        ok(json!({
            "at": place.map(|p| p.display().to_string()),
            "up": place.map(|p| p.parent().map_or(String::new(), |up| up.display().to_string())),
            "saga": place.is_some_and(saga_places::is_saga),
            "folders": inside,
        }))
    })
    .await
}

async fn companies(
    State(shared): State<Shared>,
    User(user): User,
    Query(query): Query<Place>,
) -> Response {
    with_companies(shared, move |c| {
        admin(&user)?;
        let place = FilePath::new(query.place.trim());
        match c.saga_companies(place) {
            Ok(found) => ok(found),
            // A folder without companies can still hold the archives that SAGA C made.
            Err(error) => match archive::list(place) {
                listed if listed.is_empty() => Err(error.into()),
                listed => ok(json!({ "archives": listed })),
            },
        }
    })
    .await
}

/// What the takeover of a company said.
async fn report(
    State(shared): State<Shared>,
    User(user): User,
    Path(code): Path<String>,
) -> Response {
    with_companies(shared, move |c| {
        admin(&user)?;
        let report = c.takeover_report(&code)?.ok_or(Error::Refused(
            "Societatea nu are un raport de preluare din SAGA C",
        ))?;
        ok(report)
    })
    .await
}

async fn take(
    State(shared): State<Shared>,
    Extension(auth): Extension<Arc<access::Auth>>,
    Extension(turn): Extension<Turn>,
    User(user): User,
    Input(asked): Input<Take>,
) -> Response {
    blocking(move || {
        admin(&user)?;
        let _turn = turn.wait();
        let c = &mut *shared.lock().unwrap_or_else(PoisonError::into_inner);
        let found = c.saga_companies(FilePath::new(asked.place.trim()))?;
        let mut found = found
            .into_iter()
            .find(|f| f.code == asked.code)
            .ok_or(Error::UnknownCompany(asked.code))?;
        if found.nameless {
            found.name = asked.name.trim().to_owned();
            if found.name.is_empty() {
                return Err(Error::Invalid(format!(
                    "Scrieți denumirea societății {}: nu este scrisă în datele alese",
                    found.code
                ))
                .into());
            }
        }
        let instead = asked.instead.as_deref().filter(|code| !code.is_empty());
        let report = c.take_from_saga(&user, &found, instead)?;
        if instead.is_some() {
            return ok(report);
        }
        // The users who may not see every company do not see a new one by themselves.
        if let Err(error) = auth.close_new_company(None, &report.code) {
            c.discard(&report.code)?;
            return Err(error.into());
        }
        ok(report)
    })
    .await
}

/// The link of a company with the database of SAGA C.
async fn link(
    State(shared): State<Shared>,
    finder: Option<Extension<Finder>>,
    User(user): User,
    Path(code): Path<String>,
) -> Response {
    with_companies(shared, move |c| {
        admin(&user)?;
        let link = c.saga_link(&code)?;
        let tool = find(finder);
        ok(json!({ "link": link, "tool": tool.is_some(), "tool_place": tool.map(|t| t.place()) }))
    })
    .await
}

fn find(finder: Option<Extension<Finder>>) -> Option<Tool> {
    (finder.map(|Extension(finder)| finder).unwrap_or_default().0)()
}

/// Work with SAGA C that can take minutes. The other users go on meanwhile; a second piece of
/// such work is refused.
async fn long<F>(shared: Shared, turn: Turn, user: Actor, work: F) -> Response
where
    F: FnOnce(&mut Companies, &Actor) -> Answer + Send + 'static,
{
    blocking(move || {
        admin(&user)?;
        let _turn = turn.now()?;
        let mut companies = shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .beside()?;
        work(&mut companies, &user)
    })
    .await
}

async fn set_link(
    State(shared): State<Shared>,
    Extension(auth): Extension<Arc<access::Auth>>,
    Extension(turn): Extension<Turn>,
    finder: Option<Extension<Finder>>,
    User(user): User,
    Path(code): Path<String>,
    Input(asked): Input<Link>,
) -> Response {
    long(shared, turn, user, move |c, user| {
        let place = asked.file.trim();
        let file = (!place.is_empty()).then(|| FilePath::new(place));
        let tool = find(finder);
        let engine = tool.as_ref().map(|t| t as &dyn Firebird);
        let done = c.link_to_saga(user, &code, asked.mode, file, engine)?;
        let mode = match asked.mode {
            LinkMode::Off => "oprit",
            LinkMode::Read => "numai citire",
            LinkMode::Write => "citire și scriere",
        };
        auth.record(&user.name, "legătura cu SAGA C", &format!("{code} {mode}"));
        ok(done)
    })
    .await
}

async fn sync(
    State(shared): State<Shared>,
    Extension(turn): Extension<Turn>,
    finder: Option<Extension<Finder>>,
    User(user): User,
    Path(code): Path<String>,
    Input(asked): Input<Sync>,
) -> Response {
    long(shared, turn, user, move |c, user| {
        let tool = find(finder);
        let engine = tool.as_ref().map(|t| t as &dyn Firebird);
        ok(c.sync_with_saga(user, &code, engine, &asked.keep, asked.look)?)
    })
    .await
}

/// Makes an archive that SAGA C restores, out of a new company of SAGA C and the books here.
async fn export(
    State(shared): State<Shared>,
    Extension(auth): Extension<Arc<access::Auth>>,
    Extension(turn): Extension<Turn>,
    finder: Option<Extension<Finder>>,
    User(user): User,
    Path(code): Path<String>,
    Input(asked): Input<Export>,
) -> Response {
    long(shared, turn, user, move |c, user| {
        c.get(&code)?;
        let place = FilePath::new(asked.empty.trim());
        if asked.empty.trim().is_empty() {
            return Err(Error::MissingField("Dosarul societății goale din SAGA C").into());
        }
        let tool = find(finder).ok_or(Error::Refused(
            "Arhiva are nevoie de motorul Firebird care se instalează cu SAGA C, iar el nu este \
             pe acest calculator",
        ))?;
        if !archive::is_archive(place) && c.saga_companies(place)?.len() > 1 {
            return Err(Error::Refused(
                "Dosarul are mai multe societăți. Alegeți dosarul celei goale, de exemplu 0002",
            )
            .into());
        }
        let made = c.export_to_saga(user, &code, place, &tool)?;
        auth.record(
            &user.name,
            "arhivă pentru SAGA C",
            &format!("{code} {}", made.name),
        );
        ok(
            json!({ "name": made.name, "written": made.written, "only_here": made.only_here,
            "notes": made.notes, "seconds": made.seconds }),
        )
    })
    .await
}

/// One of the archives made for SAGA C, by a name from the folder where they stand.
async fn exported(
    State(shared): State<Shared>,
    Extension(auth): Extension<Arc<access::Auth>>,
    User(user): User,
    Path((code, name)): Path<(String, String)>,
) -> Response {
    blocking(move || {
        admin(&user)?;
        let folder = {
            let companies = shared.lock().unwrap_or_else(PoisonError::into_inner);
            companies.folder().join(companies.get(&code)?.code)
        };
        let path = std::fs::read_dir(folder.join("punte"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|kind| kind.is_file()))
            .find(|e| name.ends_with(".zip") && e.file_name().to_string_lossy() == name)
            .ok_or(Error::UnknownRecord("Arhiva"))?
            .path();
        let bytes = std::fs::read(path).map_err(Error::from)?;
        auth.record(&user.name, "descărcare arhivă", &format!("{code} {name}"));
        Ok(super::maintenance::archive_answer(&name, bytes))
    })
    .await
}
