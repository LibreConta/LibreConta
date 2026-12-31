//! The public API, `/api/v1`: what a user can do on the screens, for programs. A key works in
//! the name of a user and can never do more than that user; every request goes through the same
//! addresses, rights and checks as the screens do. What is added here is what a program needs
//! and a person does not: keys, safe repeats, trials, pages of long lists.

mod answers;
#[cfg(test)]
mod described;
mod manage;
pub(crate) mod mcp;
#[cfg(test)]
mod promise_tests;
pub(crate) mod shapes;
mod table;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::{Json, Router};
use blake2::{Blake2s256, Digest};
use libreconta_core::automation::{ApiKey, Approval, Automation, KeyKind, Repeat};
use libreconta_core::stand::Stand;
use libreconta_core::users::{Limits, Operation as Right, Rights, User as Account, UserKind};
use libreconta_core::{Error, Result};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::access::{self, Auth, Client};
use super::{Failure, Shared};
use crate::folder::Near;

pub(super) use manage::routes as admin_routes;
use table::{Operation, TABLE};

/// The largest body of a request, with the files that some of them carry.
const BODY: usize = 64 * 1024 * 1024;
const ANSWER: usize = 512 * 1024 * 1024;
/// The longest text of a repeat key.
const MOST_NAMED: usize = 200;
/// The start of every key, by which people and scanners of source code know it.
pub(super) const PREFIX: &str = "lc_";
/// The screens that show salaries and personal codes.
const PERSONAL: [&str; 6] = [
    "employees",
    "payroll",
    "incomes",
    "reges",
    "perDiem",
    "shareholders",
];

/// Who asks, when it is a program: the user in whose name it works, cut to the rights of the
/// key. Only the gateway puts it in a request, so nobody can send it from outside.
#[derive(Clone)]
pub(super) struct Through {
    pub(super) account: Account,
    /// For the operation log.
    pub(super) program: String,
    pub(super) trial: bool,
    /// The books refuse what counts at once: it needs a person first.
    pub(super) drafts_only: bool,
}

pub(super) struct Gateway {
    store: Mutex<Automation>,
    auth: Arc<Auth>,
    companies: Shared,
    network: crate::net::Network,
    /// The program itself, behind the gateway.
    inner: OnceLock<Router>,
    /// What is left of the requests of this minute, by key.
    left: Mutex<HashMap<i64, (Instant, f64)>>,
}

/// One request of a program, wherever it came from.
#[derive(Clone)]
pub(super) struct Call {
    pub(super) key: ApiKey,
    pub(super) method: Method,
    pub(super) company: String,
    /// The address inside the company, each part of it read once, with its parameters.
    pub(super) path: String,
    pub(super) body: Bytes,
    pub(super) kind: Option<String>,
    /// The answered questions, as the header `Confirmed` has them.
    pub(super) confirmed: Option<String>,
    pub(super) trial: bool,
    /// The person who approved it. It is then done with the rights of that person.
    pub(super) approved: Option<Account>,
}

/// What the program answered.
pub(super) struct Reply {
    pub(super) status: StatusCode,
    pub(super) kind: String,
    pub(super) name: Option<HeaderValue>,
    pub(super) body: Bytes,
}

impl Reply {
    pub(super) fn json(status: StatusCode, body: &Value) -> Reply {
        Reply {
            status,
            kind: "application/json".to_owned(),
            name: None,
            body: Bytes::from(body.to_string()),
        }
    }

    pub(super) fn refused(status: StatusCode, code: &str, text: &str) -> Reply {
        Reply::json(status, &json!({ "error": text, "code": code }))
    }

    pub(super) fn is_json(&self) -> bool {
        self.kind.starts_with("application/json")
    }

    pub(super) fn value(&self) -> Value {
        if self.is_json() {
            serde_json::from_slice(&self.body).unwrap_or_default()
        } else {
            Value::Null
        }
    }
}

