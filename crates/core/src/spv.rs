//! SPV of ANAF: what its services do, behind a trait, and what the books do with them.
//!
//! [`Anaf`] is the client of the documented services. [`NotConnected`] refuses every call;
//! it stands in while the connection of a company is off. The connection is off until an
//! Admin turns it on ([`SpvStore::switch`]).

mod anaf;
mod store;

pub(crate) use anaf::encoded;
pub use anaf::{
    Anaf, EFACTURA, ETRANSPORT, Http, Method, OAUTH, REGISTER, REGISTER_BATCH, Request, Response,
    Tokens, authorize_url, exchange_code, refresh_tokens, register, register_many,
};
pub use store::{Checked, SpvStore, Status};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::company::Company;
use crate::document::Direction;
use crate::efactura::{SentFile, record_event};
use crate::fiscal::digits;
use crate::ledger::{Actor, Ledger, log};
use crate::partner::{Partner, PartnerKind};
use crate::xml::{self, Writer};
use crate::{Error, Result};

/// How the message of a file starts when ANAF may have it and the program does not know.
/// Such a file is sent again only when a person decides it.
pub(crate) const UNSURE: &str = "Transmitere nesigură";

/// The longest text of a message to the issuer of an invoice. ANAF publishes no limit.
pub const MESSAGE_LIMIT: usize = 500;

/// What an upload declares about its file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Upload {
    /// `CN` instead of `UBL`.
    pub credit_note: bool,
    /// The buyer is a person.
    pub consumer: bool,
    /// The buyer is not Romanian.
    pub external: bool,
    pub self_billed: bool,
    /// Filed by an enforcement office in the name of the debtor.
    pub enforcement: bool,
    /// A message of the buyer to the issuer (`RASP`).
    pub message: bool,
}

/// The answer of `stareMesaj`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadState {
    Processing,
    Accepted {
        download_id: String,
    },
    /// The download holds the errors.
    Rejected {
        download_id: String,
    },
    /// The upload itself was refused.
    Refused,
}

/// One entry of `listaMesajeFactura`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// What `descarcare` takes.
    pub id: String,
    /// The `id_incarcare` of the sender.
    pub upload_id: String,
    /// `FACTURA PRIMITA`, `FACTURA TRIMISA`, `ERORI FACTURA` or `MESAJ CUMPARATOR …`.
    pub kind: String,
    pub created: String,
    pub details: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportReceipt {
    pub upload_id: String,
    /// Valid only once the state is accepted.
    pub uit: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportState {
    Processing,
    Accepted,
    Rejected(Vec<String>),
}

/// One entry of the list of e-Transport.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TransportMessage {
    pub uit: String,
    pub upload_id: String,
    pub created: String,
    pub operation: String,
    pub partner: String,
    pub vehicle: String,
    pub notes: String,
}

/// What the register of VAT payers says.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PartnerData {
    pub name: String,
    pub trade_register: String,
    pub county: String,
    pub city: String,
    pub address: String,
    pub postal_code: String,
    pub vat: bool,
    pub cash_vat: bool,
    /// In the RO e-Factura register.
    pub efactura: bool,
    pub inactive: bool,
}

pub trait SpvClient {
    /// Returns the upload index.
    fn upload(&mut self, cui: &str, xml: &str, upload: Upload) -> Result<String>;
    fn state(&mut self, upload_id: &str) -> Result<UploadState>;
    /// The messages of the last days.
    fn messages(&mut self, cui: &str, days: u32) -> Result<Vec<Message>>;
    /// The ZIP file of a message: the invoice or its errors, with the signature.
    fn download(&mut self, id: &str) -> Result<Vec<u8>>;
    /// The errors that ANAF's validator finds.
    fn validate(&mut self, xml: &str, credit_note: bool) -> Result<Vec<String>>;
    /// The invoice as the PDF of ANAF.
    fn pdf(&mut self, xml: &str, credit_note: bool) -> Result<Vec<u8>>;
    fn transport_upload(&mut self, cui: &str, xml: &str) -> Result<TransportReceipt>;
    fn transport_state(&mut self, upload_id: &str) -> Result<TransportState>;
    fn transport_messages(&mut self, cui: &str, days: u32) -> Result<Vec<TransportMessage>>;
    fn lookup(&mut self, cui: &str, date: NaiveDate) -> Result<Option<PartnerData>>;
}

