//! Routes of sending by e-mail through the SMTP server of a company: the page "Mail" of the
//! maintenance, one message, one for each partner, and the report of the automatic
//! e-Factura sending. Without a server the browser makes drafts, as before.
//!
//! The list of companies is never held while the network works.

use std::collections::{HashMap, HashSet};
use std::path::Path as FolderPath;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::{DefaultBodyLimit, Path, State};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router};
use chrono::NaiveDate;
use libreconta_core::Error;
use libreconta_core::base64;
use libreconta_core::company::Company;
use libreconta_core::document::Direction;
use libreconta_core::document_extra::Mark;
use libreconta_core::efactura_auto::AutoReport;
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::mail::{Letter, MailAccount, MailFile, MailStore, Outgoing, Smtp};
use libreconta_core::money::Money;
use libreconta_core::partner_report::{ReportKind, ReportQuery};
use libreconta_core::users::Operation;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::access::{Auth, Identity, SCREENS};
use super::documents::Nothing;
use super::{Input, Shared, User, ok, with_companies, with_company};

/// A printed page and its table.
const REPORT_BODY: usize = 8 * 1024 * 1024;
const MESSAGES: usize = 500;
const FILES: usize = 3;
/// Finished sendings whose results can still be asked for.
const KEPT_JOBS: usize = 50;
/// Single letters that one user may send in an hour. Each address of a letter counts.
const LETTERS_AN_HOUR: usize = 100;
/// Letters of sendings to many partners that one user may send in an hour.
const MASS_LETTERS_AN_HOUR: usize = 500;
const HOUR: Duration = Duration::from_secs(60 * 60);
/// The names that the question of a mass sending shows.
const NAMED: usize = 10;

pub(crate) struct Mail {
    smtp: Arc<dyn Smtp>,
    pub(super) store: MailStore,
    jobs: Mutex<Jobs>,
    /// When each user sent each letter of the last hour, single ones and those of mass
    /// sendings apart.
    recent: Mutex<HashMap<(String, bool), Vec<Instant>>>,
}

#[derive(Default)]
struct Jobs {
    last: u64,
    list: Vec<Job>,
}

struct Job {
    id: u64,
    company: String,
    user: String,
    /// Asked to stop: the messages that did not leave stay here.
    stop: bool,
    /// The same when this says no.
    allowed: Allowed,
    progress: Progress,
}

#[derive(Clone, Default, Serialize)]
struct Progress {
    total: usize,
    finished: bool,
    stopped: bool,
    results: Vec<Outcome>,
}

#[derive(Clone, Serialize)]
struct Outcome {
    name: String,
    to: String,
    sent: bool,
    error: String,
}

/// Whether the user of a sending may still send.
type Allowed = Box<dyn Fn() -> bool + Send>;

/// A message of a mass sending, ready for the server.
struct Prepared {
    name: String,
    subject: String,
    document: String,
    message: Outgoing,
}

impl Mail {
    pub fn new(smtp: Arc<dyn Smtp>, folder: &FolderPath) -> Self {
        Mail {
            smtp,
            store: MailStore::new(folder),
            jobs: Mutex::default(),
            recent: Mutex::default(),
        }
    }

    /// Counts the letters of the user, or refuses them all when they do not fit in the hour.
    fn count(&self, user: &str, mass: bool, letters: usize) -> Result<(), Error> {
        let most = if mass {
            MASS_LETTERS_AN_HOUR
        } else {
            LETTERS_AN_HOUR
        };
        let mut recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
        let times = recent.entry((user.to_owned(), mass)).or_default();
        times.retain(|at| at.elapsed() < HOUR);
        if times.len() + letters > most {
            return Err(Error::Refused(
                "Ați trimis prea multe mesaje în ultima oră. Încercați din nou mai târziu",
            ));
        }
        times.resize(times.len() + letters, Instant::now());
        Ok(())
    }

    /// Stops the sendings of a company, or one of them when `job` is named.
    pub(super) fn stop(&self, company: &str, job: Option<u64>) {
        for running in &mut self.jobs().list {
            if running.company == company && job.is_none_or(|id| id == running.id) {
                running.stop = true;
            }
        }
    }

    /// Whether the sending was stopped, or its user has lost the right or the account.
    fn stopping(&self, id: u64) -> bool {
        let jobs = self.jobs();
        jobs.list
            .iter()
            .any(|j| j.id == id && (j.stop || !(j.allowed)()))
    }

