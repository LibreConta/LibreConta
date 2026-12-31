//! Cheques and promissory notes: issued to suppliers on 403 and 405, received from
//! customers on 413 and 5112, and their settlement through the bank.

use chrono::{Days, NaiveDate};
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::document::{Direction, Document};
use crate::ledger::{Actor, Entry, Ledger, NewEntry, insert_entry, log};
use crate::money::Money;
use crate::treasury::{Allocation, check_amount, kind_of};
use crate::{Error, Result};

/// The user is warned this many days before the due date.
const ALERT_DAYS: u64 = 5;

const ISSUED: [&str; 2] = ["403", "405"];
const RECEIVED: [&str; 2] = ["413", "5112"];

#[derive(Debug, Clone, Deserialize)]
pub struct NewInstrument {
    pub account: Symbol,
    pub partner: i64,
    #[serde(default)]
    pub number: String,
    pub date: NaiveDate,
    pub due: NaiveDate,
    pub amount: Money,
    #[serde(default)]
    pub alert: bool,
    #[serde(default)]
    pub notes: String,
    /// The invoices that the instrument settles.
    #[serde(default)]
    pub settle: Vec<Allocation>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Instrument {
    pub id: i64,
    pub account: Symbol,
    pub partner: i64,
    pub partner_name: String,
    pub partner_code: String,
    /// The account of the partner, on the other side of the entry.
    pub partner_account: Option<Symbol>,
    pub number: String,
    pub date: NaiveDate,
    pub due: NaiveDate,
    pub amount: Money,
    pub alert: bool,
    pub notes: String,
    pub received: bool,
    /// What the bank already paid or collected.
    pub settled: Money,
    /// The part not linked to any invoice.
    pub unlinked: Money,
    /// The bank entries that paid or collected it, as `number din date`.
    pub settled_with: String,
}

/// What can change of an instrument that is booked.
#[derive(Debug, Clone, Deserialize)]
pub struct Changed {
    pub due: NaiveDate,
    #[serde(default)]
    pub alert: bool,
    #[serde(default)]
    pub notes: String,
}

/// A bank entry that settles instruments, with what is not yet linked to one.
#[derive(Debug, Clone, Serialize)]
pub struct Settlement {
    #[serde(flatten)]
    pub entry: Entry,
    pub unlinked: Money,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InstrumentShare {
    pub instrument: i64,
    pub amount: Money,
}

/// A bank entry for the instruments: a new one, or one typed in the bank journal.
#[derive(Debug, Clone, Deserialize)]
pub struct NewSettlement {
    /// The bank journal entry, when it exists already.
    #[serde(default)]
    pub entry: Option<i64>,
    #[serde(default)]
    pub date: Option<NaiveDate>,
    #[serde(default)]
    pub number: String,
    #[serde(default)]
    pub bank: Option<Symbol>,
    pub shares: Vec<InstrumentShare>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct InstrumentFilter {
    pub account: String,
    pub partner: Option<i64>,
    /// Received or issued.
    pub received: Option<bool>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// The interval is of due dates.
    pub by_due: bool,
    /// Settled in full or not.
    pub settled: Option<bool>,
}

const SELECT: &str =
    "SELECT i.*, p.name AS partner_name, p.code AS partner_code, p.kind AS partner_kind,
    p.account AS partner_account,
    (SELECT coalesce(group_concat(trim(e.document || ' din ' || strftime('%d.%m.%Y', e.date)),
         ', '), '')
     FROM instrument_settlement s JOIN entry e ON e.id = s.entry WHERE s.instrument = i.id)
        AS settled_with,
    (SELECT coalesce(sum(amount), 0) FROM instrument_settlement WHERE instrument = i.id)
        AS settled,
    (SELECT coalesce(sum(amount), 0) FROM payment WHERE entry = i.entry) AS linked
    FROM instrument i JOIN partner p ON p.id = i.partner";

fn from_row(row: &Row<'_>) -> rusqlite::Result<Instrument> {
    let account: Symbol = row.get("account")?;
    let amount: Money = row.get("amount")?;
    let linked: Money = row.get("linked")?;
    Ok(Instrument {
        id: row.get("id")?,
        received: row.get::<_, String>("partner_kind")? == "C",
        account,
        partner: row.get("partner")?,
        partner_name: row.get("partner_name")?,
        partner_code: row.get("partner_code")?,
        partner_account: row.get("partner_account")?,
        number: row.get("number")?,
        date: row.get("date")?,
        due: row.get("due")?,
        amount,
        alert: row.get("alert")?,
        notes: row.get("notes")?,
        settled: row.get("settled")?,
        unlinked: amount - linked,
        settled_with: row.get("settled_with")?,
    })
}

impl Ledger {
    /// A supplier gets an issued instrument, a customer gives a received one. The accounts
    /// of "Conturi automate" count beside the standard ones.
    pub fn instrument_direction(&self, account: &Symbol) -> Result<Direction> {
        let auto = self.auto_accounts()?;
        let any = |list: [&str; 2], chosen: &str| {
            list.iter().any(|a| account.belongs_to(a))
                || !chosen.is_empty() && account.belongs_to(chosen)
        };
        if any(ISSUED, &auto.notes_payable) {
            Ok(Direction::In)
        } else if any(RECEIVED, &auto.notes_receivable) {
            Ok(Direction::Out)
        } else {
            Err(Error::Refused(
                "Alegeți contul 403, 405, 413, 5112 sau un analitic al lor",
            ))
        }
    }