impl IntoResponse for Reply {
    fn into_response(self) -> Response {
        let mut response =
            (self.status, [(header::CONTENT_TYPE, self.kind)], self.body).into_response();
        if let Some(name) = self.name {
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_DISPOSITION, name);
        }
        response
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn internal(error: Error) -> Reply {
    let status = Failure(error).into_response().status();
    Reply::refused(status, "internal", "Programul nu a putut răspunde")
}

/// Only what both allow.
fn both(a: Rights, b: Rights) -> Rights {
    Rights {
        add: a.add && b.add,
        modify: a.modify && b.modify,
        delete: a.delete && b.delete,
        validate: a.validate && b.validate,
        devalidate: a.devalidate && b.devalidate,
        pay: a.pay && b.pay,
        mail: a.mail && b.mail,
    }
}

const ALL_RIGHTS: Rights = Rights {
    add: true,
    modify: true,
    delete: true,
    validate: true,
    devalidate: true,
    pay: true,
    mail: true,
};

/// The user of a key as the program must see him: never an Admin, so nothing of
/// "Configurare" opens and closed months stay closed.
fn cut(owner: Account, key: &ApiKey) -> Account {
    let mut account = if owner.admin {
        Account {
            admin: false,
            kind: UserKind::Standard,
            limits: Some(Limits::default()),
            rights: ALL_RIGHTS,
            denied_screens: Vec::new(),
            denied_companies: Vec::new(),
            ..owner
        }
    } else {
        owner
    };
    account.rights = both(account.rights, key.rights);
    if !key.personal {
        account.denied_screens.extend(PERSONAL.map(str::to_owned));
    }
    account
}

impl Gateway {
    pub(super) fn new(
        store: Automation,
        auth: Arc<Auth>,
        companies: Shared,
        network: crate::net::Network,
    ) -> Arc<Gateway> {
        Arc::new(Gateway {
            store: Mutex::new(store),
            auth,
            companies,
            network,
            inner: OnceLock::new(),
            left: Mutex::default(),
        })
    }

    /// The whole program, once it is put together.
    pub(super) fn stands_before(&self, inner: Router) {
        let _ = self.inner.set(inner);
    }

    /// Sends the messages to the programs outside as long as this one runs.
    #[cfg_attr(test, allow(dead_code))]
    pub(super) fn send_messages(self: Arc<Self>, way: Arc<dyn crate::hooks::Post>) {
        std::thread::spawn(move || {
            loop {
                if let Err(error) = self.send_round(way.as_ref()) {
                    eprintln!("mesaje către alte programe: {error}");
                }
                std::thread::sleep(std::time::Duration::from_secs(5));
            }
        });
    }

    pub(super) fn send_round(&self, way: &dyn crate::hooks::Post) -> Result<()> {
        crate::hooks::round(
            &|work| work(&mut self.store()),
            &|code| lock(&self.companies).ledger(code),
            way,
        )
    }

    pub(super) fn store(&self) -> MutexGuard<'_, Automation> {
        lock(&self.store)
    }