    fn jobs(&self) -> MutexGuard<'_, Jobs> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn account(&self, company: &Company) -> Result<MailAccount, Error> {
        self.store.account(company)?.ok_or(Error::Refused(
            "Serverul de mail nu este configurat. Un administrator îl configurează în \
             Întreținere BD, pagina Mail",
        ))
    }

    /// Sends one message and notes the result. No transaction is open meanwhile.
    fn attempt(
        &self,
        ledger: &mut Ledger,
        actor: &Actor,
        account: &MailAccount,
        message: &Outgoing,
        subject: &str,
        document: &str,
    ) -> Result<(), Error> {
        let sent = self.smtp.send(account, message);
        let why = sent.as_ref().err().map(|e| e.why.as_str());
        let noted = ledger.log_mail(actor, &message.to, subject, document, why);
        match sent {
            Err(error) => Err(Error::Rule(format!(
                "Mesajul nu a fost trimis. {}",
                error.why
            ))),
            // The message is gone: an error now would make the user send it twice.
            Ok(()) => {
                if let Err(error) = noted {
                    eprintln!("mesaj trimis, dar neînregistrat în jurnal: {error}");
                }
                Ok(())
            }
        }
    }

    /// Asks, then sends one message that a user started.
    fn send_one(
        &self,
        ledger: &mut Ledger,
        actor: &Actor,
        company: &Company,
        account: &MailAccount,
        letter: &Letter,
        document: &str,
    ) -> Result<(), Error> {
        let message = letter.outgoing(account, &company.name)?;
        actor.confirm(format!(
            "Trimit „{}” de pe adresa {} către {}?",
            letter.subject,
            message.from,
            message.to.join(", ")
        ))?;
        self.count(&actor.name, false, message.to.len())?;
        self.attempt(ledger, actor, account, &message, &letter.subject, document)
    }

    fn start(
        self: Arc<Self>,
        shared: Shared,
        company: String,
        actor: Actor,
        account: MailAccount,
        letters: Vec<Prepared>,
        allowed: Allowed,
    ) -> Result<u64, Error> {
        let mut jobs = self.jobs();
        if jobs
            .list
            .iter()
            .any(|j| j.company == company && !j.progress.finished)
        {
            return Err(Error::Refused(
                "Se trimit deja mesaje pentru această societate. Așteptați să se termine",
            ));
        }
        self.count(&actor.name, true, letters.len())?;
        while jobs.list.len() >= KEPT_JOBS {
            let Some(at) = jobs.list.iter().position(|j| j.progress.finished) else {
                break;
            };
            jobs.list.remove(at);
        }
        jobs.last += 1;
        let id = jobs.last;
        jobs.list.push(Job {
            id,
            company: company.clone(),
            user: actor.name.clone(),
            stop: false,
            allowed,
            progress: Progress {
                total: letters.len(),
                ..Progress::default()
            },
        });
        drop(jobs);
        let mail = self.clone();
        std::thread::spawn(move || mail.run(id, &shared, &company, &actor, &account, letters));
        Ok(id)
    }

    fn update(&self, id: u64, change: impl FnOnce(&mut Progress)) {
        if let Some(job) = self.jobs().list.iter_mut().find(|j| j.id == id) {
            change(&mut job.progress);
        }
    }

    fn run(
        &self,
        id: u64,
        shared: &Shared,
        company: &str,
        actor: &Actor,
        account: &MailAccount,
        letters: Vec<Prepared>,
    ) {
        // Finished however the thread ends, so that the company can send again.
        struct Finish<'a>(&'a Mail, u64);
        impl Drop for Finish<'_> {
            fn drop(&mut self) {
                self.0.update(self.1, |p| p.finished = true);
            }
        }
        let _finish = Finish(self, id);
        // Set when the server itself fails: a wrong password tried hundreds of times
        // would lock the account.
        let mut given_up: Option<String> = None;
        let total = letters.len();
        for (at, letter) in letters.into_iter().enumerate() {
            // Looked at before each letter.
            if self.stopping(id) {
                self.update(id, |p| p.stopped = true);
                let left = format!("au rămas netrimise {} mesaje", total - at);
                let ledger = shared
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .ledger(company);
                let noted = ledger.and_then(|mut l| l.note(actor, "trimitere oprită", &left));
                if let Err(error) = noted {
                    eprintln!("trimitere oprită, neînregistrată în jurnal: {error}");
                }
                break;
            }
            let sent = match &given_up {
                Some(why) => Err(format!("Nu s-a mai încercat. {why}")),
                None => self.smtp.send(account, &letter.message).map_err(|error| {
                    if error.stop {
                        given_up = Some(error.why.clone());
                    }
                    error.why
                }),
            };
            // The list of companies is held only to open the books.
            let ledger = shared
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .ledger(company);
            let noted = ledger.and_then(|mut ledger| {
                ledger.log_mail(
                    actor,
                    &letter.message.to,
                    &letter.subject,
                    &letter.document,
                    sent.as_ref().err().map(String::as_str),
                )
            });
            if let Err(error) = noted {
                eprintln!("mesaj neînregistrat în jurnal: {error}");
            }
            let outcome = Outcome {
                name: letter.name,
                to: letter.message.to.join(", "),
                sent: sent.is_ok(),
                error: sent.err().unwrap_or_default(),
            };
            self.update(id, |p| p.results.push(outcome));
        }
    }

    /// The report of a run of the automatic sending, to the address of the company. Nothing
    /// goes without a server, or when nothing happened.
    pub(super) fn daily_report(
        &self,
        company: &Company,
        ledger: &mut Ledger,
        report: &AutoReport,
    ) -> Result<(), Error> {
        let Some(account) = self.store.account(company)? else {
            return Ok(());
        };
        let Some(letter) = ledger.auto_report_letter(company, report)? else {
            return Ok(());
        };
        let actor = Actor {
            name: "AUTOMAT".to_owned(),
            admin: false,
            confirmed: false,
        };
        let sent = if letter.to.is_empty() {
            Err("Societatea nu are o adresă de e-mail în Configurare societăți".to_owned())
        } else {
            letter
                .outgoing(&account, &company.name)
                .map_err(|e| e.to_string())
                .and_then(|m| self.smtp.send(&account, &m).map_err(|e| e.why))
        };
        let why = sent.err();
        ledger.log_mail(
            &actor,
            &letter.to,
            &letter.subject,
            "raport e-Factura",
            why.as_deref(),
        )
    }
}

