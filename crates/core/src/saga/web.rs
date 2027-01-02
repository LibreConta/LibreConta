//! Reads a company of SAGA WEB over the public service that its maker offers to its users
//! (web.sagasoft.ro/DocumentatieAPI, read on 1 January 2027). It gives lists, a balance and the
//! stock of a period, and no documents. Nothing is ever sent there but the questions.
//!
//! The questions go through [`Web`]: the program has one that uses the network, the tests have one
//! that answers as the documentation says. Every answer is hostile input. The key of the user
//! stays in memory for the length of one reading, and no error carries it.

use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::time::Duration;

use chrono::{Local, NaiveDate};
use serde::Deserialize;

use crate::import_file::{Fields, field_name, flat};
use crate::period::Month;
use crate::stock_import::plain;
use crate::{Error, Result};

/// The address of the service, with its version.
pub const WEB_SERVICE: &str = "https://web.sagasoft.ro/api/v20260225";
/// The longest answer that is read, and the longest list that stands in one.
pub const WEB_ANSWER: usize = 64 * 1024 * 1024;
const UNPACKED: u64 = 192 * 1024 * 1024;
const ROWS: usize = 100_000;
/// How often one question is asked when the service says that it is too early. It takes sixty a
/// minute, but the balance and the stock only once in ten minutes for a company, and does not say
/// whether these two count together.
const TRIES: usize = 3;
const MINUTE: Duration = Duration::from_secs(60);
const LONGEST: Duration = Duration::from_secs(11 * 60);
const KEY: usize = 4096;

/// One question. Not printable, because of the key.
pub struct Ask<'a> {
    /// The path after [`WEB_SERVICE`], with what is asked for.
    pub path: &'a str,
    pub key: &'a str,
    pub tax_code: &'a str,
}

pub struct Answer {
    pub status: u16,
    pub body: Vec<u8>,
    /// `X-Saga-Refresh-Token`: the key from now on. The old one is refused after it.
    pub new_key: Option<String>,
    /// `Retry-After`, in seconds.
    pub wait: Option<u64>,
}

/// Asks the service. An answer that did not come is an error.
pub trait Web {
    fn ask(&self, ask: &Ask<'_>) -> Result<Answer>;
    /// What is read now, in words for the user.
    fn step(&self, what: &str);
    /// Waits before the same question is asked again. An error ends the reading.
    fn rest(&self, time: Duration) -> Result<()>;
}

/// What the user wants from there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Wanted {
    /// The first month that is worked here. The balance and the stock are those of the day before.
    pub start: Month,
    #[serde(default)]
    pub balances: bool,
    #[serde(default)]
    pub stock: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Part {
    Customers,
    Suppliers,
    Groups,
    Warehouses,
    Items,
    Balance,
    Stock,
}

impl Part {
    /// The lists first: a key that is not good is found out before the two questions that can be
    /// asked only once in ten minutes.
    const ALL: [Part; 7] = [
        Part::Customers,
        Part::Suppliers,
        Part::Groups,
        Part::Warehouses,
        Part::Items,
        Part::Balance,
        Part::Stock,
    ];

    /// The path, the root of the answer, and what it is.
    const fn known(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Part::Customers => ("/Export/GetClienti", "clienti", "clienții"),
            Part::Suppliers => ("/Export/GetFurnizori", "furnizori", "furnizorii"),
            Part::Groups => ("/Export/GetGrupe", "grupe", "grupele de articole"),
            Part::Warehouses => ("/Export/GetGestiuni", "gestiuni", "gestiunile"),
            Part::Items => ("/Export/GetArticole", "articole", "articolele"),
            Part::Balance => ("/Situatii/GetBalanta", "balanta", "balanța"),
            Part::Stock => ("/Situatii/GetSituatieStocuri", "situatie", "stocurile"),
        }
    }
}

/// What was read of a company, as it came: the rows of each list, by the names of their fields.
pub struct WebReading {
    pub(super) wanted: Wanted,
    tax_code: String,
    end: NaiveDate,
    parts: BTreeMap<Part, Vec<Fields>>,
}

/// The key as it goes into a header. People also copy the word before it.
pub fn web_key(key: &str) -> Result<String> {
    let key = key.trim();
    let key = key.strip_prefix("Bearer ").unwrap_or(key).trim();
    if key.is_empty() {
        return Err(Error::MissingField("Cheia de acces"));
    }
    if key.len() > KEY || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Error::Refused(
            "Cheia de acces nu este întreagă sau are semne în plus. Copiați-o din nou din SAGA WEB",
        ));
    }
    Ok(key.to_owned())
}

