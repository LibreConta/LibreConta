//! "Declarații ANAF": the declarations that stand in the folders of a company, with what the
//! validator said, who signed them, and what became of them at ANAF.
//!
//! The files are the truth about a declaration, and the books about its way: when and by whom
//! it was sent, under which number, and the receipt. [`read`] looks at files, [`anaf`] at the
//! pages of ANAF, [`der`] at certificates, `pdf` into PDF files.

pub mod anaf;
pub mod der;
mod pdf;
pub mod read;

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;

use self::anaf::{Stand, Verdict};
pub(crate) use self::read::digest;
use self::read::{Found, plain_name};
use crate::ledger::{Actor, Ledger, log};
use crate::{Error, Result};

/// The folder with a copy of each file that was sent, under the number of ANAF.
pub const SENT: &str = "depuse";
/// The beginning of the folders in which the window of DUKIntegrator leaves a signed PDF.
pub const SIGNING: &str = "semnare-";
/// The folder with the forms of ANAF that a person fills, by kind and month.
pub const FORMS: &str = "formulare";
/// In the name of a form that somebody had changed and that a new one has replaced.
pub const MOVED_ASIDE: &str = "-modificat-";

/// Where a declaration stands on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Xml,
    Errors,
    Valid,
    Signed,
    /// ANAF may have it, and the program does not know.
    Unsure,
    Waiting,
    Accepted,
    Faulty,
    Invalid,
}

impl State {
    /// How a declaration that was sent is kept.
    fn code(self) -> &'static str {
        match self {
            State::Xml => "xml",
            State::Errors => "errors",
            State::Valid => "valid",
            State::Signed => "signed",
            State::Unsure => "unsure",
            State::Waiting => "waiting",
            State::Accepted => "accepted",
            State::Faulty => "faulty",
            State::Invalid => "invalid",
        }
    }

    fn of(code: &str) -> State {
        [
            State::Waiting,
            State::Accepted,
            State::Faulty,
            State::Invalid,
        ]
        .into_iter()
        .find(|state| state.code() == code)
        .unwrap_or(State::Unsure)
    }
}

impl From<Verdict> for State {
    fn from(verdict: Verdict) -> State {
        match verdict {
            Verdict::Waiting => State::Waiting,
            Verdict::Accepted => State::Accepted,
            Verdict::Faulty => State::Faulty,
            Verdict::Invalid => State::Invalid,
        }
    }
}

/// A sending of the same content from another place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Elsewhere {
    /// The file.
    pub name: String,
    pub at: String,
    /// Nobody knows whether it has arrived.
    pub unsure: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Filing {
    pub id: i64,
    pub kind: String,
    pub period: String,
    pub rectifying: bool,
    pub name: String,
    pub made: String,
    pub state: State,
    /// The file is not the one that was sent.
    pub changed: bool,
    pub document: String,
    pub signer: String,
    pub receipt_id: String,
    pub counter_id: String,
    pub sent: String,
    pub sent_by: String,
    pub receipt: bool,
    pub xml: bool,
    pub pdf: bool,
    /// A PDF with other content was signed after this XML was made.
    pub conflict: bool,
    /// An unsigned PDF with other content is newer: perhaps somebody corrects it.
    pub newer: bool,
    /// Somebody typed the number.
    #[serde(skip)]
    pub by_hand: bool,
    #[serde(skip)]
    pub folder: PathBuf,
    /// The PDF, by its whole path; empty without one.
    #[serde(skip)]
    pub pdf_path: PathBuf,
    pub signed: bool,
    /// The validator has looked at this XML.
    #[serde(skip)]
    pub known: bool,
    /// Which time it was sent, for what ANAF says about that one.
    #[serde(skip)]
    pub sending: Option<i64>,
    /// The XML, by its whole path; empty without one.
    #[serde(skip)]
    pub xml_file: PathBuf,
    /// Of its content: what the user has seen is what goes.
    pub digest: String,
}

impl Filing {
    /// Where its XML stands, or would stand.
    pub fn xml_path(&self) -> PathBuf {
        if self.xml {
            self.xml_file.clone()
        } else {
            self.folder.join(format!("{}.xml", self.name))
        }
    }

    /// Whether it may be sent. `again`: the user knows that it was sent before, and wants to
    /// repeat an uncertain sending, or one with errors, or to replace another variant.
    pub fn may_go(&self, again: bool) -> Result<()> {
        let refused = match self.state {
            _ if self.conflict => {
                "În dosar este și un PDF semnat cu alt conținut decât XML-ul. Semnați XML-ul cu \
                 „Validez și semnez” sau, dacă PDF-ul este cel bun, ștergeți XML-ul din dosar"
            }
            State::Waiting | State::Accepted => "Declarația a fost deja depusă",
            State::Unsure if !again => {
                "Nu se știe dacă declarația a ajuns la ANAF. Verificați în SPV; o depuneți din \
                 nou numai dacă lipsește"
            }
            State::Faulty if !again => {
                "ANAF a găsit erori în această declarație. Aceeași declarație se depune din nou \
                 numai dacă greșeala nu era în ea"
            }
            _ if self.changed && !again => {
                "O altă variantă a acestei declarații a fost deja depusă"
            }
            _ => return Ok(()),
        };
        Err(Error::Refused(refused))
    }
}

/// Another row of the same kind and period that ANAF has or may have, or that could still go.
/// One that has gone is named first.
pub fn twin_of<'a>(rows: &'a [Filing], filing: &Filing) -> Option<&'a Filing> {
    let same = || {
        rows.iter().filter(|other| {
            other.id != filing.id
                && !filing.period.is_empty()
                && (&other.kind, &other.period) == (&filing.kind, &filing.period)
        })
    };
    let went = |f: &&Filing| !f.sent.is_empty() && f.state != State::Invalid;
    let waits = |f: &&Filing| (f.xml || f.pdf) && f.state != State::Errors;
    same().find(went).or_else(|| same().find(waits))
}

const FILINGS: &str = "
    SELECT f.id, f.kind, f.period, f.rectifying, f.name, f.made, f.digest, f.folder, f.pdf, f.xml,
           f.signed, f.signer, f.checked, f.accepted, f.remarks, f.counter_id,
           s.digest, s.at, s.user, s.receipt_id, s.state, s.said, s.receipt IS NOT NULL,
           f.conflict, s.typed, s.id, f.newer
    FROM filing f
    LEFT JOIN filing_sent s ON s.id = (SELECT max(id) FROM filing_sent WHERE filing = f.id)";