    /// The key of a request, when it is good today.
    pub(super) fn key(&self, headers: &HeaderMap) -> std::result::Result<ApiKey, Reply> {
        let refused = |text: &str| {
            Err(Reply::refused(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                text,
            ))
        };
        let sent = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split_once(' '))
            .filter(|(way, _)| way.eq_ignore_ascii_case("bearer"))
            .map(|(_, key)| key.trim());
        let Some(sent) = sent else {
            return refused("Trimiteți cheia în antetul Authorization: Bearer lc_…");
        };
        let hash = Blake2s256::digest(sent.as_bytes());
        let found = self.store().use_key(&hash).map_err(internal)?;
        let Some(key) = found else {
            return refused("Cheia nu este cunoscută");
        };
        if key.stopped {
            return refused("Cheia este oprită");
        }
        if has_ended(&key) {
            return refused("Cheia a expirat");
        }
        Ok(key)
    }

    /// Takes one request from those of this minute. An error says in how many seconds the next
    /// one comes.
    pub(super) fn turn(&self, key: &ApiKey) -> std::result::Result<u32, u64> {
        let most = f64::from(key.per_minute);
        let mut left = lock(&self.left);
        let now = Instant::now();
        let (since, had) = left.get(&key.id).copied().unwrap_or((now, most));
        let have = (had + now.duration_since(since).as_secs_f64() * most / 60.0).min(most);
        if have < 1.0 {
            left.insert(key.id, (now, have));
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            return Err(((1.0 - have) * 60.0 / most).ceil().max(1.0) as u64);
        }
        left.insert(key.id, (now, have - 1.0));
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Ok((have - 1.0) as u32)
    }

    /// The user behind a key, cut to what the key may do.
    pub(super) fn account(&self, key: &ApiKey) -> std::result::Result<Account, Reply> {
        let owner = self.auth.users().get(key.user).map_err(internal)?;
        let Some(owner) = owner else {
            return Err(Reply::refused(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Utilizatorul în numele căruia lucra cheia nu mai există",
            ));
        };
        let mut account = cut(owner, key);
        if !key.companies.is_empty() {
            // A takeover works in one company and reads another one, which must be open too.
            let all = lock(&self.companies).list().map_err(internal)?;
            let closed = all.into_iter().map(|c| c.code);
            account
                .denied_companies
                .extend(closed.filter(|code| !Self::open_to(key, code)));
        }
        Ok(account)
    }

    fn open_to(key: &ApiKey, company: &str) -> bool {
        key.companies.is_empty() || key.companies.iter().any(|c| c == company)
    }

    /// The rights that a request needs, in the same words as for a person at the screens.
    fn needs(&self, call: &Call, operation: &Operation) -> Result<Vec<Right>> {
        let ledger = lock(&self.companies).ledger(&call.company)?;
        let (path, query) = call.path.split_once('?').unwrap_or((&call.path, ""));
        access::rights_of(
            operation.path,
            &call.method,
            operation.parameters(path),
            query,
            serde_json::from_slice(&call.body).ok(),
            &ledger,
        )
    }

    /// Must a person look at it first? For an assistant: everything that cannot be taken back,
    /// that leaves the program, or that decides for the whole company or about money.
    pub(super) fn waits(&self, call: &Call, operation: &Operation) -> Result<bool> {
        if call.key.kind != KeyKind::Assistant || operation.only_reads() || call.approved.is_some()
        {
            return Ok(false);
        }
        // Those in the books count at once: there is no draft of them. Some removals ask of a
        // person only the right to change the whole.
        if operation.outside
            || operation.decides
            || operation.booked()
            || call.method == Method::DELETE
        {
            return Ok(true);
        }
        let needs = self.needs(call, operation)?;
        Ok(needs
            .iter()
            .any(|right| !matches!(right, Right::Read | Right::Add | Right::Modify)))
    }

    /// Does a request of an assistant about the same record wait for a person? Then the record
    /// stays as that person sees it.
    fn is_being_decided(&self, call: &Call, operation: &Operation) -> Result<bool> {
        let body = serde_json::from_slice(&call.body).unwrap_or_default();
        let mut own = operation.touches(&call.path, &body);
        // A whole table is no record: who changes another line of it changes nothing here.
        own.retain(|stand| !stand.column.is_empty());
        if own.is_empty() {
            return Ok(false);
        }
        let waiting = self.store().approvals(true)?;
        Ok(waiting
            .iter()
            .filter(|asked| asked.company == call.company)
            .filter_map(|asked| Some((asked, operation_of(asked)?)))
            .flat_map(|(asked, operation)| operation.touches(&asked.path, &asked.body))
            .any(|stand| own.contains(&stand)))
    }

    /// Does this function wait for a person when this key calls it? Tried on the last record of
    /// the first company that has one; nothing when none has.
    pub(super) fn waits_as_a_rule(&self, key: &ApiKey, operation: &Operation) -> Option<bool> {
        let companies = self.list_companies(key).ok()?;
        let codes = companies.iter().filter_map(|c| c["code"].as_str());
        codes.map(str::to_owned).find_map(|company| {
            let ledger = lock(&self.companies).ledger(&company).ok()?;
            let last = |table: &str| ledger.last_record(table).ok().flatten().unwrap_or(1);
            let own = operation.changes.split(' ').next().unwrap_or_default();
            let own = own.split_once(".id=").map_or(1, |(table, _)| last(table));
            let fill = |part: &str| match part {
                "{direction}" => "in".to_owned(),
                "{what}" => "document".to_owned(),
                "{month}" => "2026-01".to_owned(),
                part if part.starts_with('{') => own.to_string(),
                part => part.to_owned(),
            };
            let path: Vec<String> = operation.path.split('/').map(fill).collect();
            // The names that say on which screen it is.
            let body = json!({ "ids": [own], "document": last("document"), "entry": last("entry"),
                "account": "5311", "direction": "in", "kind": "consumption", "source": company });
            let call = Call {
                key: key.clone(),
                method: operation.method.clone(),
                company,
                path: path.join("/"),
                body: Bytes::from(body.to_string()),
                kind: None,
                confirmed: None,
                trial: false,
                approved: None,
            };
            self.waits(&call, operation).ok()
        })
    }

    /// Does what was asked, with the rights of the key.
    pub(super) async fn run(&self, call: Call) -> Reply {
        if !Self::open_to(&call.key, &call.company) {
            return Reply::refused(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Cheia nu are acces la această societate",
            );
        }
        let path = call.path.split('?').next().unwrap_or_default();
        let operation = match TABLE.find(&call.method, path) {
            Ok(operation) => operation,
            Err(reply) => return reply,
        };
        if operation.personal && !call.key.personal && call.approved.is_none() {
            return Reply::refused(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Cheia nu are dreptul la salarii și date personale",
            );
        }
        let alone = call.key.kind == KeyKind::Assistant && call.approved.is_none() && !call.trial;
        if alone
            && !operation.only_reads()
            && self.is_being_decided(&call, operation).unwrap_or(true)
        {
            return Reply::refused(
                StatusCode::UNPROCESSABLE_ENTITY,
                "waiting",
                "Înregistrarea așteaptă hotărârea unei persoane în „De aprobat”. Până atunci nu se modifică",
            );
        }
        if call.trial && operation.outside {
            return Reply::refused(
                StatusCode::UNPROCESSABLE_ENTITY,
                "no_trial",
                "Această operație trimite ceva în afara programului, deci nu se poate doar încerca",
            );
        }
        let (account, program) = match &call.approved {
            Some(person) => (
                person.clone(),
                format!("cerut de asistentul „{}”", call.key.name),
            ),
            None => match self.account(&call.key) {
                Ok(account) => (account, format!("prin „{}”", call.key.name)),
                Err(reply) => return reply,
            },
        };
        let covered = !call.key.personal && call.approved.is_none();
        // A trial keeps nothing, so it may go to the end.
        let drafts_only =
            call.key.kind == KeyKind::Assistant && call.approved.is_none() && !call.trial;
        let sent: Value = serde_json::from_slice(&call.body).unwrap_or_default();
        let mut request = Request::builder()
            .method(call.method.clone())
            .uri(format!(
                "/api/companies/{}{}",
                call.company,
                written(&call.path)
            ))
            .header("station", format!("cheie-{}", call.key.id));
        if let Some(kind) = &call.kind {
            request = request.header(header::CONTENT_TYPE, kind);
        }
        if let Some(confirmed) = &call.confirmed {
            request = request.header("confirmed", confirmed);
        }
        let Ok(mut request) = request.body(Body::from(call.body)) else {
            return Reply::refused(StatusCode::BAD_REQUEST, "invalid", "Adresa nu este corectă");
        };
        let extensions = request.extensions_mut();
        extensions.insert(Through {
            account,
            program,
            trial: call.trial,
            drafts_only,
        });
        extensions.insert(Near(false));
        extensions.insert(Client::default());
        let Some(inner) = self.inner.get() else {
            return internal(Error::Refused("programul nu este gata"));
        };
        // A router never fails; it answers.
        let Ok(response) = inner.clone().oneshot(request).await;
        let (parts, body) = response.into_parts();
        let Ok(body) = to_bytes(body, ANSWER).await else {
            return internal(Error::Refused("răspuns prea mare"));
        };
        let kind = parts
            .headers
            .get(header::CONTENT_TYPE)
            .and_then(|k| k.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let reply = Reply {
            status: parts.status,
            kind,
            name: parts.headers.get(header::CONTENT_DISPOSITION).cloned(),
            body,
        };
        let reply = if !reply.status.is_success() {
            answers::explained(&reply, &sent, operation.path)
        } else if call.trial {
            Reply::json(StatusCode::OK, &json!({ "checked": true }))
        } else {
            reply
        };
        if covered {
            return answers::masked(reply);
        }
        reply
    }

    /// Puts what an assistant asked for in the list "De aprobat".
    pub(super) fn ask_person(
        &self,
        call: &Call,
        operation: &Operation,
        why: &str,
    ) -> Result<Value> {
        let body = match serde_json::from_slice(&call.body) {
            Ok(body) => body,
            Err(_) if call.body.is_empty() => Value::Null,
            Err(_) => {
                return Err(Error::Refused(
                    "Un fișier trimis de un asistent nu poate aștepta aprobarea",
                ));
            }
        };
        let asked = self.store().ask_person(
            &call.key,
            &call.company,
            (call.method.as_str(), &call.path),
            &body,
            (
                operation.ro,
                why.chars().take(1000).collect::<String>().as_str(),
            ),
        )?;
        self.auth.record(
            &call.key.name,
            "cerere de aprobare",
            &format!("{} {}", call.company, operation.ro),
        );
        Ok(json!({
            "waiting": asked.id,
            "message": "Operația așteaptă aprobarea unei persoane, în LibreConta: Administrare, De aprobat. Nu s-a făcut încă nimic.",
        }))
    }
}

