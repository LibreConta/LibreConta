//! The pages of ANAF on which a declaration is sent, its state is read and its receipt is
//! fetched, and the services of SPV for who has a digital certificate.
//!
//! ANAF publishes the services of SPV (`Prezentare_WS_SPV.txt`, static.anaf.ro). For the two
//! pages there is no document: what stands here follows the pages themselves and the notes of
//! the project `anafpy` (Apache-2.0), which tried them in July 2026. All answers are hostile
//! input: their size is limited and nothing of them is shown as anything but text.
//!
//! The certificate is shown once, by [`Door`]s that the program opens with the help of the
//! system; from then on the cookies of that visit are enough. They are a secret like a password.

use std::collections::BTreeMap;
use std::fmt;

use serde::Serialize;
use serde_json::Value;

use crate::spv::encoded;
use crate::{Error, Result};

/// Where a signed declaration is sent.
pub const SENDING: &str = "https://decl.anaf.mfinante.gov.ro";
/// The messages of SPV for a certificate.
pub const MAILBOX: &str = "https://webserviced.anaf.ro";
/// The state and the receipt of what was sent: the same pages in three places, which fail one
/// without the other.
pub const STATES: [&str; 3] = [
    "https://stare.anaf.ro",
    "https://epatrim.anaf.ro",
    "https://www.anaf.ro",
];
const POLICY: &str = "/my.policy";
const FORM: &str = "/WAS6DUS/";
const UPLOAD: &str = "/WAS6DUS/displayFile.do";
const PAGE_LIMIT: usize = 4 * 1024 * 1024;
const PDF_LIMIT: usize = 64 * 1024 * 1024;
const MOVES: usize = 6;

/// The two places that ask for the certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Door {
    Sending,
    Mailbox,
}

impl Door {
    pub fn host(self) -> &'static str {
        match self {
            Door::Sending => SENDING,
            Door::Mailbox => MAILBOX,
        }
    }

    /// The page behind it, on which one sees that the certificate was taken.
    pub fn inside(self) -> &'static str {
        match self {
            Door::Sending => FORM,
            Door::Mailbox => "/SPVWS2/rest/listaMesaje?zile=1",
        }
    }

    /// The first one has a button "Prezentare certificat" before the certificate is asked for.
    pub fn has_button(self) -> bool {
        self == Door::Sending
    }

    /// Is this the page of somebody who came in?
    pub fn came_in(self, body: &str) -> bool {
        match self {
            Door::Sending => body.to_ascii_lowercase().contains("displayfile.do"),
            Door::Mailbox => {
                serde_json::from_str::<Value>(body.trim()).is_ok_and(|v| v.get("titlu").is_some())
            }
        }
    }
}

/// The cookies of one visit.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Cookies(pub BTreeMap<String, String>);

impl fmt::Debug for Cookies {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Cookies({})", self.0.len())
    }
}

impl Cookies {
    /// Takes what a header `Set-Cookie` says.
    pub fn take(&mut self, header: &str) {
        let pair = header.split(';').next().unwrap_or_default();
        if let Some((name, value)) = pair.split_once('=') {
            let (name, value) = (name.trim(), value.trim());
            let plain = |t: &str| t.bytes().all(|b| b.is_ascii_graphic() && b != b';');
            if !name.is_empty() && plain(name) && plain(value) && self.0.len() < 40 {
                self.0.insert(name.to_owned(), value.to_owned());
            }
        }
    }

    fn header(&self) -> String {
        let pairs: Vec<String> = self.0.iter().map(|(k, v)| format!("{k}={v}")).collect();
        pairs.join("; ")
    }
}

pub struct Visit {
    pub url: String,
    pub cookies: String,
    /// What is sent, with its type. Without it the page is only read.
    pub sent: Option<(String, Vec<u8>)>,
    pub limit: usize,
}

pub struct Page {
    pub status: u16,
    pub location: String,
    pub cookies: Vec<String>,
    pub body: Vec<u8>,
}

