//! Login, sessions and what each route needs. Every `/api` route passes [`enforce`].
//! A route that is not listed here is only for an Admin.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr};
use std::path::Path as FolderPath;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use axum::body::{Body, to_bytes};
use axum::extract::{FromRequestParts, MatchedPath, Path, Query, RawPathParams, Request, State};
use axum::http::{Extensions, HeaderMap, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use blake2::{Blake2s256, Digest};
use chrono::{DateTime, Utc};
use libreconta_core::Error;
use libreconta_core::account::Symbol;
use libreconta_core::document::Direction;
use libreconta_core::guard::Restriction;
use libreconta_core::import::{ImportKind, ImportOptions};
use libreconta_core::ledger::Ledger;
pub(super) use libreconta_core::users::User as Account;
use libreconta_core::users::{LogFilter, Operation, Users, hash_password, password_matches};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::{Failure, Input, Shared, blocking, limits, ok, work_of};
use crate::net;

/// A session ends after this long without a request, and in any case after [`LIFETIME`].
const IDLE: Duration = Duration::from_secs(60 * 60);
const LIFETIME: Duration = Duration::from_secs(12 * 60 * 60);
const SESSIONS: usize = 1000;
const SESSIONS_OF_ONE: usize = 10;
const PROOF: &str = "x-session";
/// Wrong passwords for one name, from one address, that cost nothing.
const FREE_ATTEMPTS: u32 = 3;
/// The same for one name from all addresses together. Strangers must not keep a user out, so
/// it is much more, and who sits at this computer or in a known browser does not feel it.
const FREE_FROM_ALL: u32 = 30;
const LONGEST_WAIT: u64 = 15;
/// How many may wait together until such a name can be tried again, one of each address, and for
/// how long.
const PLACES: usize = 30;
const LONGEST_HOLD: Duration = Duration::from_secs(40);
/// How many of them are let through after each wait: more would be more tries at the password.
const AT_ONCE: u64 = 15;
/// Passwords that one address may try at once, by whatever names, and how many more each
/// second. One that is refused counts too. A whole office can be behind one address, and a
/// second step takes two tries.
const TRIES: f64 = 60.0;
const TRIES_A_SECOND: f64 = 0.5;
/// How many may stand in one line for a password. Each takes a small part of a second.
const LINE: usize = 32;
const OWN_ATTEMPTS: u32 = 5;
/// A shorter start code could be guessed.
const SETUP_CODE: usize = 12;
/// The largest body that a route has to read to decide the rights.
const BODY: usize = 2 * 1024 * 1024;

/// The screens of the menu, which can be closed to a user.
pub(super) const SCREENS: &[&str] = &[
    "suppliers",
    "customers",
    "agents",
    "accounts",
    "warehouses",
    "items",
    "itemTypes",
    "groups",
    "employees",
    "branches",
    "orderStatus",
    "entries",
    "purchases",
    "sales",
    "purchasesFx",
    "salesFx",
    "transfers",
    "consumption",
    "production",
    "stocktaking",
    "objectUse",
    "disassembly",
    "specialOperations",
    "adjustments",
    "priceChanges",
    "cash",
    "advances",
    "bank",
    "cashFx",
    "advancesFx",
    "bankFx",
    "cheques",
    "payroll",
    "incomes",
    "reges",
    "declarations",
    "assets",
    "closing",
    "sheet",
    "balance",
    "ledger",
    "vat",
    "supplierStatement",
    "customerStatement",
    "chequeReport",
    "journal",
    "inventory",
    "itemCard",
    "purchasesReport",
    "salesReport",
    "consumptionReport",
    "objectsReport",
    "productionReport",
    "stockStatus",
    "management",
    "statements",
    "saft",
    "efactura",
    "etransport",
    "intrastat",
    "sgr",
    "shareholders",
    "workNorms",
    "perDiem",
    "vehicles",
    "filings",
    "dashboards",
    "orders",
    "contracts",
    "deferrals",
    "pos",
    "zReport",
    "labels",
    "importData",
    "reminders",
    "firms",
    "companyInfo",
    "autoAccounts",
    "numbering",
    "opening",
    "openingStock",
    "payrollSetup",
    "settings",
    "tradeSettings",
    "rates",
];

const SUPPLIER_USERS: &[&str] = &[
    "suppliers",
    "efactura",
    "etransport",
    "purchases",
    "purchasesFx",
    "bankFx",
    "cashFx",
    "advancesFx",
    "cheques",
    "chequeReport",
    "orders",
    "tradeSettings",
    "cash",
    "bank",
    "advances",
    "supplierStatement",
    "vat",
    "stockStatus",
    "importData",
];
const CUSTOMER_USERS: &[&str] = &[
    "customers",
    "efactura",
    "etransport",
    "sales",
    "salesFx",
    "bankFx",
    "cashFx",
    "advancesFx",
    "cheques",
    "chequeReport",
    "orders",
    "contracts",
    "pos",
    "zReport",
    "cash",
    "bank",
    "advances",
    "customerStatement",
    "vat",
    "importData",
];
const TREASURY: &[&str] = &["cash", "bank", "advances", "cashFx", "bankFx", "advancesFx"];
/// The screens that show the hover note of a supplier, and of a customer.
const SUPPLIER_NOTES: &[&str] = &[
    "suppliers",
    "purchases",
    "purchasesFx",
    "cash",
    "bank",
    "advances",
    "cashFx",
    "bankFx",
    "advancesFx",
    "cheques",
    "supplierStatement",
];
const CUSTOMER_NOTES: &[&str] = &[
    "customers",
    "sales",
    "salesFx",
    "cash",
    "bank",
    "advances",
    "cashFx",
    "bankFx",
    "advancesFx",
    "cheques",
    "customerStatement",
];
/// Any screen that shows the articles of a document or of the stock.
const GOODS_USERS: &[&str] = &[
    "purchases",
    "sales",
    "purchasesFx",
    "salesFx",
    "items",
    "itemCard",
    "stockStatus",
    "transfers",
    "consumption",
    "production",
    "stocktaking",
    "objectUse",
    "disassembly",
    "specialOperations",
    "adjustments",
    "priceChanges",
    "management",
    "pos",
];
const AGENT_USERS: &[&str] = &[
    "agents",
    "suppliers",
    "customers",
    "purchases",
    "sales",
    "supplierStatement",
    "customerStatement",
];

tokio::task_local! {
    /// What the books must refuse to the user of this request, when anything.
    pub(super) static RESTRICTION: Option<Restriction>;
    /// The keys of the questions that the user agreed to. Nothing means all of them.
    pub(super) static ANSWERS: Option<Vec<String>>;
    /// The program that asks in the name of the user, and whether it only tries.
    pub(super) static PROGRAM: Option<(String, bool)>;
}

/// The header `Confirmed` holds the keys of the answered questions, or `1` for all.
fn answers(headers: &HeaderMap) -> Option<Vec<String>> {
    let text = headers.get("confirmed")?.to_str().ok()?;
    let keys: Vec<String> = text.split(',').map(|k| k.trim().to_owned()).collect();
    (!keys.iter().any(|k| k == "1")).then_some(keys)
}

/// The user of the request, put there by [`enforce`].
#[derive(Clone)]
pub(super) struct Identity(pub Arc<Account>);

/// Who asks, as the door saw it (see `net::doors`).
#[derive(Clone, Debug)]
pub(crate) struct Client {
    pub(crate) from: IpAddr,
    /// From this computer or from the network of the firm, not from the internet.
    pub(crate) inside: bool,
    /// The way is encrypted, so the browser may be told to send the cookie only like that.
    pub(crate) secure: bool,
    /// The program of the browser, as it calls itself.
    pub(crate) agent: String,
}

impl Client {
    /// Somebody at this computer, not through a door by which others come.
    fn near(&self) -> bool {
        !self.secure && self.from.is_loopback()
    }
}

impl Default for Client {
    fn default() -> Self {
        Client {
            from: IpAddr::V4(Ipv4Addr::LOCALHOST),
            inside: true,
            secure: false,
            agent: String::new(),
        }
    }
}

/// How long the picture for the phone waits for its first code.
const PHONE: Duration = Duration::from_secs(15 * 60);

struct Session {
    user: i64,
    /// How the list of the open sessions calls it.
    number: u64,
    client: Client,
    /// It began with the second step, not with the password alone.
    second: bool,
    began: DateTime<Utc>,
    last: DateTime<Utc>,
    /// The hash of the second secret. The page keeps it in a store of its own port and sends
    /// it in a header, because the browser gives the cookie to every port of the computer.
    proof: Key,
    /// Wrong answers to the question for the own password.
    failures: u32,
    created: Instant,
    seen: Instant,
}

#[derive(Clone, Copy)]
struct Attempts {
    failures: u32,
    blocked_until: Instant,
    last: Instant,
}

/// The hash of a session token. Only hashes stay on the server.
type Key = [u8; 32];

/// Who waits for a password to be worked on: one at a time, because each takes much memory on
/// purpose, and only so many.
#[derive(Default)]
struct Line {
    one: Mutex<()>,
    there: AtomicUsize,
}

/// The turn of one of them, until it is dropped.
pub(super) struct Turn<'a> {
    line: &'a Line,
    _one: MutexGuard<'a, ()>,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.line.there.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Those who wait until a name can be tried again, in the order in which they came.
#[derive(Default)]
struct Queue {
    next: u64,
    /// Those with a smaller number are let through one after the other, also when the ones
    /// before them were wrong. Without it each would wait once more for each of the others.
    through: u64,
    there: VecDeque<(u64, IpAddr)>,
    moved: Arc<Notify>,
}

/// The place of one of them, until his password was looked at or he has gone away.
struct Held {
    auth: Arc<Auth>,
    name: (String, String),
    number: u64,
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut queues = lock(&self.auth.queues);
        let Some(queue) = queues.get_mut(&self.name) else {
            return;
        };
        queue.there.retain(|(number, _)| *number != self.number);
        queue.moved.notify_waiters();
        if queue.there.is_empty() {
            queues.remove(&self.name);
        }
    }
}

/// Somebody who wants to come in with a password.
struct Trying {
    /// In capitals.
    name: String,
    password: String,
    code: Option<String>,
    client: Client,
    /// The browser is one that the user came in from before.
    known: bool,
    /// Whose wrong passwords make him wait: of his address or browser with this name, and of
    /// everybody with this name.
    own: (String, String),
    all: Option<(String, String)>,
}

pub(super) struct Auth {
    users: Mutex<Users>,
    sessions: Mutex<HashMap<Key, Session>>,
    /// Wrong passwords by the name, and by the address or the browser that they came from.
    attempts: Mutex<HashMap<(String, String), Attempts>>,
    /// Who waits for a name to which too many of them went.
    queues: Mutex<HashMap<(String, String), Queue>>,
    /// What is left of the tries of each address, and since when.
    tries: Mutex<HashMap<IpAddr, (Instant, f64)>>,
    /// Three lines, so that nobody waits behind strangers: for this computer, for the network
    /// of the firm and the known browsers, and for the internet.
    lines: [Line; 3],
    /// The secrets that wait for the first code of a phone, by user.
    phones: Mutex<HashMap<i64, (Vec<u8>, Instant)>>,
    count: std::sync::atomic::AtomicU64,
    /// Printed where the program was started. The first visitor needs it to become Admin.
    setup: Option<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn text(headers: &HeaderMap, name: header::HeaderName) -> &str {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
}

/// Cookies ignore the port, so each instance on this computer has its own name.
fn cookie_name(headers: &HeaderMap) -> String {
    let port = text(headers, header::HOST)
        .rsplit_once(':')
        .map_or("", |(_, port)| port);
    let port: String = port.chars().filter(char::is_ascii_digit).collect();
    format!("libreconta_{port}")
}

pub(super) fn secret() -> Result<String, Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|_| Error::Invalid("Sistemul nu poate genera numere aleatoare".to_owned()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub(super) fn hashed(secret: &str) -> Key {
    Blake2s256::digest(secret.as_bytes()).into()
}

fn key_of(headers: &HeaderMap) -> Option<Key> {
    let name = cookie_name(headers);
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(n, _)| *n == name)
        .map(|(_, token)| hashed(token))
}

fn cookie(
    headers: &HeaderMap,
    client: &Client,
    value: &str,
    seconds: u64,
) -> [(header::HeaderName, String); 1] {
    let name = cookie_name(headers);
    let secure = if client.secure { "; Secure" } else { "" };
    let value =
        format!("{name}={value}; HttpOnly; SameSite=Strict; Path=/api; Max-Age={seconds}{secure}");
    [(header::SET_COOKIE, value)]
}

impl Auth {
    pub(super) fn open(folder: &FolderPath) -> libreconta_core::Result<Arc<Auth>> {
        let users = Users::open(folder)?;
        // An installation without a person in front of it can choose the code itself.
        let setup = match (users.is_empty()?, std::env::var("LIBRECONTA_SETUP_CODE")) {
            (false, _) => None,
            (true, Ok(code)) if code.trim().len() >= SETUP_CODE => Some(code.trim().to_owned()),
            (true, Ok(code)) if !code.trim().is_empty() => {
                return Err(Error::OutOfRange(
                    "LIBRECONTA_SETUP_CODE (cel puțin 12 caractere)",
                ));
            }
            (true, _) => Some(secret()?.to_uppercase()[..SETUP_CODE].to_owned()),
        };
        Ok(Arc::new(Auth {
            users: Mutex::new(users),
            setup,
            sessions: Mutex::default(),
            attempts: Mutex::default(),
            queues: Mutex::default(),
            tries: Mutex::default(),
            lines: Default::default(),
            phones: Mutex::default(),
            count: Default::default(),
        }))
    }

