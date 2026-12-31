//! The connection to REGES-ONLINE and the screens around it: the connection data, the
//! protocol of the public API (github.com/reges-ro/integrare, commit 8b8021b, read
//! 27.12.2026), the import of exported XML, the history filled from the employees and the
//! documents of a line. Sending is off until an administrator turns it on, and this crate
//! has no HTTP client: a caller gives one as `RegesHttp`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use chrono::{Days, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::company::{Company, has_valid_control_digit};
use crate::employee::{Contract, Employee};
use crate::hr::Template;
use crate::ledger::{Actor, Ledger, log, put_setting};
use crate::localities::siruta_of;
use crate::money::Money;
use crate::reges::{
    NewOperation, OperationData, RegesData, RegesKnown, RegesRecord, RegesResult, RegesTransport,
    person_summary,
};
use crate::xml::{self, Node};
use crate::{Error, Result};

const LISTS: &str = include_str!("../data/reges-lists.tsv");

/// The API and its sign-on. The documentation names the test hosts on `.org`; the live
/// ones are the same names on `.ro`.
pub const API_URL: &str = "https://api.inspectiamuncii.ro";
pub const TOKEN_URL: &str =
    "https://sso.inspectiamuncii.ro/realms/API/protocol/openid-connect/token";
const CLIENT_ID: &str = "reges-api";
/// Larger answers than this are refused by the client.
pub const ANSWER_LIMIT: usize = 4 * 1024 * 1024;
/// Messages read from the queue at a time, and at most how many times in one request.
const BATCH: usize = 50;
const BATCHES: usize = 20;

/// One HTTPS request. The implementation checks the certificate, gives up after a timeout,
/// follows no redirect and refuses an answer over `ANSWER_LIMIT` bytes. It logs neither
/// the headers nor the body.
pub trait RegesHttp {
    fn post(
        &self,
        url: &str,
        bearer: Option<&str>,
        content_type: &str,
        body: &[u8],
    ) -> Result<(u16, Vec<u8>)>;
}

/// What the program has until an HTTP client is added.
pub struct NoHttp;

impl RegesHttp for NoHttp {
    fn post(&self, _: &str, _: Option<&str>, _: &str, _: &[u8]) -> Result<(u16, Vec<u8>)> {
        Err(Error::Refused(
            "Programul nu are încă un client HTTPS pentru REGES. Generați fișierul de mesaje \
             și încărcați datele din portalul REGES",
        ))
    }
}

/// The connection data as the screen sends it. An empty password or secret keeps the one
/// that is stored.
// No `Debug`: it would print the password.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RegesConnection {
    /// `ID angajator`.
    pub employer_id: String,
    pub user: String,
    pub password: String,
    pub client_secret: String,
    /// Records are sent from this date.
    pub since: Option<NaiveDate>,
    pub enabled: bool,
}

/// The connection data as the screen reads it: never the password or the secret.
#[derive(Debug, Clone, Default, Serialize)]
pub struct RegesSetup {
    pub employer_id: String,
    pub user: String,
    pub has_password: bool,
    pub has_secret: bool,
    pub since: Option<NaiveDate>,
    pub enabled: bool,
}

/// One answer of the service as it is kept.
#[derive(Debug, Clone, Serialize)]
pub struct RegesMessage {
    pub id: i64,
    pub operation: Option<i64>,
    pub employee: Option<i64>,
    pub name: String,
    pub kind: String,
    pub received: String,
    pub receipt: String,
    pub success: bool,
    pub description: String,
    pub reference: String,
}

/// A code of a list of the register with its name.
#[derive(Debug, Clone, Serialize)]
pub struct Named {
    pub list: &'static str,
    pub code: &'static str,
    pub name: &'static str,
}

pub fn reges_lists() -> Vec<Named> {
    LISTS
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|line| {
            let mut fields = line.split('\t');
            Some(Named {
                list: fields.next()?,
                code: fields.next()?,
                name: fields.next()?,
            })
        })
        .collect()
}

fn ground_name(code: &str) -> &str {
    reges_lists()
        .into_iter()
        .find(|n| n.code == code && matches!(n.list, "suspension" | "termination"))
        .map_or(code, |n| n.name)
}

/// Percent-encoding of one form value.
fn form_value(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The elements with a name, anywhere under a node.
fn find_all<'a>(node: &'a Node, name: &str, found: &mut Vec<&'a Node>) {
    for child in &node.children {
        if child.name == name {
            found.push(child);
        } else {
            find_all(child, name, found);
        }
    }
}

