//! "Declarații ANAF": the declarations of a company in one list, their check and signature by
//! DUKIntegrator, their way to ANAF, their receipts, and the messages of SPV.
//!
//! What needs the certificate works only on the computer of the program, where the token is.
//! Nothing goes to ANAF by itself, and none of this is open to keys of other programs.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path as FilePath, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, post};
use libreconta_core::company::Company;
use libreconta_core::filing::anaf::{self, Door, Mailbox, Sent};
use libreconta_core::filing::read::{
    Shelf, Unreadable, archive_in, declaration_in, digest, is_signed,
};
use libreconta_core::filing::{Filing, SENT, State as Stage, twin_of};
use libreconta_core::fiscal::digits;
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::users::Operation;
use libreconta_core::{Error, Result, base64};
use serde::Deserialize;
use serde_json::{Value, json};

use super::access::{Account, Identity};
use super::documents::Nothing;
use super::{Input, Shared, User, blocking, ok};
use crate::anaf_tool::{AnafTool, Verdict, Wish, has_screen};
use crate::certificate::{self, Certificate};
use crate::filing_net::{self, Visits};
use crate::folder::{self, Near};

/// Where an Admin keeps the name of the other folder with declarations.
const EXTRA: &str = "declaratii-dosar";

type Certificates = Box<dyn Fn() -> Result<Vec<Certificate>> + Send + Sync>;

pub(super) struct Filings {
    visits: Visits,
    certificates: Certificates,
    /// Could somebody at this computer use a certificate here?
    within_reach: fn() -> bool,
    shelf: Mutex<Shelf>,
    extra: PathBuf,
    /// The messages that a user has seen for a company: only these can be opened.
    listed: Mutex<HashMap<(String, String), HashSet<String>>>,
}

impl Filings {
    pub(super) fn new(data: &FilePath) -> Filings {
        Filings {
            visits: Visits::new(filing_net::way()),
            certificates: Box::new(certificate::all),
            within_reach: || filing_net::knows_certificates() && has_screen(),
            shelf: Mutex::default(),
            extra: data.join(EXTRA),
            listed: Mutex::default(),
        }
    }

    /// The other folder that is looked at, when there is one.
    pub(super) fn extra(&self) -> String {
        let kept = fs::read_to_string(&self.extra).unwrap_or_default();
        kept.trim().to_owned()
    }

    pub(super) fn choose_extra(&self, folder: &str) -> Result<()> {
        let folder = folder.trim();
        if folder.is_empty() {
            return match fs::remove_file(&self.extra) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
                _ => Ok(()),
            };
        }
        let path = FilePath::new(folder);
        if !path.is_absolute() || !path.is_dir() {
            return Err(Error::Refused(
                "Scrieți calea întreagă a unui dosar care există",
            ));
        }
        fs::write(&self.extra, folder)?;
        Ok(())
    }

    fn certificate(&self, id: &str) -> Result<Certificate> {
        let all = (self.certificates)()?;
        let found = all.into_iter().find(|c| c.id == id && !id.is_empty());
        let found = found.ok_or(Error::Refused(
            "Certificatul nu mai apare. Introduceți tokenul și alegeți din nou certificatul",
        ))?;
        if found.valid {
            Ok(found)
        } else {
            Err(Error::Refused("Certificatul a expirat. Alegeți altul"))
        }
    }
}

/// The screen that makes a declaration: who may not open it does not see the declaration here
/// either, because D112 holds the salaries.
fn screen(kind: &str) -> &'static str {
    match kind {
        "D112" => "payroll",
        "D300" | "D301" | "D390" | "D392" | "D394" | "D398" | "D700" => "vat",
        "D100" | "D107" | "D177" => "closing",
        kind if kind.starts_with("D406") => "saft",
        kind if kind.starts_with('S') => "statements",
        _ => "declarations",
    }
}