impl WebReading {
    /// `tax_code` in digits, as the service knows the company.
    pub fn new(tax_code: &str, wanted: Wanted) -> Result<WebReading> {
        let end = wanted.start.first_day().pred_opt();
        let end = end.ok_or(Error::InvalidPeriod)?;
        if (wanted.balances || wanted.stock) && end > Local::now().date_naive() {
            return Err(Error::Rule(format!(
                "Luna de dinainte de {} nu s-a terminat. Alegeți o lună de începere care a venit",
                wanted.start.title()
            )));
        }
        Ok(WebReading {
            wanted,
            tax_code: tax_code.to_owned(),
            end,
            parts: BTreeMap::new(),
        })
    }

    /// Whether this is the same work, so that what is here already needs no second question.
    pub fn is_for(&self, tax_code: &str, wanted: Wanted) -> bool {
        self.tax_code == tax_code && self.wanted == wanted
    }

    /// The last day that SAGA WEB is asked about.
    pub(super) fn end(&self) -> NaiveDate {
        self.end
    }

    pub(super) fn rows(&self, part: Part) -> &[Fields] {
        self.parts.get(&part).map_or(&[], Vec::as_slice)
    }

    /// Asks for what is not here yet. What came stays when a later question fails. Gives also the
    /// key that the service put in the place of the one of the user, which is then the only good
    /// one, whatever became of the reading.
    pub fn read(&mut self, web: &dyn Web, key: &str) -> (Result<()>, Option<String>) {
        let key = match web_key(key) {
            Ok(key) => key,
            Err(error) => return (Err(error), None),
        };
        let mut line = Line {
            web,
            keys: vec![key],
            tax_code: &self.tax_code,
        };
        let mut done = Ok(());
        let month = Month::of(self.end);
        for part in Part::ALL {
            let skipped = match part {
                Part::Balance => !self.wanted.balances,
                Part::Stock => !self.wanted.stock,
                _ => false,
            };
            if skipped || self.parts.contains_key(&part) {
                continue;
            }
            let (path, _, what) = part.known();
            let mut path = path.to_owned();
            if matches!(part, Part::Balance | Part::Stock) {
                path += &format!(
                    "?dataStart={}&dataEnd={}",
                    month.first_day().format("%d.%m.%Y"),
                    self.end.format("%d.%m.%Y")
                );
            }
            if part == Part::Balance {
                // With the analytic accounts.
                path += "&tipBalanta=1";
            }
            web.step(what);
            match line.list(part, &path) {
                Ok(rows) => drop(self.parts.insert(part, rows)),
                Err(error) => {
                    done = Err(error);
                    break;
                }
            }
        }
        let new = line.keys.len() > 1;
        (done, line.keys.pop().filter(|_| new))
    }
}

/// The questions, with the key of the user and those that the service put in its place.
struct Line<'a> {
    web: &'a dyn Web,
    /// Only the last one is good.
    keys: Vec<String>,
    tax_code: &'a str,
}

impl Line<'_> {
    /// The rows of one answer. The service refuses to give an empty list, and that is no failure.
    fn list(&mut self, part: Part, path: &str) -> Result<Vec<Fields>> {
        let (_, root, what) = part.known();
        let body = match self.answer(path)? {
            Ok(body) => body,
            Err(said) if nothing(part, &said) => return Ok(Vec::new()),
            Err(said) => {
                return Err(Error::Rule(format!(
                    "SAGA WEB nu a dat {what}. Răspunsul lui: {said}"
                )));
            }
        };
        let (found, rows) = flat(&unpacked(body)?, ROWS)
            .map_err(|error| Error::Rule(format!("SAGA WEB nu a dat bine {what}: {error}")))?;
        if found != root {
            return Err(Error::Rule(format!(
                "SAGA WEB nu a dat {what}, ci altceva: „{}”",
                shown(&found)
            )));
        }
        Ok(rows)
    }

    /// What an answer says against the question. A service that repeats what it was asked must
    /// not bring a key into a message.
    fn said(&self, body: &[u8]) -> Option<String> {
        said(body, |reason| {
            let hidden = self.keys.iter();
            hidden.fold(reason.to_owned(), |text, key| text.replace(key, "…"))
        })
    }

    /// The content of an answer, or what the service said against it.
    fn answer(&mut self, path: &str) -> Result<std::result::Result<Vec<u8>, String>> {
        for tried in 1..=TRIES {
            let key = self.keys.last().cloned().unwrap_or_default();
            let ask = Ask {
                path,
                key: &key,
                tax_code: self.tax_code,
            };
            let answer = self.web.ask(&ask)?;
            if let Some(new) = &answer.new_key {
                let new = web_key(new).map_err(|_| {
                    Error::Refused(
                        "SAGA WEB a schimbat cheia cu una care nu se poate folosi. Faceți alta acolo",
                    )
                })?;
                if new != key {
                    self.keys.push(new);
                }
            }
            return match answer.status {
                200 => match self.said(&answer.body) {
                    None => Ok(Ok(answer.body)),
                    Some(said) => Ok(Err(said)),
                },
                400 | 422 => Ok(Err(self
                    .said(&answer.body)
                    .unwrap_or_else(|| "cererea nu este corectă".to_owned()))),
                401 | 403 => {
                    let said = self.said(&answer.body);
                    Err(Error::Rule(format!(
                        "SAGA WEB nu a primit cheia{}. Faceți alta în SAGA WEB (Utilizatori, \
                         Integrare API) și verificați codul fiscal al societății: {}",
                        said.map(|s| format!(" ({s})")).unwrap_or_default(),
                        self.tax_code
                    )))
                }
                404 | 410 => Err(Error::Refused(
                    "SAGA WEB nu mai are această adresă. Serviciul lui s-a schimbat, iar LibreConta \
                     trebuie adus la zi",
                )),
                429 if tried < TRIES => {
                    let wait = answer.wait.map_or(MINUTE, Duration::from_secs);
                    self.web.rest(wait.clamp(Duration::from_secs(1), LONGEST))?;
                    continue;
                }
                429 => break,
                other => Err(Error::Rule(format!(
                    "SAGA WEB are o problemă tehnică ({other}). Încercați din nou mai târziu"
                ))),
            };
        }
        Err(Error::Refused(
            "SAGA WEB primește prea multe cereri pentru societate. Încercați din nou peste zece \
             minute",
        ))
    }
}