    pub fn instruments(&self, filter: &InstrumentFilter) -> Result<Vec<Instrument>> {
        let mut statement = self
            .conn
            .prepare(&format!("{SELECT} ORDER BY i.date, i.id"))?;
        let mut found: Vec<Instrument> = statement
            .query_map([], from_row)?
            .collect::<rusqlite::Result<_>>()?;
        found.retain(|i| {
            let day = if filter.by_due { i.due } else { i.date };
            (filter.account.is_empty() || i.account.as_str().starts_with(&filter.account))
                && filter.partner.is_none_or(|p| p == i.partner)
                && filter.received.is_none_or(|r| r == i.received)
                && filter.from.is_none_or(|from| day >= from)
                && filter.to.is_none_or(|to| day <= to)
                && filter.settled.is_none_or(|s| s == (i.settled >= i.amount))
        });
        Ok(found)
    }

    /// The unsettled instruments with an alert that fall due within five days.
    pub fn instrument_alerts(&self, today: NaiveDate) -> Result<Vec<Instrument>> {
        let limit = today.checked_add_days(Days::new(ALERT_DAYS));
        let mut due = self.instruments(&InstrumentFilter {
            settled: Some(false),
            ..InstrumentFilter::default()
        })?;
        due.retain(|i| i.alert && limit.is_some_and(|limit| i.due <= limit));
        Ok(due)
    }

    /// Books the instrument and settles the chosen invoices with it.
    pub fn add_instrument(&mut self, actor: &Actor, new: &NewInstrument) -> Result<i64> {
        let tx = self.write()?;
        let direction = self.instrument_direction(&new.account)?;
        self.account(&new.account)?;
        self.check_date(actor, new.date)?;
        if new.amount <= Money::ZERO {
            return Err(Error::OutOfRange("Suma"));
        }
        if new.due < new.date {
            return Err(Error::OutOfRange("Scadență"));
        }
        let number = new.number.trim();
        if number.is_empty() {
            return Err(Error::MissingField("Număr"));
        }
        self.usable_partner(Some(actor), new.partner)?;
        let party = self.party(direction, new.partner)?;
        let (debit, credit) = match direction {
            Direction::In => (party.account.clone(), new.account.clone()),
            Direction::Out => (new.account.clone(), party.account.clone()),
        };
        self.check_pair(&debit, &credit)?;
        let what = if new.account.belongs_to("5112") {
            "Cec"
        } else {
            "Bilet la ordin"
        };
        let entry = NewEntry {
            date: new.date,
            document: number.to_owned(),
            debit,
            credit,
            amount: new.amount,
            explanation: format!("{what} {number} {}", party.name),
            kind: "Cecuri/BO".to_owned(),
        };
        let entry = insert_entry(&tx, &entry, None)?;
        tx.execute(
            "INSERT INTO instrument (account, partner, number, date, due, amount, alert, entry,
                 notes)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                new.account,
                new.partner,
                number,
                new.date,
                new.due,
                new.amount,
                new.alert,
                entry,
                // Without an explanation it is the partner's name, as the reference program writes it.
                match new.notes.trim() {
                    "" => party.name.as_str(),
                    notes => notes,
                }
            ],
        )?;
        let id = tx.last_insert_rowid();
        let mut left = new.amount;
        for share in new.settle.iter().filter(|s| !s.amount.is_zero()) {
            let target = self.document(share.document)?;
            self.require_linkable(&target, direction, new.partner)?;
            check_amount(share.amount, target.unpaid)?;
            left -= share.amount;
            if left.is_negative() {
                return Err(Error::Refused("Sumele stinse depășesc suma instrumentului"));
            }
            let cash = Some((&new.account, entry));
            let payment = self.insert_payment(&tx, &target, new.date, share.amount, cash, None)?;
            if target.cash_vat() {
                tx.execute("INSERT INTO payment_deferred VALUES (?1)", [payment])?;
            }
        }
        if !left.is_zero()
            && self
                .open_documents(direction, new.partner)?
                .iter()
                .any(Document::cash_vat)
        {
            return Err(Error::Refused(
                "Suma rămasă nu este nulă. Facturile terților care aplică TVA la încasare trebuie \
                 achitate corect",
            ));
        }
        log(&tx, actor, "cec / bilet la ordin", number)?;
        tx.commit()?;
        Ok(id)
    }

