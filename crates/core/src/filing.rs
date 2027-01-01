//! "Declarații ANAF": the declarations that stand in the folders of a company, with what the
//! validator said, who signed them, and what became of them at ANAF.
//!
//! The files are the truth about a declaration, and the books about its way: when and by whom
//! it was sent, under which number, and the receipt. [`read`] looks at files, [`anaf`] at the
//! pages of ANAF, [`der`] at certificates.

pub mod anaf;
pub mod der;
pub mod read;

use std::collections::BTreeMap;
use std::path::PathBuf;

use rusqlite::{OptionalExtension, Row, params};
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

/// What the files of one name say together.
struct Together {
    main: Found,
    /// Holds the same XML.
    pdf: Option<Found>,
    xml: Option<Found>,
    conflict: bool,
    newer: bool,
}

/// The declaration is the XML that a program wrote or, without one, the PDF that somebody has
/// signed. What DUKIntegrator has made, the copies of what was sent, and last the XML that its
/// window got, say something only when nothing else is there. A PDF that was signed after the XML was made anew does not take its
/// place: a person has to choose.
fn together(files: &[&Found]) -> Option<Together> {
    let newest = |counts: &dyn Fn(&Found) -> bool| {
        let files = files.iter().copied().filter(|f| counts(f));
        files.max_by_key(|f| (&f.made, f.pdf))
    };
    let own = |f: &Found| number_of_copy(f).is_none();
    let written = |f: &Found| own(f) && !f.pdf && !of_the_window(f);
    let main = newest(&written)
        .or_else(|| newest(&|f| own(f) && f.signed))
        .or_else(|| newest(&|f| own(f) && !of_the_window(f)))
        .or_else(|| newest(&|f| !own(f)))
        .or_else(|| newest(&|_| true))?;
    let same = |f: &Found| f.digest == main.digest;
    let of_main = files.iter().copied().filter(|f| same(f));
    let pdf = of_main.clone().filter(|f| f.pdf);
    let pdf = pdf.max_by_key(|f| (f.signed, own(f), &f.made));
    let xml = of_main.filter(|f| !f.pdf);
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
        let mut names: BTreeMap<&str, Vec<&Found>> = BTreeMap::new();
        let known: Vec<String> = {
            let mut query = self.conn.prepare("SELECT name FROM filing")?;
            let rows = query.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let sent: BTreeMap<String, String> = {
            let sql = "SELECT s.receipt_id, f.name FROM filing_sent s
                       JOIN filing f ON f.id = s.filing
                       WHERE s.receipt_id <> '' AND s.typed = 0 ORDER BY s.id";
            let mut query = self.conn.prepare(sql)?;
            let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let plain = plain_names(&known, found);
        let contents: BTreeMap<&str, &str> = found
            .iter()
            .filter(|f| !f.pdf)
            .map(|f| (f.name.as_str(), f.digest.as_str()))
            .collect();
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
            names
                .entry(own.unwrap_or(&file.name))
                .or_default()
                .push(file);
        }
        let tx = self.write()?;
        for (name, files) in &names {
            let Some(Together {
                main,
                pdf,
                xml,
                conflict,
                newer,
            }) = together(files)
            else {
                continue;
            };
            // Another program can use one name for each month: what was sent stays a row.
            if number_of_copy(&main).is_none() {
                tx.execute(
                "UPDATE filing SET name = name || ' (' || kind || ' ' || period || ', ' || id || ')',
                     pdf = '', xml = '', signed = 0, signer = '', conflict = 0, newer = 0
                 WHERE name = ?1 AND (kind, period) IS NOT (?2, ?3)
                     AND EXISTS (SELECT 1 FROM filing_sent WHERE filing = filing.id)",
                params![name, main.kind, main.period],
            )?;
            }
            let folder = main.path.parent().map(PathBuf::from).unwrap_or_default();
            let signed = pdf.as_ref().is_some_and(|p| p.signed);
            let signer = pdf.as_ref().map(|p| p.signer.clone()).unwrap_or_default();
            let path = |file: Option<Found>| {
                let path = file.map(|f| f.path.to_string_lossy().into_owned());
                path.unwrap_or_default()
            };
            tx.execute(
                "INSERT INTO filing (name, kind, period, rectifying, folder, made, digest, pdf, xml,
                                     signed, signer, conflict, newer)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT (name) DO UPDATE SET
                     kind = excluded.kind, period = excluded.period,
                     rectifying = excluded.rectifying, folder = excluded.folder,
                     made = excluded.made, digest = excluded.digest, pdf = excluded.pdf,
                     xml = excluded.xml, signed = excluded.signed, signer = excluded.signer,
                     conflict = excluded.conflict, newer = excluded.newer",
                params![
                    name,
                    main.kind,
                    main.period,
                    main.rectifying,
                    folder.to_string_lossy(),
                    main.made,
                    main.digest,
                    path(pdf),
                    path(xml),
                    signed,
                    signer,
                    conflict,
                    newer
                ],
            )?;
            // Books that come from an older archive do not know what was sent after it.
            let mut copies: Vec<(&Found, &str)> = files
                .iter()
                .filter(|f| f.kind == main.kind && f.period == main.period)
                .filter_map(|f| Some((*f, number_of_copy(f)?)))
                .collect();
            copies.sort_by_key(|(copy, _)| &copy.made);
            for (copy, number) in copies {
                tx.execute(
                    "INSERT INTO filing_sent (filing, digest, at, user, certificate, receipt_id,
                                              state, said)
                     SELECT id, ?2, ?3, '', ?4, ?5, 'waiting', 'Așteaptă starea' FROM filing
                     WHERE name = ?1
                         AND NOT EXISTS (SELECT 1 FROM filing_sent WHERE receipt_id = ?5)
                         AND NOT EXISTS (SELECT 1 FROM filing_sent
                                         WHERE filing = filing.id AND at > ?3)",
                    params![name, copy.digest, copy.made, copy.signer, number],
                )?;
            }
        }
        let known: Vec<(i64, String)> = {
            let mut query = tx.prepare("SELECT id, name FROM filing")?;
            let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (id, name) in known {
            let files = names.get(name.as_str());
            if files.is_some_and(|files| files.iter().any(|f| number_of_copy(f).is_none())) {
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