    /// Whether the user is still there and may do this. What goes on by itself after a
    /// request asks again before each step.
    pub(super) fn still_may(
        &self,
        user: i64,
        company: &str,
        screen: &str,
        operation: Operation,
    ) -> bool {
        let found = lock(&self.users).get(user);
        found.is_ok_and(|found| {
            found.is_some_and(|u| u.check(Some(company), &[screen], operation).is_ok())
        })
    }

    /// The journal of what belongs to no company. A failure to write it is only reported.
    pub(super) fn record(&self, user: &str, action: &str, detail: &str) {
        if let Err(error) = lock(&self.users).record(user, action, detail) {
            eprintln!("{error}");
        }
    }

    /// A new company is not open to users that companies are closed to.
    pub(super) fn close_new_company(
        &self,
        original: Option<&str>,
        code: &str,
    ) -> Result<(), Error> {
        lock(&self.users).close_new_company(original, code)
    }

    pub(super) fn setup_code(&self) -> Option<&str> {
        self.setup.as_deref()
    }

    pub(super) fn users(&self) -> MutexGuard<'_, Users> {
        lock(&self.users)
    }

    pub(super) fn waits_for_phone(&self, user: i64, secret: Vec<u8>) {
        lock(&self.phones).insert(user, (secret, Instant::now()));
    }

    pub(super) fn waiting(&self, user: i64) -> Option<Vec<u8>> {
        let mut phones = lock(&self.phones);
        phones.retain(|_, (_, since)| since.elapsed() < PHONE);
        phones.get(&user).map(|(secret, _)| secret.clone())
    }

    pub(super) fn phone_is_known(&self, user: i64) {
        lock(&self.phones).remove(&user);
    }

    /// The open sessions, the newest first, with a mark on the one that asks.
    pub(super) fn open_sessions(&self, headers: &HeaderMap) -> Result<Vec<Value>, Error> {
        let own = key_of(headers);
        let mut open: Vec<(u64, i64, Value)> = {
            let mut sessions = lock(&self.sessions);
            sessions.retain(|_, s| s.created.elapsed() < LIFETIME && s.seen.elapsed() < IDLE);
            sessions
                .iter()
                .map(|(key, s)| {
                    let shown = json!({
                        "number": s.number, "from": s.client.from.to_string(),
                        "inside": s.client.inside, "agent": s.client.agent,
                        "began": s.began, "last": s.last, "own": own == Some(*key),
                    });
                    (s.number, s.user, shown)
                })
                .collect()
        };
        open.sort_by_key(|(number, ..)| std::cmp::Reverse(*number));
        let users = lock(&self.users);
        open.into_iter()
            .map(|(_, user, mut shown)| {
                let name = users.get(user)?.map(|u| u.name).unwrap_or_default();
                shown["user"] = json!(name);
                Ok(shown)
            })
            .collect()
    }

    /// Ends one session of the list, and says whose it was.
    pub(super) fn close_session(&self, number: u64) -> Result<String, Error> {
        let user = {
            let mut sessions = lock(&self.sessions);
            let key = sessions
                .iter()
                .find(|(_, s)| s.number == number)
                .map(|(key, _)| *key)
                .ok_or(Error::UnknownRecord("Sesiunea"))?;
            sessions.remove(&key).map(|s| s.user)
        };
        let user = user.map(|id| lock(&self.users).get(id)).transpose()?;
        Ok(user.flatten().map(|u| u.name).unwrap_or_default())
    }

    /// The own password, before a change that a stranger at an open screen must not make.
    /// The delay of the login does not apply here: strangers cause it.
    pub(super) fn own_password(
        &self,
        headers: &HeaderMap,
        who: &Account,
        typed: &str,
    ) -> Result<(), Error> {
        let client = key_of(headers)
            .and_then(|key| lock(&self.sessions).get(&key).map(|s| s.client.clone()));
        let _one = self.turn(&client.unwrap_or_default(), true)?;
        // Requests that waited here do not outlive the session that they came from.
        if self.owner(headers)?.is_none() {
            return Err(Error::Login);
        }
        let found = lock(&self.users).credentials(&who.name)?;
        let stored = found.as_ref().and_then(|(_, hash)| hash.as_deref());
        if password_matches(typed, stored) {
            return Ok(());
        }
        self.wrong_own_password(headers);
        // This must not look like an ended session.
        Err(Error::Refused("Parola actuală nu este corectă"))
    }

    /// A new session: the token of the cookie, and the proof that the page keeps.
    fn start(&self, user: i64, client: &Client, second: bool) -> Result<(String, String), Error> {
        let (token, proof) = (secret()?, secret()?);
        let now = Instant::now();
        let mut sessions = lock(&self.sessions);
        sessions.retain(|_, s| s.created.elapsed() < LIFETIME && s.seen.elapsed() < IDLE);
        let oldest = |sessions: &HashMap<Key, Session>, user: Option<i64>| {
            sessions
                .iter()
                .filter(|(_, s)| user.is_none_or(|u| s.user == u))
                .min_by_key(|(_, s)| s.seen)
                .map(|(k, _)| *k)
        };
        // One user cannot push out the sessions of the others.
        let own = sessions.values().filter(|s| s.user == user).count();
        let leaving = if own >= SESSIONS_OF_ONE {
            oldest(&sessions, Some(user))
        } else if sessions.len() >= SESSIONS {
            oldest(&sessions, None)
        } else {
            None
        };
        if let Some(key) = leaving {
            sessions.remove(&key);
        }
        let session = Session {
            user,
            number: self
                .count
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                + 1,
            client: client.clone(),
            second,
            began: Utc::now(),
            last: Utc::now(),
            proof: hashed(&proof),
            failures: 0,
            created: now,
            seen: now,
        };
        sessions.insert(hashed(&token), session);
        Ok((token, proof))
    }

    /// Counts a wrong own password. After a few of them the session ends.
    fn wrong_own_password(&self, headers: &HeaderMap) {
        let mut sessions = lock(&self.sessions);
        if let Some(key) = key_of(headers)
            && let Some(session) = sessions.get_mut(&key)
        {
            session.failures += 1;
            if session.failures >= OWN_ATTEMPTS {
                sessions.remove(&key);
            }
        }
    }

    /// The user of a session that is still valid, for a request from this place. A browser
    /// keeps its session on the way from the office into the internet, where an Admin needs the
    /// second step; the session waits until the browser is back.
    fn user(&self, headers: &HeaderMap, client: &Client) -> Result<Option<Account>, Error> {
        let Some((user, second)) = self.owner(headers)? else {
            return Ok(None);
        };
        let enough = client.inside
            || !user.admin
            || second && lock(&self.users).second_step(user.id)?.is_some();
        Ok(enough.then_some(user))
    }

    /// The user of a session that is still valid, and whether it began with the second step.
    /// Rights are read again on every request.
    fn owner(&self, headers: &HeaderMap) -> Result<Option<(Account, bool)>, Error> {
        let Some(key) = key_of(headers) else {
            return Ok(None);
        };
        let (id, second) = {
            let mut sessions = lock(&self.sessions);
            let Some(session) = sessions.get_mut(&key) else {
                return Ok(None);
            };
            let proof = headers.get(PROOF).and_then(|v| v.to_str().ok());
            if proof.is_none_or(|p| hashed(p) != session.proof) {
                return Ok(None);
            }
            if session.created.elapsed() >= LIFETIME || session.seen.elapsed() >= IDLE {
                sessions.remove(&key);
                return Ok(None);
            }
            session.seen = Instant::now();
            session.last = Utc::now();
            (session.user, session.second)
        };
        let user = lock(&self.users).get(id)?;
        if user.is_none() {
            lock(&self.sessions).remove(&key);
        }
        Ok(user.map(|user| (user, second)))
    }

    /// Ends the session of a request that has its proof too.
    fn end(&self, headers: &HeaderMap) -> Result<(), Error> {
        if self.owner(headers)?.is_some()
            && let Some(key) = key_of(headers)
        {
            lock(&self.sessions).remove(&key);
        }
        Ok(())
    }

    /// Makes every session look idle for longer.
    #[cfg(test)]
    pub(super) fn age(&self, by: Duration) {
        lock(&self.sessions).retain(|_, s| {
            let older = s.seen.checked_sub(by).zip(s.created.checked_sub(by));
            older
                .map(|(seen, created)| (s.seen, s.created) = (seen, created))
                .is_some()
        });
    }

    /// Ends every session of a user, except the one that asks.
    fn end_others(&self, user: i64, keep: Option<Key>) {
        lock(&self.sessions).retain(|key, s| s.user != user || Some(*key) == keep);
    }

    /// Waits for the turn to work on a password. `known` is somebody who is in already, or
    /// whose browser was.
    fn turn(&self, client: &Client, known: bool) -> Result<Turn<'_>, Error> {
        self.turn_of(client, known, LINE)
    }

    fn turn_of(&self, client: &Client, known: bool, most: usize) -> Result<Turn<'_>, Error> {
        let line = match client {
            client if client.near() => &self.lines[0],
            client if client.inside || known => &self.lines[1],
            _ => &self.lines[2],
        };
        if line.there.fetch_add(1, Ordering::Relaxed) >= most {
            line.there.fetch_sub(1, Ordering::Relaxed);
            return Err(Error::Throttled(2));
        }
        Ok(Turn {
            line,
            _one: lock(&line.one),
        })
    }

    /// Somebody who takes long over a password.
    #[cfg(test)]
    pub(super) fn hold(&self, client: &Client) -> Turn<'_> {
        self.turn(client, false).unwrap_or_else(|_| unreachable!())
    }

    /// Takes one try from those of an address, whatever name it goes to.
    fn take_try(&self, from: IpAddr) -> Result<(), Error> {
        let now = Instant::now();
        let filled = |(since, left): (Instant, f64)| {
            (left + now.duration_since(since).as_secs_f64() * TRIES_A_SECOND).min(TRIES)
        };
        let mut tries = lock(&self.tries);
        if tries.len() >= 10_000 {
            tries.retain(|_, left| filled(*left) < TRIES);
        }
        let left = tries.get(&from).map_or(TRIES, |left| filled(*left));
        if left < 1.0 {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let wait = ((1.0 - left) / TRIES_A_SECOND).ceil() as u64;
            return Err(Error::Throttled(wait.max(1)));
        }
        tries.insert(from, (now, left - 1.0));
        Ok(())
    }

    /// How long a name with too many wrong passwords still waits.
    fn left(&self, whose: &(String, String)) -> Duration {
        let attempts = lock(&self.attempts);
        attempts.get(whose).map_or(Duration::ZERO, |a| {
            a.blocked_until.saturating_duration_since(Instant::now())
        })
    }

    /// Refuses a name that has had too many wrong passwords, before looking at this one.
    fn wait(&self, whose: &(String, String)) -> Result<(), Error> {
        match self.left(whose) {
            Duration::ZERO => Ok(()),
            left => Err(Error::Throttled(left.as_secs() + 1)),
        }
    }

    /// Holds a request while everybody waits for a name, and gives it a place in the line.
    /// Nothing when nobody waits.
    async fn hold_place(
        self: &Arc<Self>,
        name: &(String, String),
        from: IpAddr,
        until: Instant,
    ) -> Result<Option<Held>, Error> {
        let refused = || Error::Throttled(self.left(name).as_secs() + 1);
        let (held, moved) = {
            let mut queues = lock(&self.queues);
            if !queues.contains_key(name) && self.left(name).is_zero() {
                return Ok(None);
            }
            let queue = queues.entry(name.clone()).or_default();
            if queue.there.len() >= PLACES || queue.there.iter().any(|(_, of)| *of == from) {
                return Err(refused());
            }
            let number = queue.next;
            queue.next += 1;
            queue.there.push_back((number, from));
            let held = Held {
                auth: self.clone(),
                name: name.clone(),
                number,
            };
            (held, queue.moved.clone())
        };
        loop {
            let mut moves = std::pin::pin!(moved.notified());
            // From here on no move is missed.
            moves.as_mut().enable();
            let left = self.left_in_line(&held);
            let now = Instant::now();
            match left {
                Some(Duration::ZERO) => return Ok(Some(held)),
                _ if now >= until => return Err(refused()),
                _ => {}
            }
            let look = left.map_or(until, |left| until.min(now + left));
            tokio::select! {
                () = tokio::time::sleep_until(look.into()) => {}
                () = moves => {}
            }
        }
    }

    /// How long the first of a line still waits. Nothing for those behind him.
    fn left_in_line(&self, held: &Held) -> Option<Duration> {
        let mut queues = lock(&self.queues);
        let queue = queues.get_mut(&held.name)?;
        if queue.there.front()?.0 != held.number {
            return None;
        }
        if held.number < queue.through {
            return Some(Duration::ZERO);
        }
        let left = self.left(&held.name);
        if left.is_zero() {
            queue.through = queue.next.min(held.number + AT_ONCE);
        }
        Some(left)
    }

    /// Makes a name wait as long as one can, as after many wrong passwords from the internet.
    #[cfg(test)]
    pub(super) fn tried_from_everywhere(&self, name: &str) {
        for _ in 0..FREE_FROM_ALL + 4 {
            self.failed(&(name.to_owned(), "outside".to_owned()), FREE_FROM_ALL);
        }
    }

    fn failed(&self, whose: &(String, String), free: u32) {
        let now = Instant::now();
        let mut attempts = lock(&self.attempts);
        attempts.retain(|_, a| a.last.elapsed() < LIFETIME);
        if attempts.len() >= 10_000
            && let Some(oldest) = attempts
                .iter()
                .min_by_key(|(_, a)| a.last)
                .map(|(n, _)| n.clone())
        {
            attempts.remove(&oldest);
        }
        let entry = attempts.entry(whose.clone()).or_insert(Attempts {
            failures: 0,
            blocked_until: now,
            last: now,
        });
        entry.failures = entry.failures.saturating_add(1);
        entry.last = now;
        if entry.failures >= free {
            let power = (entry.failures - free).min(16);
            entry.blocked_until = now + Duration::from_secs((1u64 << power).min(LONGEST_WAIT));
        }
    }

    /// Checks a password with the delay for wrong ones. `name` must be in capitals. The delay
    /// is of the address, or of a browser that the user has used before, so strangers do not
    /// lock the user out.
    async fn check_password(
        self: &Arc<Self>,
        name: String,
        password: String,
        device: Option<&Key>,
        code: Option<String>,
        client: Client,
    ) -> Result<Entered, Error> {
        let known = match device {
            Some(hash) => lock(&self.users).knows_device(&name, hash)?.then_some(hash),
            None => None,
        };
        let from = net::subscriber(client.from);
        let whose = known.map_or_else(
            || from.to_string(),
            |hash| hash.iter().map(|b| format!("{b:02x}")).collect(),
        );
        // The internet does not make the network of the firm wait either.
        let everywhere = if client.inside { "inside" } else { "outside" };
        let trying = Arc::new(Trying {
            own: (name.clone(), whose),
            all: (known.is_none() && !client.near()).then(|| (name.clone(), everywhere.to_owned())),
            known: known.is_some(),
            name,
            password,
            code,
            client,
        });
        if trying.all.is_some() {
            self.take_try(from)?;
        }
        // One stranger can have thousands of networks of the new kind; an office has one.
        let place = if trying.client.inside {
            from
        } else {
            net::provider(from)
        };
        self.wait(&trying.own)?;
        let until = Instant::now() + LONGEST_HOLD;
        loop {
            let held = match &trying.all {
                Some(all) => self.hold_place(all, place, until).await?,
                None => None,
            };
            let (auth, trying) = (self.clone(), trying.clone());
            // The place goes along: the next one comes after this password, also when the
            // browser has hung up meanwhile.
            let looked =
                tokio::task::spawn_blocking(move || auth.look_at(&trying, held.as_ref())).await;
            if let Some(entered) = looked.map_err(std::io::Error::other)?? {
                return Ok(entered);
            }
        }
    }

    /// Looks at one password. Nothing when the name began to wait before it was its turn.
    fn look_at(&self, trying: &Trying, held: Option<&Held>) -> Result<Option<Entered>, Error> {
        let Trying { own, all, .. } = trying;
        let failed = || {
            self.failed(own, FREE_ATTEMPTS);
            if let Some(all) = all {
                self.failed(all, FREE_FROM_ALL);
            }
        };
        // Who has waited in one line is not sent away from the next: there is one of each name.
        let most = if held.is_some() { usize::MAX } else { LINE };
        let _one = self.turn_of(&trying.client, trying.known, most)?;
        // Those who stood before in the line can have been wrong for the same name.
        self.wait(own)?;
        if held.is_none() && all.as_ref().is_some_and(|all| !self.left(all).is_zero()) {
            return Ok(None);
        }
        let found = lock(&self.users).credentials(&trying.name)?;
        let stored = found.as_ref().and_then(|(_, hash)| hash.as_deref());
        if password_matches(&trying.password, stored)
            && let Some((user, _)) = found
        {
            let second = lock(&self.users).second_step(user.id)?.is_some();
            let code = trying.code.as_deref().map(str::trim);
            match code.filter(|c| !c.is_empty()) {
                None if second => return Ok(Some(Entered::NeedsCode)),
                Some(code) if second && !self.proves(user.id, code)? => {
                    failed();
                    return Err(Error::Refused(
                        "Codul nu este bun. Fiecare cod se folosește o singură dată: așteptați-l pe următorul",
                    ));
                }
                _ => {}
            }
            let mut attempts = lock(&self.attempts);
            attempts.remove(own);
            if let Some(all) = all {
                attempts.remove(all);
            }
            return Ok(Some(Entered::Whole {
                user: Box::new(user),
                second,
            }));
        }
        failed();
        Err(Error::Login)
    }
}