/// One company, for one request.
struct Desk {
    companies: Shared,
    filings: Arc<Filings>,
    tool: AnafTool,
    company: Company,
    ledger: Ledger,
    folder: PathBuf,
    user: Arc<Account>,
    actor: Actor,
    near: bool,
}

impl Desk {
    fn sees(&self, kind: &str) -> bool {
        let code = Some(self.company.code.as_str());
        let screen = [screen(kind)];
        self.user.check(code, &screen, Operation::Read).is_ok()
    }

    fn filing(&self, id: i64) -> Result<Filing> {
        let filing = self.ledger.filing(id)?;
        // As if it were not there.
        if self.sees(&filing.kind) {
            Ok(filing)
        } else {
            Err(Error::UnknownRecord("Declarația"))
        }
    }

    fn tax_code(&self) -> String {
        digits(&self.company.tax_code)
    }

    /// The same declaration goes once, also when it stands in two folders, or in the books of two
    /// companies with one tax code: a company and its copy. Where nobody knows, a person who has
    /// looked in SPV decides. Another content of the same kind and period that went from such
    /// books is a question, unless the user has said `again`.
    fn went_elsewhere(&self, filing: &Filing, again: bool) -> Result<()> {
        const LOOKED: &str =
            "Ați verificat în SPV că declarația nu a ajuns? Cu „Da” o depuneți de aici";
        let digest = &filing.digest;
        for twin in self.ledger.filing_elsewhere(Some(filing.id), digest)? {
            let name = twin.name;
            if !twin.unsure {
                return Err(Error::Rule(format!(
                    "Aceeași declarație a fost deja depusă: rândul cu fișierul {name}"
                )));
            }
            self.actor.confirm(format!(
                "Aceeași declarație are o depunere nesigură din {}, în rândul cu fișierul {name}. {LOOKED}",
                twin.at
            ))?;
        }
        let companies = &self.companies;
        let companies = companies.lock().unwrap_or_else(PoisonError::into_inner);
        for other in companies.list()? {
            if other.code == self.company.code || digits(&other.tax_code) != self.tax_code() {
                continue;
            }
            let code = Some(other.code.as_str());
            let seen = self.user.check(code, &["filings"], Operation::Read);
            let place = if seen.is_ok() {
                format!("societatea {} {}", other.code, other.name)
            } else {
                "altă societate cu același cod fiscal".into()
            };
            let Ok(books) = companies.ledger(&other.code) else {
                self.actor.confirm(format!(
                    "Nu se știe dacă declarația a fost depusă din {place}: datele ei nu se pot citi. {LOOKED}"
                ))?;
                continue;
            };
            for twin in books.filing_elsewhere(None, digest)? {
                // Books that were copied from these hold the same sending, not another one, but
                // somebody can have learned there what became of it.
                match self.ledger.filing_known(digest, &twin.at)? {
                    Some(Stage::Unsure) if !twin.unsure => {
                        return Err(Error::Rule(format!(
                            "Depunerea nesigură a ajuns la ANAF: {place} are ID-ul ei. Scrieți-l și aici, cu „Scriu ID-ul recipisei”"
                        )));
                    }
                    Some(_) => continue,
                    None => {}
                }
                if !twin.unsure {
                    return Err(Error::Rule(format!(
                        "Aceeași declarație a fost deja depusă din {place}"
                    )));
                }
                self.actor.confirm(format!(
                    "Aceeași declarație are o depunere nesigură din {place}, la {}. {LOOKED}",
                    twin.at
                ))?;
            }
            if again {
                continue;
            }
            for (sent, at) in books.filing_sent_of(&filing.kind, &filing.period)? {
                // Not the content that is asked about above, and no sending that these books hold.
                if sent != *digest && self.ledger.filing_known(&sent, &at)?.is_none() {
                    self.actor.confirm(format!(
                        "Din {place} a fost depusă o declarație {} pentru {}, la {at}, cu alt conținut. O depuneți și pe aceasta?",
                        filing.kind, filing.period
                    ))?;
                    break;
                }
            }
        }
        Ok(())
    }

