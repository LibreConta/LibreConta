//! Takes a company over from the database of SAGA C 3.0, straight from the file that it works
//! with. The file is only read. The new company appears when everything is in it and every
//! account has, in every month, the turnover it has in the old program; until then there is
//! only a work folder, which the next takeover removes.

pub mod archive;
mod books;
mod check;
mod documents;
mod export;
mod link;
#[cfg(test)]
mod link_tests;
mod lists;
mod merge;
#[cfg(test)]
mod odd;
mod people;
mod read;
mod rest;
mod rows;
mod rows_currency;
#[cfg(test)]
mod rows_tests;
mod script;
mod stock;
mod versions;
mod web;
mod web_take;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, Transaction};
use serde::Serialize;

use crate::account::Symbol;
use crate::company::{Companies, Company, LEDGER_FILE};
use crate::decimal::Percent;
use crate::ledger::{Actor, Ledger, log};
use crate::maintenance::replace_books;
use crate::money::Money;
use crate::period::Month;
use crate::{Error, Result};

pub use export::SagaExport;
pub use link::{Conflict, Firebird, Keep, LinkMode, Moved, SagaLink, SagaSync};
use read::Source;
pub use versions::Version;
pub use web::{Answer, Ask, WEB_ANSWER, WEB_SERVICE, Wanted, Web, WebReading, web_key};
pub use web_take::{WebList, WebReport};

/// The file of a company in its folder, and the one with the list of the companies.
const BOOKS: &str = "cont_baza.fdb";
const LIST: &str = "config.fdb";
/// The start of the names of the work folders.
const WORK: &str = "preluare-";

/// The findings of the data check that no old books can explain.
const BROKEN: [&str; 3] = ["Baza de date", "Legătură spre", "Articol compus"];

/// A company that can be taken over.
#[derive(Debug, Clone, Serialize)]
pub struct Found {
    /// The number of the company in SAGA C, which is also the name of its folder.
    pub code: String,
    pub name: String,
    pub tax_code: String,
    pub file: PathBuf,
    /// What the user chose: the database itself, or the archive it was unpacked from.
    pub origin: PathBuf,
    pub size: u64,
    /// The code here of the company that was taken over from this file, or else of one with
    /// the same fiscal code.
    pub here: Option<String>,
    /// When the company here was taken over from this very file.
    pub taken: Option<String>,
    /// Why the file cannot be read, when it cannot.
    pub problem: Option<String>,
    /// The list of the companies is not there or cannot be read, so the name is not known.
    pub nameless: bool,
}

/// Rows of one table of the old program.
#[derive(Debug, Clone, Serialize)]
pub struct Rows {
    /// What they are, when the program knows it.
    pub what: String,
    pub table: String,
    pub rows: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    pub code: String,
    pub name: String,
    /// What came over, in plain words, with how many.
    pub taken: Vec<(String, usize)>,
    /// Tables with rows that have no place here.
    pub left: Vec<Rows>,
    pub notes: Vec<String>,
    /// What came over different from the old data, or not at all. The user must see to it.
    pub differs: Vec<String>,
    /// What does not add up in the old data itself.
    pub found: Vec<String>,
    /// How many accounts and months were compared and found equal.
    pub accounts: usize,
    pub months: usize,
    /// How many documents and places of an article were compared.
    pub documents: usize,
    pub stock: usize,
    pub entries: usize,
    pub debit: Money,
    pub credit: Money,
    pub seconds: f64,
}

/// An entry of the new books, by the note of the old ones that it came from.
struct Made {
    id: i64,
    date: NaiveDate,
    debit: Symbol,
    credit: Symbol,
    amount: Money,
    /// How the old program made it: `A` a document, `S` the stock, `I` a closing, or nothing.
    origin: String,
    document: String,
    text: String,
    kind: String,
}

/// What the old program keeps of a lot, by its code.
#[derive(Clone, Default)]
struct LotFacts {
    expiry: Option<NaiveDate>,
    made: Option<NaiveDate>,
    notes: String,
    alert_days: i64,
}