enum Entered {
    /// The password is right, and this user has a second step.
    NeedsCode,
    Whole {
        user: Box<Account>,
        second: bool,
    },
}

#[derive(Deserialize)]
struct NewPassword {
    password: String,
}

#[derive(Deserialize)]
struct Setup {
    code: String,
    password: String,
}

#[derive(Deserialize)]
struct Login {
    name: String,
    password: String,
    #[serde(default)]
    device: Option<String>,
    /// The code of the phone, or a spare one.
    #[serde(default)]
    code: Option<String>,
}

#[derive(Deserialize)]
struct Change {
    current: String,
    password: String,
}

#[derive(Deserialize)]
struct Nothing {}

/// `own` is the secret that the browser sent. One that is not from here gets replaced.
fn signed_in(
    auth: &Auth,
    headers: &HeaderMap,
    client: &Client,
    user: &Account,
    second: bool,
    own: Option<&Key>,
) -> Result<Response, Failure> {
    let (token, proof) = auth.start(user.id, client, second)?;
    let known = match own {
        Some(hash) if lock(&auth.users).device_exists(hash)? => Some(hash),
        _ => None,
    };
    let device = if let Some(hash) = known {
        lock(&auth.users).add_device(user.id, hash)?;
        None
    } else {
        let device = secret()?;
        lock(&auth.users).add_device(user.id, &hashed(&device))?;
        Some(device)
    };
    let set = cookie(headers, client, &token, LIFETIME.as_secs());
    let answer = json!({ "user": user, "proof": proof, "device": device });
    Ok((set, Json(answer)).into_response())
}

async fn session(
    State(auth): State<Arc<Auth>>,
    Extension(client): Extension<Client>,
    headers: HeaderMap,
    extensions: Extensions,
) -> Response {
    let work = work_of(&extensions);
    blocking(move || {
        let user = auth.user(&headers, &client)?;
        if let Some(work) = work.filter(|_| user.is_some()) {
            work.is_of_a_user();
        }
        let setup = lock(&auth.users).is_empty()?;
        // Which version it is tells a stranger which mistakes to try.
        if user.is_none() && !client.inside {
            return ok(json!({ "setup": setup, "user": user }));
        }
        let version = env!("CARGO_PKG_VERSION");
        let (commit, functions) = (env!("LIBRECONTA_COMMIT"), env!("LIBRECONTA_FUNCTIONS"));
        let built = env!("LIBRECONTA_BUILT");
        ok(json!({ "setup": setup, "user": user, "version": version, "commit": commit, "built": built, "functions": functions }))
    })
    .await
}

async fn setup(
    State(auth): State<Arc<Auth>>,
    Extension(client): Extension<Client>,
    headers: HeaderMap,
    Input(new): Input<Setup>,
) -> Response {
    blocking(move || {
        if !lock(&auth.users).is_empty()? {
            return Err(Error::Refused("Parola utilizatorului ADMIN este deja setată").into());
        }
        if !client.inside {
            return Err(Error::Refused(
                "Prima parolă se alege de pe calculatorul programului sau din rețeaua firmei, nu din internet",
            )
            .into());
        }
        if auth.setup_code() != Some(new.code.trim()) {
            return Err(Error::SetupCode.into());
        }
        let user = {
            let _one = auth.turn(&client, true)?;
            let hash = hash_password(&new.password)?;
            lock(&auth.users).create_admin(&hash)?
        };
        signed_in(&auth, &headers, &client, &user, false, None)
    })
    .await
}

async fn login(
    State(auth): State<Arc<Auth>>,
    Extension(client): Extension<Client>,
    headers: HeaderMap,
    extensions: Extensions,
    Input(login): Input<Login>,
) -> Response {
    let name: String = login.name.trim().to_uppercase().chars().take(32).collect();
    let device = login.device.as_deref().map(hashed);
    let entered = auth
        .check_password(
            name.clone(),
            login.password,
            device.as_ref(),
            login.code,
            client.clone(),
        )
        .await;
    let work = work_of(&extensions);
    blocking(move || {
        match entered {
            Ok(Entered::NeedsCode) => ok(json!({ "second": true })),
            Ok(Entered::Whole {
                user,
                second: false,
            }) if user.admin && !client.inside => {
                auth.record(&user.name, "autentificare refuzată", "din internet, fără pasul al doilea");
                Err(Error::Refused(
                    "Un Admin intră din internet numai cu pasul al doilea. Porniți-l întâi din rețeaua firmei: „Contul meu”, sus în dreapta",
                )
                .into())
            }
            Ok(Entered::Whole { user, second }) => {
                auth.end(&headers)?;
                let from = if client.from.is_loopback() {
                    String::new()
                } else {
                    client.from.to_string()
                };
                auth.record(&user.name, "autentificare", &from);
                if let Some(work) = work {
                    work.is_of_a_user();
                }
                signed_in(&auth, &headers, &client, &user, second, device.as_ref())
            }
            Err(error) => {
                if matches!(error, Error::Login) {
                    // The typed name can be a password typed in the wrong field.
                    let known = lock(&auth.users).credentials(&name)?.is_some();
                    let who = if known { name.as_str() } else { "(necunoscut)" };
                    auth.record(who, "autentificare refuzată", "");
                }
                Err(error.into())
            }
        }
    })
    .await
}

async fn logout(
    State(auth): State<Arc<Auth>>,
    Extension(client): Extension<Client>,
    headers: HeaderMap,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    blocking(move || {
        if let Some((user, _)) = auth.owner(&headers)? {
            auth.record(&user.name, "ieșire", "");
        }
        auth.end(&headers)?;
        Ok((cookie(&headers, &client, "", 0), Json(())).into_response())
    })
    .await
}

/// The own password, which needs the current one.
async fn change_password(
    State(auth): State<Arc<Auth>>,
    Extension(Identity(who)): Extension<Identity>,
    Extension(client): Extension<Client>,
    headers: HeaderMap,
    Input(change): Input<Change>,
) -> Response {
    blocking(move || {
        auth.own_password(&headers, &who, &change.current)?;
        {
            let _one = auth.turn(&client, true)?;
            let hash = hash_password(&change.password)?;
            lock(&auth.users).set_password(&who.name, who.id, &hash)?;
        }
        auth.end_others(who.id, key_of(&headers));
        ok(())
    })
    .await
}

fn known_screens(user: &Account) -> Result<(), Error> {
    match user
        .denied_screens
        .iter()
        .find(|s| !SCREENS.contains(&s.as_str()))
    {
        Some(screen) => Err(Error::Invalid(format!("Opțiunea „{screen}” nu există"))),
        None => Ok(()),
    }
}

async fn users(State(auth): State<Arc<Auth>>) -> Response {
    blocking(move || {
        let users = lock(&auth.users);
        let second = users.with_second_step()?;
        ok(json!({ "users": users.list()?, "screens": SCREENS, "second": second }))
    })
    .await
}

/// A user as the form sends it: with a `password` when one was typed.
struct Typed {
    user: Account,
    password: Option<String>,
}

impl Typed {
    fn read(mut body: Value) -> Result<Typed, Error> {
        let password = match body.as_object_mut().and_then(|o| o.remove("password")) {
            None | Some(Value::Null) => None,
            Some(Value::String(typed)) => Some(typed),
            Some(_) => return Err(Error::Refused("Parola este un text")),
        };
        let user = serde_json::from_value(body)
            .map_err(|_| Error::Refused("Datele utilizatorului nu pot fi citite"))?;
        known_screens(&user)?;
        Ok(Typed { user, password })
    }

    /// The user and the password are saved together. A password that is refused saves nothing.
    fn save(
        &self,
        auth: &Auth,
        client: &Client,
        by: &str,
        id: Option<i64>,
    ) -> Result<Account, Error> {
        let hash = match &self.password {
            None => None,
            Some(password) => {
                let _one = auth.turn(client, true)?;
                Some(hash_password(password)?)
            }
        };
        lock(&auth.users).save_whole(by, id, &self.user, hash.as_deref())
    }
}

const OWN_PASSWORD: Error =
    Error::Refused("Parola proprie se schimbă cu parola actuală, din „Schimb parola”");

async fn add_user(
    State(auth): State<Arc<Auth>>,
    Extension(Identity(who)): Extension<Identity>,
    Extension(client): Extension<Client>,
    Input(body): Input<Value>,
) -> Response {
    blocking(move || ok(Typed::read(body)?.save(&auth, &client, &who.name, None)?)).await
}

async fn update_user(
    State(auth): State<Arc<Auth>>,
    Extension(Identity(who)): Extension<Identity>,
    Extension(client): Extension<Client>,
    Path(id): Path<i64>,
    Input(body): Input<Value>,
) -> Response {
    blocking(move || {
        let typed = Typed::read(body)?;
        if typed.password.is_some() && id == who.id {
            return Err(OWN_PASSWORD.into());
        }
        let saved = typed.save(&auth, &client, &who.name, Some(id))?;
        if typed.password.is_some() {
            auth.end_others(id, None);
        }
        ok(saved)
    })
    .await
}

async fn delete_user(
    State(auth): State<Arc<Auth>>,
    Extension(Identity(who)): Extension<Identity>,
    Path(id): Path<i64>,
) -> Response {
    blocking(move || {
        if id == who.id {
            return Err(Error::Refused("Nu vă puteți șterge propriul utilizator").into());
        }
        lock(&auth.users).delete(&who.name, id)?;
        auth.end_others(id, None);
        ok(())
    })
    .await
}