/// Opens one page and follows no move by itself. A failure of the network is
/// [`Error::Unanswered`].
pub trait Visitor: Send + Sync {
    fn visit(&self, visit: Visit) -> Result<Page>;
}

/// What became of a declaration that was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    /// ANAF has it, under this number. Whether it is good is said later.
    Taken(String),
    Refused(String),
    /// An answer that says neither.
    Unclear(String),
    /// The visit was over before anything was sent.
    LoggedOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Waiting,
    Accepted,
    /// Errors of validation, which the receipt names.
    Faulty,
    /// Not a declaration that ANAF can register.
    Invalid,
}

/// Whether the page speaks of this kind. It can write `D300` or `300`.
pub fn same_kind(shown: &str, kind: &str) -> bool {
    let mut numbers = shown
        .split(|c: char| !c.is_ascii_digit())
        .filter(|n| !n.is_empty())
        .peekable();
    numbers.peek().is_none() || numbers.any(|n| n == crate::fiscal::digits(kind))
}

/// One line of the page with states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stand {
    pub receipt_id: String,
    pub kind: String,
    pub verdict: Verdict,
    pub said: String,
    /// `INTERNT-1100000001-2026 din 16.07.2026`
    pub registered: String,
    pub receipt: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Message {
    pub id: String,
    pub kind: String,
    pub details: String,
    pub created: String,
    #[serde(skip)]
    pub tax_code: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Mailbox {
    pub messages: Vec<Message>,
    /// Why there is none.
    pub note: String,
}

fn said(text: &str) -> String {
    let text: String = text.chars().filter(|c| !c.is_control()).take(500).collect();
    text.trim().to_owned()
}

/// The text of a page: no tags, no scripts, one space between words.
fn plain(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        out.push(' ');
        rest = &rest[at..];
        let lower: String = rest
            .chars()
            .take(8)
            .collect::<String>()
            .to_ascii_lowercase();
        let end = if lower.starts_with("<script") || lower.starts_with("<style") {
            let close = if lower.starts_with("<script") {
                "</script"
            } else {
                "</style"
            };
            let found = rest.to_ascii_lowercase().find(close).unwrap_or(rest.len());
            found
                + rest[found..]
                    .find('>')
                    .map_or(rest.len() - found, |n| n + 1)
        } else {
            rest.find('>').map_or(rest.len(), |n| n + 1)
        };
        rest = &rest[end..];
    }
    out.push_str(rest);
    let mut text = String::with_capacity(out.len());
    let mut rest = out.as_str();
    while let Some(at) = rest.find('&') {
        text.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.find(';').filter(|end| *end <= 10);
        let letter = end.and_then(|end| entity(&rest[1..end]));
        match (letter, end) {
            (Some(letter), Some(end)) => {
                text.push(letter);
                rest = &rest[end + 1..];
            }
            _ => {
                text.push('&');
                rest = &rest[1..];
            }
        }
    }
    text.push_str(rest);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let number = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return char::from_u32(number);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "nbsp" => ' ',
        "icirc" => 'î',
        "Icirc" => 'Î',
        "acirc" => 'â',
        "Acirc" => 'Â',
        _ => return None,
    })
}

/// Small letters without marks, for looking for a word of ANAF.
fn folded(text: &str) -> String {
    let fold = |c: char| match c {
        'ă' | 'â' | 'Ă' | 'Â' => 'a',
        'î' | 'Î' => 'i',
        'ș' | 'ş' | 'Ș' | 'Ş' => 's',
        'ț' | 'ţ' | 'Ț' | 'Ţ' => 't',
        c => c.to_ascii_lowercase(),
    };
    text.chars().map(fold).collect()
}

fn text_of(page: &Page) -> String {
    // The old pages are in ISO-8859-1, with every other letter as an entity.
    match std::str::from_utf8(&page.body) {
        Ok(text) => text.to_owned(),
        Err(_) => page.body.iter().map(|b| char::from(*b)).collect(),
    }
}