fn operation_of(asked: &Approval) -> Option<&'static Operation> {
    let path = asked.path.split('?').next().unwrap_or_default();
    TABLE.find(&asked.method.parse().ok()?, path).ok()
}

/// The records that a waiting request is about.
fn stands_of(asked: &Approval) -> Vec<Stand> {
    operation_of(asked).map_or_else(Vec::new, |o| o.stands(&asked.path, &asked.body))
}

/// An address that was read, written again for a request.
fn written(path: &str) -> String {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let parts: Vec<String> = path.split('/').map(table::coded).collect();
    let mark = if query.is_empty() { "" } else { "?" };
    format!("{}{mark}{query}", parts.join("/"))
}

/// How far the address goes in, after `/api/v1/companies/`.
fn split(path: &str) -> Option<(String, String)> {
    let rest = path.strip_prefix("/api/v1/companies/")?;
    let (company, inside) = rest.split_once('/')?;
    // The codes of the companies are figures; nothing else belongs in the address.
    company
        .chars()
        .all(|c| c.is_ascii_alphanumeric())
        .then(|| (company.to_owned(), format!("/{inside}")))
}

/// Is its last day over?
fn has_ended(key: &ApiKey) -> bool {
    let today = chrono::Local::now().date_naive();
    key.until.is_some_and(|last| last < today)
}