/// An Admin sets the password of another user without knowing the old one.
async fn reset_password(
    State(auth): State<Arc<Auth>>,
    Extension(Identity(who)): Extension<Identity>,
    Extension(client): Extension<Client>,
    Path(id): Path<i64>,
    Input(new): Input<NewPassword>,
) -> Response {
    blocking(move || {
        if id == who.id {
            return Err(OWN_PASSWORD.into());
        }
        {
            let _one = auth.turn(&client, true)?;
            let hash = hash_password(&new.password)?;
            lock(&auth.users).set_password(&who.name, id, &hash)?;
        }
        auth.end_others(id, None);
        ok(())
    })
    .await
}

async fn access_log(State(auth): State<Arc<Auth>>, Query(filter): Query<LogFilter>) -> Response {
    blocking(move || ok(lock(&auth.users).access_log(&filter, 1000)?)).await
}

pub(super) fn routes(auth: Arc<Auth>) -> Router<Shared> {
    Router::new()
        .route("/api/session", get(session))
        .route("/api/setup", post(setup))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/password", put(change_password))
        .route("/api/users", get(users).post(add_user))
        .route("/api/users/{id}", put(update_user).delete(delete_user))
        .route("/api/users/{id}/password", put(reset_password))
        .route("/api/access-log", get(access_log))
        .with_state(auth)
}

#[derive(Clone)]
pub(super) struct Gate {
    pub auth: Arc<Auth>,
    pub companies: Shared,
}

/// One thing that a request needs: a right, through one of these menu options.
#[derive(Debug)]
struct Need {
    screens: Vec<&'static str>,
    operation: Operation,
}

fn need(screens: &[&'static str], operation: Operation) -> Need {
    Need {
        screens: screens.to_vec(),
        operation,
    }
}

fn admin() -> Vec<Need> {
    vec![need(&[], Operation::Admin)]
}

/// Any user of the company.
fn member() -> Vec<Need> {
    Vec::new()
}

/// What a request says, as far as the rights depend on it.
pub(super) struct Asked {
    pub method: Method,
    /// The first path segment of a company route. It is taken by position, because a later
    /// parameter may have the same name, as in `/asset-classes/{code}`.
    pub company: String,
    pub params: HashMap<String, String>,
    pub query: HashMap<String, String>,
    pub body: Option<Value>,
}

impl Asked {
    pub fn id(&self, name: &str) -> Option<i64> {
        self.params.get(name)?.parse().ok()
    }

    pub fn body_text(&self, key: &str) -> Option<&str> {
        self.body.as_ref()?.get(key)?.as_str()
    }

    fn by_method(&self) -> Operation {
        match self.method {
            Method::POST => Operation::Add,
            Method::PUT => Operation::Modify,
            Method::DELETE => Operation::Delete,
            _ => Operation::Read,
        }
    }
}

/// The screen of a document: those in a foreign currency have their own.
fn document_screen(ledger: &Ledger, id: i64) -> Result<&'static str, Error> {
    let direction = ledger.document(id)?.header.direction;
    Ok(match (ledger.currency_of(id)?, direction) {
        (None, _) => direction_screen(direction),
        (Some(_), Direction::In) => "purchasesFx",
        (Some(_), Direction::Out) => "salesFx",
    })
}

const fn direction_screen(direction: Direction) -> &'static str {
    match direction {
        Direction::In => "purchases",
        Direction::Out => "sales",
    }
}

fn direction_named(name: Option<&str>) -> Option<&'static str> {
    match name? {
        "in" => Some("purchases"),
        "out" => Some("sales"),
        _ => None,
    }
}

fn fx_screen(direction: Option<&str>) -> Option<&'static str> {
    match direction? {
        "in" => Some("purchasesFx"),
        "out" => Some("salesFx"),
        _ => None,
    }
}

fn stock_screen(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "opening" => "openingStock",
        "transfer" => "transfers",
        "consumption" => "consumption",
        "production" => "production",
        "count" => "stocktaking",
        "use" | "scrap" => "objectUse",
        "disassembly" => "disassembly",
        "special" => "specialOperations",
        "adjustment" => "adjustments",
        "price" => "priceChanges",
        _ => return None,
    })
}

/// Each operation, once through "Import date" and once through the screen of the data.
fn import_needs(kind: ImportKind, operations: &[Operation]) -> Vec<Need> {
    let targets: &[&[&str]] = match kind {
        ImportKind::Suppliers => &[&["suppliers"]],
        ImportKind::Customers => &[&["customers"]],
        ImportKind::Items => &[&["items"]],
        // A file of invoices can hold purchases and sales.
        ImportKind::Invoices => &[&["purchases"], &["sales"]],
        ImportKind::Receipts | ImportKind::Payments => &[&["cash", "bank"]],
        ImportKind::Orders => &[&["orders"]],
        ImportKind::Entries => &[&["entries"]],
    };
    let mut needs = Vec::new();
    for &operation in operations {
        needs.push(need(&["importData"], operation));
        for screens in targets {
            needs.push(Need {
                screens: screens.to_vec(),
                operation,
            });
        }
    }
    needs
}

