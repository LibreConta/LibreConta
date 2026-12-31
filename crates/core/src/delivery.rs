//! Invoices made from delivery notes. The note moved the stock and booked 408 or 418 with
//! 4428. The invoice takes its lines, reverses that booking and moves no stock again.

use std::collections::HashMap;

use chrono::{Days, NaiveDate};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::decimal::Quantity;
use crate::document::{Direction, Document, DocumentFilter, Line, entries};
use crate::ledger::{Actor, Ledger, NewEntry, log};
use crate::money::Money;
use crate::period::Month;
use crate::{Error, Result};

/// How old a note can be to show under "only the recent ones".
const RECENT_DAYS: u64 = 31;

/// A line of a validated note with something left to invoice.
#[derive(Debug, Clone, Serialize)]
pub struct NoteLine {
    pub note: i64,
    pub number: String,
    pub date: NaiveDate,
    #[serde(flatten)]
    pub line: Line,
    pub remaining: Quantity,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Taken {
    pub note_line: i64,
    pub quantity: Quantity,
}

/// The part of `whole` that belongs to the pieces after the first `before` ones. The parts
/// of all the pieces add up to the whole.
pub(crate) fn piece(whole: Money, before: i64, taken: i64, of: i64) -> Result<Money> {
    Ok(whole.scaled(before + taken, of)? - whole.scaled(before, of)?)
}

impl Ledger {
    /// The note lines that an unvalidated invoice can still take.
    pub fn open_note_lines(&self, invoice: i64, recent: bool) -> Result<Vec<NoteLine>> {
        let invoice = self.document(invoice)?;
        let header = &invoice.header;
        if header.kind == "A" {
            return Ok(Vec::new());
        }
        let from = if recent {
            header.date.checked_sub_days(Days::new(RECENT_DAYS))
        } else {
            None
        };
        let filter = DocumentFilter {
            from,
            to: Some(header.date),
            partner: Some(header.partner),
            validated: Some(true),
        };
        let currency = self.currency_of(invoice.id)?;
        let mut open = Vec::new();
        for note in self.documents(header.direction, &filter)? {
            if note.header.kind != "A" || self.currency_of(note.id)? != currency {
                continue;
            }
            for line in self.lines(note.id)? {
                let remaining = line.quantity.units() - self.invoiced(line.id, None)?;
                if remaining != 0 {
                    open.push(NoteLine {
                        note: note.id,
                        number: note.header.number.clone(),
                        date: note.header.date,
                        line,
                        remaining: Quantity::from_units(remaining),
                    });
                }
            }
        }
        Ok(open)
    }