/// The client of the service for one company.
pub struct RegesOnline<'a> {
    http: &'a dyn RegesHttp,
    connection: RegesConnection,
    token: RefCell<Option<String>>,
    /// How many messages of the last batch wait for `CommitReadBatch`.
    unread: Cell<usize>,
}

impl<'a> RegesOnline<'a> {
    pub fn new(http: &'a dyn RegesHttp, connection: RegesConnection) -> Self {
        RegesOnline {
            http,
            connection,
            token: RefCell::new(None),
            unread: Cell::new(0),
        }
    }

    fn token(&self) -> Result<String> {
        if let Some(token) = self.token.borrow().clone() {
            return Ok(token);
        }
        let c = &self.connection;
        let body = format!(
            "grant_type=password&client_id={CLIENT_ID}&client_secret={}&username={}&password={}",
            form_value(&c.client_secret),
            form_value(&c.user),
            form_value(&c.password)
        );
        let (status, answer) = self.http.post(
            TOKEN_URL,
            None,
            "application/x-www-form-urlencoded",
            body.as_bytes(),
        )?;
        let token = (status == 200)
            .then(|| serde_json::from_slice::<serde_json::Value>(&answer).ok())
            .flatten()
            .and_then(|v| v.get("access_token")?.as_str().map(str::to_owned))
            .ok_or(Error::Refused(
                "REGES nu a acceptat datele de conectare. Verificați utilizatorul și parola API",
            ))?;
        *self.token.borrow_mut() = Some(token.clone());
        Ok(token)
    }

    fn call(&self, path: &str, body: &[u8]) -> Result<(u16, Vec<u8>)> {
        let token = self.token()?;
        let (status, answer) = self.http.post(
            &format!("{API_URL}{path}"),
            Some(&token),
            "application/xml",
            body,
        )?;
        if answer.len() > ANSWER_LIMIT {
            return Err(Error::TooLarge);
        }
        Ok((status, answer))
    }

    fn read_queue(&self, query: &str) -> Result<Vec<RegesResult>> {
        let params = format!("<BatchParams><Messages>{BATCH}</Messages></BatchParams>");
        let (status, answer) =
            self.call(&format!("/api/Status/ReadBatch{query}"), params.as_bytes())?;
        // No content: the queue has nothing new.
        if status == 204 || status == 404 {
            return Ok(Vec::new());
        }
        if status != 200 {
            return Err(Error::Invalid(format!(
                "REGES a răspuns cu eroarea HTTP {status}"
            )));
        }
        let root = xml::parse(&answer)?;
        let mut messages = Vec::new();
        if root.child("Result").is_some() {
            messages.push(&root);
        } else {
            for name in ["MessageResult", "Message", "MessageResponse"] {
                find_all(&root, name, &mut messages);
            }
        }
        Ok(messages
            .into_iter()
            .filter_map(|m| {
                let result = m.child("Result")?;
                Some(RegesResult {
                    receipt: m.value("ResponseId").to_owned(),
                    success: result.value("Code") == "SUCCES",
                    description: result.value("Description").chars().take(500).collect(),
                    reference: Some(result.value("Ref").to_owned()).filter(|r| !r.is_empty()),
                })
            })
            .collect())
    }

    fn commit(&self, query: &str, count: usize) -> Result<()> {
        let params = format!("<BatchParams><Messages>{count}</Messages></BatchParams>");
        let (status, _) = self.call(
            &format!("/api/Status/CommitReadBatch{query}"),
            params.as_bytes(),
        )?;
        if !(200..300).contains(&status) {
            return Err(Error::Invalid(format!(
                "REGES nu a confirmat citirea mesajelor (HTTP {status})"
            )));
        }
        Ok(())
    }
}