fn filing_of(r: &Row<'_>) -> rusqlite::Result<Filing> {
    let digest: String = r.get(6)?;
    let (signed, checked, accepted): (bool, String, bool) = (r.get(10)?, r.get(12)?, r.get(13)?);
    let pdf: String = r.get(8)?;
    let (signer, remarks): (String, String) = (r.get(11)?, r.get(14)?);
    let sent_digest: Option<String> = r.get(16)?;
    let changed = sent_digest.as_ref().is_some_and(|sent| *sent != digest) && !digest.is_empty();
    let known = checked == digest && !checked.is_empty();
    let conflict: bool = r.get(23)?;
    let xml: String = r.get(9)?;
    let first = || remarks.lines().next().unwrap_or_default().to_owned();
    let (state, document) = if sent_digest.is_some() && !changed {
        let state: String = r.get(20)?;
        (State::of(&state), r.get(21)?)
    } else if conflict {
        let said = "În dosar este și un PDF semnat cu alt conținut";
        let state = if known && accepted {
            State::Valid
        } else {
            State::Xml
        };
        (state, said.to_owned())
    } else if known && !accepted {
        (State::Errors, first())
    } else if signed {
        let by = if signer.is_empty() {
            String::new()
        } else {
            format!(" de {signer}")
        };
        (State::Signed, format!("Semnată{by}"))
    } else if known || !pdf.is_empty() {
        (State::Valid, first())
    } else {
        (State::Xml, String::new())
    };
    let sent = |at: usize| {
        Ok::<String, rusqlite::Error>(r.get::<_, Option<String>>(at)?.unwrap_or_default())
    };
    Ok(Filing {
        id: r.get(0)?,
        kind: r.get(1)?,
        period: r.get(2)?,
        rectifying: r.get(3)?,
        name: r.get(4)?,
        made: r.get(5)?,
        state,
        changed,
        document,
        signer: if signed { signer } else { String::new() },
        receipt_id: sent(19)?,
        counter_id: r.get(15)?,
        sent: sent(17)?,
        sent_by: sent(18)?,
        receipt: r.get::<_, Option<bool>>(22)?.unwrap_or(false),
        xml: !xml.is_empty(),
        pdf: !pdf.is_empty(),
        conflict,
        newer: r.get(26)?,
        by_hand: r.get::<_, Option<bool>>(24)?.unwrap_or(false),
        sending: r.get(25)?,
        xml_file: PathBuf::from(xml),
        folder: PathBuf::from(r.get::<_, String>(7)?),
        pdf_path: PathBuf::from(pdf),
        signed,
        known,
        digest,
    })
}

/// What the files of one declaration say together.
struct Together {
    main: Found,
    /// Holds the same XML.
    pdf: Option<Found>,
    xml: Option<Found>,
    conflict: bool,
    newer: bool,
}

/// The declaration is the XML that a program wrote or the form of ANAF that a person validated,
/// the newer of them, or, without both, the PDF that somebody has signed. What DUKIntegrator has
/// made, the copies of what was sent, and last the XML that its window got, say something only
/// when nothing else is there. A PDF that was signed after the XML was made anew does not take
/// its place: a person has to choose. One that has gone to ANAF, with a content in `sent`, and is
/// newer than what was written does take it: an old XML does not make it look unsent.
fn together(files: &[&Found], sent: &BTreeSet<String>) -> Option<Together> {
    let newest = |counts: &dyn Fn(&Found) -> bool| {
        let files = files.iter().copied().filter(|f| counts(f));
        files.max_by_key(|f| (&f.made, f.pdf))
    };
    let own = |f: &Found| number_of_copy(f).is_none();
    let written = |f: &Found| own(f) && (f.form || !f.pdf && !of_the_window(f));
    let main = match newest(&written) {
        Some(last) => {
            let signed = newest(&|f| own(f) && f.signed).map(|f| &f.made);
            newest(&|f| own(f) && f.signed && sent.contains(&f.digest))
                .filter(|gone| gone.made > last.made && signed <= Some(&gone.made))
                .unwrap_or(last)
        }
        None => newest(&|f| own(f) && f.signed)
            .or_else(|| newest(&|f| own(f) && !of_the_window(f)))
            .or_else(|| newest(&|f| !own(f)))
            .or_else(|| newest(&|_| true))?,
    };
    let same = |f: &Found| f.digest == main.digest;
    let of_main = files.iter().copied().filter(|f| same(f));
    let pdf = of_main.clone().filter(|f| f.pdf);
    let pdf = pdf.max_by_key(|f| (f.signed, own(f), &f.made));
    // The XML that was taken out of a form is older than the form once that is validated again,
    // and so can be the ZIP beside it.
    let xml = of_main.filter(|f| !f.pdf && (!main.form || f.made >= main.made));
    let xml = xml.max_by_key(|f| (!of_the_window(f), &f.made));
    let signed = |wanted: bool| {
        let found = newest(&|f| own(f) && f.signed && same(f) == wanted);
        found.map(|f| &f.made)
    };
    let conflict = written(main) && signed(false) > signed(true).max(Some(&main.made));
    let newer = newest(&|f| own(f) && f.pdf && !f.signed && !same(f));
    let newer = newer.is_some_and(|f| f.made > main.made);
    Some(Together {
        newer,
        main: xml.unwrap_or(main).clone(),
        pdf: pdf.cloned(),
        xml: xml.cloned(),
        conflict,
    })
}

/// Did the window of DUKIntegrator get this file, or leave it?
fn of_the_window(file: &Found) -> bool {
    let folder = file.path.parent().and_then(|p| p.file_name());
    folder.is_some_and(|f| f.to_string_lossy().starts_with(SIGNING))
}

/// The names of declarations by the plain ones under which DUKIntegrator gets them, where those
/// are others: of the rows that are there, and of what stands in the folders now.
fn plain_names(known: &[String], found: &[Found]) -> BTreeMap<String, String> {
    let own = || {
        found
            .iter()
            .filter(|f| !f.pdf && !of_the_window(f))
            .map(|f| &f.name)
    };
    let mut plain: BTreeMap<String, String> = known
        .iter()
        .chain(own())
        .map(|name| (plain_name(name), name.clone()))
        .collect();
    for name in own() {
        plain.remove(name);
    }
    plain
}

/// The number of ANAF, when this file is the copy of one that was sent.
fn number_of_copy(file: &Found) -> Option<&str> {
    let stem = file.path.file_stem()?.to_str()?;
    let folder = file.path.parent()?.file_name()?;
    let number = !stem.is_empty() && stem.bytes().all(|b| b.is_ascii_digit());
    (file.signed && folder == SENT && number).then_some(stem)
}

