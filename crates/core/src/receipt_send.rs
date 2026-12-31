//! Handing a receipt to the interface program of the cash register, and reading its answer.
//!
//! The command file goes into the folder that the program watches. What each program answers,
//! and in which file, is in `fiscal_drivers`.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::cash_register::{FiscalProtocol, FiscalSettings, Paid, Tender};
use crate::document_extra::Mark;
use crate::fiscal_drivers::{check_register, read_answer};
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::{Error, Result};

/// The largest answer that is read.
const ANSWER: u64 = 64 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct ReceiptSent {
    pub name: String,
    /// The file is in the folder of the interface program; else it is the user's to move.
    pub written: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct ReceiptAnswer {
    /// The interface program has answered.
    pub found: bool,
    pub ok: bool,
    /// The number of the fiscal receipt, when the answer gives it.
    pub number: String,
    /// The Z report that holds the receipt, when the answer gives it.
    pub z: String,
    /// Why the receipt was refused; on a printed one, what the register warned of.
    pub error: String,
}

/// The answer file itself, never what a link in its place points to, and never more than
/// the limit.
fn answer_text(path: &Path) -> Result<String> {
    #[cfg(unix)]
    let listed = fs::symlink_metadata(path)?;
    let file = fs::File::open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let opened = file.metadata()?;
        if (opened.dev(), opened.ino()) != (listed.dev(), listed.ino()) {
            return Err(Error::Refused(
                "Răspunsul casei de marcat s-a schimbat în timp ce era citit",
            ));
        }
    }
    let mut bytes = Vec::new();
    file.take(ANSWER + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > ANSWER {
        return Err(Error::Invalid(
            "Răspunsul casei de marcat este prea mare".to_owned(),
        ));
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Puts a command file into the folder of the interface program; false when there is none.
fn put_command(settings: &FiscalSettings, name: &str, text: &str) -> Result<bool> {
    if settings.command_folder.is_empty() {
        return Ok(false);
    }
    let folder = PathBuf::from(&settings.command_folder);
    let unfinished = folder.join(format!("{name}.tmp"));
    // The interface program watches the folder, and must not take half a file: it sees the
    // name that it knows when the whole receipt is there.
    let made = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&unfinished)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        fs::rename(&unfinished, folder.join(name))
    })();
    if let Err(error) = made {
        // Nothing with that name was made, so nothing can reach the register.
        let _ = fs::remove_file(&unfinished);
        return Err(error.into());
    }
    Ok(true)
}

impl Ledger {
    /// The fiscal receipt of one that waits in `Operare rapidă`, paid as it says. The sale that
    /// is made of it later is not printed again.
    pub fn send_pending_receipt(&mut self, actor: &Actor, id: i64) -> Result<ReceiptSent> {
        let settings = self.fiscal_settings()?;
        check_register(&self.options()?.cash_register, settings.protocol)?;
        let receipt = self.pending_receipt(id)?;
        if receipt.printed {
            actor.confirm(format!(
                "Bonul {} a fost deja trimis la casa de marcat. Un nou bon fiscal înseamnă o a \
                 doua vânzare pentru aparat. Îl trimiteți din nou?",
                receipt.number
            ))?;
        }
        // The receipt has the lines of the sale that will be made of it, also the deposit of the
        // packaging. The sale is made to read them and is not kept.
        let text = {
            let tx = self.write()?;
            let sale = self.sale_of_receipt(&tx, actor, &receipt)?;
            let total = self.document(sale)?.total;
            let paid: Vec<(Tender, Money)> = [
                (Tender::MealTickets, receipt.tickets),
                (Tender::Card, receipt.card),
                (Tender::Cash, total - receipt.tickets - receipt.card),
            ]
            .into_iter()
            .filter(|(_, amount)| *amount > Money::ZERO)
            .collect();
            let text = self.document_receipt(sale, Paid::Parts(paid))?;
            tx.rollback()?;
            text
        };
        let tx = self.write()?;
        let mark: String = tx.query_row("SELECT lower(hex(randomblob(6)))", [], |r| r.get(0))?;
        let name = settings
            .protocol
            .file_name(&format!("b{}-{mark}", receipt.number));
        let set = "UPDATE pos_receipt SET command = ?2 WHERE id = ?1";
        tx.execute(set, params![id, name])?;
        log(&tx, actor, "trimitere bon fiscal", &name)?;
        tx.commit()?;
        let written = match put_command(&settings, &name, &text) {
            Ok(written) => written,
            Err(error) => {
                let tx = self.write()?;
                tx.execute(set, params![id, ""])?;
                log(&tx, actor, "bon fiscal netrimis", &name)?;
                tx.commit()?;
                return Err(error);
            }
        };
        Ok(ReceiptSent {
            name,
            written,
            text,
        })
    }