/// Is the request only a trial? Nothing when the header says neither yes nor no: a program that
/// wanted a trial must not find its request kept.
fn is_trial(headers: &HeaderMap) -> Option<bool> {
    let mut trial = false;
    for said in headers.get_all("check-only") {
        match said.to_str().ok()?.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => trial = true,
            "false" | "0" => {}
            _ => return None,
        }
    }
    Some(trial)
}

fn text(headers: &HeaderMap, name: &str) -> Option<String> {
    Some(headers.get(name)?.to_str().ok()?.trim().to_owned()).filter(|t| !t.is_empty())
}

async fn pass(State(gateway): State<Arc<Gateway>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let headers = &parts.headers;
    let key = match in_thread(&gateway, {
        let headers = headers.clone();
        move |gateway| gateway.key(&headers)
    })
    .await
    {
        Ok(key) => key,
        Err(reply) => {
            let way = [(header::WWW_AUTHENTICATE, "Bearer realm=\"LibreConta\"")];
            return (way, reply).into_response();
        }
    };
    let limit = [("ratelimit-limit", key.per_minute.to_string())];
    let left = match gateway.turn(&key) {
        Ok(left) => left,
        Err(wait) => {
            let reply = Reply::refused(
                StatusCode::TOO_MANY_REQUESTS,
                "too_many",
                &format!("Prea multe cereri într-un minut. Mai încercați peste {wait} secunde"),
            );
            return (limit, [(header::RETRY_AFTER, wait.to_string())], reply).into_response();
        }
    };
    let Ok(body) = to_bytes(body, BODY).await else {
        return Reply::refused(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            "Cererea este prea mare: cel mult 64 MB",
        )
        .into_response();
    };
    let reply = answer(&gateway, key, &parts.method, &parts.uri, headers, body).await;
    let left = [("ratelimit-remaining", left.to_string())];
    (limit, left, reply).into_response()
}

/// The books are read with calls that block, so they stay out of the async threads.
async fn in_thread<T: Send + 'static>(
    gateway: &Arc<Gateway>,
    work: impl FnOnce(&Gateway) -> std::result::Result<T, Reply> + Send + 'static,
) -> std::result::Result<T, Reply> {
    let gateway = gateway.clone();
    tokio::task::spawn_blocking(move || work(&gateway))
        .await
        .unwrap_or_else(|_| Err(internal(Error::Refused("eroare a programului"))))
}