    fn scan(&mut self) -> Result<()> {
        let own = self.tax_code();
        let shelf = &self.filings.shelf;
        let mut shelf = shelf.lock().unwrap_or_else(PoisonError::into_inner);
        let mut found = shelf.look(&self.folder);
        found.retain(|f| f.tax_code.is_empty() || f.tax_code == own);
        let extra = self.filings.extra();
        if !extra.is_empty() {
            let more = shelf.look(FilePath::new(&extra)).into_iter();
            found.extend(more.filter(|f| f.tax_code == own));
        }
        drop(shelf);
        self.ledger.filings_found(&found)
    }

    /// Is the certificate of this user within reach?
    fn has_certificates(&self) -> bool {
        self.near && (self.filings.within_reach)()
    }

    fn certificate(&self, id: &str) -> Result<Certificate> {
        if !self.has_certificates() {
            return Err(Error::Halts(
                "Certificatul se folosește numai pe calculatorul programului, cu Windows. Semnați în DUKIntegrator și depuneți din pagina ANAF".into(),
            ));
        }
        self.filings.certificate(id).map_err(Error::halting)
    }

    fn listing(&self) -> Result<Value> {
        let all = self.ledger.filings()?;
        let rows: Vec<Value> = all
            .iter()
            .filter(|f| self.sees(&f.kind))
            .map(|filing| {
                let mut row = serde_json::to_value(filing).unwrap_or_default();
                // The screen asks before the server refuses.
                let twin = twin_of(&all, filing).map(|other| other.name.clone());
                row["twin"] = twin.unwrap_or_default().into();
                row
            })
            .collect();
        // Paths of the computer of the program are for who sits there, or runs it.
        let shown = |path: String| {
            if self.near || self.user.admin {
                path
            } else {
                String::new()
            }
        };
        Ok(json!({
            "rows": rows,
            "unread": self.unread(),
            "folder": shown(self.folder.to_string_lossy().into_owned()),
            "extra": shown(self.filings.extra()),
            "near": self.near,
            "certificates": self.has_certificates(),
            "tool": self.tool.folder().is_some(),
            "window": self.near && has_screen() && self.tool.folder().is_some(),
        }))
    }

    /// The PDF files that the last look could not read.
    fn unread(&self) -> Vec<Value> {
        let shelf = &self.filings.shelf;
        let shelf = shelf.lock().unwrap_or_else(PoisonError::into_inner);
        let mut unread = shelf.unread(&self.folder);
        let extra = self.filings.extra();
        // Nobody knows whose such a file is, and the other folder holds those of many.
        if !extra.is_empty() && self.user.admin {
            unread.extend(shelf.unread(FilePath::new(&extra)));
        }
        let said = unread.into_iter().filter(|file| self.sees(&file.kind));
        // A form that is only not validated is no news: it is not listed.
        said.filter_map(|file| {
            let why = file.why?.to_string();
            let name = file.path.file_name()?.to_string_lossy().into_owned();
            Some(json!({ "file": name, "why": why }))
        })
        .collect()
    }

    /// A form that was changed after the row was made, and that says nothing that could be
    /// sent, holds back what was made of it before: somebody is at work on it.
    fn form_in_the_way(&self, filing: &Filing) -> Result<()> {
        let shelf = &self.filings.shelf;
        let shelf = shelf.lock().unwrap_or_else(PoisonError::into_inner);
        let mut forms = shelf.unread(&self.folder).into_iter();
        // By what it declares, not by a name: the row can have that of the XML.
        let Some(form) = forms.find(|u| {
            u.form && u.kind == filing.kind && u.period == filing.period && u.made >= filing.made
        }) else {
            return Ok(());
        };
        let file = form.path.file_name().unwrap_or_default().to_string_lossy();
        let why = match form.why {
            None => "nu este validat. Apăsați „Validare” în formular și salvați-l".to_owned(),
            Some(why) => format!("nu poate fi citit: {why}"),
        };
        Err(Error::Rule(format!(
            "Formularul {file} s-a schimbat între timp și {why}. Sau ștergeți formularul din dosar"
        )))
    }