impl RegesTransport for RegesOnline<'_> {
    /// Gives the `ResponseId` of the queued message.
    fn send(&self, message: &[u8]) -> Result<String> {
        let root = xml::parse(message)?;
        let path = match root.value("Header/Operation") {
            "InregistrareSalariat" | "ModificareSalariat" => "/api/Salariat",
            "PropunereMutareContract" => "/api/Mutare/Propunere",
            "PropunereDetasareContract" => "/api/Detasare/Propunere",
            _ => "/api/Contract",
        };
        let (status, answer) = self.call(path, message)?;
        // The text of a refusal may repeat personal data, so it does not travel on.
        if status != 200 {
            return Err(Error::Invalid(format!(
                "REGES nu a primit mesajul (HTTP {status}). Verificați câmpurile operației"
            )));
        }
        let response = xml::parse(&answer)?;
        let receipt = response.value("ResponseId");
        if receipt.is_empty() || receipt.chars().all(|c| c == '0' || c == '-') {
            return Err(Error::Refused("REGES nu a acceptat mesajul"));
        }
        Ok(receipt.to_owned())
    }

    fn poll(&self) -> Result<Vec<RegesResult>> {
        let results = self.read_queue("")?;
        self.unread.set(results.len());
        Ok(results)
    }

    /// Another consumer of the queue reads it from the start.
    fn poll_all(&self) -> Result<Vec<RegesResult>> {
        let stamp = chrono::Utc::now().timestamp_millis();
        let query = format!("?consumerId={stamp}");
        let mut all = Vec::new();
        for _ in 0..BATCHES {
            let batch = self.read_queue(&query)?;
            let count = batch.len();
            if count == 0 {
                break;
            }
            self.commit(&query, count)?;
            all.extend(batch);
        }
        Ok(all)
    }

    fn acknowledge(&self, _: usize) -> Result<()> {
        match self.unread.replace(0) {
            0 => Ok(()),
            count => self.commit("", count),
        }
    }
}

/// A contract or an employee of an exported file.
#[derive(Debug, Default, Clone)]
struct Exported {
    person_ref: String,
    contract_ref: String,
    cnp: String,
    name: String,
    first_name: String,
    number: String,
    salary: Option<Money>,
    cor: String,
    contract_date: Option<NaiveDate>,
    start: Option<NaiveDate>,
    hours: Option<u32>,
    ended: Option<NaiveDate>,
}

fn day(text: &str) -> Option<NaiveDate> {
    text.get(..10)?.parse().ok()
}

/// Walks an export. A person is an element with `Cnp`, a contract one with
/// `NumarContract`; each takes the reference of the nearest element above it.
fn walk(
    node: &Node,
    person_ref: &str,
    contract_ref: &str,
    people: &mut Vec<Exported>,
    contracts: &mut Vec<Exported>,
) {
    let own = |name: &str| node.value(&format!("{name}/Id")).to_owned();
    let person_ref = match own("ReferintaSalariat") {
        id if id.is_empty() => person_ref.to_owned(),
        id => id,
    };
    let contract_ref = match own("ReferintaContract") {
        id if id.is_empty() => contract_ref.to_owned(),
        id => id,
    };
    let text = |name: &str| node.value(name).to_owned();
    if node.child("Cnp").is_some() {
        people.push(Exported {
            person_ref: person_ref.clone(),
            cnp: text("Cnp"),
            name: text("Nume"),
            first_name: text("Prenume"),
            ..Exported::default()
        });
    }
    if node.child("NumarContract").is_some() {
        let ended = node
            .child("StareCurenta")
            .map_or("", |s| s.value("DataIncetare"));
        contracts.push(Exported {
            person_ref: person_ref.clone(),
            contract_ref: contract_ref.clone(),
            number: text("NumarContract"),
            salary: node
                .value("Salariu")
                .parse::<i64>()
                .ok()
                .filter(|v| (0..1_000_000_000).contains(v))
                .map(|lei| Money::from_bani(lei * 100)),
            cor: text("Cor/Cod"),
            contract_date: day(node.value("DataContract")),
            start: day(node.value("DataInceputContract")),
            hours: (node.value("TimpMunca/IntervalTimp") != "OrePeLuna")
                .then(|| node.value("TimpMunca/Durata").parse::<u32>().ok())
                .flatten()
                .map(|h| if h > 8 { h / 5 } else { h }),
            ended: day(ended),
            ..Exported::default()
        });
    }
    for child in &node.children {
        walk(child, &person_ref, &contract_ref, people, contracts);
    }
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct RegesImported {
    pub updated: usize,
    pub added: usize,
    /// Contracts of the files that could not be matched or added, by number.
    pub skipped: Vec<String>,
    /// The newest date on which one of the files says that it was generated.
    pub generated: Option<NaiveDate>,
}

/// What `Preluare în istoric` added and what it could not.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Pushed {
    pub added: usize,
    pub missing: Vec<String>,
}