#[derive(Deserialize)]
struct Report {
    to: String,
    subject: String,
    #[serde(default)]
    text: String,
    /// The title of what is sent, for the log.
    #[serde(default)]
    document: String,
    #[serde(default)]
    files: Vec<Attached>,
}

#[derive(Deserialize)]
struct Attached {
    name: String,
    /// A printed page, as a piece of HTML.
    #[serde(default)]
    html: Option<String>,
    /// A table as a spreadsheet, in Base64.
    #[serde(default)]
    base64: String,
}

#[derive(Deserialize)]
struct Page {
    html: String,
}

#[derive(Deserialize)]
struct Statements {
    /// The end date of the report.
    to: NaiveDate,
    #[serde(default)]
    currency: Option<String>,
    messages: Vec<Statement>,
}

#[derive(Deserialize)]
struct Statement {
    partner: i64,
}

fn attached(file: &Attached, title: &str) -> Result<MailFile, Error> {
    if let Some(html) = &file.html {
        let name = file.name.strip_suffix(".html").unwrap_or(&file.name);
        return Ok(MailFile::page(name, title, html));
    }
    // A page goes only through `page`, which forbids its scripts.
    let content = base64::decode(&file.base64)
        .filter(|c| file.name.ends_with(".xlsx") && c.starts_with(b"PK"))
        .ok_or(Error::Refused("Fișierul atașat nu este un tabel XLSX"))?;
    MailFile::new(&file.name, content)
}

/// Whether there is a server, and whether this user may send what he prints through it;
/// who may not keeps the draft for his own mail program.
async fn state(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(mail): Extension<Arc<Mail>>,
    Extension(Identity(user)): Extension<Identity>,
) -> Response {
    with_company(shared, code, move |company, _| {
        let account = mail.store.account(company)?;
        // Who may not send keeps the drafts for all that he prints.
        let may = user
            .check(Some(&company.code), SCREENS, Operation::Mail)
            .is_ok();
        let smtp = account.is_some() && may;
        let report = smtp && !user.effective_limits().own_only;
        ok(json!({ "smtp": smtp, "report": report, "from": account.map(|a| a.address) }))
    })
    .await
}

/// A printed document or report, to the addresses that the user typed.
async fn report(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(mail): Extension<Arc<Mail>>,
    User(user): User,
    Input(report): Input<Report>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        let account = mail.account(company)?;
        if report.files.len() > FILES {
            return Err(Error::TooLarge.into());
        }
        let document = if report.document.is_empty() {
            &report.subject
        } else {
            &report.document
        };
        let document: String = document.chars().take(200).collect();
        let letter = Letter {
            to: libreconta_core::mail::recipients(&report.to)?,
            subject: report.subject.clone(),
            text: report.text.clone(),
            files: report
                .files
                .iter()
                .map(|f| attached(f, &document))
                .collect::<Result<_, _>>()?,
        };
        mail.send_one(ledger, &user, company, &account, &letter, &document)?;
        ok(json!({ "to": letter.to }))
    })
    .await
}