    /// Lets DUKIntegrator work on a declaration and keeps what it said.
    fn checked(&mut self, filing: &Filing, sign: Option<&Certificate>) -> Result<Verdict> {
        self.form_in_the_way(filing)?;
        let xml = content(filing)?;
        let archive = archive(filing)?;
        let wish = match sign {
            Some(certificate) => Wish::Signed(archive.as_deref(), certificate),
            None if filing.signed => Wish::Check(archive.as_deref()),
            None => Wish::Pdf(archive.as_deref()),
        };
        let verdict = self.tool.check(&self.folder, &filing.name, &xml, wish)?;
        self.ledger.filing_checked(
            filing.id,
            &digest(xml.as_bytes()),
            verdict.accepted,
            &verdict.remarks,
        )?;
        self.scan()?;
        Ok(verdict)
    }

    /// A declaration after a check. One that ANAF has refused keeps that state, so the answer
    /// says itself whether the check went well.
    fn after(&self, id: i64, verdict: &Verdict) -> Result<Value> {
        let mut row = serde_json::to_value(self.filing(id)?).unwrap_or_default();
        row["passed"] = verdict.accepted.into();
        row["remark"] = first_line(&verdict.remarks).into();
        Ok(row)
    }

    /// Validates, signs when nobody has, and sends. Gives back a declaration that the
    /// validator refuses as it is, with its errors.
    fn send(&mut self, id: i64, wanted: &Sending) -> Result<Filing> {
        let Sending { again, seen, .. } = wanted;
        if !wanted.agreed {
            return Err(Error::Refused(
                "Depunerea are nevoie de acordul dumneavoastră",
            ));
        }
        let certificate = self.certificate(&wanted.certificate)?;
        self.scan()?;
        let filing = self.filing(id)?;
        let now = (&filing.digest, filing.signed, &filing.signer);
        if (&seen.digest, seen.signed, &seen.signer) != now {
            return Err(changed());
        }
        let known = |filing: &Filing| {
            if seen.sent != filing.sent {
                return Err(Error::Refused(
                    "Între timp declarația a fost depusă. Apăsați Actualizare și verificați starea ei",
                ));
            }
            filing.may_go(*again)
        };
        known(&filing)?;
        self.went_elsewhere(&filing, *again)?;
        self.ledger.filing_alone(&filing, *again)?;
        self.form_in_the_way(&filing)?;
        if self.tool.folder().is_none() {
            return Err(Error::Halts(
                "O declarație se validează înainte de depunere: pregătiți întâi DUKIntegrator"
                    .into(),
            ));
        }
        if !filing.signed || !filing.known {
            // One that somebody else has signed keeps his signature: only its content is looked at.
            let sign = (!filing.signed).then_some(&certificate);
            let verdict = self.checked(&filing, sign)?;
            if !verdict.accepted && matches!(filing.state, Stage::Invalid | Stage::Faulty) {
                // Its row says what ANAF answered, not this.
                return Err(Error::Rule(format!(
                    "Declarația are erori: {}",
                    first_line(&verdict.remarks)
                )));
            } else if !verdict.accepted {
                return self.filing(id);
            }
        }
        let filing = self.filing(id)?;
        if filing.state == Stage::Errors {
            return Ok(filing);
        }
        // Somebody can make it anew while the PIN is waited for.
        if filing.digest != seen.digest {
            return Err(changed());
        }
        let pdf = fs::read(&filing.pdf_path)?;
        let found = declaration_in(&pdf).map_err(unreadable)?;
        let same = found.is_some_and(|(xml, _)| digest(&xml) == filing.digest);
        if !is_signed(&pdf) || !same {
            return Err(Error::Refused(
                "Fișierul s-a schimbat între timp. Apăsați Actualizare și reluați",
            ));
        }
        let (filings, user) = (self.filings.clone(), self.user.name.clone());
        let answer = filings
            .visits
            .inside(&user, &certificate.id, Door::Sending, |inside| {
                // Only one is here at a time, so nobody sends it between these questions and the note.
                known(&self.filing(id)?)?;
                self.went_elsewhere(&filing, *again)?;
                // Written down before it goes: whatever happens now, nobody sends it twice unasked.
                let name = &certificate.name;
                let digest = &filing.digest;
                let actor = &self.actor;
                let sent = self.ledger.filing_goes(actor, id, name, *again, digest)?;
                let answer = match inside.send(&filing.name, &pdf) {
                    Ok(answer) => answer,
                    Err(error) => {
                        let why = format!("{error}. Verificați în SPV dacă declarația a ajuns");
                        Sent::Unclear(why)
                    }
                };
                self.ledger.filing_answered(actor, sent, &answer)?;
                Ok(Some(answer).filter(|answer| *answer != Sent::LoggedOut))
            })?;
        if let Sent::Taken(number) = answer {
            // Only a copy, by its number; the books hold the way of the declaration.
            let kept = self.folder.join(SENT);
            let _ = fs::create_dir_all(&kept);
            let _ = fs::write(kept.join(format!("{number}.pdf")), &pdf);
        }
        self.filing(id)
    }