async fn answer(
    gateway: &Arc<Gateway>,
    key: ApiKey,
    method: &Method,
    uri: &axum::http::Uri,
    headers: &HeaderMap,
    body: Bytes,
) -> Response {
    let not_found = || {
        Reply::refused(
            StatusCode::NOT_FOUND,
            "not_found",
            "Această adresă nu face parte din API. Lista este la /api/v1/docs",
        )
        .into_response()
    };
    if uri.path() == "/api/v1/companies" && method == Method::GET {
        let list = in_thread(gateway, move |gateway| gateway.list_companies(&key)).await;
        return list.map_or_else(IntoResponse::into_response, |list| {
            answers::paged(Value::Array(list), &answers::Page::default()).into_response()
        });
    }
    let Some((company, path)) = split(uri.path()) else {
        return not_found();
    };
    let Some(mut path) = table::read_once(&path) else {
        return Reply::refused(
            StatusCode::BAD_REQUEST,
            "invalid",
            "Adresa are un semn care nu este al unui număr sau al unui cod",
        )
        .into_response();
    };
    let operation = match TABLE.find(method, &path) {
        Ok(operation) => operation,
        Err(reply) => return reply.into_response(),
    };
    let (page, query) = match answers::Page::read(uri.query().unwrap_or_default()) {
        Ok(read) => read,
        Err(text) => {
            return Reply::refused(StatusCode::BAD_REQUEST, "invalid", &text).into_response();
        }
    };
    if !query.is_empty() {
        path = format!("{path}?{query}");
    }
    let Some(trial) = is_trial(headers) else {
        return Reply::refused(
            StatusCode::BAD_REQUEST,
            "invalid",
            "Antetul Check-Only este true sau false",
        )
        .into_response();
    };
    let call = Call {
        key,
        method: method.clone(),
        company,
        path,
        body,
        kind: text(headers, "content-type"),
        confirmed: text(headers, "confirmed"),
        trial,
        approved: None,
    };
    if operation.only_reads() {
        return match page.since.clone().zip(operation.record) {
            _ if method != Method::GET => gateway.run(call).await.into_response(),
            Some((moment, what)) => {
                let company = call.company.clone();
                let changed = in_thread(gateway, move |gateway| {
                    lock(&gateway.companies)
                        .ledger(&company)
                        .and_then(|l| l.changed_since(what, &moment))
                        .map_err(internal)
                })
                .await;
                match changed {
                    Ok(changed) => {
                        let reply = gateway.run(call).await;
                        answers::page_of(reply, &page, Some(&changed)).into_response()
                    }
                    Err(reply) => reply.into_response(),
                }
            }
            None if page.since.is_some() => Reply::refused(
                StatusCode::BAD_REQUEST,
                "invalid",
                "La această listă nu se știe ce s-a modificat. Folosiți /changes",
            )
            .into_response(),
            None => {
                let reply = gateway.run(call).await;
                answers::page_of(reply, &page, None).into_response()
            }
        };
    }
    gateway
        .change(
            call,
            operation,
            text(headers, "idempotency-key"),
            text(headers, "reason"),
        )
        .await
        .into_response()
}

impl Gateway {
    /// The companies that a key may see.
    pub(super) fn list_companies(&self, key: &ApiKey) -> std::result::Result<Vec<Value>, Reply> {
        let account = self.account(key)?;
        let all = lock(&self.companies).list().map_err(internal)?;
        Ok(all
            .into_iter()
            .filter(|c| Self::open_to(key, &c.code))
            .filter(|c| account.check(Some(&c.code), &[], Right::Read).is_ok())
            .map(|c| {
                json!({ "code": c.code, "name": c.name, "tax_code": c.tax_code, "blocked": c.blocked })
            })
            .collect())
    }

    /// A request that changes something: once only for each repeat key, and through a person
    /// when an assistant asks for what cannot be taken back.
    pub(super) async fn change(
        self: &Arc<Self>,
        call: Call,
        operation: &'static Operation,
        repeat: Option<String>,
        why: Option<String>,
    ) -> Response {
        if repeat.as_ref().is_some_and(|name| name.len() > MOST_NAMED) && !call.trial {
            return Reply::refused(
                StatusCode::BAD_REQUEST,
                "invalid",
                "Idempotency-Key are cel mult 200 de caractere",
            )
            .into_response();
        }
        let (reply, again) = self.change_named(call, operation, repeat, why).await;
        if again {
            return ([("idempotent-replayed", "true")], reply).into_response();
        }
        reply.into_response()
    }

    /// The same, with the answer itself, and whether it is the one of an earlier request.
    pub(super) async fn change_named(
        self: &Arc<Self>,
        call: Call,
        operation: &'static Operation,
        repeat: Option<String>,
        why: Option<String>,
    ) -> (Reply, bool) {
        let Some(name) = repeat.filter(|_| !call.trial) else {
            return (self.change_once(call, operation, why).await, false);
        };
        // The answers to questions are not part of it: the same request comes back with them.
        let request = Blake2s256::new()
            .chain_update(call.method.as_str())
            .chain_update([0])
            .chain_update(&call.company)
            .chain_update([0])
            .chain_update(&call.path)
            .chain_update([0])
            .chain_update(&call.body)
            .finalize()
            .to_vec();
        let (gateway, sent) = (self.clone(), call.clone());
        let work = async move { gateway.change_once(sent, operation, why).await };
        self.once(call, operation, name, request, work).await
    }

    /// Does the work of a request once for each repeat key. `call` says who may hear the answer
    /// again.
    pub(super) async fn once(
        self: &Arc<Self>,
        call: Call,
        operation: &'static Operation,
        name: String,
        request: Vec<u8>,
        work: impl Future<Output = Reply> + Send + 'static,
    ) -> (Reply, bool) {
        // The request goes on also when the other side hangs up in the middle of it, from the
        // first note about it to the last.
        let gateway = self.clone();
        let done = tokio::spawn(gateway.noted(call, operation, name, request, work));
        done.await
            .unwrap_or_else(|_| (internal(Error::Refused("eroare a programului")), false))
    }