/// A row as it stands before the files are looked at.
struct Kept {
    id: i64,
    name: String,
    kind: String,
    period: String,
    /// Its last sending.
    last: Option<i64>,
    /// Handed in at a counter.
    counter: bool,
    /// The contents with which it has gone.
    sent: BTreeSet<String>,
}

impl Kept {
    /// Such a row is never given up.
    fn went(&self) -> bool {
        self.last.is_some() || self.counter
    }
}

fn kept(conn: &Connection) -> Result<Vec<Kept>> {
    let mut sent: HashMap<i64, BTreeSet<String>> = HashMap::new();
    let mut query = conn.prepare("SELECT filing, digest FROM filing_sent")?;
    let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    for row in rows {
        let (filing, digest) = row?;
        sent.entry(filing).or_default().insert(digest);
    }
    let mut query = conn.prepare(
        "SELECT id, name, kind, period, counter_id <> '',
                (SELECT max(id) FROM filing_sent WHERE filing = filing.id)
         FROM filing ORDER BY id",
    )?;
    let rows = query.query_map([], |r| {
        let id = r.get(0)?;
        Ok(Kept {
            id,
            name: r.get(1)?,
            kind: r.get(2)?,
            period: r.get(3)?,
            counter: r.get(4)?,
            last: r.get(5)?,
            sent: sent.remove(&id).unwrap_or_default(),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Which declaration a file belongs to: kind, period and what else tells two apart. One that
/// says no period goes by its name.
fn declaration_of<'a>(file: &'a Found, name: &'a str) -> (&'a str, &'a str, &'a str) {
    if file.period.is_empty() {
        ("", "", name)
    } else {
        (&file.kind, &file.period, &file.variant)
    }
}

/// The files that make one row.
struct Unit<'a> {
    /// The row that is there, by its place in the list.
    row: Option<usize>,
    files: Vec<&'a Found>,
    /// A second row of a declaration, which went its own way: it keeps its name.
    second: bool,
}

/// Which files make which row: one for each declaration, whatever its files are called. Rows
/// that went to ANAF all stay, also two of one declaration. Gives also the other rows of a
/// declaration that has one now.
fn units<'a>(rows: &[Kept], named: &[(&'a Found, &str)]) -> (Vec<Unit<'a>>, Vec<usize>) {
    let mut declarations: BTreeMap<_, Vec<(&'a Found, &str)>> = BTreeMap::new();
    for &(file, name) in named {
        let declaration = declaration_of(file, name);
        declarations
            .entry(declaration)
            .or_default()
            .push((file, name));
    }
    let mut of: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    let mut taken = vec![false; rows.len()];
    for (at, row) in rows.iter().enumerate() {
        let same = || {
            declarations.iter().filter(|((kind, period, _), _)| {
                !row.period.is_empty() && *kind == row.kind && *period == row.period
            })
        };
        // What went says best, then the name; where nothing else tells apart, all are one.
        let found = same()
            .find(|(_, files)| files.iter().any(|(f, _)| row.sent.contains(&f.digest)))
            .or_else(|| same().find(|(_, files)| files.iter().any(|(_, n)| *n == row.name)))
            .or_else(|| same().find(|((_, _, variant), _)| variant.is_empty()))
            .map(|(declaration, _)| *declaration)
            .or_else(|| {
                let by_name = ("", "", row.name.as_str());
                declarations.get_key_value(&by_name).map(|(d, _)| *d)
            });
        if let Some(declaration) = found {
            of.entry(declaration).or_default().push(at);
            taken[at] = true;
        }
    }
    let (mut units, mut doubles) = (Vec::new(), Vec::new());
    for (declaration, files) in &declarations {
        let mut own = of.remove(declaration).unwrap_or_default();
        // A file of another month under the name of a row that never went takes that row.
        if own.is_empty() {
            let row = rows.iter().enumerate().position(|(at, row)| {
                !taken[at] && !row.went() && files.iter().any(|(_, name)| *name == row.name)
            });
            if let Some(at) = row {
                own.push(at);
                taken[at] = true;
            }
        }
        let named = |at: usize| files.iter().any(|(_, name)| *name == rows[at].name);
        let first = own
            .iter()
            .copied()
            .max_by_key(|&at| (rows[at].went(), rows[at].last, named(at), Reverse(at)));
        let seconds: Vec<usize> = own
            .iter()
            .copied()
            .filter(|&at| Some(at) != first && rows[at].went())
            .collect();
        doubles.extend(
            own.iter()
                .filter(|&&at| Some(at) != first && !rows[at].went()),
        );
        let mut parts: BTreeMap<Option<usize>, Vec<&'a Found>> = BTreeMap::new();
        for &(file, name) in files {
            let gone = |at: &usize| rows[*at].sent.contains(&file.digest);
            let called = |at: &usize| rows[*at].name == name;
            // The content that went says best whose file it is, then the name.
            let second = match seconds.iter().find(|at| gone(at) && called(at)) {
                Some(at) => Some(*at),
                None if first.filter(gone).is_some() => None,
                None => seconds
                    .iter()
                    .find(|at| gone(at))
                    .or_else(|| seconds.iter().find(|at| called(at)))
                    .copied(),
            };
            parts.entry(second.or(first)).or_default().push(file);
        }
        units.extend(parts.into_iter().map(|(row, files)| Unit {
            row,
            files,
            second: row != first,
        }));
    }
    (units, doubles)
}

impl Ledger {
    pub fn filings(&self) -> Result<Vec<Filing>> {
        let mut query = self
            .conn
            .prepare(&format!("{FILINGS} ORDER BY f.period DESC, f.kind, f.name"))?;
        let rows = query.query_map([], filing_of)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn filing(&self, id: i64) -> Result<Filing> {
        self.conn
            .query_row(&format!("{FILINGS} WHERE f.id = ?1"), [id], filing_of)
            .optional()?
            .ok_or(Error::UnknownRecord("Declarația"))
    }

    /// Beside another declaration of its kind and period, one goes only when a person has said
    /// so with `again`: their files can differ in every name and byte and be the same return.
    pub fn filing_alone(&self, filing: &Filing, again: bool) -> Result<()> {
        if again {
            return Ok(());
        }
        let rows = self.filings()?;
        let Some(other) = twin_of(&rows, filing) else {
            return Ok(());
        };
        Err(Error::Rule(format!(
            "În listă mai este o declarație {} pentru {}, în fișierul {}. Apăsați „Actualizare” și reluați: o depuneți și pe aceasta numai dacă bifați că ați verificat care este cea bună",
            filing.kind, filing.period, other.name
        )))
    }

    /// The contents of this kind and period that ANAF has, or may have, with the moment of each.
    pub fn filing_sent_of(&self, kind: &str, period: &str) -> Result<Vec<(String, String)>> {
        let mut query = self.conn.prepare(
            "SELECT s.digest, s.at FROM filing_sent s JOIN filing f ON f.id = s.filing
             WHERE f.kind = ?1 AND f.period = ?2 AND ?2 <> ''
                 AND (s.state IN ('waiting', 'accepted', 'faulty') OR s.state = 'unsure'
                      AND s.id = (SELECT max(id) FROM filing_sent WHERE filing = s.filing))
             ORDER BY s.id DESC",
        )?;
        let rows = query.query_map([kind, period], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The other declarations with which this content went to ANAF, or may have gone: the same
    /// file in a second folder is a row of its own. An uncertain sending counts until that
    /// declaration was sent again.
    pub fn filing_elsewhere(&self, id: Option<i64>, digest: &str) -> Result<Vec<Elsewhere>> {
        let mut query = self.conn.prepare(
            "SELECT f.name, s.at, s.state = 'unsure' FROM filing_sent s
             JOIN filing f ON f.id = s.filing
             WHERE s.digest = ?1 AND s.filing IS NOT ?2
                 AND (s.state IN ('waiting', 'accepted') OR s.state = 'unsure'
                      AND s.id = (SELECT max(id) FROM filing_sent WHERE filing = s.filing))
             ORDER BY s.state = 'unsure', s.id DESC",
        )?;
        let rows = query.query_map(params![digest, id], |r| {
            Ok(Elsewhere {
                name: r.get(0)?,
                at: r.get(1)?,
                unsure: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What these books know of the sending of this moment. Those of a copy of the company hold
    /// the same ones.
    pub fn filing_known(&self, digest: &str, at: &str) -> Result<Option<State>> {
        let found = self.conn.query_row(
            "SELECT state FROM filing_sent WHERE digest = ?1 AND at = ?2 ORDER BY id DESC LIMIT 1",
            [digest, at],
            |r| Ok(State::of(&r.get::<_, String>(0)?)),
        );
        Ok(found.optional()?)
    }

    /// Takes what stands in the folders now. A declaration whose files are gone stays when it
    /// was sent, and goes when it was not.
    pub fn filings_found(&mut self, found: &[Found]) -> Result<()> {
        // From the reading on nobody else writes: what is decided about a row stays true.
        let tx = self.write()?;
        let rows = kept(&tx)?;
        let known: Vec<String> = rows.iter().map(|row| row.name.clone()).collect();
        let sent: BTreeMap<String, String> = {
            let sql = "SELECT s.receipt_id, f.name FROM filing_sent s
                       JOIN filing f ON f.id = s.filing
                       WHERE s.receipt_id <> '' AND s.typed = 0 ORDER BY s.id";
            let mut query = tx.prepare(sql)?;
            let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let plain = plain_names(&known, found);
        let contents: BTreeMap<&str, &str> = found
            .iter()
            .filter(|f| !f.pdf)
            .map(|f| (f.name.as_str(), f.digest.as_str()))
            .collect();
        // The name under which each file would stand by itself.
        let mut named = Vec::new();
        for file in found {
            let copy = number_of_copy(file);
            let content = Some(&file.digest.as_str());
            let own = plain.get(&file.name).filter(|name| {
                of_the_window(file) || copy.is_some() || contents.get(name.as_str()) == content
            });
            // The number says best to which declaration a copy belongs.
            let own = copy.and_then(|number| sent.get(number)).or(own);
            // Somebody has given the XML and its PDF a new name: inside, it has the old one.
            let stem = file.path.file_stem().and_then(|s| s.to_str());
            let beside = stem.filter(|stem| {
                file.pdf
                    && contents.get(stem) == content
                    && !contents.contains_key(file.name.as_str())
            });
            let own = own.map(String::as_str).or(beside);
            named.push((file, own.unwrap_or(&file.name)));
        }
        let names: HashMap<&Path, &str> = named
            .iter()
            .map(|(file, name)| (file.path.as_path(), *name))
            .collect();
        let (units, doubles) = units(&rows, &named);
        let none = BTreeSet::new();
        let mut units: Vec<(Unit, Together)> = units
            .into_iter()
            .filter_map(|unit| {
                let sent = unit.row.map_or(&none, |at| &rows[at].sent);
                let together = together(&unit.files, sent)?;
                Some((unit, together))
            })
            .collect();
        // Of two that want one name, the newer gets it.
        units.sort_by(|a, b| {
            let of = |u: &(Unit, Together)| (u.0.second, u.1.main.made.clone());
            of(b).cmp(&of(a))
        });
        let mut free = vec![true; rows.len()];
        for at in units
            .iter()
            .filter_map(|(unit, _)| unit.row)
            .chain(doubles.iter().copied())
        {
            free[at] = false;
        }
        // The rows without files, which keep their names as long as nothing else wants them.
        let idle = || {
            rows.iter()
                .zip(&free)
                .filter(|(_, free)| **free)
                .map(|(row, _)| row)
        };
        let mut taken = BTreeSet::new();
        let mut chosen = Vec::new();
        for (unit, together) in &units {
            let main = &together.main;
            let row = unit.row.map(|at| &rows[at]);
            let copy = number_of_copy(main).is_some();
            let wanted = match row {
                Some(row) if unit.second || copy || of_the_window(main) => row.name.clone(),
                _ => names
                    .get(main.path.as_path())
                    .map_or_else(|| main.name.clone(), |name| (*name).to_owned()),
            };
            // A copy takes no name from a row that went.
            let held = |name: &str| {
                taken.contains(name)
                    || row.is_none() && copy && idle().any(|r| r.went() && r.name == name)
            };
            let mut name = wanted.clone();
            if held(&name) {
                name = match row {
                    Some(row) if !held(&row.name) => row.name.clone(),
                    _ => format!("{wanted} ({} {})", main.kind, main.period),
                };
                while held(&name) || idle().any(|r| r.name == name) {
                    name.push('+');
                }
            }
            taken.insert(name.clone());
            chosen.push(name);
        }
        for &at in &doubles {
            tx.execute("DELETE FROM filing WHERE id = ?1", [rows[at].id])?;
        }
        // Names change hands: first all that change step aside.
        for ((unit, _), name) in units.iter().zip(&chosen) {
            if let Some(row) = unit.row.map(|at| &rows[at])
                && row.name != *name
            {
                tx.execute(
                    "UPDATE filing SET name = char(1) || id WHERE id = ?1",
                    [row.id],
                )?;
            }
        }
        // Another program can use one name for each month: what was sent stays a row.
        for row in idle().filter(|row| taken.contains(&row.name)) {
            tx.execute(
                "UPDATE filing SET name = name || ' (' || kind || ' ' || period || ', ' || id || ')',
                     pdf = '', xml = '', signed = 0, signer = '', conflict = 0, newer = 0
                 WHERE id = ?1 AND (counter_id <> ''
                     OR EXISTS (SELECT 1 FROM filing_sent WHERE filing = filing.id))",
                [row.id],
            )?;
            // One that never went still has the name, and goes.
            tx.execute(
                "DELETE FROM filing WHERE id = ?1 AND name = ?2",
                params![row.id, row.name],
            )?;
        }
        // Which rows have files, and whether more than copies of what was sent.
        let mut filled: BTreeMap<i64, bool> = BTreeMap::new();
        for ((unit, together), name) in units.into_iter().zip(chosen) {
            let Together {
                main,
                pdf,
                xml,
                conflict,
                newer,
            } = together;
            let folder = main.path.parent().map(PathBuf::from).unwrap_or_default();
            let signed = pdf.as_ref().is_some_and(|p| p.signed);
            let signer = pdf.as_ref().map(|p| p.signer.clone()).unwrap_or_default();
            let path = |file: Option<Found>| {
                let path = file.map(|f| f.path.to_string_lossy().into_owned());
                path.unwrap_or_default()
            };
            let (pdf, xml) = (path(pdf), path(xml));
            let values = params![
                name,
                main.kind,
                main.period,
                main.rectifying,
                folder.to_string_lossy(),
                main.made,
                main.digest,
                pdf,
                xml,
                signed,
                signer,
                conflict,
                newer,
                unit.row.map(|at| rows[at].id)
            ];
            tx.execute(
                "INSERT INTO filing (name, kind, period, rectifying, folder, made, digest, pdf, xml,
                                     signed, signer, conflict, newer, id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT (id) DO UPDATE SET
                     name = excluded.name, kind = excluded.kind, period = excluded.period,
                     rectifying = excluded.rectifying, folder = excluded.folder,
                     made = excluded.made, digest = excluded.digest, pdf = excluded.pdf,
                     xml = excluded.xml, signed = excluded.signed, signer = excluded.signer,
                     conflict = excluded.conflict, newer = excluded.newer",
                values,
            )?;
            let id = unit
                .row
                .map_or_else(|| tx.last_insert_rowid(), |at| rows[at].id);
            let written = unit.files.iter().any(|f| number_of_copy(f).is_none());
            filled.insert(id, written);
            // Books that come from an older archive do not know what was sent after it.
            let mut copies: Vec<(&Found, &str)> = unit
                .files
                .iter()
                .filter(|f| f.kind == main.kind && f.period == main.period)
                .filter_map(|f| Some((*f, number_of_copy(f)?)))
                .collect();
            copies.sort_by_key(|(copy, _)| &copy.made);
            for (copy, number) in copies {
                tx.execute(
                    "INSERT INTO filing_sent (filing, digest, at, user, certificate, receipt_id,
                                              state, said)
                     SELECT ?1, ?2, ?3, '', ?4, ?5, 'waiting', 'Așteaptă starea'
                     WHERE NOT EXISTS (SELECT 1 FROM filing_sent WHERE receipt_id = ?5)
                         AND NOT EXISTS (SELECT 1 FROM filing_sent
                                         WHERE filing = ?1 AND at > ?3)",
                    params![id, copy.digest, copy.made, copy.signer, number],
                )?;
            }
        }
        let known: Vec<i64> = {
            let mut query = tx.prepare("SELECT id FROM filing")?;
            let rows = query.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for id in known {
            let files = filled.get(&id);
            if files == Some(&true) {
                continue;
            }
            // Its file has another name now: what became of it goes along.
            let renamed: Option<i64> = tx
                .query_row(
                    "SELECT id FROM filing f
                     WHERE id <> ?1 AND (xml <> '' OR pdf <> '')
                         AND digest = (SELECT digest FROM filing_sent WHERE filing = ?1
                                       ORDER BY id DESC LIMIT 1)
                         AND NOT EXISTS (SELECT 1 FROM filing_sent WHERE filing = f.id)
                     ORDER BY id LIMIT 1",
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(renamed) = renamed {
                for change in [
                    "UPDATE filing_sent SET filing = ?2 WHERE filing = ?1",
                    "UPDATE filing SET counter_id = (SELECT counter_id FROM filing WHERE id = ?1)
                     WHERE id = ?2",
                    "UPDATE filing SET counter_id = '' WHERE id = ?1 AND id <> ?2",
                ] {
                    tx.execute(change, [id, renamed])?;
                }
            }
            tx.execute(
                "DELETE FROM filing WHERE id = ?1 AND counter_id = ''
                 AND NOT EXISTS (SELECT 1 FROM filing_sent WHERE filing = ?1)",
                [id],
            )?;
            if files.is_none() {
                tx.execute(
                    "UPDATE filing SET pdf = '', xml = '', signed = 0, signer = '', conflict = 0, newer = 0
                     WHERE id = ?1",
                    [id],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Keeps what the validator said about the file with this digest.
    pub fn filing_checked(
        &mut self,
        id: i64,
        digest: &str,
        accepted: bool,
        remarks: &str,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE filing SET checked = ?2, accepted = ?3, remarks = ?4 WHERE id = ?1",
            params![id, digest, accepted, remarks],
        )?;
        Ok(())
    }

    /// Notes that a declaration goes to ANAF, before it goes: a program that stops in the
    /// middle leaves a declaration of which nobody knows whether it has arrived. `digest` is
    /// that of the file which was read for it.
    pub fn filing_goes(
        &mut self,
        actor: &Actor,
        id: i64,
        certificate: &str,
        again: bool,
        digest: &str,
    ) -> Result<i64> {
        let filing = self.filing(id)?;
        if !filing.signed || filing.digest != digest {
            return Err(Error::Refused(
                "Fișierul s-a schimbat între timp. Apăsați Actualizare și reluați",
            ));
        }
        filing.may_go(again)?;
        self.filing_alone(&filing, again)?;
        self.conn.execute(
            "INSERT INTO filing_sent (filing, digest, at, user, certificate, state, said)
             VALUES (?1, ?2, datetime('now', 'localtime'), ?3, ?4, 'unsure',
                     'Nu se știe dacă a ajuns la ANAF. Verificați în SPV')",
            params![id, filing.digest, actor.name, certificate],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Nothing went out after all.
    pub fn filing_stayed(&mut self, sent: i64) -> Result<()> {
        self.conn.execute(
            "DELETE FROM filing_sent WHERE id = ?1 AND state = 'unsure' AND receipt_id = ''",
            [sent],
        )?;
        Ok(())
    }

    /// What ANAF answered to one that was sent.
    pub fn filing_answered(&mut self, actor: &Actor, sent: i64, answer: &anaf::Sent) -> Result<()> {
        let (number, state, said) = match answer {
            anaf::Sent::Taken(number) => (number.as_str(), State::Waiting, "Așteaptă starea"),
            anaf::Sent::Refused(why) => ("", State::Invalid, why.as_str()),
            anaf::Sent::Unclear(why) => ("", State::Unsure, why.as_str()),
            anaf::Sent::LoggedOut => return self.filing_stayed(sent),
        };
        let tx = self.write()?;
        tx.execute(
            "UPDATE filing_sent SET receipt_id = ?2, state = ?3, said = ?4 WHERE id = ?1",
            params![sent, number, state.code(), said],
        )?;
        let what: String = tx.query_row(
            "SELECT f.kind || ' ' || f.period || ', certificat ' || s.certificate
             FROM filing_sent s JOIN filing f ON f.id = s.filing WHERE s.id = ?1",
            [sent],
            |r| r.get(0),
        )?;
        let (event, end) = match answer {
            anaf::Sent::Taken(number) => ("depunere declarație", format!(", ID {number}")),
            anaf::Sent::Refused(_) => ("depunere respinsă de ANAF", String::new()),
            _ => ("depunere nesigură", String::new()),
        };
        log(&tx, actor, event, &format!("{what}{end}"))?;
        tx.commit()?;
        Ok(())
    }

    /// The state that ANAF shows for one sending.
    pub fn filing_stands(&mut self, sent: i64, stand: &Stand) -> Result<()> {
        let said = if stand.registered.is_empty() {
            stand.said.clone()
        } else {
            format!("{} {}", stand.said, stand.registered)
        };
        self.conn.execute(
            "UPDATE filing_sent SET state = ?2, said = ?3 WHERE id = ?1",
            params![sent, State::from(stand.verdict).code(), said],
        )?;
        Ok(())
    }

    /// What is known about one that waits.
    pub fn filing_said(&mut self, sent: i64, said: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE filing_sent SET said = ?2 WHERE id = ?1",
            params![sent, said],
        )?;
        Ok(())
    }

    pub fn filing_keep_receipt(&mut self, sent: i64, pdf: &[u8]) -> Result<()> {
        self.conn.execute(
            "UPDATE filing_sent SET receipt = ?2 WHERE id = ?1",
            params![sent, pdf],
        )?;
        Ok(())
    }

    /// The receipt of the last time it was sent, with its number.
    pub fn filing_receipt(&self, id: i64) -> Result<Option<(String, Vec<u8>)>> {
        let found = self.conn.query_row(
            "SELECT receipt_id, receipt FROM filing_sent
             WHERE id = (SELECT max(id) FROM filing_sent WHERE filing = ?1)",
            [id],
            |r| Ok((r.get(0)?, r.get::<_, Option<Vec<u8>>>(1)?)),
        );
        let found: Option<(String, Option<Vec<u8>>)> = found.optional()?;
        Ok(found.and_then(|(number, pdf)| Some((number, pdf?))))
    }

    /// The numbers that ANAF gave to one that was handed in without the program.
    pub fn filing_numbers(
        &mut self,
        actor: &Actor,
        id: i64,
        receipt_id: &str,
        counter_id: &str,
    ) -> Result<()> {
        let (receipt_id, counter_id) = (receipt_id.trim(), counter_id.trim());
        if receipt_id.len() > 20 || !receipt_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::OutOfRange("ID recipisă"));
        }
        let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'/' | b'.' | b' ');
        if counter_id.len() > 40 || !counter_id.bytes().all(plain) {
            return Err(Error::OutOfRange("ID ghișeu"));
        }
        let filing = self.filing(id)?;
        if filing.receipt_id == receipt_id && filing.counter_id == counter_id {
            return Ok(());
        }
        let tx = self.write()?;
        struct Last {
            id: i64,
            /// The program has sent it, and the number is that of ANAF's answer.
            ours: bool,
            typed: bool,
            receipt: bool,
            unsure: bool,
        }
        let last = tx
            .query_row(
                "SELECT id, certificate <> '', typed, receipt IS NOT NULL, state = 'unsure'
                 FROM filing_sent
                 WHERE filing = ?1 ORDER BY id DESC LIMIT 1",
                [id],
                |r| {
                    Ok(Last {
                        id: r.get(0)?,
                        ours: r.get(1)?,
                        typed: r.get(2)?,
                        receipt: r.get(3)?,
                        unsure: r.get(4)?,
                    })
                },
            )
            .optional()?;
        tx.execute(
            "UPDATE filing SET counter_id = ?2 WHERE id = ?1",
            params![id, counter_id],
        )?;
        let numbered = !receipt_id.is_empty() || !counter_id.is_empty();
        let kept = !filing.receipt_id.is_empty();
        match last {
            // Only the number of the counter is new: what is there stays as it is.
            Some(_) if kept && filing.receipt_id == receipt_id => {}
            // Typed by mistake: it was never sent from here.
            Some(last) if !numbered && !last.ours && !last.receipt => {
                tx.execute("DELETE FROM filing_sent WHERE id = ?1", [last.id])?;
            }
            Some(last) if receipt_id.is_empty() && last.ours && last.typed && !last.receipt => {
                tx.execute(
                    "UPDATE filing_sent SET receipt_id = '', typed = 0, state = 'unsure',
                         said = 'Nu se știe dacă a ajuns la ANAF. Verificați în SPV'
                     WHERE id = ?1",
                    [last.id],
                )?;
            }
            // Found later in SPV: it is that of the sending, whatever stands in the file now.
            Some(last) if last.ours && last.unsure && !receipt_id.is_empty() => {
                tx.execute(
                    "UPDATE filing_sent SET receipt_id = ?2, typed = 1, state = 'waiting',
                                            said = 'Așteaptă starea' WHERE id = ?1",
                    params![last.id, receipt_id],
                )?;
            }
            // A wrong number that brought nothing.
            Some(last)
                if !filing.changed
                    && !last.receipt
                    && (!last.ours || !receipt_id.is_empty() && last.typed) =>
            {
                tx.execute(
                    "UPDATE filing_sent SET receipt_id = ?2, typed = 1, state = 'waiting',
                                            said = 'Așteaptă starea' WHERE id = ?1",
                    params![last.id, receipt_id],
                )?;
            }
            Some(_) if kept && receipt_id.is_empty() => {
                return Err(Error::Refused(
                    "ID-ul a venit de la ANAF sau are deja recipisa în contabilitate. Scrieți ID-ul corect, nu îl ștergeți",
                ));
            }
            // What was there stays, with its receipt.
            _ if numbered => {
                tx.execute(
                    "INSERT INTO filing_sent (filing, digest, at, user, receipt_id, typed, state,
                                              said)
                     VALUES (?1, ?2, datetime('now', 'localtime'), ?3, ?4, 1, 'waiting',
                             'Așteaptă starea')",
                    params![id, filing.digest, actor.name, receipt_id],
                )?;
            }
            _ => {}
        }
        let number = if receipt_id.is_empty() {
            counter_id
        } else {
            receipt_id
        };
        let what = format!("{} {}: {number}", filing.kind, filing.period);
        log(&tx, actor, "număr depunere declarație", &what)?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A file as the look into the folders tells it; `content` stands for its bytes.
    fn file(place: &str, kind: &str, period: &str, content: &str, minute: u32) -> Found {
        let path = PathBuf::from("/firma/declaratii").join(place);
        let form = place.starts_with("formulare");
        let stem = path.file_stem().unwrap().to_str().unwrap().to_owned();
        let name = if form {
            format!("{kind}_98765438_{period}")
        } else {
            stem
        };
        Found {
            name,
            kind: kind.to_owned(),
            period: period.to_owned(),
            rectifying: content.starts_with("rectificativa"),
            tax_code: "98765438".to_owned(),
            digest: content.to_owned(),
            made: format!("2027-01-01 10:{minute:02}:00"),
            pdf: place.ends_with(".pdf"),
            path,
            signed: false,
            signer: String::new(),
            form,
            variant: String::new(),
        }
    }

    fn signed(mut file: Found) -> Found {
        file.signed = true;
        file
    }

    fn admin() -> Actor {
        Actor {
            name: "ADMIN".into(),
            admin: true,
            confirmed: false,
        }
    }

    fn rows(ledger: &mut Ledger, files: &[Found]) -> Vec<Filing> {
        ledger.filings_found(files).unwrap();
        ledger.filings().unwrap()
    }

    /// A row as the books have it from the time when each file name was a declaration.
    fn old_row(ledger: &Ledger, name: &str, kind: &str, period: &str, content: &str) -> i64 {
        ledger
            .conn
            .execute(
                "INSERT INTO filing (name, kind, period, folder, made, digest, xml)
                 VALUES (?1, ?2, ?3, '/firma/declaratii', '2026-12-01 10:00:00', ?4, ?1)",
                params![name, kind, period, content],
            )
            .unwrap();
        ledger.conn.last_insert_rowid()
    }

    /// ANAF has it, and its receipt is in the books.
    fn accepted(ledger: &Ledger, id: i64, content: &str, number: &str) {
        ledger
            .conn
            .execute(
                "INSERT INTO filing_sent (filing, digest, at, user, certificate, receipt_id, state,
                                          said, receipt)
                 VALUES (?1, ?2, '2026-12-02 10:00:00', 'ADMIN', 'Popescu Ana', ?3, 'accepted',
                         'Documentul este valid', CAST(?3 AS BLOB))",
                params![id, content, number],
            )
            .unwrap();
    }

    fn receipt(ledger: &Ledger, id: i64) -> String {
        ledger.filing_receipt(id).unwrap().unwrap().0
    }

    #[test]
    fn one_declaration_is_one_row_whatever_its_files_are_called() {
        for (kind, period, xml, month) in [
            ("D205", "2026", "D205_2026", "Decembrie"),
            ("D101", "2026", "D101_2026", "Decembrie"),
            ("D107", "2026", "D107_2026", "Decembrie"),
            ("S1005", "2025", "S1005_98765438_2025-12", "Decembrie"),
            ("D100", "2026-03", "D100_2026-03", "Martie"),
            ("D710", "2026-03", "D710_2026-03", "Martie"),
        ] {
            let xml = file(&format!("{xml}.xml"), kind, period, "din XML", 1);
            let place = format!("formulare/{kind}/{month}2026/formular.pdf");
            let form = file(&place, kind, period, "din formular", 2);
            let mut ledger = Ledger::in_memory().unwrap();
            let all = rows(&mut ledger, &[xml.clone(), form.clone()]);
            assert_eq!(all.len(), 1, "{kind}: {all:?}");
            // The newer one is the declaration, and the row is called as it is.
            assert_eq!(all[0].digest, "din formular", "{kind}");
            assert_eq!(all[0].name, form.name, "{kind}");
            // "Generare XML" once more: the same row, under the name of that file.
            let again = file(&xml.path.to_string_lossy(), kind, period, "din nou", 3);
            let next = rows(&mut ledger, &[again, form]);
            assert_eq!(next.len(), 1, "{kind}: {next:?}");
            assert_eq!(
                (next[0].id, &next[0].name, next[0].digest.as_str()),
                (all[0].id, &xml.name, "din nou")
            );
        }
        // Another period and another kind are other declarations.
        let mut ledger = Ledger::in_memory().unwrap();
        let all = rows(
            &mut ledger,
            &[
                file("a.xml", "D205", "2026", "a", 1),
                file("b.xml", "D205", "2025", "b", 2),
                file("c.xml", "D101", "2026", "c", 3),
            ],
        );
        assert_eq!(all.len(), 3);
    }

    #[test]
    fn two_rows_of_old_books_become_one_and_what_went_stays() {
        let mut ledger = Ledger::in_memory().unwrap();
        let sent = old_row(&ledger, "D205_2026", "D205", "2026", "din XML");
        accepted(&ledger, sent, "din XML", "1100000001");
        old_row(
            &ledger,
            "D205_98765438_2026",
            "D205",
            "2026",
            "din formular",
        );
        let xml = file("D205_2026.xml", "D205", "2026", "din XML", 1);
        let form = "formulare/D205/Decembrie2026/formular.pdf";
        let form = file(form, "D205", "2026", "din formular", 2);

        let all = rows(&mut ledger, &[xml.clone(), form]);
        assert_eq!(all.len(), 1, "{all:?}");
        let row = &all[0];
        assert_eq!((row.id, row.receipt_id.as_str()), (sent, "1100000001"));
        assert!(
            row.changed && row.receipt && !row.sent.is_empty(),
            "{row:?}"
        );
        assert_eq!(receipt(&ledger, sent), "1100000001");
        let refused = row.may_go(false).unwrap_err().to_string();
        assert!(refused.contains("altă variantă"), "{refused}");
        // Without the newer form the row says again that it went.
        let all = rows(&mut ledger, &[xml]);
        assert_eq!(
            (all[0].id, all[0].state, all[0].changed),
            (sent, State::Accepted, false)
        );
    }

    #[test]
    fn an_old_xml_that_was_left_does_not_make_what_went_look_unsent() {
        let mut ledger = Ledger::in_memory().unwrap();
        old_row(&ledger, "D205_2026", "D205", "2026", "vechi");
        let sent = old_row(&ledger, "D205_98765438_2026", "D205", "2026", "semnat");
        accepted(&ledger, sent, "semnat", "1100000002");
        let stale = file("D205_2026.xml", "D205", "2026", "vechi", 1);
        let pdf = "D205_98765438_2026.pdf";
        let pdf = signed(file(pdf, "D205", "2026", "semnat", 2));
        for _ in 0..2 {
            let all = rows(&mut ledger, &[stale.clone(), pdf.clone()]);
            assert_eq!(all.len(), 1, "{all:?}");
            let row = &all[0];
            assert_eq!((row.id, row.state), (sent, State::Accepted), "{row:?}");
            assert!(!row.changed && !row.conflict, "{row:?}");
        }
        // One that is written after it is a new variant.
        let new = file("D205_2026.xml", "D205", "2026", "nou", 3);
        let all = rows(&mut ledger, &[new, pdf]);
        assert!(all.len() == 1 && all[0].changed, "{all:?}");
    }

    #[test]
    fn two_rows_that_both_went_keep_their_receipts() {
        let mut ledger = Ledger::in_memory().unwrap();
        let first = old_row(&ledger, "D205_2026", "D205", "2026", "a");
        accepted(&ledger, first, "a", "1100000001");
        let second = old_row(&ledger, "D205_98765438_2026", "D205", "2026", "b");
        accepted(&ledger, second, "b", "1100000002");
        let files = [
            file("D205_2026.xml", "D205", "2026", "a", 1),
            file("D205_98765438_2026.xml", "D205", "2026", "b", 2),
        ];
        // Also when only one of the two files is left, or none.
        for left in [&files[..], &files[..1], &files[1..], &[]] {
            let all = rows(&mut ledger, left);
            assert_eq!(all.len(), 2, "{all:?}");
            assert_eq!(receipt(&ledger, first), "1100000001");
            assert_eq!(receipt(&ledger, second), "1100000002");
            assert!(
                all.iter().all(|row| row.state == State::Accepted),
                "{all:?}"
            );
        }
    }

    #[test]
    fn a_rectifying_return_goes_after_the_first_with_again() {
        let mut ledger = Ledger::in_memory().unwrap();
        let first = signed(file("D205_2026.pdf", "D205", "2026", "prima", 1));
        let id = rows(&mut ledger, std::slice::from_ref(&first))[0].id;
        let sent = ledger
            .filing_goes(&admin(), id, "Popescu Ana", false, "prima")
            .unwrap();
        let taken = anaf::Sent::Taken("1100000001".into());
        ledger.filing_answered(&admin(), sent, &taken).unwrap();
        let second = "rectificativa.pdf";
        let second = signed(file(second, "D205", "2026", "rectificativa", 2));
        let all = rows(&mut ledger, &[first, second]);
        assert_eq!(all.len(), 1, "{all:?}");
        assert!(all[0].rectifying && all[0].changed && all[0].id == id);
        assert_eq!(all[0].receipt_id, "1100000001");
        let go = |ledger: &mut Ledger, again| {
            ledger.filing_goes(&admin(), id, "Popescu Ana", again, "rectificativa")
        };
        assert!(go(&mut ledger, false).is_err());
        go(&mut ledger, true).unwrap();
    }

    #[test]
    fn two_of_one_kind_and_period_go_only_when_a_person_says_so() {
        let of = |name: &str, content: &str, boxes: &str, minute| {
            let place = format!("{name}.pdf");
            let mut file = signed(file(&place, "D700", "2026-03", content, minute));
            boxes.clone_into(&mut file.variant);
            file
        };
        let mut ledger = Ledger::in_memory().unwrap();
        let files = [
            of("perioada", "a", "B B1", 1),
            of("incasare", "b", "B B4", 2),
            // The same boxes under another name: one more file of the first.
            of("perioada bis", "c", "B B1", 3),
        ];
        let all = rows(&mut ledger, &files);
        assert_eq!(all.len(), 2, "{all:?}");
        let go = |ledger: &mut Ledger, content: &str, again| {
            let rows = ledger.filings().unwrap();
            let id = rows.iter().find(|f| f.digest == content).unwrap().id;
            ledger.filing_goes(&admin(), id, "Popescu Ana", again, content)
        };
        // Both can still go, so neither does without a word.
        for content in ["b", "c"] {
            let refused = go(&mut ledger, content, false).unwrap_err().to_string();
            assert!(refused.contains("mai este o declarație"), "{refused}");
        }
        let sent = go(&mut ledger, "b", true).unwrap();
        let taken = anaf::Sent::Taken("1100000001".into());
        ledger.filing_answered(&admin(), sent, &taken).unwrap();
        // One has gone: the other still asks, with its file or without that of the first.
        assert!(go(&mut ledger, "c", false).is_err());
        rows(&mut ledger, &files[2..]);
        assert!(go(&mut ledger, "c", false).is_err());
        go(&mut ledger, "c", true).unwrap();
    }

    #[test]
    fn a_row_with_a_number_of_the_counter_gives_up_only_its_name() {
        let mut ledger = Ledger::in_memory().unwrap();
        let may = old_row(&ledger, "Decont", "D300", "2026-05", "mai");
        ledger
            .conn
            .execute("UPDATE filing SET counter_id = '7' WHERE id = ?1", [may])
            .unwrap();
        let june = file("Decont.xml", "D300", "2026-06", "iunie", 1);
        let all = rows(&mut ledger, &[june]);
        assert_eq!(all.len(), 2, "{all:?}");
        assert!(all.iter().any(|f| f.id == may && f.counter_id == "7"));
        assert!(
            all.iter()
                .any(|f| f.name == "Decont" && f.period == "2026-06")
        );
    }
}