    /// Asks ANAF what became of a declaration, and fetches its receipt.
    fn state(&mut self, id: i64) -> Result<Filing> {
        let filing = self.filing(id)?;
        let at_counter = filing.receipt_id.is_empty();
        let number = if at_counter {
            &filing.counter_id
        } else {
            &filing.receipt_id
        };
        if number.is_empty() {
            return Err(Error::Refused("Declarația nu are încă un ID de recipisă"));
        }
        let filings = self.filings.clone();
        let visitor = filings.visits.visitor();
        let found = anaf::stand(visitor, number, at_counter, &self.tax_code())?;
        // One that was sent from here, or typed: it is that one which gets the answer.
        let Some(sent) = filing.sending else {
            return Ok(filing);
        };
        let Some(stand) = found else {
            if filing.state == Stage::Waiting {
                let said = "ANAF nu arată încă această depunere";
                self.ledger.filing_said(sent, said)?;
            }
            return self.filing(id);
        };
        // A number that somebody typed can be that of another declaration.
        if filing.by_hand && !anaf::same_kind(&stand.kind, &filing.kind) {
            return Err(Error::Rule(format!(
                "ID-ul {number} este al unei declarații {}, nu {}. Corectați-l cu „Scriu ID-ul recipisei”",
                stand.kind, filing.kind
            )));
        }
        self.ledger.filing_stands(sent, &stand)?;
        if stand.receipt
            && !(filing.receipt && filing.state == Stage::from(stand.verdict))
            && let Some(pdf) = anaf::receipt(visitor, &stand.receipt_id)?
        {
            self.ledger.filing_keep_receipt(sent, &pdf)?;
            let kept = self.folder.join(SENT);
            let _ = fs::create_dir_all(&kept);
            let name = format!("recipisa_{}.pdf", stand.receipt_id);
            let _ = fs::write(kept.join(name), &pdf);
        }
        self.filing(id)
    }

    fn messages(&mut self, certificate: &str, days: u32) -> Result<Mailbox> {
        let certificate = self.certificate(certificate)?;
        let (user, tax_code) = (self.user.name.clone(), self.tax_code());
        let door = Door::Mailbox;
        let visits = &self.filings.visits;
        let mut mailbox = visits.inside(&user, &certificate.id, door, |inside| {
            inside.messages(days, &tax_code)
        })?;
        // A receipt or a copy of D112 is not for who may not see the salaries.
        let code = Some(self.company.code.as_str());
        let hidden: Vec<&str> = ["D112", "D205"]
            .into_iter()
            .filter(|kind| {
                let screen = [screen(kind)];
                self.user.check(code, &screen, Operation::Read).is_err()
            })
            .collect();
        let shown = |details: &str| !hidden.iter().any(|kind| details.contains(kind));
        mailbox.messages.retain(|m| shown(&m.details));
        let ids = mailbox.messages.iter().map(|m| m.id.clone()).collect();
        let listed = &self.filings.listed;
        let mut listed = listed.lock().unwrap_or_else(PoisonError::into_inner);
        listed.insert((user, self.company.code.clone()), ids);
        Ok(mailbox)
    }

