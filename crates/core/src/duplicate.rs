//! "Copiere" of a whole document with its lines, and where a record of a journal comes from.

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::account::Symbol;
use crate::document::{Direction, Document, DocumentHeader};
use crate::ledger::{Actor, Ledger, log};
use crate::{Error, Result};

/// The screen that made a record, and the record to select there.
#[derive(Debug, Clone, Serialize)]
pub struct Source {
    pub screen: &'static str,
    pub id: i64,
    /// The account of the register, for a line of cash or bank.
    pub account: Option<Symbol>,
}

impl Ledger {
    /// A new unvalidated document of today with the header and the lines of another.
    pub fn duplicate_document(
        &mut self,
        actor: &Actor,
        id: i64,
        today: NaiveDate,
    ) -> Result<Document> {
        let tx = self.write()?;
        let old = self.document(id)?;
        for item in self.lines(id)?.into_iter().filter_map(|l| l.item) {
            self.usable_item(item)?;
        }
        let in_currency = self.currency_of(id)?.is_some();
        let header = DocumentHeader {
            number: match old.header.direction {
                Direction::In => format!("{} (copie)", old.header.number),
                Direction::Out => self.copy_number(actor, &old.header.kind, today, in_currency)?,
            },
            date: today,
            due: None,
            spv_id: String::new(),
            document_date: None,
            ..old.header
        };
        let new = self.put_document(&tx, actor, None, &header, in_currency)?;
        tx.execute(
            "INSERT INTO document_line (document, item_type, warehouse, item, name, unit, rate,
                 quantity, price, value, vat, total, deductibility, account, notes, sale_price)
             SELECT ?2, item_type, warehouse, item, name, unit, rate, quantity, price, value,
                 vat, total, deductibility, account, notes, sale_price
             FROM document_line WHERE document = ?1 ORDER BY id",
            [id, new],
        )?;
        self.copy_document_fx(&tx, id, new, 1)?;
        self.copy_extras(&tx, id, new)?;
        log(&tx, actor, "copiere document", &old.header.number)?;
        tx.commit()?;
        self.document(new)
    }

    /// The same for a stock document: a new unvalidated one of today.
    pub fn duplicate_stock_document(
        &mut self,
        actor: &Actor,
        id: i64,
        today: NaiveDate,
    ) -> Result<i64> {
        let tx = self.write()?;
        self.check_date(actor, today)?;
        let (old, _) = self.stock_document(id)?;
        let kind = serde_json::to_value(old.header.kind).ok();
        if kind.as_ref().and_then(|k| k.as_str()) == Some("opening") {
            return Err(Error::Refused("Stocul inițial nu se copiază"));
        }
        for line in self.stored_stock_lines(id)? {
            self.usable_item(line.item)?;
        }
        tx.execute(
            "INSERT INTO stock_doc (kind, number, date, warehouse, target, item, quantity, price,
                 notes)
             SELECT kind, number || ' (copie)', ?2, warehouse, target, item, quantity, price, notes
             FROM stock_doc WHERE id = ?1",
            params![id, today],
        )?;
        let new = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO stock_line (doc, warehouse, item, target, quantity, price, value,
                 account, notes)
             SELECT ?2, warehouse, item, target, quantity, price, value, account, notes
             FROM stock_line WHERE doc = ?1 ORDER BY id",
            [id, new],
        )?;
        tx.execute(
            "INSERT INTO stock_line_activity
             SELECT n.id, a.activity FROM
                 (SELECT id, row_number() OVER (ORDER BY id) AS place
                  FROM stock_line WHERE doc = ?1) o
                 JOIN (SELECT id, row_number() OVER (ORDER BY id) AS place
                       FROM stock_line WHERE doc = ?2) n ON n.place = o.place
                 JOIN stock_line_activity a ON a.line = o.id",
            [id, new],
        )?;
        // The consumption of a long production is validated apart, in the copy too.
        tx.execute(
            "INSERT INTO production_long SELECT ?2 FROM production_long WHERE doc = ?1",
            [id, new],
        )?;
        tx.execute(
            "INSERT INTO production_line SELECT l.id, ?2, 0 FROM stock_line l
             JOIN production_long p ON p.doc = l.doc WHERE l.doc = ?1",
            params![new, today],
        )?;
        tx.execute(
            "INSERT INTO production_handover
             SELECT ?2, h.production_order FROM production_handover h
             JOIN production_order o ON o.id = h.production_order
             WHERE h.doc = ?1 AND o.closed IS NULL",
            [id, new],
        )?;
        log(&tx, actor, "copiere document de stoc", &old.header.number)?;
        tx.commit()?;
        Ok(new)
    }

    /// The screen that a document is operated in.
    pub fn document_source(&self, id: i64) -> Result<Source> {
        let direction = self.document(id)?.header.direction;
        let screen = match (direction, self.currency_of(id)?.is_some()) {
            (Direction::In, false) => "purchases",
            (Direction::Out, false) => "sales",
            (Direction::In, true) => "purchasesFx",
            (Direction::Out, true) => "salesFx",
        };
        Ok(Source {
            screen,
            id,
            account: None,
        })
    }

    /// The operation that made a journal entry, for the jump to its screen.
    pub fn entry_source(&self, entry: i64) -> Result<Source> {
        let document: Option<i64> = self
            .conn
            .query_row(
                "SELECT document FROM document_entry WHERE entry = ?1
                 UNION ALL SELECT document FROM payment WHERE ?1 IN (entry, vat_entry)
                 LIMIT 1",
                [entry],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = document {
            return self.document_source(id);
        }
        let line = self.entry(entry)?;
        let treasury = self.settings()?.treasury;
        // Money in transit (581) has no register: the other side of the transfer names it.
        let money = [line.debit, line.credit]
            .into_iter()
            .find(|a| !a.belongs_to("581") && treasury.iter().any(|t| a.belongs_to(t.as_str())));
        let screen = match &money {
            Some(account) if self.keeps_money_currency(account)? => {
                if account.belongs_to("5314") {
                    "cashFx"
                } else if account.belongs_to("5124") {
                    "bankFx"
                } else {
                    "advancesFx"
                }
            }
            Some(account) => self.auto_accounts()?.register_of(account),
            None => "entries",
        };
        Ok(Source {
            screen,
            id: entry,
            account: money,
        })
    }
}