    /// The pieces of a note line on invoices other than the line `except`.
    fn invoiced(&self, note_line: i64, except: Option<i64>) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT coalesce(sum(l.quantity), 0) FROM note_link n
             JOIN document_line l ON l.id = n.line WHERE n.note_line = ?1 AND l.id IS NOT ?2",
            params![note_line, except],
            |r| r.get(0),
        )?)
    }

    /// Copies note lines into an unvalidated invoice of the same partner.
    pub fn take_from_notes(
        &mut self,
        actor: &Actor,
        invoice: i64,
        taken: &[Taken],
    ) -> Result<usize> {
        let tx = self.write()?;
        let document = self.document(invoice)?;
        self.open_document(actor, &document)?;
        let open = self.open_note_lines(invoice, false)?;
        let rate = self.document_fx(invoice)?.map(|fx| fx.rate);
        let mut added = 0;
        for wanted in taken.iter().filter(|t| t.quantity != Quantity::ZERO) {
            let Some(from) = open.iter().find(|o| o.line.id == wanted.note_line) else {
                return Err(Error::Refused(
                    "Linia de aviz nu poate fi asociată acestei facturi",
                ));
            };
            let (quantity, whole) = (wanted.quantity.units(), from.line.quantity.units());
            let before = self.invoiced(wanted.note_line, None)?;
            let left = whole - before;
            if quantity.signum() != left.signum() || quantity.abs() > left.abs() {
                return Err(Error::Refused(
                    "Cantitatea facturată depășește cantitatea nefacturată din aviz",
                ));
            }
            // As the reference program asks: a note taken at another rate books no difference by itself.
            let note: i64 = tx.query_row(
                "SELECT document FROM document_line WHERE id = ?1",
                [wanted.note_line],
                |r| r.get(0),
            )?;
            if let (Some(rate), Some(noted)) = (rate, self.document_fx(note)?)
                && noted.rate != rate
            {
                actor.confirm(format!(
                    "Cursul din aviz ({}) diferă de cursul din factură ({rate}). Diferențele de \
                     curs se înregistrează manual. Continuați?",
                    noted.rate
                ))?;
            }
            let value = piece(from.line.value, before, quantity, whole)?;
            let vat = piece(from.line.vat, before, quantity, whole)?;
            tx.execute(
                "INSERT INTO document_line (document, item_type, warehouse, item, name, unit,
                     rate, quantity, price, value, vat, total, deductibility, account, notes,
                     sale_price)
                 SELECT ?1, item_type, warehouse, item, name, unit, rate, ?3, price, ?4, ?5,
                     ?4 + ?5, deductibility, account, notes, sale_price
                 FROM document_line WHERE id = ?2",
                params![invoice, wanted.note_line, wanted.quantity, value, vat],
            )?;
            let line = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO note_link (line, note_line) VALUES (?1, ?2)",
                [line, wanted.note_line],
            )?;
            self.copy_line_fx(&tx, wanted.note_line, line, before, quantity, whole)?;
            added += 1;
        }
        if added > 0 {
            let detail = format!("{} {added} linii", document.header.number);
            log(&tx, actor, "asociere aviz", &detail)?;
        }
        tx.commit()?;
        Ok(added)
    }

    /// A line taken from a note keeps its item and warehouse, and at most the pieces left.
    pub(crate) fn check_taken(&self, id: i64, line: &Line) -> Result<()> {
        let note_line: Option<i64> = self
            .conn
            .query_row(
                "SELECT note_line FROM note_link WHERE line = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(note_line) = note_line else {
            return Ok(());
        };
        let (item_type, warehouse, item, whole): (Option<String>, Option<i64>, Option<i64>, i64) =
            self.conn.query_row(
                "SELECT item_type, warehouse, item, quantity FROM document_line WHERE id = ?1",
                [note_line],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
        let left = whole - self.invoiced(note_line, Some(id))?;
        let quantity = line.quantity.units();
        if (&line.item_type, line.warehouse, line.item) != (&item_type, warehouse, item)
            || quantity.signum() != left.signum()
            || quantity.abs() > left.abs()
        {
            return Err(Error::Refused(
                "Linia provine din aviz: gestiunea și articolul nu se schimbă, iar cantitatea \
                 nu depășește avizul",
            ));
        }
        Ok(())
    }

    /// The entries that take back what the notes booked for the lines of this invoice.
    pub(crate) fn note_reversals(
        &self,
        tx: &Transaction<'_>,
        document: &Document,
        lines: &[Line],
    ) -> Result<Vec<NewEntry>> {
        let mut parts: Vec<(Symbol, Vec<Line>)> = Vec::new();
        let mut reversals = Vec::new();
        for line in lines {
            let Some(note_line) = line.note_line else {
                continue;
            };
            let (note, date, account): (i64, NaiveDate, Option<Symbol>) = tx.query_row(
                "SELECT d.id, d.date, d.account FROM document_line l
                 JOIN document d ON d.id = l.document WHERE l.id = ?1",
                [note_line],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let note_number = self.document(note)?.header.number;
            let Some(account) = account else {
                return Err(Error::NotValidated(note_number));
            };
            if date > document.header.date {
                return Err(Error::Refused("Factura nu poate fi anterioară avizului"));
            }
            let original = self
                .lines(note)?
                .into_iter()
                .find(|l| l.id == note_line)
                .ok_or(Error::UnknownRecord("Linia de aviz"))?;
            // What other validated invoices already reversed.
            let (pieces, value, vat): (i64, Money, Money) = tx.query_row(
                "SELECT coalesce(sum(l.quantity), 0), coalesce(sum(n.value), 0),
                     coalesce(sum(n.vat), 0)
                 FROM note_link n JOIN document_line l ON l.id = n.line
                 WHERE n.note_line = ?1 AND n.line <> ?2 AND n.value IS NOT NULL",
                [note_line, line.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let (quantity, whole) = (line.quantity.units(), original.quantity.units());
            let (value, vat) = if pieces + quantity == whole {
                (original.value - value, original.vat - vat)
            } else {
                (
                    piece(original.value, pieces, quantity, whole)?,
                    piece(original.vat, pieces, quantity, whole)?,
                )
            };
            // The revaluation of the note goes back with the part that is invoiced.
            tx.execute("DELETE FROM note_revaluation WHERE line = ?1", [line.id])?;
            let share = self.revaluation_share(
                tx,
                note,
                &original,
                pieces,
                quantity,
                document.header.date,
            )?;
            if !share.is_zero() {
                let results = (self.exchange_account(true)?, self.exchange_account(false)?);
                let entry = take_back(document, &account, share, results)?;
                reversals.push(entry);
                tx.execute(
                    "INSERT INTO note_revaluation VALUES (?1, ?2)",
                    params![line.id, share],
                )?;
            }
            tx.execute(
                "UPDATE note_link SET value = ?2, vat = ?3 WHERE line = ?1",
                params![line.id, value, vat],
            )?;
            let part = Line {
                value,
                vat,
                total: value + vat,
                ..original
            };
            match parts.iter_mut().find(|(a, _)| *a == account) {
                Some((_, lines)) => lines.push(part),
                None => parts.push((account, vec![part])),
            }
        }
        for (account, part) in parts {
            let mut note = document.clone();
            "A".clone_into(&mut note.header.kind);
            note.header.cash_vat = false;
            for entry in entries(
                &note,
                &account,
                &part,
                &self.options()?,
                &self.vat_accounts()?,
                false,
            )? {
                let explanation = match entry.explanation.strip_prefix("TVA ") {
                    Some(rest) => format!("TVA aviz {rest}"),
                    None => format!("Aviz {}", document.partner_name),
                };
                reversals.push(NewEntry {
                    amount: -entry.amount,
                    explanation,
                    ..entry
                });
            }
        }
        Ok(reversals)
    }

    /// The part of a note's revaluation that belongs to `quantity` of one of its lines,
    /// by the amounts in currency. The last part takes what is left.
    fn revaluation_share(
        &self,
        tx: &Transaction<'_>,
        note: i64,
        line: &Line,
        pieces: i64,
        quantity: i64,
        invoiced_on: NaiveDate,
    ) -> Result<Money> {
        let month = Month::of(invoiced_on).to_string();
        let revalued: Money = tx.query_row(
            "SELECT coalesce(sum(difference), 0) FROM revalued_document
             WHERE document = ?1 AND month < ?2",
            params![note, month],
            |r| r.get(0),
        )?;
        if revalued.is_zero() {
            return Ok(Money::ZERO);
        }
        let last = NaiveDate::from_ymd_opt(9999, 12, 31).ok_or(Error::InvalidPeriod)?;
        let left = self.note_left(note, last)?;
        let balance = revalued - left.taken_back;
        let fx = self.line_fx(line.id)?.unwrap_or_default();
        let taken = piece(fx.value + fx.vat, pieces, quantity, line.quantity.units())?;
        if taken == left.foreign {
            Ok(balance)
        } else {
            balance.scaled(taken.bani(), left.foreign.bani())
        }
    }

    /// What validation reversed for each line of an invoice: value and VAT.
    pub(crate) fn reversed(&self, document: i64) -> Result<HashMap<i64, (Money, Money)>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT n.line, n.value, n.vat FROM note_link n
             JOIN document_line l ON l.id = n.line
             WHERE l.document = ?1 AND n.value IS NOT NULL",
        )?;
        let rows = statement.query_map([document], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A note with invoiced lines stays validated.
    pub(crate) fn require_note_unused(&self, note: &Document) -> Result<()> {
        let used = "SELECT 1 FROM note_link n JOIN document_line l ON l.id = n.note_line
                    WHERE l.document = ?1";
        if self.conn.prepare(used)?.exists([note.id])? {
            return Err(Error::Refused(
                "Avizul este asociat unei facturi. Ștergeți mai întâi liniile din factură",
            ));
        }
        Ok(())
    }

    /// An invoice with note lines keeps its partner, and does not become a note.
    pub(crate) fn check_note_header(&self, old: &Document, partner: i64, kind: &str) -> Result<()> {
        let taken = "SELECT 1 FROM note_link n JOIN document_line l ON l.id = n.line
                     WHERE l.document = ?1";
        if (old.header.partner != partner || (kind == "A" && old.header.kind != "A"))
            && self.conn.prepare(taken)?.exists([old.id])?
        {
            return Err(Error::Refused(
                "Factura are linii din avize. Ștergeți-le înainte de a schimba terțul sau tipul",
            ));
        }
        Ok(())
    }

    /// How much of each validated note of a partner is invoiced.
    pub fn delivery_notes(
        &self,
        direction: Direction,
        partner: Option<i64>,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<DeliveryNote>> {
        let filter = DocumentFilter {
            from: Some(from),
            to: Some(to),
            partner,
            validated: Some(true),
        };
        let mut invoices = self.conn.prepare(
            "SELECT DISTINCT d.number, d.date FROM note_link n
             JOIN document_line i ON i.id = n.line JOIN document d ON d.id = i.document
             JOIN document_line o ON o.id = n.note_line WHERE o.document = ?1
             ORDER BY d.date, d.number",
        )?;
        let mut invoiced = self.conn.prepare(
            "SELECT coalesce(sum(i.total), 0) FROM note_link n
             JOIN document_line i ON i.id = n.line WHERE n.note_line = ?1",
        )?;
        let mut notes = Vec::new();
        for note in self.documents(direction, &filter)? {
            if note.header.kind != "A" {
                continue;
            }
            let billed: Vec<NoteInvoice> = invoices
                .query_map([note.id], |r| {
                    Ok(NoteInvoice {
                        number: r.get(0)?,
                        date: r.get(1)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            let mut lines = Vec::new();
            for line in self.lines(note.id)? {
                let pieces = self.invoiced(line.id, None)?;
                let remaining = line.quantity.units() - pieces;
                lines.push(NoteProgress {
                    invoiced: Quantity::from_units(pieces),
                    to_invoice: Quantity::from_units(remaining),
                    invoiced_total: invoiced.query_row([line.id], |r| r.get(0))?,
                    to_invoice_total: line.total.scaled(remaining, line.quantity.units())?,
                    line,
                });
            }
            notes.push(DeliveryNote {
                id: note.id,
                number: note.header.number.clone(),
                date: note.header.date,
                partner: note.partner_name.clone(),
                value: note.value,
                vat: note.vat,
                total: note.total,
                invoiced: lines.iter().map(|l| l.invoiced_total).sum(),
                to_invoice: lines.iter().map(|l| l.to_invoice_total).sum(),
                invoices: billed,
                lines,
            });
        }
        Ok(notes)
    }
}

/// Books back a share of a revaluation. A positive share is what the balance of the note
/// grew by.
fn take_back(
    document: &Document,
    account: &Symbol,
    share: Money,
    (loss, gained): (Symbol, Symbol),
) -> Result<NewEntry> {
    let purchase = document.header.direction == Direction::In;
    // A debt that grew was a loss, so taking it back is a gain; a claim the other way.
    let gain = purchase != share.is_negative();
    let result = if gain { gained } else { loss };
    let (debit, credit) = if gain {
        (account.clone(), result)
    } else {
        (result, account.clone())
    };
    Ok(NewEntry {
        date: document.header.date,
        document: document.header.number.clone(),
        debit,
        credit,
        amount: share.abs(),
        explanation: format!("Dif. curs aviz {}", document.partner_name),
        kind: if purchase { "Intrări" } else { "Ieșiri" }.to_owned(),
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct DeliveryNote {
    pub id: i64,
    pub number: String,
    pub date: NaiveDate,
    pub partner: String,
    pub value: Money,
    pub vat: Money,
    pub total: Money,
    pub invoiced: Money,
    pub to_invoice: Money,
    /// The invoices that took lines of the note.
    pub invoices: Vec<NoteInvoice>,
    pub lines: Vec<NoteProgress>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NoteInvoice {
    pub number: String,
    pub date: NaiveDate,
}

/// A line of a note with how much of it is invoiced.
#[derive(Debug, Clone, Serialize)]
pub struct NoteProgress {
    #[serde(flatten)]
    pub line: Line,
    pub invoiced: Quantity,
    pub to_invoice: Quantity,
    pub invoiced_total: Money,
    pub to_invoice_total: Money,
}