    /// An invoice that an instrument can settle.
    fn require_linkable(
        &self,
        target: &Document,
        direction: Direction,
        partner: i64,
    ) -> Result<()> {
        self.require_lei(target.id)?;
        if !target.validated
            || target.header.direction != direction
            || target.header.partner != partner
        {
            return Err(Error::Refused("Documentul este al altui terț"));
        }
        Ok(())
    }

    /// Makes the cash VAT of an instrument due as far as the bank has paid it: each invoice
    /// gets the same part of its share as the instrument is paid of its amount.
    fn post_instrument_vat(
        &self,
        tx: &Transaction<'_>,
        entry: &Entry,
        instrument: i64,
    ) -> Result<()> {
        let (found, note) = self.instrument(instrument)?;
        // What still waits of each invoice, and what the invoice had on the instrument.
        let waiting: Vec<(i64, Money, Money)> = tx
            .prepare(
                "SELECT p.document, sum(p.amount),
                     sum(CASE WHEN v.back IS NULL THEN p.amount ELSE 0 END)
                 FROM payment p JOIN payment_deferred d ON d.payment = p.id
                 LEFT JOIN instrument_vat v ON v.back = p.id
                 WHERE p.entry = ?1 GROUP BY p.document",
            )?
            .query_map([note], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (document, left, whole) in waiting {
            let due = whole.scaled(found.settled.bani(), found.amount.bani())? - (whole - left);
            if due.is_zero() {
                continue;
            }
            let target = self.document(document)?;
            let cash = Some((&found.account, note));
            let back = self.insert_payment(tx, &target, entry.date, -due, cash, None)?;
            tx.execute("INSERT INTO payment_deferred VALUES (?1)", [back])?;
            // The pair is marked before the VAT, so that the bank journal finds it.
            let paid = self.insert_payment(tx, &target, entry.date, due, cash, None)?;
            tx.execute(
                "INSERT INTO instrument_vat VALUES (?1, ?2, ?3)",
                params![entry.id, back, paid],
            )?;
            self.post_payment_vat(tx, document, paid)?;
        }
        Ok(())
    }

    /// Takes back the VAT that a settlement made due, when the bank entry is deleted.
    pub(crate) fn drop_instrument_vat(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        settlement: i64,
    ) -> Result<bool> {
        let pairs: Vec<(i64, i64)> = tx
            .prepare("SELECT back, paid FROM instrument_vat WHERE settlement = ?1")?
            .query_map([settlement], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for &(back, paid) in &pairs {
            self.drop_payment_vat(tx, actor, paid)?;
            tx.execute("DELETE FROM payment WHERE id IN (?1, ?2)", [back, paid])?;
        }
        Ok(!pairs.is_empty())
    }

    fn instrument(&self, id: i64) -> Result<(Instrument, i64)> {
        self.conn
            .query_row(&format!("{SELECT} WHERE i.id = ?1"), [id], |row| {
                Ok((from_row(row)?, row.get("entry")?))
            })
            .optional()?
            .ok_or(Error::UnknownRecord("Instrumentul"))
    }

    /// Changes what has no part in the accounts: the due date, the alert and the
    /// explanation.
    pub fn update_instrument(&mut self, actor: &Actor, id: i64, new: &Changed) -> Result<()> {
        let tx = self.write()?;
        let (instrument, _) = self.instrument(id)?;
        self.check_date(actor, instrument.date)?;
        if new.due < instrument.date {
            return Err(Error::OutOfRange("Scadență"));
        }
        tx.execute(
            "UPDATE instrument SET due = ?2, alert = ?3, notes = ?4 WHERE id = ?1",
            params![id, new.due, new.alert, new.notes.trim()],
        )?;
        log(
            &tx,
            actor,
            "modificare cec / bilet la ordin",
            &instrument.number,
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Deletes an instrument that the bank did not settle, with its entry and links.
    pub fn delete_instrument(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let (instrument, entry) = self.instrument(id)?;
        self.check_date(actor, instrument.date)?;
        if !instrument.settled.is_zero() {
            return Err(Error::Refused(
                "Instrumentul este decontat. Ștergeți mai întâi decontarea din bancă",
            ));
        }
        let payments: Vec<i64> = tx
            .prepare("SELECT id FROM payment WHERE entry = ?1")?
            .query_map([entry], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for payment in payments {
            tx.execute("DELETE FROM payment WHERE id = ?1", [payment])?;
        }
        tx.execute("DELETE FROM instrument WHERE id = ?1", [id])?;
        tx.execute("DELETE FROM entry WHERE id = ?1", [entry])?;
        log(
            &tx,
            actor,
            "ștergere cec / bilet la ordin",
            &instrument.number,
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The bank entries on the instrument accounts, with what is not yet linked.
    pub fn instrument_settlements(&self, account: &Symbol) -> Result<Vec<Settlement>> {
        let direction = self.instrument_direction(account)?;
        // A settlement debits an issued account and credits a received one.
        let side = match direction {
            Direction::In => "debit",
            Direction::Out => "credit",
        };
        let other = match direction {
            Direction::In => "credit",
            Direction::Out => "debit",
        };
        let mut statement = self.conn.prepare(&format!(
            "SELECT e.*, e.amount - (SELECT coalesce(sum(amount), 0)
                 FROM instrument_settlement WHERE entry = e.id) AS unlinked
             FROM entry e WHERE e.{side} = ?1 AND substr(e.{other}, 1, 1) = '5'
             ORDER BY e.date, e.id"
        ))?;
        let rows = statement.query_map([account], |row| {
            Ok(Settlement {
                entry: Entry::from_row(row)?,
                unlinked: row.get("unlinked")?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn link_settlement(
        &self,
        tx: &Transaction<'_>,
        entry: &Entry,
        shares: &[InstrumentShare],
    ) -> Result<()> {
        let mut left: Money = entry.amount
            - tx.query_row(
                "SELECT coalesce(sum(amount), 0) FROM instrument_settlement WHERE entry = ?1",
                [entry.id],
                |r| r.get::<_, Money>(0),
            )?;
        for share in shares.iter().filter(|s| !s.amount.is_zero()) {
            let (instrument, _) = self.instrument(share.instrument)?;
            let matches = match self.instrument_direction(&instrument.account)? {
                Direction::In => entry.debit == instrument.account,
                Direction::Out => entry.credit == instrument.account,
            };
            if !matches {
                return Err(Error::Refused("Instrumentul este pe alt cont"));
            }
            check_amount(share.amount, instrument.amount - instrument.settled)?;
            left -= share.amount;
            if left.is_negative() {
                return Err(Error::Refused("Sumele depășesc suma decontării"));
            }
            tx.execute(
                "INSERT INTO instrument_settlement VALUES (?1, ?2, ?3)
                 ON CONFLICT (instrument, entry) DO UPDATE SET amount = amount + ?3",
                params![share.instrument, entry.id, share.amount],
            )?;
            self.post_instrument_vat(tx, entry, share.instrument)?;
        }
        Ok(())
    }

    /// Settles instruments through the bank.
    pub fn settle_instruments(&mut self, actor: &Actor, new: &NewSettlement) -> Result<i64> {
        let tx = self.write()?;
        let entry = match new.entry {
            Some(id) => self.entry(id)?,
            None => {
                let date = new.date.ok_or(Error::MissingField("Data"))?;
                let bank = new.bank.clone().ok_or(Error::MissingField("Cont bancă"))?;
                self.require_treasury(&bank)?;
                self.check_date(actor, date)?;
                let first = new
                    .shares
                    .first()
                    .ok_or(Error::MissingField("Instrument"))?;
                let account = self.instrument(first.instrument)?.0.account;
                let total: Money = new.shares.iter().map(|s| s.amount).sum();
                let (debit, credit) = match self.instrument_direction(&account)? {
                    Direction::In => (account, bank.clone()),
                    Direction::Out => (bank.clone(), account),
                };
                self.check_pair(&debit, &credit)?;
                let entry = NewEntry {
                    date,
                    document: new.number.trim().to_owned(),
                    debit,
                    credit,
                    amount: total,
                    explanation: "Decontare efecte".to_owned(),
                    kind: kind_of(&bank).to_owned(),
                };
                let id = insert_entry(&tx, &entry, None)?;
                self.entry(id)?
            }
        };
        self.check_date(actor, entry.date)?;
        self.link_settlement(&tx, &entry, &new.shares)?;
        log(&tx, actor, "decontare efecte", &entry.document)?;
        tx.commit()?;
        Ok(entry.id)
    }

    pub(crate) fn is_instrument_entry(&self, entry: i64) -> Result<bool> {
        let sql = "SELECT 1 FROM instrument WHERE entry = ?1";
        Ok(self.conn.prepare(sql)?.exists([entry])?)
    }
}