pub struct NotConnected;

fn not_connected<T>() -> Result<T> {
    Err(Error::Refused(
        "Programul nu este conectat la SPV. Încărcați manual fișierul XML și importați \
         arhivele descărcate din SPV",
    ))
}

impl SpvClient for NotConnected {
    fn upload(&mut self, _: &str, _: &str, _: Upload) -> Result<String> {
        not_connected()
    }

    fn state(&mut self, _: &str) -> Result<UploadState> {
        not_connected()
    }

    fn messages(&mut self, _: &str, _: u32) -> Result<Vec<Message>> {
        not_connected()
    }

    fn download(&mut self, _: &str) -> Result<Vec<u8>> {
        not_connected()
    }

    fn validate(&mut self, _: &str, _: bool) -> Result<Vec<String>> {
        not_connected()
    }

    fn pdf(&mut self, _: &str, _: bool) -> Result<Vec<u8>> {
        not_connected()
    }

    fn transport_upload(&mut self, _: &str, _: &str) -> Result<TransportReceipt> {
        not_connected()
    }

    fn transport_state(&mut self, _: &str) -> Result<TransportState> {
        not_connected()
    }

    fn transport_messages(&mut self, _: &str, _: u32) -> Result<Vec<TransportMessage>> {
        not_connected()
    }

    fn lookup(&mut self, _: &str, _: NaiveDate) -> Result<Option<PartnerData>> {
        not_connected()
    }
}

/// A message as it is kept.
#[derive(Debug, Clone, Serialize)]
pub struct StoredMessage {
    pub id: String,
    pub upload_id: String,
    pub kind: String,
    pub created: String,
    pub details: String,
    /// The errors or the message of the buyer, read from the archive.
    pub text: String,
    pub read: bool,
    pub has_file: bool,
    /// The number of the invoice of the company that the message is about.
    pub number: Option<String>,
}

/// What one reading of SPV brought.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Synced {
    /// Files of the company that got an answer.
    pub answered: usize,
    pub messages: usize,
    pub received: usize,
    pub issued: usize,
    pub warnings: Vec<String>,
}

/// The errors and the messages inside a downloaded archive.
fn archive_text(archive: &[u8]) -> Result<String> {
    let mut found = Vec::new();
    for (name, content) in xml::unzip(archive)? {
        let lower = name.to_ascii_lowercase();
        if !lower.ends_with(".xml") || lower.starts_with("semnatura") {
            continue;
        }
        let root = xml::parse(&content)?;
        let message = root.attribute("message");
        if !message.is_empty() {
            found.push(message.to_owned());
        }
        found.extend(
            root.all("Error")
                .chain(root.all("Errors"))
                .map(|e| e.attribute("errorMessage").to_owned())
                .filter(|e| !e.is_empty()),
        );
    }
    Ok(found.join("; ").chars().take(2000).collect())
}

/// The messages that end a run over many invoices: no access, too many calls, no answer.
fn fatal(error: &Error) -> bool {
    matches!(
        error,
        Error::Refused(_) | Error::Unanswered(_) | Error::Database(_) | Error::Io(_)
    )
}

impl Ledger {
    fn sent_file(&self, id: i64) -> Result<SentFile> {
        self.efactura_files()?
            .into_iter()
            .find(|f| f.id == id)
            .ok_or(Error::UnknownRecord("Fișierul"))
    }

    fn upload_of(&self, document: i64, xml: &str) -> Result<Upload> {
        let header = self.document(document)?.header;
        let kind = header.direction.partner_kind();
        let partner: Partner = self
            .partners(kind)?
            .into_iter()
            .find(|p| p.id == header.partner)
            .ok_or(Error::UnknownRecord("Partenerul"))?;
        let person = partner.country == "RO" && {
            let code = partner.tax_code.replace(' ', "");
            code.is_empty() || code.len() == 13 && code.bytes().all(|b| b.is_ascii_digit())
        };
        let extra = self.efactura_extra(document)?;
        let sale = kind == PartnerKind::Customer;
        Ok(Upload {
            credit_note: xml.contains("<CreditNote "),
            consumer: sale && person,
            external: sale && partner.country != "RO",
            // "autofactura=DA" is for a buyer that issues for the supplier, not for a
            // self-invoice of the company.
            self_billed: xml.contains(">389</cbc:InvoiceTypeCode>")
                && !self.is_self_invoice(document)?,
            enforcement: extra.get("enforcement").is_some_and(|v| v == "da"),
            message: false,
        })
    }