/// What one takeover knows while it runs.
struct Taking<'a> {
    source: &'a Source,
    ledger: &'a Ledger,
    tx: &'a Transaction<'a>,
    report: Report,
    accounts: HashSet<String>,
    notes: HashMap<i64, Vec<Made>>,
    /// Entries that a record already stands on.
    used: HashSet<i64>,
    // The new numbers of the lists, by the old codes.
    groups: HashMap<(&'static str, String), i64>,
    projects: HashMap<i64, i64>,
    agents: HashMap<String, i64>,
    partners: HashMap<(&'static str, String), i64>,
    warehouses: HashMap<String, i64>,
    value_warehouses: HashMap<String, i64>,
    /// Codes of the article types, by the names that the lines carry.
    types: HashMap<String, String>,
    items: HashMap<String, i64>,
    lots: HashMap<String, LotFacts>,
    /// Tariff positions: code, transport, duty, commission, excise and VAT.
    positions: HashMap<i64, (String, [Money; 5])>,
    // The new numbers of documents and lines, by the old ones.
    documents: HashMap<i64, i64>,
    lines: HashMap<i64, i64>,
    packages: Vec<(i64, i64, bool)>,
    payments: usize,
    // The new numbers of the stock documents and their lines, by the old ones.
    stock_documents: HashMap<i64, i64>,
    stock_lines: HashMap<i64, i64>,
    /// Stocktakings that are not the standard one.
    count_kinds: HashMap<i64, &'static str>,
    /// Productions and the sales that made them, by the old numbers.
    sale_productions: Vec<(i64, i64)>,
    /// Stock documents and the old codes of the employees who hold the objects.
    holders: Vec<(i64, String)>,
    /// Sale prices by article: day, price before, price after.
    changes: HashMap<i64, Vec<(NaiveDate, i64, i64)>>,
    /// How goods leave the stock now.
    method: &'static str,
    /// The new numbers of the employees and of their bonuses, by the old codes.
    staff: HashMap<String, i64>,
    bonuses: HashMap<String, i64>,
    /// Pay items of the user: payroll, employee, name, amount.
    awards: Vec<(i64, i64, String, Money)>,
    /// Hours of the types of the user: payroll, employee, type, hours, percentage and pay.
    hours: Vec<(i64, i64, i64, u32, Option<Percent>, Money)>,
    payroll_ids: BTreeMap<Month, i64>,
    /// The new entries by the rows of the old journal.
    journal: HashMap<i64, i64>,
    /// The closing notes of expenses and income in advance.
    deferral_notes: Vec<(Month, i64)>,
    /// Assets by their inventory number, with the monthly amount of the old program.
    fixed_assets: HashMap<String, Money>,
    /// The old numbers of the assets, their operations and the deferrals, by the new ones.
    assets: HashMap<i64, i64>,
    asset_events: HashMap<i64, i64>,
    deferrals: HashMap<i64, i64>,
}

/// Which record of SAGA each record here came from, by their numbers.
#[derive(Debug, Default)]
struct Numbers {
    documents: HashMap<i64, i64>,
    lines: HashMap<i64, i64>,
    stock_documents: HashMap<i64, i64>,
    stock_lines: HashMap<i64, i64>,
    assets: HashMap<i64, i64>,
    asset_events: HashMap<i64, i64>,
    deferrals: HashMap<i64, i64>,
    /// The note of each entry.
    entries: HashMap<i64, i64>,
}

impl Numbers {
    /// The numbers of the records that are not notes, by the kind of the record.
    fn by_kind(&self) -> [(&'static str, &HashMap<i64, i64>); 7] {
        [
            ("document", &self.documents),
            ("line", &self.lines),
            ("stock", &self.stock_documents),
            ("stock line", &self.stock_lines),
            ("asset", &self.assets),
            ("asset event", &self.asset_events),
            ("deferral", &self.deferrals),
        ]
    }
}

impl<'a> Taking<'a> {
    fn numbers(&self) -> Numbers {
        let turned = |map: &HashMap<i64, i64>| map.iter().map(|(old, new)| (*new, *old)).collect();
        let notes = self.notes.iter();
        Numbers {
            documents: turned(&self.documents),
            lines: turned(&self.lines),
            stock_documents: turned(&self.stock_documents),
            stock_lines: turned(&self.stock_lines),
            assets: self.assets.clone(),
            asset_events: self.asset_events.clone(),
            deferrals: self.deferrals.clone(),
            entries: notes
                .flat_map(|(note, made)| made.iter().map(|m| (m.id, *note)))
                .collect(),
        }
    }

    fn new(source: &'a Source, ledger: &'a Ledger, tx: &'a Transaction<'a>) -> Self {
        Taking {
            source,
            ledger,
            tx,
            report: Report::default(),
            accounts: HashSet::new(),
            notes: HashMap::new(),
            used: HashSet::new(),
            groups: HashMap::new(),
            projects: HashMap::new(),
            agents: HashMap::new(),
            partners: HashMap::new(),
            warehouses: HashMap::new(),
            value_warehouses: HashMap::new(),
            types: HashMap::new(),
            items: HashMap::new(),
            lots: HashMap::new(),
            positions: HashMap::new(),
            documents: HashMap::new(),
            lines: HashMap::new(),
            packages: Vec::new(),
            payments: 0,
            stock_documents: HashMap::new(),
            stock_lines: HashMap::new(),
            count_kinds: HashMap::new(),
            sale_productions: Vec::new(),
            holders: Vec::new(),
            changes: HashMap::new(),
            method: "fifo",
            staff: HashMap::new(),
            bonuses: HashMap::new(),
            awards: Vec::new(),
            hours: Vec::new(),
            payroll_ids: BTreeMap::new(),
            journal: HashMap::new(),
            deferral_notes: Vec::new(),
            fixed_assets: HashMap::new(),
            assets: HashMap::new(),
            asset_events: HashMap::new(),
            deferrals: HashMap::new(),
        }
    }

    fn count(&mut self, what: &str, rows: usize) {
        if rows > 0 {
            self.report.taken.push((what.to_owned(), rows));
        }
    }

    fn note(&mut self, text: impl Into<String>) {
        self.report.notes.push(text.into());
    }
}

/// A takeover that stops leaves nothing behind, and says so.
fn stopped(mut lines: Vec<String>) -> Error {
    lines.push("Nu s-a preluat nimic.".to_owned());
    Error::Rule(lines.join("\n"))
}

/// A row that breaks a rule of the tables here, in words. The table is named when it is known.
fn in_words(error: Error) -> Error {
    match error {
        Error::Database(rusqlite::Error::SqliteFailure(code, Some(rule)))
            if code.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            stopped(vec![format!(
                "O înregistrare din SAGA C are o valoare care nu poate fi păstrată aici ({rule}). \
                 Rulați în SAGA C „Verificare date”, corectați înregistrarea și reluați"
            )])
        }
        other => other,
    }
}

fn digits(code: &str) -> String {
    code.chars().filter(char::is_ascii_digit).collect()
}

impl Companies {
    /// The companies of a folder of SAGA C, or the one of a single database file or of an archive.
    pub fn saga_companies(&self, place: &Path) -> Result<Vec<Found>> {
        if !archive::is_archive(place) {
            return self.companies_at(place, None);
        }
        let file = archive::unpack(&self.folder, place)?;
        self.companies_at(&file, Some(place))
    }

    fn companies_at(&self, place: &Path, archive: Option<&Path>) -> Result<Vec<Found>> {
        let here = self.list()?;
        let known = |file: &Path, tax_code: &str| {
            let code = digits(tax_code);
            let place = file.display().to_string();
            here.iter()
                .find(|c| c.origin == place)
                .or_else(|| here.iter().find(|c| !code.is_empty() && c.tax_code == code))
        };
        let (folder, only) = match place.file_name() {
            Some(name) if place.is_file() => {
                let name = name.to_string_lossy().to_lowercase();
                if name.ends_with(".zip") {
                    return Err(archive::why_not(place));
                }
                if !name.ends_with(".fdb") {
                    return Err(Error::Refused(
                        "Alegeți dosarul programului SAGA C, un fișier cont_baza.fdb sau o arhivă \
                         (ZIP) făcută de SAGA C",
                    ));
                }
                let company = place.parent().unwrap_or(Path::new("."));
                let folder = company.parent().unwrap_or(company);
                (folder.to_owned(), Some(company.to_owned()))
            }
            _ => (place.to_owned(), None),
        };
        // A folder of one company works too.
        let (folder, only) = match only {
            None if folder.join(BOOKS).is_file() => (
                folder.parent().unwrap_or(&folder).to_owned(),
                Some(folder.clone()),
            ),
            only => (folder, only),
        };
        let names = Source::list(&folder.join(LIST)).unwrap_or_default();
        // A database that was brought from elsewhere can have another name.
        let chosen = Some(place).filter(|place| place.is_file());
        let mut found = Vec::new();
        let entries = fs::read_dir(&folder)
            .map_err(|_| Error::Refused("Dosarul nu există sau nu poate fi citit"))?;
        for entry in entries.flatten() {
            let path = entry.path();
            let file = chosen.map_or_else(|| path.join(BOOKS), Path::to_owned);
            if only.as_ref().is_some_and(|o| *o != path) || !file.is_file() {
                continue;
            }
            let code = entry.file_name().to_string_lossy().into_owned();
            let (name, mut tax_code) = names.get(&code).cloned().unwrap_or_default();
            let source = Source::open(&file);
            // The books know the fiscal code too, so a company that is here already is found.
            if let (true, Ok(source)) = (tax_code.is_empty(), &source) {
                tax_code = books::tax_code(source).unwrap_or_default();
            }
            let problem = source.err().map(|e| e.to_string());
            let origin = archive.unwrap_or(&file).to_owned();
            let same = known(&origin, &tax_code);
            // An archive has no list of the companies; the one with the same fiscal code is asked.
            let name = match same {
                Some(own) if name.is_empty() && archive.is_some() => own.name.clone(),
                _ => name,
            };
            found.push(Found {
                here: same.map(|c| c.code.clone()),
                taken: same
                    .filter(|c| c.origin == origin.display().to_string())
                    .map(|c| c.taken.clone()),
                size: fs::metadata(&file)?.len(),
                nameless: name.is_empty(),
                origin,
                code,
                name,
                tax_code,
                file,
                problem,
            });
        }
        found.sort_by(|a, b| a.code.cmp(&b.code));
        if found.is_empty() {
            return Err(Error::Refused(
                "În dosar nu este nicio societate SAGA C (subdosare 0001, 0002… cu cont_baza.fdb)",
            ));
        }
        Ok(found)
    }

    /// Takes one company over. Either it is here afterwards, whole and with equal turnovers, or
    /// nothing has changed. With `instead` it takes the place of the company with that code,
    /// whose books stay as an archive.
    pub fn take_from_saga(
        &mut self,
        actor: &Actor,
        found: &Found,
        instead: Option<&str>,
    ) -> Result<Report> {
        if !actor.admin {
            return Err(Error::AdminOnly);
        }
        let started = Instant::now();
        if let Some(code) = instead {
            let company = self.get(code)?;
            actor.confirm(format!(
                "Datele societății {code} {} vor fi înlocuite cu cele de acum din SAGA C. Ce ați \
                 lucrat în ea aici rămâne numai în arhiva care se face întâi. Continuați?",
                company.name
            ))?;
        } else if let Some(code) = &found.here {
            actor.confirm(format!(
                "Societatea {} cu acest cod fiscal există deja ({code}). Preluarea face încă o \
                 societate, alături de ea. Continuați?",
                found.name
            ))?;
        }
        self.remove_unfinished()?;
        let before = fs::metadata(&found.file)?;
        let source = Source::open(&found.file)?;
        let work = self.folder.join(format!("{WORK}{}", found.code));
        fs::create_dir(&work)?;
        let done = (|| {
            let (company, mut report, _) =
                self.fill(actor, &source, found, &work).map_err(in_words)?;
            let after = fs::metadata(&found.file)?;
            if before.len() != after.len() || before.modified()? != after.modified()? {
                return Err(Error::Refused(
                    "Baza de date s-a schimbat în timpul preluării. Închideți SAGA C și reluați",
                ));
            }
            let company = match instead {
                Some(code) => {
                    let (company, archive) = self.put_in_place(&work, company, code)?;
                    report
                        .notes
                        .insert(0, format!("Datele de dinainte sunt în arhiva {archive}"));
                    company
                }
                None => self.adopt(&work, company)?,
            };
            self.conn.execute(
                "INSERT OR REPLACE INTO company_origin VALUES (?1, ?2, ?3)",
                [
                    &company.code,
                    &found.origin.display().to_string(),
                    &chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
                ],
            )?;
            report.code = company.code;
            report.name = company.name;
            report.seconds = started.elapsed().as_secs_f64();
            self.conn.execute(
                "INSERT OR REPLACE INTO takeover_report VALUES (?1, ?2)",
                [
                    &report.code,
                    &serde_json::to_string(&report)
                        .map_err(|_| Error::Refused("Raportul preluării nu poate fi păstrat"))?,
                ],
            )?;
            Ok(report)
        })();
        if done.is_err() {
            let _ = fs::remove_dir_all(&work);
        } else if found.origin != found.file {
            drop(source);
            let _ = archive::clear(&self.folder);
        }
        done
    }

    /// Puts the company of an archive of SAGA C in the place of the books of one that is here.
    pub fn restore_from_saga(&mut self, actor: &Actor, code: &str, file: &Path) -> Result<Report> {
        let company = self.get(code)?;
        let mut found = self
            .saga_companies(file)?
            .into_iter()
            .next()
            .ok_or(Error::Refused("Arhiva nu conține nicio societate"))?;
        found.name = company.name;
        self.take_from_saga(actor, &found, Some(code))
    }

    /// What the last takeover of a company said, as [`Report`] was then.
    pub fn takeover_report(&self, code: &str) -> Result<Option<serde_json::Value>> {
        let text: Option<String> = self
            .conn
            .query_row(
                "SELECT report FROM takeover_report WHERE code = ?1",
                [code],
                |r| r.get(0),
            )
            .optional()?;
        Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
    }

    fn fill(
        &self,
        actor: &Actor,
        source: &Source,
        found: &Found,
        work: &Path,
    ) -> Result<(Company, Report, Numbers)> {
        let ledger = Ledger::create(&work.join(LEDGER_FILE))?;
        let company = books::company(source, found)?;
        let (mut report, numbers) = {
            let tx = ledger.write()?;
            // The history of every record would only repeat the takeover.
            let triggers = books::pause_history(&tx)?;
            let mut taking = Taking::new(source, &ledger, &tx);
            taking.books()?;
            taking.lists()?;
            taking.trade()?;
            taking.stock()?;
            taking.serials()?;
            taking.people()?;
            taking.rest()?;
            taking.compare()?;
            taking.compare_records()?;
            let numbers = taking.numbers();
            let mut report = taking.report;
            report.left.extend(source.left()?);
            for trigger in triggers {
                tx.execute_batch(&trigger)?;
            }
            log(
                &tx,
                actor,
                "preluare din SAGA C",
                &format!("{} {}", found.code, found.name),
            )?;
            tx.commit()?;
            (report, numbers)
        };
        // A broken file is ours; anything else was so in the old books.
        let (broken, found): (Vec<_>, Vec<_>) = ledger
            .verify()?
            .into_iter()
            .partition(|p| BROKEN.iter().any(|b| p.starts_with(b)));
        if !broken.is_empty() {
            return Err(stopped(broken));
        }
        report.found.extend(found);
        Ok((company, report, numbers))
    }

    /// Puts the finished books in the place of those of a company, which are archived in the
    /// same moment. Gives the name of the archive.
    fn put_in_place(
        &mut self,
        work: &Path,
        company: Company,
        code: &str,
    ) -> Result<(Company, String)> {
        let before = self.get(code)?;
        let stem = chrono::Local::now()
            .format("inainte-de-preluare-%d-%m-%Y")
            .to_string();
        let staged = Connection::open(work.join(LEDGER_FILE))?;
        self.idle.forget(&self.books_path(code));
        let mut live = Connection::open(self.books_path(code))?;
        let (_, archive) =
            replace_books(&staged, &mut live, || self.write_archive(&before, &stem))?;
        live.busy_timeout(std::time::Duration::from_secs(10))?;
        live.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        drop((staged, live));
        fs::remove_dir_all(work)?;
        let company = Company {
            code: before.code,
            blocked: before.blocked,
            ..company
        };
        self.save(&company)?;
        Ok((company, archive))
    }

    /// Gives the finished books their code and their place in the list.
    fn adopt(&mut self, work: &Path, company: Company) -> Result<Company> {
        let mut number = self.last_code()? + 1;
        let mut code = format!("{number:04}");
        while self.folder.join(&code).exists() {
            number += 1;
            code = format!("{number:04}");
        }
        let folder = self.folder.join(&code);
        fs::rename(work, &folder)?;
        let company = Company { code, ..company };
        if let Err(error) = self.save(&company) {
            let _ = fs::remove_dir_all(&folder);
            return Err(error);
        }
        Ok(company)
    }

    /// What a takeover left behind that was killed.
    fn remove_unfinished(&self) -> Result<()> {
        for entry in fs::read_dir(&self.folder)?.flatten() {
            if entry.file_name().to_string_lossy().starts_with(WORK) {
                fs::remove_dir_all(entry.path())?;
            }
        }
        Ok(())
    }
}

/// Turnovers by account and month.
type Turnovers = BTreeMap<(String, String), (i64, i64)>;