impl Ledger {
    pub fn reges_messages_kept(&self) -> Result<Vec<RegesMessage>> {
        let mut statement = self.conn.prepare(
            "SELECT m.id, m.operation, o.employee,
                 coalesce(e.name || ' ' || e.first_name, ''), coalesce(o.operation, ''),
                 m.received, m.receipt, m.success, m.description, m.reference
             FROM reges_message m LEFT JOIN reges_operation o ON o.id = m.operation
             LEFT JOIN employee e ON e.id = o.employee ORDER BY m.id DESC",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(RegesMessage {
                id: r.get(0)?,
                operation: r.get(1)?,
                employee: r.get(2)?,
                name: r.get(3)?,
                kind: r.get(4)?,
                received: r.get(5)?,
                receipt: r.get(6)?,
                success: r.get(7)?,
                description: r.get(8)?,
                reference: r.get(9)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Reads the files that REGES exports. Contracts are matched by number, people by
    /// CNP. Existing ones are updated after a confirmation, new ones are added.
    pub fn import_reges(
        &mut self,
        actor: &Actor,
        county: &str,
        files: &[String],
    ) -> Result<RegesImported> {
        // One file for each of the three types.
        if files.len() > 3 {
            return Err(Error::TooLarge);
        }
        let (mut people, mut contracts) = (Vec::new(), Vec::new());
        let mut generated = None;
        for file in files {
            let root = xml::parse(file.as_bytes())?;
            // The header of the register, as in its messages.
            generated = generated.max(day(root.value("Header/Timestamp")));
            walk(&root, "", "", &mut people, &mut contracts);
        }
        if contracts.is_empty() && people.is_empty() {
            return Err(Error::Refused(
                "Fișierele nu conțin salariați sau contracte în forma REGES",
            ));
        }
        if contracts.len() > 5_000 || people.len() > 5_000 {
            return Err(Error::TooLarge);
        }
        let employees = self.employees()?;
        let matched = |c: &Exported| employees.iter().find(|e| e.contract_number == c.number);
        let known = contracts.iter().filter(|c| matched(c).is_some()).count();
        actor.confirm(format!(
            "Se actualizează {known} contracte existente și se adaugă {} din REGES. Continuați?",
            contracts.len() - known
        ))?;
        let tx = self.write()?;
        let lines: i64 = tx.query_row(
            "SELECT coalesce(max(id), 0) FROM reges_operation",
            [],
            |r| r.get(0),
        )?;
        let mut result = RegesImported {
            generated,
            ..RegesImported::default()
        };
        for c in &contracts {
            let person = people
                .iter()
                .find(|p| !p.person_ref.is_empty() && p.person_ref == c.person_ref)
                .or_else(|| (people.len() == 1).then(|| &people[0]));
            let found = matched(c);
            // A contract of another person under the same number is not overwritten.
            let other = found
                .zip(person)
                .is_some_and(|(e, p)| !e.cnp.is_empty() && !p.cnp.is_empty() && e.cnp != p.cnp);
            if other {
                result.skipped.push(c.number.clone());
                continue;
            }
            let employee = match (found, person) {
                (Some(old), _) => {
                    let mut changed: Employee = old.clone();
                    changed.salary = c.salary.unwrap_or(changed.salary);
                    if !c.cor.is_empty() {
                        changed.cor_code = c.cor.clone();
                    }
                    changed.contract_date = c.contract_date.or(changed.contract_date);
                    changed.hired = c.start.or(changed.hired);
                    if let Some(hours) = c.hours.filter(|h| (1..=8).contains(h)) {
                        changed.daily_hours = hours;
                    }
                    changed.last_day = c
                        .ended
                        .and_then(|d| d.checked_sub_days(Days::new(1)))
                        .or(changed.last_day);
                    result.updated += 1;
                    self.put_employee(&tx, actor, county, Some(old.id), &changed)?
                }
                (None, Some(p))
                    if c.start.is_some()
                        && !c.number.is_empty()
                        && !p.name.is_empty()
                        && !p.first_name.is_empty()
                        && has_valid_control_digit(&p.cnp) =>
                {
                    let new = Employee {
                        name: p.name.clone(),
                        first_name: p.first_name.clone(),
                        cnp: p.cnp.clone(),
                        contract_number: c.number.clone(),
                        contract_date: c.contract_date,
                        hired: c.start,
                        salary: c.salary.unwrap_or_default(),
                        cor_code: c.cor.clone(),
                        daily_hours: c.hours.filter(|h| (1..=8).contains(h)).unwrap_or(8),
                        last_day: c.ended.and_then(|d| d.checked_sub_days(Days::new(1))),
                        ..Employee::default()
                    };
                    result.added += 1;
                    self.put_employee(&tx, actor, county, None, &new)?
                }
                _ => {
                    result.skipped.push(c.number.clone());
                    continue;
                }
            };
            let mut record = self.reges_record(employee.id)?;
            if !c.person_ref.is_empty() {
                record.employee_ref = c.person_ref.clone();
            }
            if !c.contract_ref.is_empty() {
                record.contract_ref = c.contract_ref.clone();
            }
            // The file says what REGES holds, whatever the history says.
            record.data.known = RegesKnown {
                after: lines,
                content: Some(self.content_of(&employee)?),
                person: person_summary(&employee),
            };
            self.put_reges_record(&record)?;
        }
        // `Date de conectare` shows it until the next import.
        let shown = serde_json::json!({ "generated": generated }).to_string();
        put_setting(&tx, "screen_reges_import", &shown)?;
        let detail = format!("{} actualizate, {} adăugate", result.updated, result.added);
        log(&tx, actor, "import REGES", &detail)?;
        tx.commit()?;
        Ok(result)
    }

    /// Adds to the history what changed in `Salariați` since the last operation, or since
    /// the identifiers were imported or typed: new people and contracts, changed contracts
    /// and person data. Fields new in REGES that are empty get their default once.
    pub fn push_reges_history(
        &mut self,
        actor: &Actor,
        county: &str,
        city: &str,
        on: NaiveDate,
    ) -> Result<Pushed> {
        let tx = self.write()?;
        let operations = self.reges_operations()?;
        let mut result = Pushed::default();
        for who in self.employees()? {
            if who.contract != Contract::Permanent {
                continue;
            }
            let record = self.reges_record(who.id)?;
            let mine: Vec<_> = operations.iter().filter(|o| o.employee == who.id).collect();
            let has = |name: &str| mine.iter().any(|o| o.operation == name);
            let content = self.content_of(&who)?;
            let known = &record.data.known;
            let newer = || mine.iter().rev().filter(|o| o.id > known.after);
            let last_content = newer()
                .find_map(|o| o.data.content.clone())
                .or_else(|| known.content.clone());
            let last_person = newer()
                .map(|o| o.data.person.as_str())
                .chain([known.person.as_str()])
                .find(|p| !p.is_empty());
            let mut kept = filled(record.clone(), county, city);
            // Identifiers with nothing to compare with, as those saved by an earlier
            // version: what is there now counts as registered.
            if !record.employee_ref.is_empty() && last_person.is_none() {
                kept.data.known.person = person_summary(&who);
            }
            if !record.contract_ref.is_empty() && last_content.is_none() {
                kept.data.known.content = Some(content.clone());
            }
            self.put_reges_record(&kept)?;
            let mut wanted: Vec<&str> = Vec::new();
            let gone = who.last_day.is_some_and(|d| d < on);
            if record.employee_ref.is_empty() && !has("InregistrareSalariat") {
                wanted.push("InregistrareSalariat");
            } else if last_person.is_some_and(|p| p != person_summary(&who)) {
                wanted.push("ModificareSalariat");
            }
            if record.contract_ref.is_empty() && !has("AdaugareContract") {
                if !gone {
                    wanted.push("AdaugareContract");
                }
            } else if last_content.is_some_and(|c| c != content) {
                wanted.push("ModificareContract");
            }
            for operation in wanted {
                let new = NewOperation {
                    employee: who.id,
                    operation: operation.to_owned(),
                    recorded: on,
                    data: OperationData::default(),
                };
                match self.put_reges_operation(&tx, actor, county, &new) {
                    Ok(_) => result.added += 1,
                    Err(Error::Report(lines)) => result.missing.extend(lines),
                    Err(other) => return Err(other),
                }
            }
            if gone && !has("IncetareContract") {
                result.missing.push(format!(
                    "{}: adăugați operația de încetare și alegeți temeiul",
                    who.code
                ));
            }
        }
        log(
            &tx,
            actor,
            "preluare istoric REGES",
            &result.added.to_string(),
        )?;
        tx.commit()?;
        Ok(result)
    }

    /// `Act adițional` of a history line, or `Decizie de încetare` for a termination.
    pub fn reges_document(
        &self,
        company: &Company,
        operation: i64,
        on: NaiveDate,
    ) -> Result<Template> {
        let line = self.reges_operation(operation)?;
        let data = &line.data;
        let mut values: BTreeMap<&str, String> = BTreeMap::new();
        let ro = |d: NaiveDate| d.format("%d.%m.%Y").to_string();
        let key = match line.operation.as_str() {
            "IncetareContract" => {
                if let Some(day) = data.effective {
                    values.insert("data_incetare", ro(day));
                }
                values.insert("temei", ground_name(&data.ground).to_owned());
                "termination"
            }
            "SuspendareContract" => {
                if let Some(from) = data.effective {
                    let to = data
                        .end
                        .map_or_else(String::new, |d| format!(" - {}", ro(d)));
                    values.insert("perioada", format!("{}{to}", ro(from)));
                }
                values.insert("temei", ground_name(&data.ground).to_owned());
                "suspension"
            }
            _ => {
                values.insert("data_modificare", ro(line.recorded));
                if let Some(c) = &data.content {
                    values.insert(
                        "modificare",
                        format!(
                            "cod COR {}, salariul de bază brut {} lei, {} ore pe zi.",
                            c.cor_code, c.salary, c.daily_hours
                        ),
                    );
                }
                "addendum"
            }
        };
        self.contract_document(company, line.employee, key, on, values)
    }

    /// The events of one contract in the order of their dates, each with the time that
    /// passed until the next one.
    pub fn contract_evolution(&self, employee: i64, on: NaiveDate) -> Result<Vec<Event>> {
        let who = self.register_employee(employee)?;
        let mut events: Vec<(NaiveDate, String)> = Vec::new();
        if let Some(hired) = who.hired {
            events.push((hired, "Început de contract".to_owned()));
        }
        for change in self.salary_history(who.id)? {
            events.push((
                change.since,
                format!(
                    "Funcția {}, cod COR {}, salariu {} lei, {} ore pe zi",
                    change.job, change.cor_code, change.salary, change.daily_hours
                ),
            ));
        }
        for leave in self.leaves()? {
            use crate::employee::LeaveKind;
            let text = match leave.kind {
                LeaveKind::Suspension => "Suspendare",
                LeaveKind::Unpaid => "Concediu fără plată",
                LeaveKind::ChildCare => "Concediu pentru creșterea copilului",
                LeaveKind::Technical | LeaveKind::TechnicalOug30 => "Șomaj tehnic",
                _ => continue,
            };
            if leave.employee == who.id {
                let until = leave.to.format("%d.%m.%Y");
                events.push((leave.from, format!("{text} până la {until}")));
            }
        }
        for line in self.reges_operations()? {
            if line.employee != who.id {
                continue;
            }
            if let Some(day) = line.data.effective
                && line.operation != "SuspendareContract"
            {
                let name = crate::reges::OPERATIONS
                    .iter()
                    .find(|o| o.0 == line.operation)
                    .map_or(line.operation.as_str(), |o| o.1);
                events.push((day, format!("{name} {}", ground_name(&line.data.ground))));
            }
        }
        if let Some(end) = who.last_day {
            events.push((end, "Ultima zi de lucru".to_owned()));
        }
        events.sort();
        let last = who.last_day.map_or(on, |l| l.min(on));
        let starts: Vec<NaiveDate> = events.iter().map(|e| e.0).collect();
        Ok(events
            .into_iter()
            .enumerate()
            .map(|(at, (from, text))| {
                let to = starts
                    .get(at + 1)
                    .and_then(|next| next.checked_sub_days(Days::new(1)))
                    .unwrap_or(last)
                    .max(from);
                Event {
                    from,
                    to,
                    days: (to - from).num_days() + 1,
                    text,
                }
            })
            .collect())
    }
}

/// One interval of the contract.
#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// Calendar days of the interval.
    pub days: i64,
    pub text: String,
}

/// The fields that REGES added, filled where they are empty.
pub(crate) fn filled(mut record: RegesRecord, county: &str, city: &str) -> RegesRecord {
    let data: &mut RegesData = &mut record.data;
    for (field, value) in [
        (&mut data.study_level, "NA"),
        (&mut data.distribution, "Zilnic"),
        (&mut data.workplace, "Fix"),
        (&mut data.county, county),
    ] {
        if field.is_empty() {
            value.clone_into(field);
        }
    }
    data.siruta = data.siruta.or_else(|| siruta_of(county, city));
    record
}