/// Whether a refusal only says that there is nothing to give. The documentation has the words for
/// the lists; those for a company without stock are not known.
fn nothing(part: Part, said: &str) -> bool {
    let said = plain(said);
    said.starts_with("nuexistanicio") || part == Part::Stock && said.starts_with("nuexista")
}

/// A text from outside, short and on one line.
pub(super) fn shown(text: &str) -> String {
    let text: String = text.chars().filter(|c| !c.is_control()).take(200).collect();
    text.trim().to_owned()
}

/// The refusal in an answer: a JSON object with its reason in `error` or in `message`. The samples
/// of the documentation lack a comma, so an object that does not read as one is searched.
fn said(body: &[u8], clear: impl Fn(&str) -> String) -> Option<String> {
    let body = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body);
    if body.trim_ascii_start().first() != Some(&b'{') {
        return None;
    }
    let text = std::str::from_utf8(body).ok()?;
    let value: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let reason = ["error", "message", "Message", "title"]
        .iter()
        .filter_map(|key| match value.get(*key) {
            Some(reason) => Some(shown(&clear(reason.as_str()?))),
            None => {
                let (_, rest) = text.split_once(&format!("\"{key}\""))?;
                let rest = rest.trim_start().strip_prefix(':')?.trim_start();
                let reason = rest.strip_prefix('"')?.split('"').next()?;
                Some(shown(&clear(reason)))
            }
        })
        .find(|reason| !reason.is_empty());
    Some(reason.unwrap_or_else(|| "fără un motiv".to_owned()))
}

/// The lists come as a ZIP with one file, the balance and the stock as they are.
fn unpacked(body: Vec<u8>) -> Result<Vec<u8>> {
    if !body.starts_with(b"PK") {
        return Ok(body);
    }
    let damaged = || Error::Refused("Arhiva trimisă de SAGA WEB este deteriorată. Reluați");
    let mut zip = zip::ZipArchive::new(Cursor::new(body)).map_err(|_| damaged())?;
    if zip.len() != 1 {
        return Err(damaged());
    }
    let entry = zip.by_index(0).map_err(|_| damaged())?;
    let mut content = Vec::new();
    // The declared size is not trusted.
    let read = entry.take(UNPACKED + 1).read_to_end(&mut content);
    if read.map_err(|_| damaged())? as u64 > UNPACKED {
        return Err(Error::TooLarge);
    }
    Ok(content)
}

/// The value of a field, by its name in the documentation.
pub(super) fn get<'a>(row: &'a Fields, field: &str) -> &'a str {
    row.get(&field_name(field)).map_or("", |v| v.trim())
}

/// A figure of a row with any count of decimals, in units of `places` decimals. An empty field is
/// zero. Nothing for what is no number, and for a field that is not there: the service has changed.
pub(super) fn figure(row: &Fields, field: &str, places: u32) -> Option<i64> {
    let text = row.get(&field_name(field))?.trim();
    if text.is_empty() {
        return Some(0);
    }
    let text = crate::import::number(text);
    let (whole, decimals) = text.split_once('.').unwrap_or((&text, ""));
    // Six are kept: beyond them a figure is the rest of a division.
    let decimals = decimals.get(..6).unwrap_or(decimals);
    crate::stock_import::rounded(&format!("{whole}.{decimals}"), places)
}