    /// Uploads a generated file and records its index. A file that was sent is not sent
    /// again.
    pub fn efactura_send(
        &mut self,
        actor: &Actor,
        company: &Company,
        file: i64,
        client: &mut dyn SpvClient,
    ) -> Result<String> {
        let kept = self.sent_file(file)?;
        if kept.state == "sent" || kept.state == "accepted" {
            return Err(Error::Refused("Fișierul a fost deja transmis"));
        }
        // ANAF may have the file although no answer came: a second upload would repeat it.
        if kept.message.starts_with(UNSURE) {
            actor.confirm(format!(
                "La transmiterea facturii {} nu a venit un răspuns clar de la ANAF. Verificați \
                 în răspunsurile SPV că factura nu a ajuns. O transmiteți din nou?",
                kept.number
            ))?;
        }
        let (_, xml) = self.efactura_file(file)?;
        let upload = self.upload_of(kept.document, &xml)?;
        let cui = digits(&company.tax_code);
        if self.efactura_settings()?.online_validation {
            match client.validate(&xml, upload.credit_note) {
                Ok(errors) if errors.is_empty() => {}
                Ok(errors) => {
                    let message = errors.join("; ");
                    self.efactura_state(actor, file, "rejected", "", &message)?;
                    return Err(Error::Checks(errors));
                }
                // The local rules were checked when the file was made.
                Err(error) => self.note_event(
                    actor,
                    kept.document,
                    &format!("Validarea online nu a răspuns: {error}"),
                )?,
            }
        }
        // Marked before it leaves: whatever happens from now on, the program does not send
        // it a second time by itself.
        let started = format!("{UNSURE}: a pornit și răspunsul ANAF nu a fost primit");
        self.efactura_mark(actor, &kept, &started, "Transmitere în SPV pornită")?;
        match client.upload(&cui, &xml, upload) {
            Ok(upload_id) => {
                self.efactura_state(actor, file, "sent", &upload_id, "")?;
                Ok(upload_id)
            }
            Err(Error::Unanswered(why)) => {
                let message = format!("{UNSURE}: fără un răspuns clar de la ANAF ({why})");
                self.efactura_state(actor, file, "generated", "", &message)?;
                Err(Error::Unanswered(why))
            }
            // ANAF has clearly refused it: the mark of before comes back.
            Err(error) => {
                let event = format!("Netransmisă: {error}");
                self.efactura_mark(actor, &kept, &kept.message, &event)?;
                Err(error)
            }
        }
    }

    /// Changes the message of a file and leaves its state as it is.
    fn efactura_mark(
        &mut self,
        actor: &Actor,
        file: &SentFile,
        message: &str,
        event: &str,
    ) -> Result<()> {
        let tx = self.write()?;
        tx.execute(
            "UPDATE efactura_file SET message = ?2 WHERE id = ?1",
            params![file.id, message],
        )?;
        record_event(&tx, file.document, event)?;
        log(&tx, actor, "transmitere e-Factura", &file.number)?;
        tx.commit()?;
        Ok(())
    }