    fn message(&mut self, certificate: &str, id: &str) -> Result<Vec<u8>> {
        let certificate = self.certificate(certificate)?;
        let who = (self.user.name.clone(), self.company.code.clone());
        let listed = &self.filings.listed;
        let listed = listed.lock().unwrap_or_else(PoisonError::into_inner);
        // The same certificate opens the messages of other companies too.
        if !listed.get(&who).is_some_and(|ids| ids.contains(id)) {
            return Err(Error::UnknownRecord("Mesajul"));
        }
        drop(listed);
        let visits = &self.filings.visits;
        visits.inside(&who.0, &certificate.id, Door::Mailbox, |inside| {
            inside.message(id)
        })
    }
}

fn changed() -> Error {
    Error::Refused(
        "Fișierul s-a schimbat de când ați văzut lista. Apăsați Actualizare și verificați-l",
    )
}

fn first_line(remarks: &str) -> &str {
    remarks.lines().next().unwrap_or_default()
}

fn unreadable(why: Unreadable) -> Error {
    Error::Invalid(why.to_string())
}

/// The ZIP that goes with some declarations: in the PDF from which the XML is taken, as in a
/// form of ANAF, or beside the XML.
fn archive(filing: &Filing) -> Result<Option<Vec<u8>>> {
    if !filing.xml
        && filing.pdf
        && let Some(zip) = archive_in(&fs::read(&filing.pdf_path)?).map_err(unreadable)?
    {
        return Ok(Some(zip));
    }
    match fs::read(filing.xml_path().with_extension("zip")) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        read => Ok(Some(read?)),
    }
}

/// The XML of a declaration, from its file or from its PDF.
fn content(filing: &Filing) -> Result<String> {
    let bytes = if filing.xml {
        fs::read(filing.xml_path())?
    } else if filing.pdf {
        let pdf = fs::read(&filing.pdf_path)?;
        let found = declaration_in(&pdf).map_err(unreadable)?;
        found.map(|(xml, _)| xml).unwrap_or_default()
    } else {
        return Err(Error::Refused(
            "Fișierul declarației nu mai este în dosar. Generați-l din nou",
        ));
    };
    if digest(&bytes) != filing.digest {
        return Err(Error::Refused(
            "Fișierul s-a schimbat între timp. Apăsați Actualizare și reluați",
        ));
    }
    String::from_utf8(bytes).map_err(|_| Error::Refused("Fișierul nu este în UTF-8"))
}

/// Gives the work its company, its user and the folder of the declarations.
async fn at_desk<F>(from: From, code: String, work: F) -> Response
where
    F: FnOnce(&mut Desk) -> super::Answer + Send + 'static,
{
    let From {
        shared,
        filings,
        tool,
        user,
        actor,
        near,
    } = from;
    blocking(move || {
        let (company, ledger, folder) = {
            let companies = shared.lock().unwrap_or_else(PoisonError::into_inner);
            // The company is looked up first, so the code is one the program gave.
            let company = companies.get(&code)?;
            let folder = companies.folder().join(&company.code).join("declaratii");
            (company, companies.ledger(&code)?, folder)
        };
        work(&mut Desk {
            companies: shared,
            filings,
            tool,
            company,
            ledger,
            folder: std::path::absolute(folder).map_err(Error::from)?,
            user,
            actor,
            near,
        })
    })
    .await
}

/// What every address here needs of its request.
struct From {
    shared: Shared,
    filings: Arc<Filings>,
    tool: AnafTool,
    user: Arc<Account>,
    actor: Actor,
    near: bool,
}