fn first_number(text: &str) -> Option<String> {
    let from = text.find(|c: char| c.is_ascii_digit())?;
    let number: String = text[from..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    (number.len() >= 6).then_some(number)
}

/// Reads the page that answers a sent declaration.
pub fn answer(html: &str) -> Sent {
    let text = plain(html);
    let small = folded(&text);
    if small.contains("depus cu succes") {
        let after = small.find("indexul este").map(|at| &small[at..]);
        return match after.and_then(first_number) {
            Some(number) => Sent::Taken(number),
            None => Sent::Unclear(said(&text)),
        };
    }
    if small.contains("ne cerem scuze") {
        // The reason stands in red.
        let red = html.find("color: red").or_else(|| html.find("color:red"));
        let reason = red
            .and_then(|at| html[at..].find('>').map(|n| at + n + 1))
            .map(|at| &html[at..html[at..].find('<').map_or(html.len(), |n| at + n)])
            .map(|text| said(&plain(text)))
            .filter(|text| !text.is_empty());
        return Sent::Refused(reason.unwrap_or_else(|| said(&text)));
    }
    Sent::Unclear(said(&text))
}

fn verdict(text: &str) -> Option<Verdict> {
    let small = folded(text);
    // "nu este un document valid" stands before "este valid".
    Some(if small.contains("nu este un document valid") {
        Verdict::Invalid
    } else if small.contains("erori de validare") {
        Verdict::Faulty
    } else if small.contains("este valid") {
        Verdict::Accepted
    } else if small.contains("in prelucrare") {
        Verdict::Waiting
    } else {
        return None;
    })
}

/// Reads the page with the states of what a company has sent.
pub fn stands(html: &str) -> Vec<Stand> {
    let mut found = Vec::new();
    let lower = html.to_ascii_lowercase();
    // `to_ascii_lowercase` keeps every byte in its place.
    for (at, _) in lower.match_indices("<tr") {
        let end = lower[at..].find("</tr").map_or(html.len(), |n| at + n);
        let row = &html[at..end];
        let cells: Vec<&str> = lower[at..end]
            .match_indices("<td")
            .map(|(cell, _)| {
                let end = lower[at + cell..end]
                    .find("</td")
                    .map_or(row.len(), |n| cell + n);
                &row[cell..end]
            })
            .collect();
        let [number, kind, state, registered, receipt, ..] = cells[..] else {
            continue;
        };
        let state = plain(state);
        if let (Some(receipt_id), Some(verdict)) = (first_number(&plain(number)), verdict(&state)) {
            found.push(Stand {
                receipt_id,
                kind: said(&plain(kind)),
                verdict,
                said: said(&state),
                registered: said(&plain(registered)),
                receipt: receipt.contains("ObtineRecipisa"),
            });
        }
    }
    found
}

/// Reads the list of messages of SPV.
pub fn mailbox(body: &str) -> Result<Mailbox> {
    let value: Value = serde_json::from_str(body.trim())
        .map_err(|_| Error::Invalid("ANAF: răspunsul SPV nu poate fi citit".to_owned()))?;
    let text = |value: &Value, key: &str| match value.get(key) {
        Some(Value::String(text)) => said(text),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    };
    let problem = text(&value, "eroare");
    if !problem.is_empty() {
        // Without messages there is no list, only this note.
        return if folded(&problem).contains("nu exista mesaje") {
            Ok(Mailbox {
                messages: Vec::new(),
                note: problem,
            })
        } else {
            Err(Error::Invalid(format!("ANAF: {problem}")))
        };
    }
    let all = value.get("mesaje").and_then(Value::as_array);
    let messages = all.into_iter().flatten().map(|m| Message {
        id: text(m, "id"),
        kind: text(m, "tip"),
        details: text(m, "detalii"),
        created: text(m, "data_creare"),
        tax_code: text(m, "cif"),
    });
    let known = |m: &Message| !m.id.is_empty() && m.id.bytes().all(|b| b.is_ascii_digit());
    Ok(Mailbox {
        messages: messages.filter(known).take(5_000).collect(),
        note: String::new(),
    })
}

/// Opens pages in the name of somebody who has shown the certificate.
pub struct Inside<'a> {
    pub visitor: &'a dyn Visitor,
    pub door: Door,
    pub cookies: Cookies,
}