/// What a route of one company needs. `None` when the request does not say enough to
/// decide, which only an Admin may then send.
fn company_needs(route: &str, asked: &Asked, ledger: &Ledger) -> Result<Option<Vec<Need>>, Error> {
    use Operation::{Admin, Devalidate, Pay, Read, Validate};
    let accounts = ledger.auto_accounts()?;
    let treasury_screen = |account: &Symbol| {
        let under = |own: &str| !own.is_empty() && account.belongs_to(own);
        if under(&accounts.cash_currency) {
            "cashFx"
        } else if under(&accounts.bank_currency) {
            "bankFx"
        } else if account.belongs_to("542")
            && matches!(ledger.keeps_money_currency(account), Ok(true))
        {
            "advancesFx"
        } else {
            accounts.register_of(account)
        }
    };
    let op = asked.by_method();
    let read = asked.method == Method::GET;
    let one = |screen: &'static str, operation| Some(vec![need(&[screen], operation)]);
    let any = |screens: &[&'static str], operation| Some(vec![need(screens, operation)]);
    // The screen of a record, and that of the direction in the body, when there is one.
    let document = |operation| -> Result<Option<Vec<Need>>, Error> {
        let Some(id) = asked.id("id") else {
            return Ok(None);
        };
        Ok(one(document_screen(ledger, id)?, operation))
    };
    // A payroll books the statement of the other persons of its month with it, and its note and
    // declaration 112 show them.
    let payroll_note = |operation| -> Result<Option<Vec<Need>>, Error> {
        let Some(id) = asked.id("id") else {
            return Ok(None);
        };
        let mut needs = vec![need(&["payroll"], operation)];
        if ledger.income_of_month(ledger.payroll(id)?.month)?.is_some() {
            needs.push(need(&["incomes"], operation));
        }
        Ok(Some(needs))
    };
    let stock_document = |operation| -> Result<Option<Vec<Need>>, Error> {
        let Some(id) = asked.id("id") else {
            return Ok(None);
        };
        let (found, _) = ledger.stock_document(id)?;
        let kind = serde_json::to_value(found.header.kind).ok();
        let screen = kind.as_ref().and_then(Value::as_str).and_then(stock_screen);
        Ok(screen.map(|screen| vec![need(&[screen], operation)]))
    };
    let master = |screen: &'static str, readers: &[&'static str]| {
        if read {
            any(readers, Read)
        } else {
            one(screen, op)
        }
    };
    let nomenclature = |screen: &'static str| {
        if read {
            Some(member())
        } else {
            one(screen, op)
        }
    };
    Ok(match route {
        // Who changed what, with the earlier values.
        "/history/{what}/{id}" => Some(admin()),
        "/documents/{id}/duplicate" => document(Operation::Add)?,
        "/stock-documents/{id}/duplicate" => stock_document(Operation::Add)?,
        // The jump needs the screen that it goes to.
        "/document-source/{id}" => document(Read)?,
        "/entry-source/{id}" => {
            let Some(id) = asked.id("id") else {
                return Ok(None);
            };
            one(ledger.entry_source(id)?.screen, Read)
        }
        "/per-diem/{id}/travel" => one("perDiem", Read),
        "/fiscal-changes" | "/fiscal-changes/{id}" => any(&["settings", "companyInfo"], op),
        "/fiscal-changes/{id}/d700" | "/fiscal-changes/{id}/d700/form" => {
            any(&["settings", "companyInfo"], Read)
        }
        "/attachments/{what}/{id}" | "/attachments/{what}/{id}/{file}" => {
            let Some(id) = asked.id("id") else {
                return Ok(None);
            };
            // Adding a file changes the record; taking one away deletes.
            let operation = match asked.method {
                Method::POST => Operation::Modify,
                Method::DELETE => Operation::Delete,
                _ => Read,
            };
            let what = asked.params.get("what").map(String::as_str);
            match what {
                Some("document") => Some(vec![need(&[document_screen(ledger, id)?], operation)]),
                Some("stock") => stock_document(operation)?,
                Some("partner") => ledger
                    .partner_screen(id)?
                    .map(|screen| vec![need(&[screen], operation)]),
                Some("item") => one("items", operation),
                Some("entry") => one("entries", operation),
                Some("employee") => one("employees", operation),
                Some("asset") => one("assets", operation),
                Some("contract") => one("contracts", operation),
                Some("order") => one("orders", operation),
                Some("sick" | "leave") => any(&["employees", "payroll"], operation),
                _ => None,
            }
        }
        "/documents/{id}/print-account" => document(Operation::Modify)?,
        "/print-settings" | "/print-forms" => {
            if read {
                Some(member())
            } else {
                any(&["settings", "companyInfo"], op)
            }
        }
        "/state" | "/units" | "/line-amounts" | "/item-price" | "/barcode"
        | "/next-code/{list}" => read.then(member),
        "/settings" => any(&["settings", "companyInfo"], op),
        "/company-options" => {
            if read {
                Some(member())
            } else {
                any(&["settings", "companyInfo"], op)
            }
        }
        "/auto-accounts" => one("autoAccounts", op),
        "/reminders" | "/reminders/{id}" => one("reminders", op),
        "/alerts" => Some(member()),
        "/alerts/{id}/done" => one("reminders", Operation::Modify),
        "/alert-settings" => one("reminders", op),
        "/branches" | "/branches/{id}" => {
            if read {
                any(&["branches", "employees", "payroll"], Read)
            } else {
                one("branches", op)
            }
        }
        "/employee-branches" => one("employees", Read),
        "/employees/{id}/branch" => one("employees", Operation::Modify),
        "/opening/partner-balances" => one("opening", Operation::Modify),
        "/opening/take-over" => Some(vec![
            need(&["opening"], Operation::Add),
            need(&["opening"], Validate),
        ]),
        "/number-ranges" | "/number-ranges/{id}" | "/number-ranges/generate" | "/number-kinds" => {
            one("numbering", op)
        }
        "/imports" if read => one("importData", Read),
        "/imports/columns" => one("importData", Read),
        // An import needs the screen of what it brings, besides its own.
        "/imports" | "/imports/preview" => {
            let kind = asked
                .query
                .get("kind")
                .and_then(|k| ImportKind::from_code(k));
            let Some(kind) = kind else {
                return Ok(None);
            };
            let mut operations = vec![Read];
            if route == "/imports" {
                let options = asked.query.get("options").map(String::as_str);
                let updates = options.is_some_and(|text| {
                    serde_json::from_str::<ImportOptions>(text).is_ok_and(|o| o.update_existing)
                });
                operations = vec![Operation::Add];
                if updates {
                    operations.push(Operation::Modify);
                }
                if matches!(kind, ImportKind::Receipts | ImportKind::Payments) {
                    operations.push(Pay);
                }
            }
            Some(import_needs(kind, &operations))
        }
        "/imports/{id}" | "/imports/{id}/validation" => {
            let Some(id) = asked.id("id") else {
                return Ok(None);
            };
            let kind = ledger.import_kind(id)?;
            let mut operations = match asked.method {
                Method::DELETE => vec![Operation::Delete, Operation::Modify],
                _ => vec![Validate],
            };
            if asked.method == Method::DELETE
                && matches!(kind, ImportKind::Receipts | ImportKind::Payments)
            {
                operations.push(Pay);
            }
            Some(import_needs(kind, &operations))
        }
        // One document from its own screen: the file that printing gives.
        "/exports/{kind}" if asked.query.contains_key("id") => {
            let id = asked.query.get("id").and_then(|id| id.parse().ok());
            match (asked.params.get("kind").map(String::as_str), id) {
                (Some("invoices"), Some(id)) => one(document_screen(ledger, id)?, Read),
                (Some("orders"), Some(_)) => one("orders", Read),
                _ => None,
            }
        }
        "/exports/{kind}" => {
            let kind = asked
                .params
                .get("kind")
                .and_then(|k| ImportKind::from_code(k));
            kind.map(|kind| import_needs(kind, &[Read]))
        }
        "/items/{id}/extras" => {
            if read {
                any(&["items", "sales"], Read)
            } else {
                one("items", op)
            }
        }
        "/items/{id}/offer" => one("sales", Read),
        "/items/{id}/price-panel" => {
            if read {
                any(&["items", "purchases"], Read)
            } else {
                one("items", Operation::Modify)
            }
        }
        "/items/vat" => one("items", Operation::Modify),
        "/accounts" | "/accounts/{symbol}" => nomenclature("accounts"),
        // The refresh of the chart adds, renames and removes accounts.
        "/accounts/chart" => Some(vec![
            need(&["accounts"], Operation::Add),
            need(&["accounts"], Operation::Modify),
            need(&["accounts"], Operation::Delete),
        ]),
        "/opening" => one("opening", op),
        "/opening/validation" => {
            let operation = if asked.method == Method::DELETE {
                Devalidate
            } else {
                Validate
            };
            one("opening", operation)
        }
        "/opening/entries" | "/opening/turnover-entries" => one("opening", Read),
        "/entries" | "/entries/{id}" | "/compounds" => one("entries", op),
        "/entries/{id}/currency" => one("entries", Operation::Modify),
        "/entry-marks" => one("entries", Read),
        // Only which records changed, not what is in them.
        "/changes" => Some(vec![need(
            &[
                "entries",
                "purchases",
                "sales",
                "items",
                "suppliers",
                "customers",
            ],
            Read,
        )]),
        "/opening-currencies" => one("opening", Read),
        "/opening-currency" => one("opening", op),
        "/trial-balance" | "/book-currencies" => one("balance", Read),
        "/account-sheet" | "/currency-sheet" => one("sheet", Read),
        "/account-note" => Some(vec![need(&["entries", "cash", "bank", "advances"], Read)]),
        "/journal" => one("journal", Read),
        "/general-ledger" => one("ledger", Read),
        "/inventory" => one("inventory", op),
        "/closing/{step}" => {
            let step = asked.params.get("step").map(String::as_str);
            match asked.method {
                Method::GET => one("closing", Read),
                Method::POST => one("closing", Validate),
                // Only an Admin opens a closed month again.
                Method::DELETE if step == Some("month") => {
                    Some(vec![need(&["closing"], Devalidate), need(&[], Admin)])
                }
                Method::DELETE => one("closing", Devalidate),
                _ => None,
            }
        }
        "/closing/discharge/calculation" | "/closing-turnover" | "/closed-month" => {
            one("closing", Read)
        }

        "/documents" => {
            let named = if read {
                asked.query.get("direction").map(String::as_str)
            } else {
                asked.body_text("direction")
            };
            direction_named(named).map(|screen| vec![need(&[screen], op)])
        }
        "/documents/validation" => {
            let ids = asked.body.as_ref().and_then(|b| b.get("ids")?.as_array());
            let Some(ids) = ids else {
                return Ok(None);
            };
            let mut needs = Vec::new();
            for id in ids {
                let Some(id) = id.as_i64() else {
                    return Ok(None);
                };
                needs.push(need(&[document_screen(ledger, id)?], Validate));
            }
            needs.push(need(
                &["purchases", "sales", "purchasesFx", "salesFx"],
                Validate,
            ));
            Some(needs)
        }
        "/documents/{id}" => {
            let mut needs = document(op)?;
            if let Some(needs) = needs.as_mut().filter(|_| asked.method == Method::PUT) {
                match direction_named(asked.body_text("direction")) {
                    Some(screen) => needs.push(need(&[screen], op)),
                    None => return Ok(None),
                }
            }
            needs
        }
        "/documents/{id}/lines" | "/documents/{id}/lines/{line}" => document(op)?,
        "/documents/{id}/devalidation" => {
            // Anything but a plain "no" counts as a request to delete the payments.
            let keeps = asked.body.as_ref().is_some_and(|body| {
                body.as_object().is_some_and(|fields| {
                    fields
                        .get("delete_payments")
                        .is_none_or(|v| v.as_bool() == Some(false))
                })
            });
            let mut needs = document(Devalidate)?;
            if let Some(needs) = needs.as_mut()
                && !keeps
            {
                let screens = needs[0].screens.clone();
                for operation in [Operation::Delete, Pay] {
                    needs.push(Need {
                        screens: screens.clone(),
                        operation,
                    });
                }
            }
            needs
        }
        "/documents/{id}/entries" => document(Read)?,
        "/documents/{id}/storno" => document(Operation::Add)?,
        "/documents/{id}/payment" => document(if read { Read } else { Pay })?,
        "/documents/{id}/settlement" => document(Pay)?,
        "/open-documents" => direction_named(asked.query.get("direction").map(String::as_str))
            .map(|screen| vec![need(&[screen, "cash", "bank", "advances"], Read)]),
        "/treasury" | "/print/expense-report" => {
            let account = asked.query.get("account").and_then(|a| a.parse().ok());
            account.map(|a: Symbol| vec![need(&[treasury_screen(&a)], Read)])
        }
        "/treasury/lines" => {
            let account = asked.body_text("account").and_then(|a| a.parse().ok());
            account.map(|a: Symbol| {
                let screen = treasury_screen(&a);
                vec![need(&[screen], Operation::Add), need(&[screen], Pay)]
            })
        }
        "/treasury/day/delete" | "/treasury/day/move" => {
            let account = asked.body_text("account").and_then(|a| a.parse().ok());
            let operation = if route.ends_with("delete") {
                Operation::Delete
            } else {
                Operation::Modify
            };
            account.map(|a: Symbol| vec![need(&[treasury_screen(&a)], operation)])
        }
        "/treasury/lines/{id}" => {
            let Some(id) = asked.id("id") else {
                return Ok(None);
            };
            let entry = ledger.entry(id)?;
            let screens: Vec<&'static str> = [&entry.debit, &entry.credit]
                .into_iter()
                .filter(|a| a.as_str().starts_with('5'))
                .map(treasury_screen)
                .collect();
            let screens = if screens.is_empty() {
                TREASURY.to_vec()
            } else {
                screens
            };
            if read {
                return Ok(Some(vec![need(&screens, Read)]));
            }
            let first = if asked.method == Method::PUT {
                Operation::Modify
            } else {
                Operation::Delete
            };
            let mut needs = vec![need(&screens, first), need(&screens, Pay)];
            // A changed line can go to another register, which must be open to the user too.
            let account = asked.body_text("account").and_then(|a| a.parse().ok());
            if let Some(account) = account {
                needs.push(need(&[treasury_screen(&account)], Pay));
            }
            Some(needs)
        }
        "/vat-journal/{direction}" | "/vat-return" => one("vat", Read),
        "/statements/{direction}" => match asked.params.get("direction").map(String::as_str) {
            Some("in") => one("supplierStatement", Read),
            Some("out") => one("customerStatement", Read),
            _ => None,
        },

        "/suppliers" | "/suppliers/{id}" => master("suppliers", SUPPLIER_USERS),
        "/customers" | "/customers/{id}" => master("customers", CUSTOMER_USERS),
        // Agents carry identity card data, so only the screens that use them read them.
        "/agents" | "/agents/{id}" => master("agents", AGENT_USERS),
        "/warehouses" | "/warehouses/{id}" => nomenclature("warehouses"),
        "/items" | "/items/{id}" => nomenclature("items"),
        // The API calls the part of the address by what it is: a code.
        "/item-types" | "/item-types/{id}" | "/item-types/{code}" => nomenclature("itemTypes"),
        route if route.starts_with("/groups/") => nomenclature("groups"),

        "/stock-documents" => {
            let kind = if read {
                asked.query.get("kind").map(String::as_str)
            } else {
                asked.body_text("kind")
            };
            kind.and_then(stock_screen)
                .map(|screen| vec![need(&[screen], op)])
        }
        "/stock-documents/{id}" => {
            let mut needs = stock_document(op)?;
            if let Some(needs) = needs.as_mut().filter(|_| asked.method == Method::PUT) {
                match asked.body_text("kind").and_then(stock_screen) {
                    Some(screen) => needs.push(need(&[screen], op)),
                    None => return Ok(None),
                }
            }
            needs
        }
        "/stock-documents/{id}/lines" | "/stock-documents/{id}/lines/{line}" => stock_document(op)?,
        "/stock-documents/{id}/validation" => stock_document(Validate)?,
        "/stock-documents/{id}/devalidation" => stock_document(Devalidate)?,
        "/stock-documents/{id}/entries" => stock_document(Read)?,
        "/stock-documents/{id}/fill" => stock_document(Operation::Modify)?,
        "/stock-adjustments" => one("adjustments", op),
        "/items/{id}/recipe" => {
            if read {
                any(&["items", "production"], Read)
            } else {
                one("items", op)
            }
        }
        "/stock/current" => any(GOODS_USERS, Read),
        "/stock/status" => one("stockStatus", Read),
        "/stock/card" => one("itemCard", Read),
        "/stock/management" => one("management", Read),
        "/stock/reports/{report}" => match asked.params.get("report").map(String::as_str) {
            Some("purchases") => one("purchasesReport", Read),
            Some("sales") => one("salesReport", Read),
            Some("consumption") => one("consumptionReport", Read),
            Some("objects") => one("objectsReport", Read),
            Some("production") => one("productionReport", Read),
            _ => None,
        },

        "/bonuses" | "/bonuses/{id}" => {
            master("payrollSetup", &["payrollSetup", "employees", "payroll"])
        }
        "/leaves" | "/leaves/{id}" | "/retentions" | "/retentions/{id}" => {
            any(&["employees", "payroll"], op)
        }
        // The register of employees shows their data by its nature.
        "/employees" => master("employees", &["employees", "payroll", "reges"]),
        "/employee-names" => any(
            &[
                "employees",
                "payroll",
                "perDiem",
                "workNorms",
                "incomes",
                "objectUse",
                "consumption",
                "purchases",
            ],
            Read,
        ),
        "/sick-codes" => any(&["employees", "payroll"], Read),
        "/sick-leaves" | "/sick-leaves/{id}" | "/sick-leaves/{id}/base" => {
            any(&["employees", "payroll"], op)
        }
        "/employees/{id}" => one("employees", op),
        // The months show what was paid.
        "/employees/{id}/months" => {
            Some(vec![need(&["employees"], Read), need(&["payroll"], Read)])
        }
        "/leave-status" => one("employees", Read),
        "/payroll-simulation" => any(&["employees", "payroll"], Read),
        "/payroll-settings" => {
            if read {
                any(&["payrollSetup", "employees", "payroll"], Read)
            } else {
                any(&["payrollSetup", "payroll"], op)
            }
        }
        "/minimum-wages" | "/holidays" => {
            master("payrollSetup", &["payrollSetup", "employees", "payroll"])
        }
        "/minimum-wages/{month}" | "/holidays/{date}" => one("payrollSetup", op),
        "/payrolls" | "/payrolls/{id}" => one("payroll", op),
        "/payrolls/{id}/sick" | "/payrolls/{id}/tickets" => one("payroll", Read),
        // The sheet stands beside the pay: to change it is to change the payroll.
        "/payrolls/{id}/timesheet" if read => one("payroll", Read),
        "/payrolls/{id}/timesheet"
        | "/payrolls/{id}/timesheet/{row}"
        | "/payrolls/{id}/timesheet-refresh" => one("payroll", Operation::Modify),
        "/payrolls/{id}/lines/{employee}/item-value" => one("payroll", Read),
        "/payrolls/{id}/refresh" | "/payrolls/{id}/lines/{employee}" => {
            one("payroll", Operation::Modify)
        }
        "/payrolls/{id}/validation" => payroll_note(Validate)?,
        "/payrolls/{id}/devalidation" => payroll_note(Devalidate)?,
        "/payrolls/{id}/card" => one("payroll", Pay),
        "/awards" | "/awards/{id}" => one("payroll", op),
        "/award-kinds" | "/award-kinds/{id}" => {
            master("payrollSetup", &["payrollSetup", "payroll"])
        }
        "/work-points" | "/work-points/{id}" => {
            master("employees", &["employees", "payroll", "reges"])
        }
        "/employees/{id}/detail" => one("employees", op),
        "/employees/{id}/document" => any(&["employees", "reges"], Read),
        "/employees/{id}/history" | "/seniority" => one("employees", Read),
        "/salary-history/{id}" | "/templates" | "/templates/{key}" => one("employees", op),
        "/salary-raise" => one("employees", Operation::Modify),
        "/employees/import" => one("employees", Operation::Add),
        "/occupations" => read.then(member),
        "/income-records" | "/income-records/{id}" => one("incomes", op),
        "/income-register" => one("incomes", Read),
        "/income-payrolls" | "/income-payrolls/{id}" => one("incomes", op),
        "/income-payrolls/{id}/refresh" => one("incomes", Operation::Modify),
        "/income-payrolls/{id}/validation" => one("incomes", Validate),
        "/income-payrolls/{id}/devalidation" => one("incomes", Devalidate),
        "/income-payrolls/{id}/entries" => one("incomes", Read),
        "/income-payrolls/{id}/payment" => one("incomes", if read { Read } else { Pay }),
        "/income-accounts/{kind}" => one("incomes", op),
        "/d205/refresh" => one("declarations", Operation::Modify),
        "/d205/xml" | "/d101/xml" | "/d710/xml" | "/d205/form" | "/d101/form" | "/d710/form" => {
            one("declarations", Read)
        }
        "/d101/formula" | "/d101/payer" => one("declarations", op),
        "/d101/formulas/reset" => one("declarations", Operation::Modify),
        "/d205" | "/d205/{id}" | "/d101" | "/treasury-accounts" | "/payment-orders" => {
            one("declarations", op)
        }
        // This file orders the bank to pay.
        "/payment-orders/xml" => one("declarations", Pay),
        "/reges" | "/reges/operations/{id}" | "/reges/records/{employee}" => one("reges", op),
        "/reges/file" | "/reges/send" | "/reges/messages" | "/reges/suspensions" => {
            one("reges", Operation::Modify)
        }

        "/counties" | "/localities" | "/nationalities" | "/reges/lists" => read.then(member),
        "/employees/{id}/setup" | "/employees/{id}/bonuses" => one("employees", op),
        "/employee-bonuses" => any(&["employees", "payroll"], Read),
        "/employees/{id}/evolution" => any(&["employees", "reges"], Read),
        "/bonus-types" => any(&["payrollSetup", "employees", "payroll"], Read),
        "/bonus-rules" => master("payrollSetup", &["payrollSetup", "employees", "payroll"]),
        "/hour-kinds" | "/hour-kinds/{id}" => master("payrollSetup", &["payrollSetup", "payroll"]),
        "/average-wages" | "/sick-percents" => {
            master("payrollSetup", &["payrollSetup", "employees", "payroll"])
        }
        // The signers of the printed documents are typed on the payroll.
        "/payroll-options" => {
            if read {
                any(&["payrollSetup", "employees", "payroll"], Read)
            } else {
                any(&["payrollSetup", "payroll"], op)
            }
        }
        "/deduction-table" => any(&["payrollSetup", "payroll"], Read),
        // The base of a sick leave is the pay of the months before.
        "/sick-base" | "/sick-table" => one("payroll", Read),
        "/leave-days" => any(&["employees", "payroll"], Read),
        "/leaves/{id}/document" => any(&["employees", "payroll"], Read),
        "/tax-redirects" => any(&["employees", "payroll"], op),
        "/payrolls/{id}/lines/{employee}/hours"
        | "/payrolls/{id}/lines/{employee}/awards"
        | "/payrolls/{id}/lines/{employee}/tickets" => {
            one("payroll", if read { Read } else { Operation::Modify })
        }
        "/payrolls/{id}/ticket-copy" => one("payroll", Operation::Modify),
        "/payrolls/{id}/parts" | "/payrolls/{id}/lines/{employee}/mail" => one("payroll", Read),
        "/reges/connection" | "/reges/log" | "/reges/operations/{id}/document" => one("reges", op),
        "/reges/import" => Some(vec![
            need(&["reges"], Operation::Modify),
            need(&["employees"], Operation::Modify),
            need(&["employees"], Operation::Add),
        ]),
        "/reges/push" | "/reges/messages/all" => one("reges", Operation::Modify),

        "/payrolls/{id}/entries" | "/payrolls/{id}/d112" => payroll_note(Read)?,
        "/payrolls/{id}/payment" => one("payroll", if read { Read } else { Pay }),

        "/documents/{id}/excise"
        | "/documents/{id}/associated"
        | "/documents/{id}/associated/{at}" => document(op)?,
        "/distributed-costs" => any(&["purchases", "purchasesFx"], Read),
        "/assets/import" | "/assets/import-xls" => one("assets", Operation::Add),
        "/assets/{id}/events/{event}/validation" => {
            let wanted = if op == Operation::Delete {
                Operation::Devalidate
            } else {
                Operation::Validate
            };
            one("assets", wanted)
        }
        "/assets"
        | "/asset-number"
        | "/assets/{id}"
        | "/assets/{id}/events"
        | "/assets/{id}/events/{event}"
        | "/assets/{id}/events/{event}/entries"
        | "/assets/{id}/plan"
        | "/depreciation-plan"
        | "/asset-register"
        | "/asset-purchases"
        | "/asset-classes"
        | "/asset-classes/{code}" => one("assets", op),

        "/tax" | "/tax/regime" | "/tax/settings" | "/tax/input" | "/d100" => one("closing", op),
        "/tax/extras" | "/tax/bonus" | "/tax/register" | "/tax/yearly" | "/tax/yearly/xml"
        | "/d107" | "/d177" | "/vat-adjustments" | "/tax/nondeductible" => one("closing", op),
        "/tax/yearly/refresh" | "/d100/refresh" => one("closing", Operation::Modify),
        "/d107/xml"
        | "/d177/xml"
        | "/d107/form"
        | "/d177/form"
        | "/tax/yearly/form"
        | "/tax/yearly/form-700" => one("closing", Read),
        "/payment-orders/chosen" => match asked.body_text("source") {
            Some("100") => one("closing", Read),
            Some("112") => one("payroll", Read),
            _ => one("declarations", Read),
        },
        // The orders of a declaration belong to the screen that makes them.
        "/tax-orders" => {
            let source = match asked.method {
                Method::GET => asked.query.get("source").map(String::as_str),
                _ => asked.body_text("source"),
            };
            one(orders_screen(source), op)
        }
        "/tax-orders/removal" => one(orders_screen(asked.body_text("source")), Operation::Delete),
        "/payrolls/{id}/d112-screen" => match asked.method {
            // Writing over the declaration and giving it up are changes of it.
            Method::GET => payroll_note(Read)?,
            _ => payroll_note(Operation::Modify)?,
        },
        "/payrolls/{id}/lines/{employee}/override" => {
            one("payroll", if read { Read } else { Operation::Modify })
        }
        "/mobility-clause" => one("payrollSetup", op),
        "/employee-activities" => any(&["employees", "payroll"], Read),
        "/payrolls/{id}/mails" => one("payroll", Read),
        "/leaves/{id}/declaration" => any(&["employees", "payroll"], Read),
        "/d300/{month}/information" => one("vat", Read),
        "/activity-journal" => one("journal", Read),
        // The journal and the registers show the project of an entry.
        "/entry-projects" => any(
            &[
                "journal",
                "cash",
                "bank",
                "advances",
                "cashFx",
                "bankFx",
                "advancesFx",
            ],
            Read,
        ),
        "/entry-activities" => one("entries", Read),
        "/entries/{id}/activity" => one("entries", Operation::Modify),
        "/saft/basis" => one("saft", op),
        "/rates/bnr" => one("rates", Operation::Add),

        "/declarant" => any(
            &[
                "vat",
                "payroll",
                "efactura",
                "etransport",
                "intrastat",
                "closing",
            ],
            op,
        ),
        "/declarations/{form}/{period}" => match asked.params.get("form").map(String::as_str) {
            Some("112") => one("payroll", op),
            Some("statements") => one("statements", op),
            Some("saft") => one("saft", op),
            Some(form) if form.starts_with("intrastat") => one("intrastat", op),
            _ => one("vat", op),
        },
        "/fiscal-codes" => read.then(member),
        // A filled form shows what its declaration holds, salaries too, so it opens only for who
        // may make it.
        "/form-open/{kind}/{period}" => match asked.params.get("kind").map(String::as_str) {
            Some("D112") => one("payroll", Read),
            Some("D300" | "D301" | "D390" | "D394" | "D398") => one("vat", Read),
            Some("D101" | "D205" | "D710") => one("declarations", Read),
            Some("D100" | "D107" | "D177" | "D392") => one("closing", Read),
            Some("D700") => any(&["closing", "settings", "companyInfo"], Read),
            Some("S1002" | "S1003" | "S1005") => one("statements", Read),
            _ => return Ok(None),
        },
        // The user already has the file that these look at.
        "/declaration-check" | "/declaration-sign" => any(
            &[
                "vat",
                "payroll",
                "declarations",
                "closing",
                "saft",
                "statements",
            ],
            Read,
        ),
        // Which of them a user sees follows from the screens that make them (see `filings`).
        "/filings"
        | "/filings/scan"
        | "/filings/certificates"
        | "/filings/messages"
        | "/filings/messages/{message}"
        | "/filings/{id}/receipt"
        | "/filings/{id}/file/{what}"
        | "/filings/{id}/show" => one("filings", Read),
        "/filings/{id}"
        | "/filings/{id}/check"
        | "/filings/{id}/sign"
        | "/filings/{id}/window"
        | "/filings/{id}/send"
        | "/filings/{id}/state" => one("filings", Operation::Modify),
        "/payrolls/{id}/declaration/xml" | "/payrolls/{id}/declaration/form" => payroll_note(Read)?,
        "/d300/{month}/saved" => one("vat", op),
        "/d300/{month}/form" | "/d301/{month}/form" | "/d390/{month}/form"
        | "/d394/{month}/form" | "/d398/{month}/form" => one("vat", Read),
        "/d300/{month}" | "/d300/{month}/xml" | "/d394/{month}" | "/d394/{month}/xml"
        | "/d390/{month}" | "/d390/{month}/xml" | "/d301/{month}" | "/d301/{month}/xml"
        | "/d398/{month}" | "/d398/{month}/xml" | "/vat-offers" => one("vat", Read),
        // A kept invoice is a purchase or a sale, and needs the rights of that screen.
        "/efactura/received/{id}/import" | "/efactura/received/{id}/link" => {
            let Some(id) = asked.id("id") else {
                return Ok(None);
            };
            let (screen, operation) = match ledger.efactura_direction(id)? {
                Direction::In => ("purchases", Operation::Add),
                Direction::Out => ("sales", Operation::Add),
            };
            let operation = if route.ends_with("/link") {
                Operation::Modify
            } else {
                operation
            };
            Some(vec![
                need(&["efactura"], Operation::Modify),
                need(&[screen], operation),
            ])
        }
        "/efactura/received/accept" => Some(vec![
            need(&["efactura"], Operation::Modify),
            need(&["purchases"], Operation::Add),
        ]),
        "/efactura/issued/accept" => Some(vec![
            need(&["efactura"], Operation::Modify),
            need(&["sales"], Operation::Add),
        ]),
        // These call ANAF, also the two that only look like reading.
        "/efactura/refresh"
        | "/efactura/send"
        | "/efactura/received/{id}/message"
        | "/efactura/received/{id}/pdf"
        | "/efactura/documents/{id}/pdf"
        | "/efactura/documents/{id}/folder"
        | "/efactura/received/{id}/folder" => one("efactura", Operation::Modify),
        route if route.starts_with("/efactura/") => one("efactura", op),
        "/spv/status" => any(&["efactura", "etransport"], Read),
        "/places" | "/places/{id}" => any(&["efactura", "etransport"], op),
        "/partner-verification/{kind}/{id}" => match asked.params.get("kind").map(String::as_str) {
            Some("suppliers") => one("suppliers", Operation::Modify),
            Some("customers") => one("customers", Operation::Modify),
            _ => None,
        },
        // The kept checks are read as the partners; a run of checks changes them.
        "/partner-checks/{kind}" => {
            let operation = if read { Read } else { Operation::Modify };
            match asked.params.get("kind").map(String::as_str) {
                Some("suppliers") => one("suppliers", operation),
                Some("customers") => one("customers", operation),
                _ => None,
            }
        }
        "/partner-lookup" => any(&["suppliers", "customers"], Operation::Add),
        // Anybody of the company sees whether it is on, only an Admin turns it on.
        "/vies" => {
            if read {
                Some(member())
            } else {
                Some(admin())
            }
        }
        // Asked on the VAT screens and by "Verificare" of a partner.
        "/vies/check" => any(&["vat", "suppliers", "customers"], Operation::Modify),
        "/partner-warning" => any(&["purchases", "purchasesFx"], Read),
        "/rates/source" => {
            if read {
                Some(member())
            } else {
                Some(admin())
            }
        }
        // Only an Admin sets a connection; anybody of the company sees which are on.
        "/online/services" => Some(member()),
        "/online/services/{service}" => Some(admin()),
        // The quantities of the shop are replaced.
        "/online/stock" => one("stockStatus", Operation::Modify),
        "/online/orders" => Some(vec![
            need(&["importData"], Operation::Add),
            need(&["sales"], Operation::Add),
        ]),
        "/online/statement" => {
            let account = asked.body_text("account").and_then(|a| a.parse().ok());
            account.map(|a: Symbol| vec![need(&[treasury_screen(&a)], Operation::Add)])
        }
        "/documents/{id}/payment-link" => document(match asked.method {
            // The link itself stays payable, so forgetting it is not a small change.
            Method::DELETE => Operation::Delete,
            _ if read => Read,
            _ => Operation::Modify,
        })?,
        "/transports/messages"
        | "/transports/{id}/send"
        | "/transports/{id}/check"
        | "/transports/{id}/correction"
        | "/transports/{id}/deletion"
        | "/transports/{id}/vehicle" => one("etransport", Operation::Modify),
        "/transports" | "/transports/{id}" | "/transports/{id}/uit" => one("etransport", op),
        "/transports/{id}/file" | "/transports/{id}/confirmation" => {
            one("etransport", Operation::Modify)
        }
        "/transports/from-document/{id}" | "/transports/from-transfer/{id}" => {
            let source = if route.starts_with("/transports/from-document") {
                document(Read)?
            } else {
                stock_document(Read)?
            };
            source.map(|mut needs| {
                needs.push(need(&["etransport"], Operation::Add));
                needs
            })
        }
        "/intrastat/{month}/{flow}" | "/intrastat/{month}/{flow}/xml" => one("intrastat", Read),
        "/sgr/items" => master("sgr", &["sgr", "items"]),
        "/sgr/report" => one("sgr", Read),

        route if route.starts_with("/statement/in/") => {
            one("supplierStatement", if read { Read } else { Pay })
        }
        route if route.starts_with("/statement/out/") => {
            one("customerStatement", if read { Read } else { Pay })
        }
        "/last-receipts" | "/last-preset-price" | "/serials" | "/available-serials" => {
            any(GOODS_USERS, Read)
        }
        "/documents/{id}/extras"
        | "/documents/{id}/sale-prices"
        | "/documents/{id}/deferral-suggestions"
        | "/documents/{id}/asset-suggestions"
        | "/documents/{id}/receipt-file"
        | "/documents/{id}/discount-preview" => document(Read)?,
        "/documents/{id}/note-lines"
        | "/documents/{id}/order-lines"
        | "/documents/{id}/discount"
        | "/documents/{id}/cost-documents"
        | "/documents/{id}/lines/{line}/serials"
        | "/documents/{id}/lines/{line}/activity" => document(op)?,
        // The vouchers of materials and of inventory objects, whichever the purchase has.
        "/documents/{id}/vouchers" => {
            let (Some(id), Some(mut needs)) = (asked.id("id"), document(Read)?) else {
                return Ok(None);
            };
            needs.push(need(&["consumption", "objectUse"], Operation::Add));
            for (screen, objects) in [("consumption", false), ("objectUse", true)] {
                if !ledger.voucher_lines(id, objects)?.is_empty() {
                    needs.push(need(&[screen], Operation::Add));
                }
            }
            Some(needs)
        }
        "/documents/devalidation" => {
            let Some(body) = &asked.body else {
                return Ok(None);
            };
            let Some(ids) = body.get("ids").and_then(Value::as_array) else {
                return Ok(None);
            };
            // Anything but a plain "no" counts as a request to delete the payments.
            let keeps = body
                .get("delete_payments")
                .is_none_or(|v| v.as_bool() == Some(false));
            let mut needs = vec![need(
                &["purchases", "sales", "purchasesFx", "salesFx"],
                Devalidate,
            )];
            for id in ids {
                let Some(id) = id.as_i64() else {
                    return Ok(None);
                };
                let screen = document_screen(ledger, id)?;
                needs.push(need(&[screen], Devalidate));
                if !keeps {
                    needs.push(need(&[screen], Operation::Delete));
                    needs.push(need(&[screen], Pay));
                }
            }
            Some(needs)
        }
        "/sale-prices" => one("items", Operation::Modify),
        "/price-change-generation" => one("priceChanges", Operation::Add),
        "/goods/opening-stock" => Some(vec![
            need(&["openingStock"], Operation::Add),
            need(&["openingStock"], Operation::Modify),
        ]),
        "/opening-stock" => one("openingStock", Read),
        "/opening-stock/lines" | "/opening-stock/lines/{id}" => one("openingStock", op),
        "/opening-stock/month" => one("openingStock", Operation::Modify),
        "/opening-stock/validation" => one("openingStock", Validate),
        "/opening-stock/devalidation" => one("openingStock", Devalidate),
        "/production-orders" | "/production-orders/{id}" => one("production", op),
        "/production-orders/{id}/notes" => one("production", Operation::Add),
        // Closing changes the order, and so does opening it again.
        "/production-orders/{id}/closing" => one("production", Operation::Modify),
        "/goods/productions" => one("production", Operation::Add),
        "/goods/opening-stock/take-over" => one("openingStock", Operation::Add),
        "/goods/opening-stock/template" => one("openingStock", Read),
        // Reads the file into the window of the serial numbers; saving them has its own right.
        "/goods/serials" => any(GOODS_USERS, Read),
        "/goods/columns" => any(
            &[
                "openingStock",
                "transfers",
                "consumption",
                "production",
                "stocktaking",
            ],
            Operation::Add,
        ),
        "/stock-documents/{id}/import" => stock_document(Operation::Add)?,
        "/stock-documents/{id}/count-sheet"
        | "/stock-documents/{id}/goods"
        | "/stock-documents/{id}/open-discharges"
        | "/stock-documents/{id}/lines/{line}/discharge" => stock_document(Read)?,
        "/stock-documents/{id}/production-costs"
        | "/stock-documents/{id}/production-costs/{line}"
        | "/stock-documents/{id}/alternatives"
        | "/stock-documents/{id}/count-type"
        | "/stock-documents/{id}/product-lot"
        | "/stock-documents/{id}/lines/{line}/transfer-price"
        | "/stock-documents/{id}/lines/{line}/stock-choice"
        | "/stock-documents/{id}/lines/{line}/project" => stock_document(Operation::Modify)?,
        "/stock-documents/{id}/consumption-validation" => {
            stock_document(if asked.method == Method::DELETE {
                Devalidate
            } else {
                Validate
            })?
        }
        "/documents/{id}/goods"
        | "/documents/{id}/open-discharges"
        | "/documents/{id}/lines/{line}/discharge" => document(Read)?,
        "/documents/{id}/lines/{line}/stock-choice" | "/documents/{id}/lines/{line}/project" => {
            document(Operation::Modify)?
        }
        "/goods/item-flags" => nomenclature("items"),
        "/goods/lots" => {
            if read {
                any(GOODS_USERS, Read)
            } else {
                one("items", op)
            }
        }
        "/goods/lots/{id}" => one("items", op),
        "/goods/codes" => read.then(member),
        "/goods/price-changes" | "/goods/price-differences" => one("priceChanges", Read),
        "/goods/recipes" => any(&["items", "production"], Read),
        "/items/{id}/recipe-card" => {
            if read {
                any(&["items", "production"], Read)
            } else {
                one("items", op)
            }
        }
        "/goods/general-prices" => any(&["transfers", "items", "sales"], Read),
        "/goods/available" => any(GOODS_USERS, Read),
        "/goods/currency-price" => any(&["sales", "salesFx"], Read),
        "/pos/deposits" => one("pos", Read),
        "/items/{id}/alternatives" => {
            if read {
                any(&["items", "production"], Read)
            } else {
                one("items", op)
            }
        }
        "/goods/images/{name}" => match asked.params.get("name").map(String::as_str) {
            Some("label") => nomenclature("labels"),
            Some("offer") => nomenclature("items"),
            // The logo of the company on its invoices.
            Some("invoice") if !read => any(&["settings", "companyInfo"], op),
            Some("invoice") => any(&["sales", "salesFx", "purchases"], Read),
            // The header picture of the warranty certificate, kept by who makes them.
            Some("warranty") if !read => any(&["transfers", "sales"], Operation::Modify),
            Some("warranty") => any(&["transfers", "sales"], Read),
            _ => None,
        },
        "/goods/settings/{key}" => match asked.params.get("key").map(String::as_str) {
            Some("warranty") => any(&["transfers", "sales"], Operation::Modify),
            Some("offers") => one("items", Operation::Modify),
            _ => None,
        },
        "/stock-documents/{id}/employee" | "/stock-documents/{id}/product-serials" => {
            stock_document(op)?
        }
        "/stock-documents/{id}/serials" | "/stock-documents/{id}/activities" => {
            stock_document(Read)?
        }
        "/stock-documents/{id}/lines/{line}/serials"
        | "/stock-documents/{id}/lines/{line}/activity" => stock_document(op)?,
        "/sale-number" => any(&["sales", "salesFx"], Read),
        "/partner-defaults" => any(
            &[
                "purchases",
                "sales",
                "purchasesFx",
                "salesFx",
                "orders",
                "contracts",
            ],
            Read,
        ),
        "/trade-options" | "/fiscal-settings" => nomenclature("tradeSettings"),
        "/screen-settings" => read.then(member),
        "/screen-settings/labels" => one("labels", op),
        "/instruments" if read => any(&["cheques", "chequeReport"], Read),
        "/instruments" | "/instruments/{id}" => {
            Some(vec![need(&["cheques"], op), need(&["cheques"], Pay)])
        }
        "/instrument-alerts" => any(&["cheques", "chequeReport"], Read),
        "/instrument-settlements" if read => any(&["cheques", "chequeReport"], Read),
        "/instrument-settlements" => one("cheques", Pay),
        "/print/invoice/{id}" | "/documents/{id}/storno-targets" => document(Read)?,
        // Sending to the cash register writes a file and marks the document, as the mark does.
        "/documents/{id}/mark" | "/documents/{id}/receipt" | "/documents/{id}/receipt-answer" => {
            document(Operation::Add)?
        }
        "/documents/{id}/extra" => document(if read { Read } else { Operation::Modify })?,
        "/documents/{id}/storno-links" => document(Operation::Modify)?,
        "/documents/{id}/currency-payment" => document(Pay)?,
        // Booking a consumption is a validation.
        "/documents/{id}/free-consumption" => {
            let mut needs = document(Read)?;
            if let Some(needs) = needs.as_mut().filter(|_| !read) {
                for operation in [Operation::Add, Validate] {
                    needs.push(need(&["consumption", "objectUse"], operation));
                }
            }
            needs
        }
        "/documents/{id}/line-import" => document(Operation::Add)?,
        // A correction of what is unpaid works on the statement of the side.
        "/documents/{id}/unpaid" => {
            let Some(id) = asked.id("id") else {
                return Ok(None);
            };
            let screen = match ledger.document(id)?.header.direction {
                Direction::In => "supplierStatement",
                Direction::Out => "customerStatement",
            };
            one(screen, Pay)
        }
        "/print/cash/{id}" => {
            let Some(id) = asked.id("id") else {
                return Ok(None);
            };
            let entry = ledger.entry(id)?;
            let screens: Vec<&'static str> = [&entry.debit, &entry.credit]
                .into_iter()
                .filter(|a| a.as_str().starts_with('5'))
                .map(treasury_screen)
                .collect();
            let screens = if screens.is_empty() {
                TREASURY.to_vec()
            } else {
                screens
            };
            Some(vec![Need {
                screens,
                operation: Read,
            }])
        }
        // This file orders the bank to pay, and names the account of the partner.
        "/treasury/lines/{id}/payment-file" => {
            let Some(id) = asked.id("id") else {
                return Ok(None);
            };
            let paid = ledger.entry(id)?.credit;
            let screens = if paid.as_str().starts_with('5') {
                vec![treasury_screen(&paid)]
            } else {
                TREASURY.to_vec()
            };
            Some(vec![Need {
                screens,
                operation: Pay,
            }])
        }
        "/print/statement/{direction}" => match asked.params.get("direction").map(String::as_str) {
            Some("in") => one("supplierStatement", Read),
            Some("out") => one("customerStatement", Read),
            _ => None,
        },
        "/mail" => read.then(member),
        // The handler lets the one who started a sending, or an Admin, see and stop it.
        "/mail/jobs/{job}" => Some(member()),
        // Sending in the name of the company is a right of its own. A printed page needs a
        // user who may open some screen.
        "/mail/report" => any(SCREENS, Operation::Mail),
        "/documents/{id}/mail" => document(Operation::Mail)?,
        "/mail/statements/{direction}" => match asked.params.get("direction").map(String::as_str) {
            Some("in") => one("supplierStatement", Operation::Mail),
            Some("out") => one("customerStatement", Operation::Mail),
            _ => None,
        },
        "/payrolls/{id}/lines/{employee}/send" => one("payroll", Operation::Mail),
        "/mail-drafts/{direction}" => match asked.params.get("direction").map(String::as_str) {
            Some("in") => any(&["supplierStatement", "purchases"], Read),
            Some("out") => any(&["customerStatement", "sales", "salesFx"], Read),
            _ => None,
        },
        "/document-marks" | "/line-names" => {
            match asked.query.get("direction").map(String::as_str) {
                Some("in") => any(&["purchases", "purchasesFx"], Read),
                Some("out") => any(&["sales", "salesFx"], Read),
                _ => None,
            }
        }
        "/bank-import/preview" => {
            let account = asked.query.get("account").and_then(|a| a.parse().ok());
            account.map(|a: Symbol| vec![need(&[treasury_screen(&a)], Operation::Add)])
        }
        "/bank-import" => {
            let account = asked.body_text("account").and_then(|a| a.parse().ok());
            account.map(|a: Symbol| {
                let screen = treasury_screen(&a);
                vec![need(&[screen], Operation::Add), need(&[screen], Pay)]
            })
        }
        "/z-files" => one("zReport", Operation::Add),
        // A file of an order can add the partner that wrote it.
        "/order-files" => Some(vec![
            need(&["orders"], Operation::Add),
            need(&["suppliers", "customers"], Operation::Add),
        ]),
        // The links of one entry can be of both sides, as in a compensation.
        "/payment-links/entry/{id}" => {
            let Some(id) = asked.id("id") else {
                return Ok(None);
            };
            let mut needs = Vec::new();
            for document in ledger.entry_documents(id)? {
                needs.push(match ledger.document(document)?.header.direction {
                    Direction::In => need(&["supplierStatement"], Pay),
                    Direction::Out => need(&["customerStatement"], Pay),
                });
            }
            if needs.is_empty() {
                return any(&["supplierStatement", "customerStatement"], Pay)
                    .map_or(Ok(None), |n| Ok(Some(n)));
            }
            Some(needs)
        }
        "/payment-links" | "/payment-links/{id}" => {
            let id = match asked.id("id") {
                Some(payment) => Some(ledger.payment_document(payment)?),
                None => asked
                    .body
                    .as_ref()
                    .and_then(|b| b.get("document")?.as_i64()),
            };
            let Some(id) = id else {
                return Ok(None);
            };
            match ledger.document(id)?.header.direction {
                Direction::In => one("supplierStatement", Pay),
                Direction::Out => one("customerStatement", Pay),
            }
        }
        "/orders" | "/orders/{id}" if read => any(
            &["orders", "purchases", "sales", "consumption", "production"],
            Read,
        ),
        "/orders/{id}/invoice" => Some(vec![
            need(&["orders"], Operation::Modify),
            need(&["sales", "salesFx"], Operation::Add),
        ]),
        route if route.starts_with("/orders") => one("orders", op),
        "/order-status" => one("orderStatus", Read),
        "/installments/invoices" => Some(vec![
            need(&["contracts"], Operation::Modify),
            need(&["sales"], Operation::Add),
            need(&["sales"], Validate),
        ]),
        "/installments/due" | "/installments/printed" => one("contracts", Operation::Modify),
        "/installments/{id}" => one("contracts", op),
        "/installments/{id}/penalty" => Some(vec![
            need(&["contracts"], Operation::Modify),
            need(&["entries"], Operation::Add),
        ]),
        "/contract-types"
        | "/contract-types/{id}"
        | "/contracts"
        | "/contracts/{id}"
        | "/contracts/{id}/installments" => one("contracts", op),
        "/deferrals" | "/deferrals/{id}" => one("deferrals", op),
        "/deferral-closing/entries"
        | "/fx/revaluation/entries"
        | "/fx/revaluation/validated"
        | "/fx/revaluation/preview" => one("closing", Read),
        "/deferral-closing" | "/fx/revaluation" => match asked.method {
            Method::GET => one("closing", Read),
            Method::POST => one("closing", Validate),
            Method::DELETE => one("closing", Devalidate),
            _ => None,
        },
        "/pos/receipts" | "/pos/receipts/{id}" | "/pos/receipts/{id}/receipt" | "/pos/posting" => {
            one("pos", op)
        }
        "/z-report" => Some(vec![
            need(&["zReport"], Operation::Add),
            need(&["zReport"], Validate),
        ]),
        "/rates" => nomenclature("rates"),
        "/rates/of" => read.then(member),
        "/rates/removal" => one("rates", Operation::Delete),
        "/rates/import" | "/rates/fetch" => one("rates", Operation::Add),
        "/entry-currencies" => one("entries", Read),
        "/reverse-codes" => read.then(member),
        "/fx/documents" => {
            let named = if read {
                asked.query.get("direction").map(String::as_str)
            } else {
                asked.body_text("direction")
            };
            fx_screen(named).map(|screen| vec![need(&[screen], op)])
        }
        "/fx/documents/{id}" => {
            let mut needs = document(op)?;
            if let Some(needs) = needs.as_mut().filter(|_| asked.method == Method::PUT) {
                match fx_screen(asked.body_text("direction")) {
                    Some(screen) => needs.push(need(&[screen], op)),
                    None => return Ok(None),
                }
            }
            needs
        }
        "/fx/documents/{id}/lines"
        | "/fx/documents/{id}/lines/{line}"
        | "/fx/documents/{id}/lines/{line}/lei"
        | "/fx/documents/{id}/tariffs"
        | "/fx/documents/{id}/tariffs/{tariff}" => document(op)?,
        "/fx/documents/{id}/payment" => document(if read { Read } else { Pay })?,
        "/fx/register" | "/fx/register/{id}" => {
            let named = if read {
                asked.query.get("account").map(String::as_str)
            } else {
                asked.body_text("account")
            };
            let account: Option<Symbol> = named.and_then(|a| a.parse().ok());
            account.map(|a| {
                // The currency register of an advance account is a screen of its own, also
                // before the account holds any currency.
                let screen = if a.belongs_to("542") {
                    "advancesFx"
                } else {
                    treasury_screen(&a)
                };
                if read {
                    vec![need(&[screen], Read)]
                } else {
                    vec![need(&[screen], op), need(&[screen], Pay)]
                }
            })
        }
        "/fx/opening" => one("opening", op),
        "/currency-advances" => any(TREASURY, Read),
        // The note has the balance of the partner, so it needs a screen that shows the note.
        // Without a known kind the route answers nothing.
        "/partner-notes" => match asked.query.get("kind").map(String::as_str) {
            Some("customers") => any(CUSTOMER_NOTES, Read),
            _ => any(SUPPLIER_NOTES, Read),
        },
        // The files are only written out, so reading is enough.
        "/d100/xml" | "/d100/form" => one("closing", Read),
        "/statements/form" => one("statements", Read),
        "/statements"
        | "/statements/value"
        | "/statements/formula"
        | "/statements/formulas"
        | "/statements/data"
        | "/statements/paper"
        | "/statements/notes"
        | "/statements/xml"
        | "/statements/versions"
        | "/statements/versions/{id}" => one("statements", op),
        "/saft"
        | "/saft/file"
        | "/saft/codes"
        | "/saft/codes-chosen"
        | "/saft/entry-code"
        | "/saft/document-code"
        | "/saft/account-code"
        | "/saft/payment"
        | "/saft/payment-taken" => one("saft", op),

        "/shareholders"
        | "/shareholders/{id}"
        | "/beneficial-owners"
        | "/beneficial-declaration" => one("shareholders", op),
        "/shareholders/{id}/supplier" if read => one("shareholders", Read),
        "/shareholders/{id}/supplier" => Some(vec![
            need(&["shareholders"], Operation::Modify),
            need(&["suppliers"], Operation::Add),
        ]),
        "/dividends/split" => one("shareholders", Read),
        "/dividends" if read => one("shareholders", Read),
        "/dividends" => one("shareholders", Validate),
        "/dividends/{id}" => one("shareholders", Devalidate),
        "/management" | "/management/activities" => one("dashboards", Read),
        "/vehicles"
        | "/vehicles/{id}"
        | "/vehicles/{id}/papers"
        | "/vehicles/{id}/trips"
        | "/vehicle-papers"
        | "/vehicle-papers/{id}"
        | "/trips"
        | "/trips/{id}" => one("vehicles", op),
        "/per-diem" | "/per-diem/{id}" => one("perDiem", op),
        "/per-diem/rates" | "/per-diem/amounts" => one("perDiem", Read),
        "/per-diem/{id}/payment" => one("perDiem", Pay),
        "/per-diem/{id}/payroll" => Some(vec![
            need(&["perDiem"], Operation::Modify),
            need(&["payroll"], Operation::Modify),
        ]),
        "/norms" | "/norms/{id}" | "/work-records" | "/work-records/{id}" => one("workNorms", op),

        _ => None,
    })
}