/// The notification of one invoice to the address of its partner.
async fn invoice(
    State(shared): State<Shared>,
    Path((code, id)): Path<(String, i64)>,
    Extension(mail): Extension<Arc<Mail>>,
    User(user): User,
    Input(page): Input<Page>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        let account = mail.account(company)?;
        let (mut letter, label) = ledger.invoice_letter(company, id)?;
        if letter.to.is_empty() {
            return Err(Error::Refused(
                "Partenerul nu are o adresă de e-mail validă. Completați-o în fișa lui",
            )
            .into());
        }
        letter
            .files
            .push(MailFile::page(&label, &label, &page.html));
        mail.send_one(ledger, &user, company, &account, &letter, &label)?;
        if let Err(error) = ledger.mark_document(&user, id, Mark::Mailed) {
            eprintln!("factură trimisă, dar nemarcată: {error}");
        }
        ok(json!({ "to": letter.to }))
    })
    .await
}

/// One message with its unpaid invoices for each partner that has some. The sending goes on
/// by itself.
async fn statements(
    State(shared): State<Shared>,
    Path((code, direction)): Path<(String, Direction)>,
    Extension(mail): Extension<Arc<Mail>>,
    Extension(auth): Extension<Arc<Auth>>,
    Extension(Identity(who)): Extension<Identity>,
    User(user): User,
    Input(body): Input<Statements>,
) -> Response {
    let (books, of) = (shared.clone(), code.clone());
    with_company(shared, code, move |company, ledger| {
        let account = mail.account(company)?;
        if body.messages.len() > MESSAGES {
            return Err(Error::TooLarge.into());
        }
        let currency = body.currency.filter(|c| !c.is_empty());
        let query = ReportQuery {
            kind: ReportKind::Unpaid,
            from: body.to,
            to: body.to,
            partner: None,
            currency: currency.clone(),
        };
        let report = ledger.partner_report(company, direction, &query)?;
        let unpaid: HashMap<i64, _> = report
            .partners
            .into_iter()
            .filter(|p| p.open > Money::ZERO)
            .map(|p| (p.partner, p))
            .collect();
        let known = ledger.partners(direction.partner_kind())?;
        let mut letters = Vec::new();
        let mut without = Vec::new();
        let mut owing_nothing = Vec::new();
        let mut named = Vec::new();
        let mut seen = HashSet::new();
        for one in body.messages.iter().filter(|m| seen.insert(m.partner)) {
            let name = &known
                .iter()
                .find(|p| p.id == one.partner)
                .ok_or(Error::UnknownRecord("Terțul"))?
                .name;
            let Some(owed) = unpaid.get(&one.partner) else {
                owing_nothing.push(name.clone());
                continue;
            };
            let letter = Letter::statement(company, owed, body.to, currency.as_deref());
            if letter.to.is_empty() {
                without.push(name.clone());
                continue;
            }
            named.push(format!("{name} ({})", letter.to.join(", ")));
            letters.push(Prepared {
                document: format!("facturi neachitate {name}"),
                message: letter.outgoing(&account, &company.name)?,
                subject: letter.subject,
                name: name.clone(),
            });
        }
        if letters.is_empty() {
            return Err(Error::Refused(
                "Niciun terț cu facturi neachitate nu are adresă de e-mail",
            )
            .into());
        }
        let more = named.len().saturating_sub(NAMED);
        named.truncate(NAMED);
        let mut question = format!(
            "Trimit {} mesaje cu facturile neachitate, de pe adresa {}: {}",
            letters.len(),
            account.address,
            named.join("; ")
        );
        if more > 0 {
            question.push_str(&format!("; și încă {more}"));
        }
        if !without.is_empty() {
            question.push_str(&format!(
                ". Fără adresă de e-mail, nu primesc: {}",
                without.join(", ")
            ));
        }
        if !owing_nothing.is_empty() {
            question.push_str(&format!(
                ". Fără facturi neachitate, nu primesc: {}",
                owing_nothing.join(", ")
            ));
        }
        question.push_str(". Continuați?");
        user.confirm(question)?;
        let screen = match direction {
            Direction::In => "supplierStatement",
            Direction::Out => "customerStatement",
        };
        let company = company.code.clone();
        let allowed = move || auth.still_may(who.id, &company, screen, Operation::Mail);
        let job = mail.start(books, of, user, account, letters, Box::new(allowed))?;
        ok(json!({ "job": job, "without": without, "owing_nothing": owing_nothing }))
    })
    .await
}