    /// Makes the receipt of a sale and puts it where the interface program takes it from. A
    /// receipt that was already printed is asked about: another one is another sale for the
    /// register.
    pub fn send_receipt(
        &mut self,
        actor: &Actor,
        document: i64,
        paid: impl Into<Paid>,
    ) -> Result<ReceiptSent> {
        let settings = self.fiscal_settings()?;
        check_register(&self.options()?.cash_register, settings.protocol)?;
        let text = self.document_receipt(document, paid)?;
        let tried = self
            .conn
            .prepare("SELECT 1 FROM receipt_command WHERE document = ?1")?
            .exists([document])?;
        if tried || self.document_extra(document)?.receipt_made {
            actor.confirm(
                "Bonul acestui document a fost deja trimis la casa de marcat. Un nou bon fiscal \
                 înseamnă o a doua vânzare pentru aparat. Îl trimiteți din nou?"
                    .to_owned(),
            )?;
        }
        let tx = self.write()?;
        let attempt: i64 = tx.query_row(
            "SELECT coalesce(max(attempt), 0) + 1 FROM receipt_command WHERE document = ?1",
            [document],
            |r| r.get(0),
        )?;
        // No other company, try or restored copy of the books gets the same name, so that
        // only the answer to this file is taken for it.
        let mark: String = tx.query_row("SELECT lower(hex(randomblob(6)))", [], |r| r.get(0))?;
        let name = settings
            .protocol
            .file_name(&format!("{document}-{attempt}-{mark}"));
        tx.execute(
            "INSERT INTO receipt_command VALUES (?1, ?2, ?3)",
            params![document, attempt, name],
        )?;
        log(&tx, actor, "trimitere bon fiscal", &name)?;
        tx.commit()?;
        // Recorded first: the books know of every file that the register can see.
        let written = match put_command(&settings, &name, &text) {
            Ok(written) => written,
            Err(error) => {
                let tx = self.write()?;
                tx.execute("DELETE FROM receipt_command WHERE name = ?1", [&name])?;
                log(&tx, actor, "bon fiscal netrimis", &name)?;
                tx.commit()?;
                return Err(error);
            }
        };
        Ok(ReceiptSent {
            name,
            written,
            text,
        })
    }

    /// The answer to the last receipt of a document. A good one marks the receipt as made.
    pub fn receipt_answer(&mut self, actor: &Actor, document: i64) -> Result<ReceiptAnswer> {
        let name: Option<String> = self
            .conn
            .query_row(
                "SELECT name FROM receipt_command WHERE document = ?1
                 ORDER BY attempt DESC LIMIT 1",
                [document],
                |r| r.get(0),
            )
            .optional()?;
        let name = name.ok_or(Error::UnknownRecord("Bonul trimis"))?;
        let settings = self.fiscal_settings()?;
        let folder = match settings.protocol {
            // SuccesM7DRV answers in the folder that it watches.
            FiscalProtocol::Succesm7 if settings.answer_folder.is_empty() => {
                &settings.command_folder
            }
            _ => &settings.answer_folder,
        };
        if folder.is_empty() {
            return Err(Error::Invalid(
                "Completați folderul de răspunsuri în Setări comerciale".to_owned(),
            ));
        }
        for file in settings.protocol.answer_names(&name) {
            let path = Path::new(folder).join(file);
            if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
                continue;
            }
            let Some(answer) = read_answer(settings.protocol, &answer_text(&path)?) else {
                continue;
            };
            if answer.ok {
                self.mark_document(actor, document, Mark::Receipt)?;
                if !answer.number.is_empty() || !answer.z.is_empty() {
                    // The register's numbers of the receipt stay in the log of operations.
                    let tx = self.write()?;
                    let kept = format!("{name}: bon {}, Z {}", answer.number, answer.z);
                    log(&tx, actor, "număr bon fiscal", &kept)?;
                    tx.commit()?;
                }
            }
            return Ok(answer);
        }
        Ok(ReceiptAnswer::default())
    }
}