/// What a route that belongs to no single company needs, and the company it names.
fn global_needs(route: &str, asked: &Asked) -> (Option<String>, Vec<Need>) {
    match route {
        "/api/password" | "/api/second-step" => (None, member()),
        // The list shows each user only what that user could do.
        "/api/approvals" | "/api/approvals/waiting" | "/api/approvals/{id}" => (None, member()),
        "/api/companies" => match asked.method {
            Method::GET => (None, member()),
            Method::POST | Method::PUT => {
                let operation = if asked.method == Method::POST {
                    Operation::Add
                } else {
                    Operation::Modify
                };
                let needs = vec![need(&["firms"], operation)];
                match asked.body_text("code") {
                    _ if asked.method == Method::POST => (None, needs),
                    Some(code) => (Some(code.to_owned()), needs),
                    None => (None, admin()),
                }
            }
            _ => (None, admin()),
        },
        _ => (None, admin()),
    }
}

/// The screen that makes the payment orders of a declaration.
fn orders_screen(source: Option<&str>) -> &'static str {
    match source {
        Some("100") => "closing",
        Some("112") => "payroll",
        _ => "declarations",
    }
}

const PUBLIC: &[&str] = &[
    "/api/session",
    "/api/setup",
    "/api/login",
    "/api/logout",
    "/api/window",
];