/// The payslip goes to the address of the employee alone.
async fn payslip(
    State(shared): State<Shared>,
    Path((code, id, employee)): Path<(String, i64, i64)>,
    Extension(mail): Extension<Arc<Mail>>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        let account = mail.account(company)?;
        let (letter, who) = ledger.payslip_letter(company, id, employee)?;
        let document = format!("fluturaș salariat {who}");
        mail.send_one(ledger, &user, company, &account, &letter, &document)?;
        ok(json!({ "to": letter.to }))
    })
    .await
}

/// Stops a sending to many partners: the one who started it, or an Admin.
async fn halt(
    Path((code, id)): Path<(String, u64)>,
    Extension(mail): Extension<Arc<Mail>>,
    User(user): User,
) -> Response {
    let mine = mail
        .jobs()
        .list
        .iter()
        .any(|j| j.id == id && j.company == code && (user.admin || j.user == user.name));
    if mine {
        mail.stop(&code, Some(id));
    }
    super::blocking(move || {
        ok(mine
            .then(|| json!({}))
            .ok_or(Error::UnknownRecord("Trimiterea"))?)
    })
    .await
}

async fn progress(
    Path((code, id)): Path<(String, u64)>,
    Extension(mail): Extension<Arc<Mail>>,
    User(user): User,
) -> Response {
    let found = mail
        .jobs()
        .list
        .iter()
        .find(|j| j.id == id && j.company == code && (user.admin || j.user == user.name))
        .map(|j| j.progress.clone());
    super::blocking(move || ok(found.ok_or(Error::UnknownRecord("Trimiterea"))?)).await
}

async fn setup(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(mail): Extension<Arc<Mail>>,
) -> Response {
    with_company(shared, code, move |company, _| {
        ok(mail.store.setup(company)?)
    })
    .await
}

/// Sends a test message to the sender's own address, and keeps the settings only when it
/// went.
async fn test(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(mail): Extension<Arc<Mail>>,
    User(user): User,
    Input(form): Input<MailAccount>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        if !user.admin {
            return Err(Error::AdminOnly.into());
        }
        let account = mail.store.candidate(company, &form)?;
        let letter = Letter {
            to: vec![account.address.clone()],
            subject: "Mesaj de probă LibreConta".to_owned(),
            text: format!(
                "Acesta este un mesaj de probă pentru societatea {}.\nSetările serverului de \
                 mail funcționează.\n",
                company.name
            ),
            files: Vec::new(),
        };
        let message = letter.outgoing(&account, &company.name)?;
        mail.attempt(ledger, &user, &account, &message, &letter.subject, "test")?;
        mail.store.save(ledger, &user, company, account)?;
        ok(mail.store.setup(company)?)
    })
    .await
}

/// The tested settings of one company for all of them.
async fn everywhere(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(mail): Extension<Arc<Mail>>,
    User(user): User,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    with_companies(shared, move |companies| {
        let from = companies.get(&code)?;
        let all = companies.list()?;
        mail.account(&from)?;
        user.confirm(format!(
            "Setările de mail ale societății {} {} le înlocuiesc pe cele ale tuturor celor {} \
             societăți. Continuați?",
            from.code,
            from.name,
            all.len()
        ))?;
        mail.store.apply_everywhere(&user, &from, &all)?;
        let detail = format!("preluate de la societatea {}", from.code);
        for company in &all {
            let noted = companies
                .ledger(&company.code)
                .and_then(|mut l| l.note(&user, "setări de mail", &detail));
            if let Err(error) = noted {
                eprintln!("setări de mail, societatea {}: {error}", company.code);
            }
        }
        ok(json!({ "companies": all.len() }))
    })
    .await
}

async fn remove(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Extension(mail): Extension<Arc<Mail>>,
    User(user): User,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        mail.store.delete(ledger, &user, company)?;
        // Without a server nothing more goes out, also from a sending that is on its way.
        mail.stop(&company.code, None);
        ok(mail.store.setup(company)?)
    })
    .await
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/mail", get(state))
        .route(
            "/mail/report",
            post(report).layer(DefaultBodyLimit::max(REPORT_BODY)),
        )
        .route("/documents/{id}/mail", post(invoice))
        .route("/mail/statements/{direction}", post(statements))
        .route("/payrolls/{id}/lines/{employee}/send", post(payslip))
        .route("/mail/jobs/{job}", get(progress).delete(halt))
}

/// Outside `/api/companies`, so only an Admin may use them.
pub fn admin_routes() -> Router<Shared> {
    Router::new()
        .route("/api/maintenance/{code}/mail", get(setup).delete(remove))
        .route("/api/maintenance/{code}/mail/test", post(test))
        .route("/api/maintenance/{code}/mail/everywhere", post(everywhere))
}