impl Inside<'_> {
    /// A page, after the moves inside this place. Nothing when the certificate is asked again.
    fn open(&mut self, path: &str, limit: usize) -> Result<Option<Page>> {
        let mut path = path.to_owned();
        for _ in 0..MOVES {
            let page = self.visitor.visit(Visit {
                url: format!("{}{path}", self.door.host()),
                cookies: self.cookies.header(),
                sent: None,
                limit,
            })?;
            for cookie in &page.cookies {
                self.cookies.take(cookie);
            }
            if !(300..400).contains(&page.status) {
                return Ok(Some(page));
            }
            let place = page.location.strip_prefix(self.door.host());
            let next = place.unwrap_or(&page.location);
            // The cookies go nowhere else, and the bare policy page wants the certificate.
            if !next.starts_with('/') || next.starts_with("//") || next == POLICY {
                return Ok(None);
            }
            next.clone_into(&mut path);
        }
        Ok(None)
    }

    /// Whether the visit still lasts, without asking for the certificate.
    pub fn lasts(&mut self) -> Result<bool> {
        if self.cookies.0.is_empty() {
            return Ok(false);
        }
        let page = self.open(self.door.inside(), PAGE_LIMIT)?;
        Ok(page.is_some_and(|p| p.status == 200 && self.door.came_in(&text_of(&p))))
    }

    /// Sends a signed declaration, once. After a failure of the network nobody knows whether
    /// it has arrived.
    pub fn send(&mut self, name: &str, pdf: &[u8]) -> Result<Sent> {
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
        let name: String = name
            .chars()
            .map(|c| if plain(c) { c } else { '_' })
            .collect();
        let limit = format!("----LibreConta{}", super::digest(pdf));
        let mut body = format!(
            "--{limit}\r\nContent-Disposition: form-data; name=\"linkdoc\"; \
             filename=\"{name}.pdf\"\r\nContent-Type: application/pdf\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(pdf);
        body.extend_from_slice(format!("\r\n--{limit}--\r\n").as_bytes());
        let page = self.visitor.visit(Visit {
            url: format!("{SENDING}{UPLOAD}"),
            cookies: self.cookies.header(),
            sent: Some((format!("multipart/form-data; boundary={limit}"), body)),
            limit: PAGE_LIMIT,
        })?;
        for cookie in &page.cookies {
            self.cookies.take(cookie);
        }
        Ok(match page.status {
            200 => {
                let text = text_of(&page);
                if folded(&text).contains("nu a fost prezentat") {
                    Sent::LoggedOut
                } else {
                    answer(&text)
                }
            }
            // The wall at the door has answered, not the page behind it.
            300..=399 if at_the_wall(&page.location) => Sent::LoggedOut,
            other => Sent::Unclear(format!("eroare tehnică a serverului ({other})")),
        })
    }

    /// The messages for one tax code. Nothing when the certificate is asked again.
    pub fn messages(&mut self, days: u32, tax_code: &str) -> Result<Option<Mailbox>> {
        let path = format!(
            "/SPVWS2/rest/listaMesaje?zile={}&cif={}",
            days.clamp(1, 60),
            encoded(tax_code)
        );
        let Some(page) = self.open(&path, PAGE_LIMIT)? else {
            return Ok(None);
        };
        let text = text_of(&page);
        if page.status == 200 && folded(&text).contains("nu a fost prezentat") {
            return Ok(None);
        }
        if page.status != 200 {
            return Err(technical(page.status));
        }
        let mut mailbox = mailbox(&text)?;
        mailbox.messages.retain(|m| m.tax_code == tax_code);
        Ok(Some(mailbox))
    }

    /// The document of a message.
    pub fn message(&mut self, id: &str) -> Result<Option<Vec<u8>>> {
        let path = format!("/SPVWS2/rest/descarcare?id={}", encoded(id));
        let Some(page) = self.open(&path, PDF_LIMIT)? else {
            return Ok(None);
        };
        if page.body.starts_with(b"%PDF") {
            return Ok(Some(page.body));
        }
        let text = text_of(&page);
        if folded(&text).contains("nu a fost prezentat") {
            return Ok(None);
        }
        // An answer that is no PDF says why.
        mailbox(&text)?;
        Err(Error::Invalid(
            "ANAF: mesajul nu are un document".to_owned(),
        ))
    }
}

