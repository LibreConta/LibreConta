//! What a purchase or sale keeps beside its header: the receipts behind a `B` document,
//! the reference rate, whether a receipt file or a mail draft was made, and the names of
//! earlier lines that a new line can complete from.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::currency::Rate;
use crate::document::Direction;
use crate::ledger::{Actor, Ledger, log};
use crate::{Error, Result};

const MAX_RECEIPTS: i64 = 100_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DocumentExtra {
    pub receipts: i64,
    pub ref_rate: Option<Rate>,
    pub receipt_made: bool,
    pub mailed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mark {
    Receipt,
    Mailed,
}

impl Ledger {
    pub fn document_extra(&self, id: i64) -> Result<DocumentExtra> {
        Ok(self
            .conn
            .query_row(
                "SELECT receipts, ref_rate, receipt_made, mailed FROM sale_extra
                 WHERE document = ?1",
                [id],
                |r| {
                    Ok(DocumentExtra {
                        receipts: r.get(0)?,
                        ref_rate: r.get(1)?,
                        receipt_made: r.get(2)?,
                        mailed: r.get(3)?,
                    })
                },
            )
            .optional()?
            .unwrap_or_default())
    }

    /// The marks of the documents of one side, for the colours of their type.
    pub fn document_marks(&self, direction: Direction) -> Result<BTreeMap<i64, DocumentExtra>> {
        let mut statement = self.conn.prepare(
            "SELECT s.document, s.receipts, s.ref_rate, s.receipt_made, s.mailed
             FROM sale_extra s JOIN document d ON d.id = s.document WHERE d.direction = ?1",
        )?;
        let rows = statement.query_map([direction.code()], |r| {
            Ok((
                r.get(0)?,
                DocumentExtra {
                    receipts: r.get(1)?,
                    ref_rate: r.get(2)?,
                    receipt_made: r.get(3)?,
                    mailed: r.get(4)?,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The number of receipts and the reference rate, typed by the user. The declarations
    /// use the first, so a validated document keeps it.
    pub fn save_document_extra(
        &mut self,
        actor: &Actor,
        id: i64,
        receipts: i64,
        ref_rate: Option<Rate>,
    ) -> Result<()> {
        if !(0..=MAX_RECEIPTS).contains(&receipts) {
            return Err(Error::OutOfRange("Nr. bonuri"));
        }
        if ref_rate.is_some_and(|r| r.units() <= 0) {
            return Err(Error::OutOfRange("Curs de referință"));
        }
        let tx = self.write()?;
        let document = self.document(id)?;
        self.open_document(actor, &document)?;
        tx.execute(
            "INSERT INTO sale_extra (document, receipts, ref_rate) VALUES (?1, ?2, ?3)
             ON CONFLICT (document) DO UPDATE SET receipts = ?2, ref_rate = ?3",
            params![id, receipts, ref_rate],
        )?;
        log(&tx, actor, "date suplimentare", &document.header.number)?;
        tx.commit()?;
        Ok(())
    }

    /// Notes that a receipt file or a mail draft was made for a document.
    pub fn mark_document(&mut self, actor: &Actor, id: i64, mark: Mark) -> Result<()> {
        let tx = self.write()?;
        let document = self.document(id)?;
        let (column, action) = match mark {
            Mark::Receipt => ("receipt_made", "bon fiscal"),
            Mark::Mailed => ("mailed", "mesaj pentru client"),
        };
        // The column name is one of the two above.
        tx.execute(
            &format!(
                "INSERT INTO sale_extra (document, {column}) VALUES (?1, 1)
                 ON CONFLICT (document) DO UPDATE SET {column} = 1"
            ),
            [id],
        )?;
        log(&tx, actor, action, &document.header.number)?;
        tx.commit()?;
        Ok(())
    }

    /// What a copy or a storno keeps beside the header and the lines: the activity of
    /// each line and the number of receipts.
    pub(crate) fn copy_extras(&self, tx: &Transaction<'_>, from: i64, to: i64) -> Result<()> {
        for (old, new) in self.lines(from)?.iter().zip(self.lines(to)?) {
            tx.execute(
                "INSERT INTO line_activity SELECT ?2, activity FROM line_activity
                 WHERE line = ?1",
                [old.id, new.id],
            )?;
        }
        tx.execute(
            "INSERT INTO sale_extra (document, receipts)
             SELECT ?2, receipts FROM sale_extra WHERE document = ?1 AND receipts > 0",
            [from, to],
        )?;
        Ok(())
    }

    /// The names typed before on lines of one side, the newest first.
    pub fn line_names(&self, direction: Direction) -> Result<Vec<String>> {
        let mut statement = self.conn.prepare(
            "SELECT l.name FROM document_line l JOIN document d ON d.id = l.document
             WHERE d.direction = ?1 GROUP BY l.name ORDER BY max(l.id) DESC LIMIT 500",
        )?;
        let rows = statement.query_map([direction.code()], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