impl axum::extract::FromRequestParts<Shared> for From {
    type Rejection = axum::http::StatusCode;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        shared: &Shared,
    ) -> std::result::Result<Self, Self::Rejection> {
        let missing = axum::http::StatusCode::INTERNAL_SERVER_ERROR;
        let User(actor) = User::from_request_parts(parts, shared).await?;
        let held = &parts.extensions;
        let Identity(user) = held.get().cloned().ok_or(missing)?;
        let Near(near) = held.get().copied().ok_or(missing)?;
        Ok(From {
            shared: shared.clone(),
            filings: held.get().cloned().ok_or(missing)?,
            tool: held.get().cloned().ok_or(missing)?,
            user,
            actor,
            near,
        })
    }
}

#[derive(Deserialize)]
struct Chosen {
    #[serde(default)]
    certificate: String,
}

#[derive(Deserialize)]
struct Sending {
    #[serde(default)]
    certificate: String,
    /// The user has seen the list and said yes, for what he has `seen`.
    #[serde(default)]
    agreed: bool,
    /// It was sent before, and the user wants it once more.
    #[serde(default)]
    again: bool,
    seen: Seen,
}

/// The row as the user has seen it when he said yes.
#[derive(Deserialize)]
struct Seen {
    digest: String,
    #[serde(default)]
    signed: bool,
    signer: String,
    sent: String,
}

#[derive(Deserialize)]
struct Numbers {
    #[serde(default)]
    receipt_id: String,
    #[serde(default)]
    counter_id: String,
}

#[derive(Deserialize)]
struct Wanted {
    #[serde(default)]
    certificate: String,
    #[serde(default)]
    days: u32,
}

pub(super) fn routes() -> Router<Shared> {
    Router::new()
        .route("/filings", get(list))
        .route("/filings/scan", post(scan))
        .route("/filings/certificates", get(certificates))
        .route("/filings/messages", post(messages))
        .route("/filings/messages/{message}", post(message))
        .route("/filings/{id}", axum::routing::put(numbers))
        .route("/filings/{id}/check", post(check))
        .route("/filings/{id}/sign", post(sign))
        .route("/filings/{id}/window", post(window))
        .route("/filings/{id}/send", post(send))
        .route("/filings/{id}/state", post(state))
        .route("/filings/{id}/receipt", get(receipt))
        .route("/filings/{id}/file/{what}", get(file))
        .route("/filings/{id}/show", post(show))
}

async fn list(from: From, State(_): State<Shared>, Path(code): Path<String>) -> Response {
    at_desk(from, code, |desk| ok(desk.listing()?)).await
}

async fn scan(from: From, Path(code): Path<String>, Input(Nothing {}): Input<Nothing>) -> Response {
    at_desk(from, code, |desk| {
        desk.scan()?;
        ok(desk.listing()?)
    })
    .await
}

async fn certificates(from: From, Path(code): Path<String>) -> Response {
    at_desk(from, code, |desk| {
        if !desk.has_certificates() {
            return ok(Vec::<Certificate>::new());
        }
        ok((desk.filings.certificates)()?)
    })
    .await
}

async fn check(
    from: From,
    Path((code, id)): Path<(String, i64)>,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    at_desk(from, code, move |desk| {
        desk.scan()?;
        let filing = desk.filing(id)?;
        let verdict = desk.checked(&filing, None)?;
        ok(desk.after(id, &verdict)?)
    })
    .await
}

async fn sign(
    from: From,
    Path((code, id)): Path<(String, i64)>,
    Input(chosen): Input<Chosen>,
) -> Response {
    at_desk(from, code, move |desk| {
        let certificate = desk.certificate(&chosen.certificate)?;
        desk.scan()?;
        let filing = desk.filing(id)?;
        let verdict = desk.checked(&filing, Some(&certificate))?;
        ok(desk.after(id, &verdict)?)
    })
    .await
}