fn technical(status: u16) -> Error {
    Error::Unanswered(format!("eroare tehnică a serverului ({status})"))
}

/// Asks the places one after the other, until one gives a usable answer.
fn anywhere(
    visitor: &dyn Visitor,
    path: &str,
    sent: Option<(&str, String)>,
    limit: usize,
    good: impl Fn(&Page) -> bool,
) -> Result<Page> {
    let mut last = None;
    for place in STATES {
        let page = visitor.visit(Visit {
            url: format!("{place}{path}"),
            cookies: String::new(),
            sent: sent
                .as_ref()
                .map(|(kind, body)| ((*kind).to_owned(), body.clone().into_bytes())),
            limit,
        });
        match page {
            Ok(page) if page.status == 200 && good(&page) => return Ok(page),
            Ok(page) => last = Some(technical(page.status)),
            Err(error) => last = Some(error),
        }
    }
    Err(last.unwrap_or_else(|| technical(0)))
}

/// What ANAF says about the declaration with this number, open to everybody who knows the
/// number and the tax code. Nothing when it does not know it, or not yet.
pub fn stand(
    visitor: &dyn Visitor,
    number: &str,
    at_counter: bool,
    tax_code: &str,
) -> Result<Option<Stand>> {
    let body = format!(
        "ghiseu={}&id={}&cui={}",
        if at_counter { "Y" } else { "N" },
        encoded(number),
        encoded(tax_code)
    );
    let kind = "application/x-www-form-urlencoded";
    let known = |page: &Page| {
        let text = folded(&plain(&text_of(page)));
        [
            "documente depuse",
            "nu a fost identificata",
            "nu ati introdus",
        ]
        .iter()
        .any(|sign| text.contains(sign))
    };
    let path = "/StareD112/vizualizareStare.do";
    let page = anywhere(visitor, path, Some((kind, body)), PAGE_LIMIT, known)?;
    let all = stands(&text_of(&page));
    Ok(all.into_iter().find(|s| {
        // One that was handed in at a counter is known by its registration number.
        s.receipt_id == number || at_counter && s.registered.contains(number)
    }))
}

/// Is this one of the pages that ask who comes in?
fn at_the_wall(location: &str) -> bool {
    let path = location.split_once("://").map_or(location, |(_, rest)| {
        rest.find('/').map_or("", |at| &rest[at..])
    });
    path.starts_with("/my.") || path.starts_with("/vdesk/")
}

/// The receipt, which can be fetched for 60 days. Nothing when it is not there.
pub fn receipt(visitor: &dyn Visitor, number: &str) -> Result<Option<Vec<u8>>> {
    let path = format!(
        "/StareD112/ObtineRecipisa?numefisier={}.pdf",
        encoded(number)
    );
    // An empty answer is the only sign that there is none.
    let known = |page: &Page| page.body.is_empty() || page.body.starts_with(b"%PDF");
    let page = anywhere(visitor, &path, None, PDF_LIMIT, known)?;
    Ok(Some(page.body).filter(|body| !body.is_empty()))
}