    async fn noted(
        self: Arc<Self>,
        call: Call,
        operation: &'static Operation,
        name: String,
        request: Vec<u8>,
        work: impl Future<Output = Reply> + Send,
    ) -> (Reply, bool) {
        let key = call.key.id;
        let begun = {
            let name = name.clone();
            in_thread(&self, move |gateway| {
                gateway
                    .store()
                    .begin(key, &name, &request)
                    .map_err(internal)
            })
            .await
        };
        match begun {
            Err(reply) => return (reply, false),
            Ok(Repeat::New) => {}
            Ok(Repeat::Done { status, body }) => {
                let reply = Reply {
                    status: StatusCode::from_u16(status).unwrap_or(StatusCode::OK),
                    kind: "application/json".to_owned(),
                    name: None,
                    body: Bytes::from(body),
                };
                let heard = in_thread(&self, move |g| g.heard_again(&call, operation, reply));
                return match heard.await {
                    Ok(reply) => (reply, true),
                    Err(reply) => (reply, false),
                };
            }
            Ok(Repeat::Unknown) => {
                let refused = Reply::refused(
                    StatusCode::CONFLICT,
                    "in_progress",
                    "Aceeași cerere este în lucru sau s-a întrerupt. Căutați înregistrarea înainte să o trimiteți cu alt Idempotency-Key",
                );
                return (refused, false);
            }
            Ok(Repeat::Other) => {
                let refused = Reply::refused(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "other_request",
                    "Acest Idempotency-Key a fost folosit pentru altă cerere",
                );
                return (refused, false);
            }
        }
        let reply = work.await;
        // Only what was done is kept. What was refused changed nothing.
        let text = String::from_utf8_lossy(&reply.body).into_owned();
        let kept =
            (reply.status.is_success() && reply.is_json()).then(|| (reply.status.as_u16(), text));
        // After a fault of the program nobody knows how far it went.
        if reply.status.is_server_error() {
            return (reply, false);
        }
        let kept = if reply.status.is_success() {
            Some(kept.unwrap_or_else(|| (200, "null".to_owned())))
        } else {
            None
        };
        let noted = in_thread(&self, move |gateway| {
            gateway
                .store()
                .end(key, &name, kept.as_ref().map(|(s, b)| (*s, b.as_str())))
                .map_err(internal)
        })
        .await;
        if let Err(error) = noted {
            eprintln!("API: {}", error.status);
        }
        (reply, false)
    }

    /// The kept answer of a request goes only to who could still send that request.
    fn heard_again(
        &self,
        call: &Call,
        operation: &Operation,
        kept: Reply,
    ) -> std::result::Result<Reply, Reply> {
        let account = self.account(&call.key)?;
        let allowed = Self::open_to(&call.key, &call.company)
            && (call.key.personal || !operation.personal)
            && match self.allows(&account, call, operation) {
                Ok(()) => true,
                // The record can be gone since then, by this same request, and nobody knows any
                // more on which screen it was.
                Err(
                    Error::UnknownRecord(_) | Error::UnknownEntry(_) | Error::UnknownAccount(_),
                ) => {
                    let open = |s: &String| !call.key.personal && PERSONAL.contains(&s.as_str());
                    kept.value().is_null()
                        || account.denied_screens.iter().all(open)
                            && account.restriction(&call.company).is_none()
                }
                Err(_) => false,
            };
        if allowed && !call.key.personal {
            Ok(answers::masked(kept))
        } else if allowed {
            Ok(kept)
        } else {
            Err(Reply::refused(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Cheia nu mai are dreptul pentru această cerere",
            ))
        }
    }

