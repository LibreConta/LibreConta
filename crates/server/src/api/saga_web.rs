//! Beginning a company from SAGA WEB, for an Admin. The reading can wait ten minutes for the
//! service, so it goes on by itself while the screen asks how far it is. What was read, and a key
//! that the service put in the place of the one of the user, stand in memory only.

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router};
use libreconta_core::company::Companies;
use libreconta_core::ledger::Actor;
use libreconta_core::saga::{Answer as Told, Ask, Wanted, Web, WebReading, WebReport, web_key};
use libreconta_core::{Error, Result};
use serde::Deserialize;
use serde_json::{Value, json};

use super::saga::{Turn, admin};
use super::{Input, Shared, User, access, blocking, ok};
use crate::saga_web::{Way, trial};

/// How long what was read waits for the user, and how long a new key does.
const KEPT: Duration = Duration::from_secs(60 * 60);
const KEY_KEPT: Duration = Duration::from_secs(24 * 60 * 60);
/// How many keys that are not good any more are known for one that is.
const REPLACED: usize = 50;
const TICK: Duration = Duration::from_millis(200);

#[derive(Deserialize)]
struct Read {
    key: String,
    #[serde(flatten)]
    wanted: Wanted,
}

/// What is read or was read for one company.
struct Work {
    /// Who began it, and with which key.
    user: String,
    typed: String,
    reading: Option<WebReading>,
    whole: bool,
    runs: bool,
    /// It is looked at or written now.
    busy: bool,
    stopped: bool,
    step: String,
    until: Option<Instant>,
    report: Option<WebReport>,
    problem: Option<String>,
    at: Instant,
}

impl Work {
    fn is_out(&self) -> bool {
        self.runs || self.busy
    }
}

/// A key that the service gave, with those that it replaced. Without it the user would have to
/// make another, so it does not go away with what was read.
struct Kept {
    replaced: Vec<String>,
    key: String,
    /// Who typed one of these, for which company. It is shown to nobody else.
    of: BTreeSet<Who>,
    at: Instant,
}

impl Kept {
    fn has(&self, key: &str) -> bool {
        self.key == key || self.replaced.iter().any(|old| old == key)
    }
}

/// A company and a user.
type Who = (String, String);

#[derive(Default)]
struct Things {
    works: HashMap<String, Work>,
    keys: Vec<Kept>,
}

impl Things {
    /// From now on this user works for this company with the key at `place`, or with one of which
    /// nothing is known.
    fn goes_with(&mut self, who: &Who, place: Option<usize>) {
        for (at, kept) in self.keys.iter_mut().enumerate() {
            if Some(at) == place {
                kept.of.insert(who.clone());
            } else {
                kept.of.remove(who);
            }
        }
    }
}

#[derive(Clone, Default)]
struct Desk(Arc<Mutex<Things>>);

impl Desk {
    fn open(&self) -> MutexGuard<'_, Things> {
        let mut things = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let old = |work: &Work| !work.is_out() && work.at.elapsed() > KEPT;
        things.works.retain(|_, work| !old(work));
        things.keys.retain(|kept| kept.at.elapsed() < KEY_KEPT);
        things
    }

    /// How far the work of a company is.
    fn state(&self, code: &str, user: &Actor) -> Value {
        let things = self.open();
        let work = things.works.get(code);
        let left = |until: Instant| until.saturating_duration_since(Instant::now()).as_secs();
        let who = (code.to_owned(), user.name.clone());
        let kept = things.keys.iter().find(|kept| kept.of.contains(&who));
        // While another key of the same user is tried, the one of before says nothing. It comes
        // back when that one is refused.
        let other = |w: &Work| w.runs && w.user == user.name;
        let kept = kept.filter(|kept| !work.is_some_and(|w| other(w) && !kept.has(&w.typed)));
        json!({
            "runs": work.is_some_and(|w| w.runs),
            "stops": work.is_some_and(|w| w.runs && w.stopped),
            "step": work.map(|w| &w.step),
            "wait": work.and_then(|w| w.until).map(left),
            "ready": work.is_some_and(|w| w.whole && !w.runs),
            "report": work.and_then(|w| w.report.as_ref()),
            "problem": work.and_then(|w| w.problem.as_ref()),
            "key": kept.map(|k| &k.key),
            "trial": trial().is_some(),
        })
    }

    /// The service took a key, and answered perhaps with another one.
    fn took(&self, who: &Who, old: &str, new: Option<String>) {
        let mut things = self.open();
        let mut place = things.keys.iter().position(|kept| kept.has(old));
        if let Some(new) = new.filter(|new| new != old) {
            let at = place.unwrap_or_else(|| {
                things.keys.push(Kept {
                    replaced: Vec::new(),
                    key: old.to_owned(),
                    of: BTreeSet::new(),
                    at: Instant::now(),
                });
                things.keys.len() - 1
            });
            let kept = &mut things.keys[at];
            let before = std::mem::replace(&mut kept.key, new);
            kept.replaced.push(before);
            if kept.replaced.len() > REPLACED {
                kept.replaced.remove(0);
            }
            kept.at = Instant::now();
            place = Some(at);
        }
        things.goes_with(who, place);
    }

    /// The key to ask with. One that was replaced can still be typed: in a window that was open
    /// for long, by another user or for another company.
    fn good(&self, typed: &str) -> String {
        let things = self.open();
        let kept = things.keys.iter().find(|kept| kept.has(typed));
        kept.map_or(typed, |kept| &kept.key).to_owned()
    }
}