async fn window(
    from: From,
    Path((code, id)): Path<(String, i64)>,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    at_desk(from, code, move |desk| {
        if !desk.near || !has_screen() {
            return Err(Error::Refused(
                "Fereastra DUKIntegrator se deschide numai pe calculatorul programului",
            )
            .into());
        }
        desk.scan()?;
        let filing = desk.filing(id)?;
        desk.form_in_the_way(&filing)?;
        let xml = content(&filing)?;
        let archive = archive(&filing)?;
        let tool = &desk.tool;
        let place = tool.sign(&desk.folder, &filing.name, &xml, archive.as_deref())?;
        // The signed PDF appears there, and the next look finds it.
        let _ = folder::show(&place, Near(desk.near));
        ok(json!({ "folder": place }))
    })
    .await
}

async fn send(
    from: From,
    Path((code, id)): Path<(String, i64)>,
    Input(sending): Input<Sending>,
) -> Response {
    at_desk(from, code, move |desk| ok(desk.send(id, &sending)?)).await
}

async fn state(
    from: From,
    Path((code, id)): Path<(String, i64)>,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    at_desk(from, code, move |desk| ok(desk.state(id)?)).await
}

async fn numbers(
    from: From,
    Path((code, id)): Path<(String, i64)>,
    Input(typed): Input<Numbers>,
) -> Response {
    at_desk(from, code, move |desk| {
        desk.filing(id)?;
        let actor = desk.actor.clone();
        let ledger = &mut desk.ledger;
        ledger.filing_numbers(&actor, id, &typed.receipt_id, &typed.counter_id)?;
        ok(desk.filing(id)?)
    })
    .await
}

async fn receipt(from: From, Path((code, id)): Path<(String, i64)>) -> Response {
    at_desk(from, code, move |desk| {
        desk.filing(id)?;
        let (number, pdf) = desk
            .ledger
            .filing_receipt(id)?
            .ok_or(Error::UnknownRecord("Recipisa"))?;
        ok(json!({ "name": format!("recipisa_{number}.pdf"), "pdf": base64::encode(&pdf) }))
    })
    .await
}

async fn file(from: From, Path((code, id, what)): Path<(String, i64, String)>) -> Response {
    at_desk(from, code, move |desk| {
        let filing = desk.filing(id)?;
        match what.as_str() {
            "pdf" if filing.pdf => {
                let pdf = fs::read(&filing.pdf_path).map_err(Error::from)?;
                let name = format!("{}.pdf", filing.name);
                ok(json!({ "name": name, "pdf": base64::encode(&pdf) }))
            }
            "xml" => {
                let name = format!("{}.xml", filing.name);
                ok(json!({ "name": name, "xml": content(&filing)? }))
            }
            _ => Err(Error::UnknownRecord("Fișierul").into()),
        }
    })
    .await
}

async fn show(
    from: From,
    Path((code, id)): Path<(String, i64)>,
    Input(Nothing {}): Input<Nothing>,
) -> Response {
    at_desk(from, code, move |desk| {
        let filing = desk.filing(id)?;
        let place = filing.pdf_path.parent().filter(|_| filing.pdf);
        let place = place.unwrap_or(&filing.folder);
        folder::show(place, Near(desk.near))?;
        ok(json!({}))
    })
    .await
}

async fn messages(from: From, Path(code): Path<String>, Input(wanted): Input<Wanted>) -> Response {
    at_desk(from, code, move |desk| {
        let days = if wanted.days == 0 { 60 } else { wanted.days };
        ok(desk.messages(&wanted.certificate, days)?)
    })
    .await
}

async fn message(
    from: From,
    Path((code, id)): Path<(String, String)>,
    Input(chosen): Input<Chosen>,
) -> Response {
    at_desk(from, code, move |desk| {
        let pdf = desk.message(&chosen.certificate, &id)?;
        ok(json!({ "name": format!("mesaj_{id}.pdf"), "pdf": base64::encode(&pdf) }))
    })
    .await
}

#[cfg(all(test, unix))]
#[path = "filings_tests.rs"]
mod tests;