    pub(super) async fn change_once(
        self: &Arc<Self>,
        call: Call,
        operation: &'static Operation,
        why: Option<String>,
    ) -> Reply {
        if let Some(refused) = answers::cover_sent_back(&call.body) {
            return refused;
        }
        let call = match in_thread(self, move |g| Ok(g.with_what_is_covered(call, operation))).await
        {
            Ok(call) => call,
            Err(reply) => return reply,
        };
        if call.key.kind == KeyKind::Program || call.trial {
            return self.run(call).await;
        }
        // The rights first: what the key may not ask for does not go to a person either.
        if !Self::open_to(&call.key, &call.company) || operation.personal && !call.key.personal {
            return self.run(call).await;
        }
        let waits = {
            let call = call.clone();
            in_thread(self, move |gateway| {
                gateway.waits(&call, operation).map_err(internal)
            })
            .await
        };
        match waits {
            Err(reply) => return reply,
            Ok(true) => {}
            Ok(false) => {
                let reply = self.run(call.clone()).await;
                // The books themselves say that it is no draft, alone or in a list of reasons.
                let counts = libreconta_core::guard::needs_a_person().to_string();
                let said = reply.value()["error"].as_str().map(str::to_owned);
                if reply.status.is_success() || said.is_none_or(|s| !s.contains(&counts)) {
                    return reply;
                }
            }
        }
        in_thread(self, move |gateway| {
            if let Err(error) = gateway.may_ask(&call, operation) {
                let text = error.to_string();
                return Err(Reply::refused(StatusCode::FORBIDDEN, "forbidden", &text));
            }
            gateway
                .ask_person(&call, operation, why.as_deref().unwrap_or_default())
                .map(|told| Reply::json(StatusCode::ACCEPTED, &told))
                .map_err(|e| {
                    Reply::refused(StatusCode::UNPROCESSABLE_ENTITY, "invalid", &e.to_string())
                })
        })
        .await
        .unwrap_or_else(|reply| reply)
    }

    /// A body replaces the whole record, and what it leaves out becomes empty. A field that this
    /// key sees covered cannot be sent back, so it goes along as it is kept.
    fn with_what_is_covered(&self, mut call: Call, operation: &Operation) -> Call {
        let path = call.path.split('?').next().unwrap_or_default();
        let stand = operation.replaces(path).filter(|_| !call.key.personal);
        let sent = stand.zip(serde_json::from_slice::<Value>(&call.body).ok());
        let Some((stand, mut sent)) = sent else {
            return call;
        };
        let kept = lock(&self.companies)
            .ledger(&call.company)
            .and_then(|ledger| ledger.texts_of(&stand));
        if let (Some(fields), Ok(kept)) = (sent.as_object_mut(), kept) {
            let sent_fields = fields.len();
            for (name, text) in kept {
                if !fields.contains_key(&name) && answers::is_covered(&name, &text) {
                    fields.insert(name, json!(text));
                }
            }
            if fields.len() > sent_fields {
                call.body = Bytes::from(sent.to_string());
            }
        }
        call
    }

    /// Removes the draft that the same request of an assistant began and could not finish. The
    /// right to delete is not needed for that: nobody else has seen the draft.
    pub(super) async fn take_back(&self, key: &ApiKey, company: &str, id: &Value) {
        let Ok(mut account) = self.account(key) else {
            return;
        };
        account.rights.delete = true;
        let reply = self
            .run(Call {
                key: key.clone(),
                method: Method::DELETE,
                company: company.to_owned(),
                path: format!("/documents/{id}"),
                body: Bytes::new(),
                kind: None,
                confirmed: None,
                trial: false,
                approved: Some(account),
            })
            .await;
        if !reply.status.is_success() {
            eprintln!("asistent: documentul {id} a rămas fără linii");
        }
    }

    /// An assistant asks a person only for what its key allows at all. The same is looked at
    /// again when the person approves: the key can have lost the right since.
    fn may_ask(&self, call: &Call, operation: &Operation) -> Result<()> {
        const NO_RIGHT: Error = Error::Refused("Cheia nu are dreptul pentru această cerere");
        if !Self::open_to(&call.key, &call.company) || operation.personal && !call.key.personal {
            return Err(NO_RIGHT);
        }
        let account = self
            .account(&call.key)
            .map_err(|_| Error::Refused("Utilizatorul cheii nu mai există"))?;
        self.allows(&account, call, operation)
            .map_err(|error| match error {
                Error::Database(_) | Error::Io(_) => error,
                _ => NO_RIGHT,
            })
    }

    /// Refuses what this account could not send from the screens.
    fn allows(&self, account: &Account, call: &Call, operation: &Operation) -> Result<()> {
        let (path, query) = call.path.split_once('?').unwrap_or((&call.path, ""));
        access::may(
            account,
            &self.companies,
            operation.path,
            &call.company,
            &call.method,
            operation.parameters(path),
            query,
            serde_json::from_slice(&call.body).ok(),
        )
    }
}

pub(super) fn routes(gateway: Arc<Gateway>) -> Router {
    Router::new()
        .route("/api/v1", get(answers::about))
        .route(
            "/api/v1/openapi.json",
            get(|| async { Json(table::openapi()) }),
        )
        .route("/api/v1/docs", get(answers::docs))
        .route("/api/v1/{*rest}", any(pass))
        .route("/mcp", any(mcp::mcp))
        .with_state(gateway)
}