/// The work of one company while it is read: the service on one side, the screen on the other.
struct Watch {
    desk: Desk,
    code: String,
    who: Who,
    way: Way,
    /// The work is over: what stands on the desk now can be the next one.
    over: Cell<bool>,
}

impl Watch {
    fn change(&self, change: impl FnOnce(&mut Work)) {
        if let Some(work) = self.desk.open().works.get_mut(&self.code) {
            change(work);
        }
    }

    fn stopped(&self) -> Result<()> {
        let things = self.desk.open();
        if things.works.get(&self.code).is_none_or(|work| work.stopped) {
            return Err(Error::Refused("Citirea a fost oprită"));
        }
        Ok(())
    }
}

impl Web for Watch {
    fn ask(&self, ask: &Ask<'_>) -> Result<Told> {
        self.stopped()?;
        let told = (self.way.0)(ask)?;
        let new = told.new_key.as_deref().and_then(|new| web_key(new).ok());
        if new.is_some() || matches!(told.status, 200 | 400 | 422 | 429) {
            self.desk.took(&self.who, ask.key, new);
        }
        Ok(told)
    }

    fn step(&self, what: &str) {
        self.change(|work| what.clone_into(&mut work.step));
    }

    fn rest(&self, time: Duration) -> Result<()> {
        let until = Instant::now() + time;
        self.change(|work| work.until = Some(until));
        while Instant::now() < until {
            self.stopped()?;
            std::thread::sleep(TICK.min(time));
        }
        self.change(|work| work.until = None);
        Ok(())
    }
}

/// Whatever happens to the thread, nobody waits for it forever.
impl Drop for Watch {
    fn drop(&mut self) {
        if !self.over.get() {
            self.change(|work| {
                work.runs = false;
                work.problem = Some("Citirea s-a întrerupt. Reluați".to_owned());
            });
        }
    }
}

pub(super) fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/saga/web/{code}", get(state).post(read).delete(stop))
        .route("/api/saga/web/{code}/look", post(look))
        .route("/api/saga/web/{code}/take", post(take))
        .layer(Extension(Desk::default()))
}

async fn state(
    Extension(desk): Extension<Desk>,
    User(user): User,
    Path(code): Path<String>,
) -> Response {
    blocking(move || {
        admin(&user)?;
        ok(desk.state(&code, &user))
    })
    .await
}

/// Begins to read, or goes on with what an earlier reading of the same did not get.
async fn read(
    State(shared): State<Shared>,
    Extension(auth): Extension<Arc<access::Auth>>,
    Extension(desk): Extension<Desk>,
    way: Option<Extension<Way>>,
    User(user): User,
    Path(code): Path<String>,
    Input(asked): Input<Read>,
) -> Response {
    blocking(move || {
        admin(&user)?;
        let tax_code = {
            let companies = shared.lock().unwrap_or_else(PoisonError::into_inner);
            companies.ready_for_web(&user, &code, asked.wanted)?
        };
        let fresh = WebReading::new(&tax_code, asked.wanted)?;
        let key = web_key(&asked.key)?;
        {
            let mut things = desk.open();
            if let Some(work) = things.works.get(&code).filter(|work| work.is_out()) {
                return Err(Error::Rule(format!(
                    "{} citește sau scrie chiar acum din SAGA WEB pentru această societate. \
                     Așteptați să se termine",
                    work.user
                ))
                .into());
            }
            let before = things.works.remove(&code);
            let half = before.filter(|work| !work.whole && work.user == user.name);
            let reading = half
                .and_then(|work| work.reading)
                .filter(|reading| reading.is_for(&tax_code, asked.wanted))
                .unwrap_or(fresh);
            let work = Work {
                user: user.name.clone(),
                typed: key.clone(),
                reading: Some(reading),
                whole: false,
                runs: true,
                busy: false,
                stopped: false,
                step: String::new(),
                until: None,
                report: None,
                problem: None,
                at: Instant::now(),
            };
            things.works.insert(code.clone(), work);
        }
        let key = desk.good(&key);
        auth.record(&user.name, "citire din SAGA WEB", &code);
        let watch = Watch {
            desk: desk.clone(),
            code: code.clone(),
            who: (code.clone(), user.name.clone()),
            way: way.map(|Extension(way)| way).unwrap_or_default(),
            over: Cell::default(),
        };
        let actor = user.clone();
        std::thread::spawn(move || run(&watch, &shared, &actor, &key));
        ok(desk.state(&code, &user))
    })
    .await
}