/// Bodies with a direction, a list of ids or an account say which screen they are about.
/// The body is read here only where the rights depend on it, and is given back unchanged.
fn reads_body(method: &Method, route: &str) -> bool {
    let route = route.strip_prefix("/api/companies/{code}").unwrap_or(route);
    matches!(*method, Method::POST | Method::PUT)
        && matches!(
            route,
            "/api/companies"
                | "/documents"
                | "/documents/validation"
                | "/documents/{id}"
                | "/documents/{id}/devalidation"
                | "/documents/devalidation"
                | "/payment-links"
                | "/payment-orders/chosen"
                | "/tax-orders"
                | "/tax-orders/removal"
                | "/fx/documents"
                | "/fx/documents/{id}"
                | "/fx/register"
                | "/fx/register/{id}"
                | "/opening/take-over"
                | "/goods/opening-stock/take-over"
                | "/treasury/lines"
                | "/treasury/lines/{id}"
                | "/treasury/day/delete"
                | "/treasury/day/move"
                | "/bank-import"
                | "/online/statement"
                | "/stock-documents"
                | "/stock-documents/{id}"
        )
}

/// Lets a request through only with a valid session and the rights of its route.
pub(super) async fn enforce(State(gate): State<Gate>, request: Request, next: Next) -> Response {
    let Some(route) = request.extensions().get::<MatchedPath>() else {
        return next.run(request).await;
    };
    let route = route.as_str().to_owned();
    if !route.starts_with("/api/") || PUBLIC.contains(&route.as_str()) {
        return next.run(request).await;
    }
    let (mut parts, body) = request.into_parts();
    let headers = parts.headers.clone();
    let auth = gate.auth.clone();
    let through = parts.extensions.remove::<super::v1::Through>();
    let program = through.as_ref().map(|t| (t.program.clone(), t.trial));
    let drafts_only = through.as_ref().is_some_and(|t| t.drafts_only);
    let client = parts.extensions.get::<Client>().cloned();
    let client = client.unwrap_or_else(|| Client {
        inside: false,
        ..Client::default()
    });
    let found = move || match through {
        Some(through) => Ok(Some(through.account)),
        None => auth.user(&headers, &client),
    };
    let user = match tokio::task::spawn_blocking(found).await {
        Ok(Ok(Some(user))) => {
            if let Some(work) = work_of(&parts.extensions) {
                work.is_of_a_user();
            }
            user
        }
        Ok(Ok(None)) => {
            let body = Json(json!({ "error": "Autentificați-vă din nou", "login": true }));
            return (StatusCode::UNAUTHORIZED, body).into_response();
        }
        Ok(Err(error)) => return Failure(error).into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };

    let segments: Vec<(String, String)> =
        match RawPathParams::from_request_parts(&mut parts, &()).await {
            Ok(params) => params
                .iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
            Err(_) => Vec::new(),
        };
    let company = segments.first().map(|(_, v)| v.clone()).unwrap_or_default();
    let params = segments.into_iter().collect();
    let query = Query::<HashMap<String, String>>::try_from_uri(&parts.uri)
        .map(|q| q.0)
        .unwrap_or_default();
    let restricted_body = limits::needs_body(&user, &parts.method, &route);
    let (body, value) = if reads_body(&parts.method, &route) || restricted_body {
        let Ok(bytes) = to_bytes(body, BODY).await else {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        };
        let value = serde_json::from_slice(&bytes).ok();
        (Body::from(bytes), value)
    } else {
        (body, None)
    };
    // HEAD runs the GET handler.
    let method = match parts.method {
        Method::HEAD => Method::GET,
        ref other => other.clone(),
    };
    let asked = Asked {
        method,
        company,
        params,
        query,
        body: value,
    };

    let user = Arc::new(user);
    let who = user.clone();
    let companies = gate.companies.clone();
    let company = asked.company.clone();
    let inner = route
        .strip_prefix("/api/companies/{code}")
        .map(str::to_owned);
    let checked =
        tokio::task::spawn_blocking(move || check(&who, &companies, &route, &asked)).await;
    match checked {
        Ok(Ok(())) => {}
        Ok(Err(error)) => return Failure(error).into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
    parts.extensions.insert(Identity(user.clone()));
    let mut restriction = inner.as_ref().and_then(|_| user.restriction(&company));
    if drafts_only {
        restriction.get_or_insert_default().drafts_only = true;
    }
    let answers = answers(&parts.headers);
    let handled = next.run(Request::from_parts(parts, body));
    let handled = PROGRAM.scope(program, ANSWERS.scope(answers, handled));
    let response = RESTRICTION.scope(restriction, handled).await;
    let Some(inner) = inner else {
        return response;
    };
    let companies = gate.companies.clone();
    let open = || lock(&companies).ledger(&company);
    match limits::filter(&user, &company, &inner, open, response).await {
        Ok(response) => response,
        Err(error) => Failure(error).into_response(),
    }
}

/// The rights that an address of one company needs, for who decides before the request is made.
pub(super) fn rights_of(
    route: &str,
    method: &Method,
    params: HashMap<String, String>,
    query: &str,
    body: Option<Value>,
    ledger: &Ledger,
) -> Result<Vec<Operation>, Error> {
    let query = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    let asked = Asked {
        method: method.clone(),
        company: String::new(),
        params,
        query,
        body,
    };
    let needs = company_needs(route, &asked, ledger)?.unwrap_or_else(admin);
    Ok(needs.iter().map(|need| need.operation).collect())
}

/// Refuses what this user could not send from the screens.
#[allow(clippy::too_many_arguments)]
pub(super) fn may(
    user: &Account,
    companies: &Shared,
    route: &str,
    company: &str,
    method: &Method,
    params: HashMap<String, String>,
    query: &str,
    body: Option<Value>,
) -> Result<(), Error> {
    let query = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    let asked = Asked {
        method: method.clone(),
        company: company.to_owned(),
        params,
        query,
        body,
    };
    let route = format!("/api/companies/{{code}}{route}");
    check(user, companies, &route, &asked)
}

fn check(user: &Account, companies: &Shared, route: &str, asked: &Asked) -> Result<(), Error> {
    let mut scoped = None;
    let (company, needs) = match route.strip_prefix("/api/companies/{code}") {
        Some(route) => {
            let code = asked.company.clone();
            // The company first: nothing inside a closed one is looked at.
            user.check(Some(&code), &[], Operation::Read)?;
            let (ledger, blocked) = {
                let companies = lock(companies);
                let blocked = companies.get(&code)?.blocked;
                (companies.ledger(&code)?, blocked)
            };
            if blocked {
                return Err(Error::Refused(
                    "Societatea este blocată. Deblocați-o din Configurare societăți",
                ));
            }
            // Taking data over from a company also reads that one.
            let taking = match route {
                "/opening/take-over" => Some("opening"),
                "/goods/opening-stock/take-over" => Some("openingStock"),
                _ => None,
            };
            if let Some(screen) = taking {
                let source = asked.body_text("source").unwrap_or_default();
                user.check(Some(source), &[screen], Operation::Read)?;
                if lock(companies).get(source)?.blocked {
                    return Err(Error::Refused("Societatea sursă este blocată"));
                }
            }
            let needs = company_needs(route, asked, &ledger)?.unwrap_or_else(admin);
            scoped = Some((route, ledger));
            (Some(code), needs)
        }
        None => global_needs(route, asked),
    };
    for Need { screens, operation } in needs {
        user.check(company.as_deref(), &screens, operation)?;
    }
    if let Some((route, ledger)) = scoped {
        limits::check(user, route, asked, &ledger)?;
    }
    Ok(())
}