    fn note_event(&mut self, actor: &Actor, document: i64, text: &str) -> Result<()> {
        let tx = self.write()?;
        record_event(&tx, document, text)?;
        log(&tx, actor, "e-Factura", &document.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// Asks for the state of every file that is still on its way.
    pub fn efactura_refresh(&mut self, actor: &Actor, client: &mut dyn SpvClient) -> Result<usize> {
        let mut changed = 0;
        for file in self.efactura_files()? {
            if file.state != "sent" {
                continue;
            }
            let answer = match client.state(&file.upload_id) {
                Ok(answer) => answer,
                Err(error) if fatal(&error) => return Err(error),
                // What ANAF says about this one file, such as a wrong typed index.
                Err(error) => {
                    self.note_event(actor, file.document, &format!("Fără stare: {error}"))?;
                    continue;
                }
            };
            let (state, message) = match answer {
                UploadState::Processing => continue,
                UploadState::Accepted { .. } => ("accepted", String::new()),
                UploadState::Rejected { download_id } => {
                    let errors = client
                        .download(&download_id)
                        .and_then(|archive| archive_text(&archive));
                    ("rejected", errors.unwrap_or_else(|e| e.to_string()))
                }
                UploadState::Refused => ("rejected", "XML cu erori nepreluat de sistem".to_owned()),
            };
            self.efactura_state(actor, file.id, state, &file.upload_id, &message)?;
            changed += 1;
        }
        Ok(changed)
    }

    /// Reads the messages of SPV: the answers for the invoices sent, the invoices received
    /// and, when the option is on, those issued by another program.
    pub fn spv_sync(
        &mut self,
        actor: &Actor,
        company: &Company,
        client: &mut dyn SpvClient,
    ) -> Result<Synced> {
        let settings = self.efactura_settings()?;
        let mut synced = Synced {
            answered: self.efactura_refresh(actor, client)?,
            ..Synced::default()
        };
        let messages = client.messages(&digits(&company.tax_code), settings.period())?;
        // Accepted answers show once: what was here before is read.
        {
            let tx = self.write()?;
            tx.execute(
                "UPDATE spv_message SET read = 1 WHERE kind = 'FACTURA TRIMISA'",
                [],
            )?;
            tx.commit()?;
        }
        // The file came from SPV for this company, so its questions are answered.
        let trusted = Actor {
            confirmed: true,
            ..actor.clone()
        };
        for message in messages {
            let known: bool = self.conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM spv_message WHERE id = ?1)",
                [&message.id],
                |r| r.get(0),
            )?;
            let held: bool = self.conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM efactura_received WHERE upload_id = ?1)",
                [&message.upload_id],
                |r| r.get(0),
            )?;
            let own: Option<i64> = self
                .conn
                .query_row(
                    "SELECT id FROM efactura_file WHERE upload_id = ?1",
                    [&message.upload_id],
                    |r| r.get(0),
                )
                .optional()?;
            let kind = message.kind.as_str();
            // An issued invoice that was only noted while its import was off is fetched
            // when the import is on: the history lists the whole period.
            let missed =
                kind == "FACTURA TRIMISA" && settings.import_issued && own.is_none() && !held;
            if known && !missed {
                continue;
            }
            let wanted = match kind {
                "FACTURA PRIMITA" => !held,
                "FACTURA TRIMISA" => own.is_none() && !held && settings.import_issued,
                _ => true,
            };
            let archive = if wanted {
                match client.download(&message.id) {
                    Ok(archive) => Some(archive),
                    Err(error) => {
                        synced
                            .warnings
                            .push(format!("Mesajul {}: {error}", message.id));
                        if fatal(&error) {
                            break;
                        }
                        // It is asked for again at the next reading.
                        continue;
                    }
                }
            } else {
                None
            };
            let mut text = String::new();
            if let Some(archive) = &archive {
                let kept = match kind {
                    "FACTURA PRIMITA" => self
                        .receive_from_spv(
                            &trusted,
                            company,
                            Direction::In,
                            &message.upload_id,
                            archive,
                        )
                        .map(|_| synced.received += 1),
                    "FACTURA TRIMISA" => self
                        .receive_from_spv(
                            &trusted,
                            company,
                            Direction::Out,
                            &message.upload_id,
                            archive,
                        )
                        .map(|_| synced.issued += 1),
                    _ => archive_text(archive).map(|found| text = found),
                };
                if let Err(error) = kept {
                    text = error.to_string();
                    synced
                        .warnings
                        .push(format!("Factura {}: {error}", message.upload_id));
                }
            }
            if let Some(file) = own {
                let state = self.sent_file(file)?.state;
                let answer = match kind {
                    "FACTURA TRIMISA" if state == "sent" => Some(("accepted", "")),
                    "ERORI FACTURA" if state == "sent" => Some(("rejected", text.as_str())),
                    _ => None,
                };
                if let Some((state, why)) = answer {
                    self.efactura_state(actor, file, state, &message.upload_id, why)?;
                    synced.answered += 1;
                }
            }
            // An invoice that was read is kept with the invoices, not twice.
            let invoice = matches!(kind, "FACTURA PRIMITA" | "FACTURA TRIMISA");
            let content = archive.filter(|_| !invoice || !text.is_empty());
            let tx = self.write()?;
            tx.execute(
                "INSERT OR IGNORE INTO spv_message
                     (id, upload_id, kind, created, details, text, content)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    message.id,
                    message.upload_id,
                    message.kind,
                    message.created,
                    message.details,
                    text,
                    content
                ],
            )?;
            tx.commit()?;
            synced.messages += usize::from(!known);
        }
        let tx = self.write()?;
        let detail = format!(
            "{} mesaje, {} facturi primite",
            synced.messages, synced.received
        );
        log(&tx, actor, "preluare mesaje SPV", &detail)?;
        tx.commit()?;
        Ok(synced)
    }

    /// The messages that wait, or with `history` all of them, the newest first.
    pub fn spv_messages(&self, history: bool) -> Result<Vec<StoredMessage>> {
        let mut statement = self.conn.prepare(
            "SELECT m.id, m.upload_id, m.kind, m.created, m.details, m.text, m.read,
                 m.content IS NOT NULL, d.number
             FROM spv_message m
             LEFT JOIN efactura_file f ON f.upload_id = m.upload_id
             LEFT JOIN document d ON d.id = f.document
             WHERE ?1 OR m.read = 0 ORDER BY m.created DESC, m.id DESC LIMIT 5000",
        )?;
        let rows = statement.query_map([history], |r| {
            Ok(StoredMessage {
                id: r.get(0)?,
                upload_id: r.get(1)?,
                kind: r.get(2)?,
                created: r.get(3)?,
                details: r.get(4)?,
                text: r.get(5)?,
                read: r.get(6)?,
                has_file: r.get(7)?,
                number: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// "Citit": hides a message from the main view, or shows it again.
    pub fn spv_message_read(&mut self, actor: &Actor, id: &str, read: bool) -> Result<()> {
        let tx = self.write()?;
        let changed = tx.execute(
            "UPDATE spv_message SET read = ?2 WHERE id = ?1",
            params![id, read],
        )?;
        if changed == 0 {
            return Err(Error::UnknownRecord("Mesajul"));
        }
        log(&tx, actor, "mesaj SPV citit", id)?;
        tx.commit()?;
        Ok(())
    }

    /// The archive of a message, as it was downloaded.
    pub fn spv_message_file(&self, id: &str) -> Result<(String, Vec<u8>)> {
        let content: Option<Vec<u8>> = self
            .conn
            .query_row("SELECT content FROM spv_message WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()?
            .flatten();
        content
            .map(|c| (format!("{id}.zip"), c))
            .ok_or(Error::UnknownRecord("Fișierul"))
    }

    /// Downloads the received invoices that are not here yet. Gives their number.
    pub fn efactura_fetch(
        &mut self,
        actor: &Actor,
        company: &Company,
        client: &mut dyn SpvClient,
    ) -> Result<usize> {
        Ok(self.spv_sync(actor, company, client)?.received)
    }

    /// A message of the buyer to the issuer of a received invoice (`RASP`).
    pub fn efactura_message_issuer(
        &mut self,
        actor: &Actor,
        company: &Company,
        received: i64,
        text: &str,
        client: &mut dyn SpvClient,
    ) -> Result<String> {
        let upload_id: String = self
            .conn
            .query_row(
                "SELECT upload_id FROM efactura_received WHERE id = ?1 AND direction = 'in'",
                [received],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Factura primită"))?;
        let text = text.trim();
        if text.is_empty() {
            return Err(Error::MissingField("Mesaj"));
        }
        if text.chars().count() > MESSAGE_LIMIT {
            return Err(Error::OutOfRange("Mesaj"));
        }
        let mut w = Writer::new();
        w.empty(
            "header",
            &[
                ("xmlns", "mfp:anaf:dgti:spv:reqMesaj:v1"),
                ("index_incarcare", upload_id.as_str()),
                ("message", text),
            ],
        );
        let upload = Upload {
            message: true,
            ..Upload::default()
        };
        let sent = client.upload(&digits(&company.tax_code), &w.finish(), upload)?;
        let tx = self.write()?;
        log(
            &tx,
            actor,
            "mesaj către emitent",
            &format!("{upload_id} {sent}"),
        )?;
        tx.commit()?;
        Ok(sent)
    }
}