fn run(watch: &Watch, shared: &Shared, user: &Actor, key: &str) {
    let mut taken = None;
    watch.change(|work| taken = work.reading.take());
    let Some(mut reading) = taken else { return };
    let (done, _) = reading.read(watch, key);
    let whole = done.is_ok();
    watch.change(|work| "verificarea a ceea ce a venit".clone_into(&mut work.step));
    let looked = done.and_then(|()| beside(shared)?.look_at_web(user, &watch.code, &reading));
    watch.over.set(true);
    watch.change(|work| {
        work.reading = Some(reading);
        work.whole = whole;
        work.told(looked);
        work.runs = false;
    });
}

/// The companies for work that takes a while, so that nobody waits for the lock meanwhile.
fn beside(shared: &Shared) -> Result<Companies> {
    let companies = shared.lock().unwrap_or_else(PoisonError::into_inner);
    companies.beside()
}

impl Work {
    fn told(&mut self, looked: Result<WebReport>) {
        self.until = None;
        self.at = Instant::now();
        (self.report, self.problem) = match looked {
            Ok(report) => (Some(report), None),
            Err(error) => (None, Some(error.to_string())),
        };
    }
}

/// What was read, out of the desk for a piece of work. It goes back whatever comes of that,
/// unless the work is over with it.
struct Out<'a> {
    desk: &'a Desk,
    code: &'a str,
    reading: Option<WebReading>,
    over: bool,
}

impl<'a> Out<'a> {
    fn of(desk: &'a Desk, code: &'a str) -> Result<Out<'a>> {
        let mut things = desk.open();
        let work = things.works.get_mut(code).ok_or(Error::Refused(
            "Datele citite din SAGA WEB nu mai sunt în memorie. Citiți-le din nou",
        ))?;
        if work.is_out() {
            return Err(Error::Refused(
                "Datele din SAGA WEB se citesc, se verifică sau se scriu chiar acum. Așteptați să se \
                 termine",
            ));
        }
        if !work.whole {
            return Err(Error::Refused(
                "Citirea din SAGA WEB nu s-a terminat. Citiți din nou, ca să vină și restul",
            ));
        }
        let reading = work.reading.take();
        work.busy = true;
        Ok(Out {
            desk,
            code,
            reading,
            over: false,
        })
    }

    fn work<T>(&self, work: impl FnOnce(&WebReading) -> Result<T>) -> Result<T> {
        work(
            self.reading
                .as_ref()
                .ok_or(Error::UnknownRecord("Citirea"))?,
        )
    }
}

impl Drop for Out<'_> {
    fn drop(&mut self) {
        let mut things = self.desk.open();
        if self.over {
            things.works.remove(self.code);
        } else if let Some(work) = things.works.get_mut(self.code) {
            work.reading = self.reading.take();
            work.busy = false;
        }
    }
}

/// The same look again, after something was put right here.
async fn look(
    State(shared): State<Shared>,
    Extension(desk): Extension<Desk>,
    User(user): User,
    Path(code): Path<String>,
) -> Response {
    blocking(move || {
        admin(&user)?;
        {
            let out = Out::of(&desk, &code)?;
            let looked = out.work(|reading| beside(&shared)?.look_at_web(&user, &code, reading));
            if let Some(work) = desk.open().works.get_mut(&code) {
                work.told(looked);
            }
        }
        ok(desk.state(&code, &user))
    })
    .await
}

async fn take(
    State(shared): State<Shared>,
    Extension(auth): Extension<Arc<access::Auth>>,
    Extension(desk): Extension<Desk>,
    Extension(turn): Extension<Turn>,
    User(user): User,
    Path(code): Path<String>,
) -> Response {
    blocking(move || {
        admin(&user)?;
        let _turn = turn.now()?;
        let mut out = Out::of(&desk, &code)?;
        let report = out.work(|reading| beside(&shared)?.take_from_web(&user, &code, reading))?;
        out.over = true;
        drop(out);
        auth.record(&user.name, "preluare din SAGA WEB", &code);
        ok(report)
    })
    .await
}

/// Ends a reading that goes on, or forgets what was read.
async fn stop(
    Extension(desk): Extension<Desk>,
    User(user): User,
    Path(code): Path<String>,
) -> Response {
    blocking(move || {
        admin(&user)?;
        {
            let mut things = desk.open();
            match things.works.get_mut(&code) {
                Some(work) if work.runs => work.stopped = true,
                Some(work) if work.is_out() => {
                    return Err(Error::Refused(
                        "Datele din SAGA WEB se verifică sau se scriu chiar acum",
                    )
                    .into());
                }
                _ => drop(things.works.remove(&code)),
            }
        }
        ok(desk.state(&code, &user))
    })
    .await
}
