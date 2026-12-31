//! Contracts that are invoiced again and again: their types, their instalments and the
//! invoices made from them.

use chrono::{Days, Months, NaiveDate};
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::currency::{Rate, currency_code, in_lei};
use crate::decimal::{Percent, Price, Quantity};
use crate::document::{Direction, Document, DocumentHeader, NewLine};
use crate::ledger::{Actor, Entry, Ledger, NewEntry, insert_entry, log};
use crate::money::Money;
use crate::partner::MAX_DUE_DAYS;
use crate::period::Month;
use crate::stock::unit_price;
use crate::{Error, Result};

const MAX_INSTALLMENTS: u32 = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Recurrence {
    #[default]
    Monthly,
    Quarterly,
    Halfyearly,
    Yearly,
    /// Monthly, by the consumption read on a meter.
    Index,
}

impl Recurrence {
    const fn code(self) -> &'static str {
        match self {
            Recurrence::Monthly => "monthly",
            Recurrence::Quarterly => "quarterly",
            Recurrence::Halfyearly => "halfyearly",
            Recurrence::Yearly => "yearly",
            Recurrence::Index => "index",
        }
    }

    const fn months(self) -> u32 {
        match self {
            Recurrence::Monthly | Recurrence::Index => 1,
            Recurrence::Quarterly => 3,
            Recurrence::Halfyearly => 6,
            Recurrence::Yearly => 12,
        }
    }

    fn from_code(code: &str) -> Self {
        match code {
            "quarterly" => Recurrence::Quarterly,
            "halfyearly" => Recurrence::Halfyearly,
            "yearly" => Recurrence::Yearly,
            "index" => Recurrence::Index,
            _ => Recurrence::Monthly,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContractType {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub recurrence: Recurrence,
    /// Empty for lei.
    #[serde(default)]
    pub currency: String,
    #[serde(default)]
    pub unlimited: bool,
    /// Late payment penalty, percent for each day, with four decimals.
    #[serde(default)]
    pub penalty: Price,
    /// The penalty is of the unpaid value without VAT.
    #[serde(default)]
    pub penalty_net: bool,
    #[serde(default)]
    pub due_days: u32,
    pub income_account: Symbol,
    #[serde(default)]
    pub penalty_account: Option<Symbol>,
    #[serde(default)]
    pub advance_account: Option<Symbol>,
    #[serde(default)]
    pub rate_text: String,
    #[serde(default)]
    pub activity: Option<i64>,
    #[serde(default)]
    pub unit: String,
    /// The price of one unit of an index contract.
    #[serde(default)]
    pub price: Price,
    #[serde(default)]
    pub vat: Option<Percent>,
}

impl ContractType {
    fn advance_account(&self) -> Result<Symbol> {
        match &self.advance_account {
            Some(account) => Ok(account.clone()),
            None => "419".parse(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContractLine {
    pub name: String,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub rate: Option<Percent>,
    pub quantity: Quantity,
    pub price: Price,
    /// `Tip`, `Gestiune`, the article and `Cont` of the line of the invoice, when named.
    #[serde(default)]
    pub item_type: Option<String>,
    #[serde(default)]
    pub warehouse: Option<i64>,
    #[serde(default)]
    pub item: Option<i64>,
    #[serde(default)]
    pub account: Option<Symbol>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Contract {
    #[serde(default)]
    pub id: i64,
    pub contract_type: i64,
    #[serde(default)]
    pub number: String,
    pub partner: i64,
    #[serde(default)]
    pub advance: Money,
    #[serde(default)]
    pub value: Money,
    #[serde(default)]
    pub installments: u32,
    /// The amount of each instalment; the value shared out when empty.
    #[serde(default)]
    pub amount: Money,
    pub start: NaiveDate,
    #[serde(default)]
    pub closed: bool,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub lines: Vec<ContractLine>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Installment {
    pub id: i64,
    pub contract: i64,
    pub number: u32,
    pub date: NaiveDate,
    pub advance: bool,
    pub amount: Money,
    pub previous_index: Option<Quantity>,
    pub current_index: Option<Quantity>,
    pub document: Option<i64>,
    pub invoice: Option<String>,
    pub printed: bool,
    pub partner: String,
    pub contract_number: String,
    pub recurrence: Recurrence,
    pub currency: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Generation {
    pub installment: i64,
    /// The invoice date; the date of the instalment when empty.
    #[serde(default)]
    pub date: Option<NaiveDate>,
    #[serde(default)]
    pub due: Option<NaiveDate>,
    #[serde(default)]
    pub previous_index: Option<Quantity>,
    #[serde(default)]
    pub current_index: Option<Quantity>,
    /// The reference rate of a currency contract; the stored one when empty.
    #[serde(default)]
    pub rate: Option<Rate>,
}

/// An instalment with what the table "Rate" of its contract shows about its invoice.
#[derive(Debug, Clone, Serialize)]
pub struct InstallmentRow {
    #[serde(flatten)]
    pub installment: Installment,
    pub due: Option<NaiveDate>,
    /// The value of the invoice without VAT.
    pub invoiced: Option<Money>,
    pub collected: Money,
    /// Days past the due date on which something was still unpaid.
    pub late_days: i64,
    /// The percent of the contract type for each day, on what was unpaid on that day.
    pub penalty: Money,
    /// What of it is in the books.
    pub penalty_booked: Money,
}

/// What "Generare facturi" made.
#[derive(Debug, Clone, Serialize)]
pub struct Invoiced {
    pub documents: Vec<i64>,
    pub warnings: Vec<String>,
}

/// An error of one instalment of a batch, with its name. A question and a refusal of the
/// rights stay as they are.
fn named(installment: &Installment, error: Error) -> Error {
    let name = format!(
        "Contractul {}, rata {}",
        installment.contract_number, installment.number
    );
    match error {
        Error::Database(_)
        | Error::Io(_)
        | Error::Confirm(_)
        | Error::Forbidden(_)
        | Error::AdminOnly => error,
        Error::Report(lines) => {
            Error::Report(lines.iter().map(|line| format!("{name}: {line}")).collect())
        }
        error => Error::Report(vec![format!("{name}: {error}")]),
    }
}

const INSTALLMENTS: &str = "SELECT i.*, p.name AS partner_name, c.number AS contract_number,
    t.recurrence, t.currency, d.number AS invoice
    FROM installment i JOIN contract c ON c.id = i.contract
    JOIN contract_type t ON t.id = c.type JOIN partner p ON p.id = c.partner
    LEFT JOIN document d ON d.id = i.document";

fn installment_from_row(row: &Row<'_>) -> rusqlite::Result<Installment> {
    let recurrence: String = row.get("recurrence")?;
    Ok(Installment {
        id: row.get("id")?,
        contract: row.get("contract")?,
        number: row.get("number")?,
        date: row.get("date")?,
        advance: row.get("advance")?,
        amount: row.get("amount")?,
        previous_index: row.get("previous_index")?,
        current_index: row.get("current_index")?,
        document: row.get("document")?,
        invoice: row.get("invoice")?,
        printed: row.get("printed")?,
        partner: row.get("partner_name")?,
        contract_number: row.get("contract_number")?,
        recurrence: Recurrence::from_code(&recurrence),
        currency: row.get("currency")?,
    })
}

impl Ledger {
    pub fn contract_types(&self) -> Result<Vec<ContractType>> {
        let mut statement = self
            .conn
            .prepare("SELECT * FROM contract_type ORDER BY name")?;
        let rows = statement.query_map([], |r| {
            let recurrence: String = r.get("recurrence")?;
            Ok(ContractType {
                id: r.get("id")?,
                name: r.get("name")?,
                recurrence: Recurrence::from_code(&recurrence),
                currency: r.get("currency")?,
                unlimited: r.get("unlimited")?,
                penalty: r.get("penalty")?,
                penalty_net: r.get("penalty_net")?,
                due_days: r.get("due_days")?,
                income_account: r.get("income_account")?,
                penalty_account: r.get("penalty_account")?,
                advance_account: r.get("advance_account")?,
                rate_text: r.get("rate_text")?,
                activity: r.get("activity")?,
                unit: r.get("unit")?,
                price: r.get("price")?,
                vat: Some(r.get("vat")?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn contract_type(&self, id: i64) -> Result<ContractType> {
        self.contract_types()?
            .into_iter()
            .find(|t| t.id == id)
            .ok_or(Error::UnknownRecord("Tipul de contract"))
    }

    pub fn save_contract_type(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        new: &ContractType,
    ) -> Result<i64> {
        let tx = self.write()?;
        // Contracts carry prices of their own, which become sale lines as they are.
        self.require_price_right()?;
        let name = new.name.trim();
        if name.is_empty() {
            return Err(Error::MissingField("Denumire"));
        }
        self.account(&new.income_account)?;
        for account in [&new.penalty_account, &new.advance_account]
            .into_iter()
            .flatten()
        {
            self.account(account)?;
        }
        let currency = if new.currency.trim().is_empty() {
            String::new()
        } else {
            currency_code(&new.currency)?
        };
        let vat = new.vat.map_or_else(|| self.default_vat(), Ok)?;
        crate::catalog::check_vat(vat)?;
        if new.due_days > MAX_DUE_DAYS {
            return Err(Error::OutOfRange("Zile scadență (cel mult 3650)"));
        }
        if new.price.is_negative() || new.penalty.is_negative() {
            return Err(Error::OutOfRange("Preț unitar"));
        }
        if new.recurrence == Recurrence::Index && new.price.units() == 0 {
            return Err(Error::MissingField("Preț unitar"));
        }
        if new.penalty.units() != 0 && new.penalty_account.is_none() {
            return Err(Error::MissingField("Cont penalizări"));
        }
        tx.execute(
            "INSERT INTO contract_type (id, name, recurrence, currency, unlimited, penalty,
                 due_days, income_account, penalty_account, advance_account, rate_text,
                 activity, unit, price, vat, penalty_net)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
             ON CONFLICT (id) DO UPDATE SET (name, recurrence, currency, unlimited, penalty,
                 due_days, income_account, penalty_account, advance_account, rate_text,
                 activity, unit, price, vat, penalty_net)
             = (?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            params![
                id,
                name,
                new.recurrence.code(),
                currency,
                new.unlimited,
                new.penalty,
                new.due_days,
                new.income_account,
                new.penalty_account,
                new.advance_account,
                new.rate_text,
                new.activity,
                new.unit,
                new.price,
                vat,
                new.penalty_net
            ],
        )
        .map_err(crate::master::taken(name))?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        log(&tx, actor, "tip de contract", name)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn contracts(&self) -> Result<Vec<Contract>> {
        let mut statement = self
            .conn
            .prepare("SELECT * FROM contract ORDER BY start, id")?;
        let mut contracts: Vec<Contract> = statement
            .query_map([], |r| {
                Ok(Contract {
                    id: r.get("id")?,
                    contract_type: r.get("type")?,
                    number: r.get("number")?,
                    partner: r.get("partner")?,
                    advance: r.get("advance")?,
                    value: r.get("value")?,
                    installments: r.get("installments")?,
                    amount: r.get("amount")?,
                    start: r.get("start")?,
                    closed: r.get("closed")?,
                    notes: r.get("notes")?,
                    lines: Vec::new(),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut lines = self.conn.prepare(
            "SELECT name, unit, rate, quantity, price, item_type, warehouse, item, account
             FROM contract_line WHERE contract = ?1 ORDER BY position",
        )?;
        for contract in &mut contracts {
            contract.lines = lines
                .query_map([contract.id], |r| {
                    Ok(ContractLine {
                        name: r.get(0)?,
                        unit: r.get(1)?,
                        rate: Some(r.get(2)?),
                        quantity: r.get(3)?,
                        price: r.get(4)?,
                        item_type: r.get(5)?,
                        warehouse: r.get(6)?,
                        item: r.get(7)?,
                        account: r.get(8)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
        }
        Ok(contracts)
    }

    /// Writes the instalments that are not invoiced yet, up to `until` for a contract of
    /// unlimited duration.
    fn plan_installments(
        &self,
        tx: &Transaction<'_>,
        contract: &Contract,
        kind: &ContractType,
        until: NaiveDate,
    ) -> Result<()> {
        tx.execute(
            "DELETE FROM installment WHERE contract = ?1 AND document IS NULL",
            [contract.id],
        )?;
        let invoiced: Vec<u32> = tx
            .prepare(
                "SELECT number FROM installment WHERE contract = ?1
                 UNION ALL SELECT number FROM installment_removed WHERE contract = ?1",
            )?
            .query_map([contract.id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let insert = |number: u32, date: NaiveDate, advance: bool, amount: Money| {
            if invoiced.contains(&number) {
                return Ok::<_, Error>(());
            }
            tx.execute(
                "INSERT INTO installment (contract, number, date, advance, amount)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![contract.id, number, date, advance, amount],
            )?;
            Ok(())
        };
        if !contract.advance.is_zero() {
            insert(0, contract.start, true, contract.advance)?;
        }
        let count = if kind.unlimited {
            MAX_INSTALLMENTS
        } else {
            contract.installments
        };
        // A value of the whole contract is shared; without one each instalment has the
        // typed amount.
        let shared = !kind.unlimited && count > 0 && !contract.value.is_zero();
        let each = if shared {
            (contract.value - contract.advance).scaled(1, i64::from(count))?
        } else {
            contract.amount
        };
        let mut left = contract.value - contract.advance;
        for at in 0..count {
            let date = contract
                .start
                .checked_add_months(Months::new(at * kind.recurrence.months()))
                .ok_or(Error::OutOfRange("Data început"))?;
            if kind.unlimited && Month::of(date) > Month::of(until) {
                break;
            }
            // The last instalment of a shared value takes what is left.
            let amount = if kind.recurrence == Recurrence::Index {
                Money::ZERO
            } else if shared && at + 1 == count {
                left
            } else {
                each
            };
            left -= amount;
            insert(at + 1, date, false, amount)?;
        }
        Ok(())
    }

    /// Removes a type that no contract has.
    pub fn delete_contract_type(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        if tx
            .prepare("SELECT 1 FROM contract WHERE type = ?1")?
            .exists([id])?
        {
            return Err(Error::Refused("Tipul are contracte"));
        }
        tx.execute("DELETE FROM contract_type WHERE id = ?1", [id])?;
        log(&tx, actor, "ștergere tip de contract", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// Adds a contract when `id` is empty, or else changes that one, and plans its
    /// instalments.
    pub fn save_contract(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        new: &Contract,
        today: NaiveDate,
    ) -> Result<i64> {
        let tx = self.write()?;
        self.require_price_right()?;
        let kind = self.contract_type(new.contract_type)?;
        self.party(Direction::Out, new.partner)?;
        // As the reference program, the lines of the content make the instalment, and the instalments the
        // value of the contract.
        let mut new = new.clone();
        if !new.lines.is_empty() && kind.recurrence != Recurrence::Index {
            let mut content = Money::ZERO;
            for line in &new.lines {
                content += line.quantity.times(line.price)?;
            }
            new.amount = content;
            if !kind.unlimited {
                new.value = new.advance + content.scaled(i64::from(new.installments), 1)?;
            }
        }
        let new = &new;
        if new.advance.is_negative() || new.value.is_negative() || new.amount.is_negative() {
            return Err(Error::OutOfRange("Valoare"));
        }
        if !kind.unlimited && !new.value.is_zero() && new.advance > new.value {
            return Err(Error::OutOfRange("Avans"));
        }
        if new.installments > MAX_INSTALLMENTS {
            return Err(Error::OutOfRange("Nr. de rate"));
        }
        if !kind.unlimited && new.installments == 0 {
            return Err(Error::MissingField("Nr. de rate"));
        }
        // Another schedule gives the instalment numbers another meaning.
        if let Some(id) = id {
            tx.execute(
                "DELETE FROM installment_removed WHERE contract = ?1 AND EXISTS (
                     SELECT 1 FROM contract WHERE id = ?1
                     AND (type <> ?2 OR start <> ?3 OR installments <> ?4))",
                params![id, new.contract_type, new.start, new.installments],
            )?;
        }
        tx.execute(
            "INSERT INTO contract (id, type, number, partner, advance, value, installments,
                 amount, start, closed, notes)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT (id) DO UPDATE SET (type, number, partner, advance, value,
                 installments, amount, start, closed, notes)
             = (?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                id,
                new.contract_type,
                new.number.trim(),
                new.partner,
                new.advance,
                new.value,
                new.installments,
                new.amount,
                new.start,
                new.closed,
                new.notes
            ],
        )?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        tx.execute("DELETE FROM contract_line WHERE contract = ?1", [id])?;
        for (position, line) in new.lines.iter().enumerate() {
            let name = line.name.trim();
            if name.is_empty() || line.quantity.units() == 0 {
                return Err(Error::MissingField("Linia de contract"));
            }
            let rate = line.rate.map_or_else(|| self.default_vat(), Ok)?;
            if let Some(account) = &line.account {
                self.account(account)?;
            }
            // The article says its type.
            let item_type = match line.item {
                Some(item) => Some(self.item(item)?.item_type),
                None => line.item_type.clone(),
            };
            tx.execute(
                "INSERT INTO contract_line (contract, position, name, unit, rate, quantity, price,
                     item_type, warehouse, item, account)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    id,
                    position as i64,
                    name,
                    line.unit,
                    rate,
                    line.quantity,
                    line.price,
                    item_type,
                    line.warehouse,
                    line.item,
                    line.account
                ],
            )?;
        }
        let contract = Contract { id, ..new.clone() };
        self.plan_installments(&tx, &contract, &kind, today)?;
        log(&tx, actor, "salvare contract", &contract.number)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn delete_contract(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let used = "SELECT 1 FROM installment WHERE contract = ?1 AND document IS NOT NULL";
        if tx.prepare(used)?.exists([id])? {
            return Err(Error::Refused(
                "Contractul are facturi generate. Marcați-l ca închis",
            ));
        }
        tx.execute("DELETE FROM contract WHERE id = ?1", [id])?;
        log(&tx, actor, "ștergere contract", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }

    pub fn installments(&self, contract: i64) -> Result<Vec<Installment>> {
        let mut statement = self.conn.prepare(&format!(
            "{INSTALLMENTS} WHERE i.contract = ?1 ORDER BY i.number"
        ))?;
        let rows = statement.query_map([contract], installment_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The instalments of a contract with their invoices and what is late on `today`.
    pub fn installment_rows(&self, contract: i64, today: NaiveDate) -> Result<Vec<InstallmentRow>> {
        let kind = self
            .contracts()?
            .into_iter()
            .find(|c| c.id == contract)
            .map(|c| self.contract_type(c.contract_type))
            .ok_or(Error::UnknownRecord("Contractul"))??;
        self.installments(contract)?
            .into_iter()
            .map(|installment| {
                let mut row = InstallmentRow {
                    due: installment
                        .date
                        .checked_add_days(Days::new(kind.due_days.into())),
                    invoiced: None,
                    collected: Money::ZERO,
                    late_days: 0,
                    penalty: Money::ZERO,
                    penalty_booked: Money::ZERO,
                    installment,
                };
                if let Some(id) = row.installment.document {
                    let invoice = self.document(id)?;
                    row.due = invoice.header.due;
                    row.invoiced = Some(invoice.value);
                    let payments = self.payments(id)?;
                    row.collected = payments.iter().map(|p| p.amount).sum();
                    if let (true, Some(due)) = (invoice.validated, invoice.header.due) {
                        // Each part is late until the day that paid it, the rest until today.
                        let parts = payments
                            .iter()
                            .map(|p| (p.date.min(today), p.amount))
                            .chain([(today, invoice.unpaid)]);
                        let mut weighted = Money::ZERO;
                        for (paid_on, amount) in parts {
                            let days = (paid_on - due).num_days();
                            if days > 0 && amount > Money::ZERO {
                                row.late_days = row.late_days.max(days);
                                weighted += amount.scaled(days, 1)?;
                            }
                        }
                        if kind.penalty_net && !invoice.total.is_zero() {
                            weighted =
                                weighted.scaled(invoice.value.bani(), invoice.total.bani())?;
                        }
                        // The percent has four decimals.
                        row.penalty = weighted.scaled(kind.penalty.units(), 1_000_000)?;
                    }
                    row.penalty_booked = self.conn.query_row(
                        "SELECT coalesce(sum(e.amount), 0) FROM installment_penalty p
                         JOIN entry e ON e.id = p.entry WHERE p.installment = ?1",
                        [row.installment.id],
                        |r| r.get(0),
                    )?;
                }
                Ok(row)
            })
            .collect()
    }

    /// Books what the penalty of an instalment came to on a day, less what is booked already:
    /// income when it is certain, not when it is invoiced or collected (OMFP 1802/2014). It is
    /// outside VAT (Cod fiscal art. 286 (4) b)).
    pub fn book_penalty(&mut self, actor: &Actor, id: i64, date: NaiveDate) -> Result<Entry> {
        let tx = self.write()?;
        self.check_date(actor, date)?;
        let contract: i64 = tx
            .query_row(
                "SELECT contract FROM installment WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Rata"))?;
        let row = self
            .installment_rows(contract, date)?
            .into_iter()
            .find(|r| r.installment.id == id)
            .ok_or(Error::UnknownRecord("Rata"))?;
        let amount = row.penalty - row.penalty_booked;
        if amount <= Money::ZERO {
            return Err(Error::Refused(
                "Rata nu are la această dată penalități neînregistrate",
            ));
        }
        let kind = self
            .contracts()?
            .into_iter()
            .find(|c| c.id == contract)
            .ok_or(Error::UnknownRecord("Contractul"))?
            .contract_type;
        let credit = self
            .contract_type(kind)?
            .penalty_account
            .ok_or(Error::MissingField("Cont penalizări"))?;
        let debit: Symbol = "461".parse()?;
        self.check_pair(&debit, &credit)?;
        let invoice = row.installment.invoice.unwrap_or_default();
        let entry = insert_entry(
            &tx,
            &NewEntry {
                date,
                document: invoice.clone(),
                debit,
                credit,
                amount,
                explanation: format!(
                    "Penalități de întârziere, contract {}, factura {invoice}",
                    row.installment.contract_number
                ),
                kind: "Diverse".to_owned(),
            },
            None,
        )?;
        tx.execute(
            "INSERT INTO installment_penalty VALUES (?1, ?2)",
            [entry, id],
        )?;
        log(&tx, actor, "înregistrare penalități contract", &invoice)?;
        tx.commit()?;
        self.entry(entry)
    }

    /// Takes an instalment that is not invoiced out of its contract.
    pub fn delete_installment(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        self.require_price_right()?;
        let installment = tx
            .query_row(
                &format!("{INSTALLMENTS} WHERE i.id = ?1"),
                [id],
                installment_from_row,
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Rata"))?;
        if installment.document.is_some() {
            return Err(Error::Refused("Rata este facturată și nu se mai șterge"));
        }
        tx.execute(
            "INSERT OR IGNORE INTO installment_removed VALUES (?1, ?2)",
            params![installment.contract, installment.number],
        )?;
        tx.execute("DELETE FROM installment WHERE id = ?1", [id])?;
        let detail = format!(
            "{} rata {}",
            installment.contract_number, installment.number
        );
        log(&tx, actor, "ștergere rată", &detail)?;
        tx.commit()?;
        Ok(())
    }

    /// The instalments of the month and of earlier ones, of open contracts. An unlimited
    /// contract gets its new instalments here.
    pub fn due_installments(
        &mut self,
        actor: &Actor,
        month: Month,
        today: NaiveDate,
    ) -> Result<Vec<Installment>> {
        if month > Month::of(today) {
            return Err(Error::Refused(
                "Se pot genera doar luna curentă și lunile anterioare",
            ));
        }
        let tx = self.write()?;
        let types = self.contract_types()?;
        for contract in self.contracts()? {
            let Some(kind) = types.iter().find(|t| t.id == contract.contract_type) else {
                continue;
            };
            if kind.unlimited && !contract.closed {
                self.plan_installments(&tx, &contract, kind, month.last_day())?;
            }
        }
        log(&tx, actor, "rate de facturat", &month.to_string())?;
        tx.commit()?;
        let mut statement = self.conn.prepare(&format!(
            "{INSTALLMENTS} WHERE i.date <= ?1 AND (c.closed = 0 OR i.document IS NOT NULL)
             ORDER BY i.date, c.id, i.number"
        ))?;
        let rows = statement.query_map([month.last_day()], installment_from_row)?;
        let mut due: Vec<Installment> = rows.collect::<rusqlite::Result<_>>()?;
        // A new meter reading starts where the last invoiced one ended.
        let mut last = self.conn.prepare(
            "SELECT current_index FROM installment
             WHERE contract = ?1 AND date < ?2 AND current_index IS NOT NULL
             ORDER BY date DESC, number DESC LIMIT 1",
        )?;
        for installment in &mut due {
            if installment.document.is_none() && installment.recurrence == Recurrence::Index {
                installment.previous_index = last
                    .query_row(params![installment.contract, installment.date], |r| {
                        r.get(0)
                    })
                    .optional()?
                    .or(installment.previous_index);
            }
        }
        Ok(due)
    }

    /// Makes one validated sale for each chosen instalment, or none at all.
    pub fn invoice_installments(
        &mut self,
        actor: &Actor,
        chosen: &[Generation],
        today: NaiveDate,
    ) -> Result<Invoiced> {
        let tx = self.write()?;
        let contracts = self.contracts()?;
        let mut made = Vec::new();
        let mut warnings = Vec::new();
        // The advance is invoiced before the instalments that take it back.
        let mut chosen: Vec<(u32, &Generation)> = chosen
            .iter()
            .map(|wanted| {
                let number: Option<u32> = tx
                    .query_row(
                        "SELECT number FROM installment WHERE id = ?1",
                        [wanted.installment],
                        |r| r.get(0),
                    )
                    .optional()?;
                Ok((number.unwrap_or_default(), wanted))
            })
            .collect::<Result<_>>()?;
        chosen.sort_by_key(|(number, _)| *number);
        for (_, wanted) in chosen {
            let installment = tx
                .query_row(
                    &format!("{INSTALLMENTS} WHERE i.id = ?1"),
                    [wanted.installment],
                    installment_from_row,
                )
                .optional()?
                .ok_or(Error::UnknownRecord("Rata"))?;
            // One invoice that cannot be made and validated stops the whole batch.
            let id = self
                .invoice_one(&tx, actor, &contracts, &installment, wanted, today)
                .and_then(|id| {
                    let report = self.validate_within(&tx, actor, &[id])?;
                    warnings.extend(report.warnings);
                    Ok(id)
                })
                .map_err(|error| named(&installment, error))?;
            made.push(id);
        }
        log(&tx, actor, "generare facturi", &made.len().to_string())?;
        tx.commit()?;
        Ok(Invoiced {
            documents: made,
            warnings,
        })
    }

    /// The unvalidated sale of one instalment.
    fn invoice_one(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        contracts: &[Contract],
        installment: &Installment,
        wanted: &Generation,
        today: NaiveDate,
    ) -> Result<i64> {
        let contract = contracts
            .iter()
            .find(|c| c.id == installment.contract)
            .ok_or(Error::UnknownRecord("Contractul"))?;
        if installment.document.is_some() || contract.closed {
            return Err(Error::Refused(
                "Rata este deja facturată sau contractul este închis",
            ));
        }
        if Month::of(installment.date) > Month::of(today) {
            return Err(Error::Refused("Rata nu este încă de facturat"));
        }
        let kind = self.contract_type(contract.contract_type)?;
        let date = wanted.date.unwrap_or(installment.date);
        self.check_date(actor, date)?;
        let due = match wanted.due {
            Some(due) => Some(due),
            None => date.checked_add_days(Days::new(kind.due_days.into())),
        };
        let header = DocumentHeader {
            direction: Direction::Out,
            kind: String::new(),
            number: String::new(),
            partner: contract.partner,
            cash_vat: self.trade_options()?.cash_vat,
            date,
            due,
            spv_id: String::new(),
            document_date: None,
            notes: contract.notes.clone(),
            agent: None,
        };
        self.usable_partner(Some(actor), contract.partner)?;
        let id = self.put_document(tx, actor, None, &header, false)?;
        let document = self.document(id)?;
        // A currency contract is invoiced in lei at the reference rate.
        let rate = if kind.currency.is_empty() {
            None
        } else {
            let rate = self.rate_or_stored(wanted.rate, &kind.currency, date)?;
            // A typed rate sets the price in lei.
            if wanted.rate.is_some()
                && self.rate_for(&kind.currency, date)?.map(|r| r.rate) != Some(rate)
            {
                self.require_price_right()?;
            }
            Some(rate)
        };
        let in_lei_price = |price: Price, quantity: Quantity| -> Result<Price> {
            match rate {
                Some(rate) => Ok(unit_price(in_lei(quantity.times(price)?, rate)?, quantity)),
                None => Ok(price),
            }
        };
        let mut amount = installment.amount;
        let mut quantity = Quantity::from_units(1_000);
        let mut price = Price::from_units(amount.bani() * 100);
        let index = kind.recurrence == Recurrence::Index && !installment.advance;
        if index {
            let (Some(previous), Some(current)) = (wanted.previous_index, wanted.current_index)
            else {
                return Err(Error::MissingField("Index"));
            };
            if current < previous {
                return Err(Error::OutOfRange("Index curent"));
            }
            quantity = Quantity::from_units(current.units() - previous.units());
            if quantity.units() == 0 {
                return Err(Error::OutOfRange("Consum"));
            }
            price = kind.price;
            amount = quantity.times(price)?;
        }
        let text = format!("{} {}", kind.name, kind.rate_text)
            .trim()
            .to_owned();
        let income = if installment.advance {
            kind.advance_account()?
        } else {
            kind.income_account.clone()
        };
        let lines: Vec<NewLine> = if contract.lines.is_empty() || installment.advance || index {
            let name = if installment.advance {
                format!("Avans contract {}", contract.number)
            } else {
                text
            };
            vec![NewLine {
                name,
                unit: kind.unit.clone(),
                rate: kind.vat,
                quantity,
                price: in_lei_price(price, quantity)?,
                account: Some(income),
                ..NewLine::default()
            }]
        } else {
            contract
                .lines
                .iter()
                .map(|line| {
                    Ok(NewLine {
                        name: line.name.clone(),
                        unit: line.unit.clone(),
                        rate: line.rate,
                        quantity: line.quantity,
                        price: in_lei_price(line.price, line.quantity)?,
                        item_type: line.item_type.clone(),
                        warehouse: line.warehouse,
                        item: line.item,
                        // A line with an article has the account of its type.
                        account: line
                            .account
                            .clone()
                            .or_else(|| line.item_type.is_none().then(|| income.clone())),
                        ..NewLine::default()
                    })
                })
                .collect::<Result<_>>()?
        };
        let share = if installment.advance || kind.unlimited || index {
            Money::ZERO
        } else {
            self.advance_share(tx, contract, &kind, installment.id)?
        };
        for new in lines {
            let line = self.complete_line(&document, &new)?;
            self.insert_line(tx, id, None, &line, None)?;
        }
        if !share.is_zero() {
            self.take_advance_off(tx, &document, contract, &kind, share)?;
        }
        if kind.activity.is_some() {
            for line in self.lines(id)? {
                self.put_line_activity(tx, line.id, kind.activity)?;
            }
        }
        tx.execute(
            "UPDATE installment SET document = ?2, amount = ?3, previous_index = ?4,
                 current_index = ?5 WHERE id = ?1",
            params![
                installment.id,
                id,
                amount,
                wanted.previous_index,
                wanted.current_index
            ],
        )?;
        Ok(id)
    }

    /// The part of the advance that one instalment earns. The instalments bill the value
    /// without the advance, so it goes over them in proportion and the last takes the rest.
    fn advance_share(
        &self,
        tx: &Transaction<'_>,
        contract: &Contract,
        kind: &ContractType,
        installment: i64,
    ) -> Result<Money> {
        if contract.advance.is_zero() {
            return Ok(Money::ZERO);
        }
        let waiting = tx
            .prepare(
                "SELECT 1 FROM installment WHERE contract = ?1 AND advance AND document IS NULL",
            )?
            .exists([contract.id])?;
        if waiting {
            return Err(Error::Invalid(format!(
                "Facturați întâi avansul contractului {}",
                contract.number
            )));
        }
        // The advance invoice added to the account, the earlier invoices took away.
        let left: Money = tx.query_row(
            "SELECT coalesce(sum(l.value), 0) FROM installment i
             JOIN document_line l ON l.document = i.document
             WHERE i.contract = ?1 AND l.account = ?2",
            params![contract.id, kind.advance_account()?],
            |r| r.get(0),
        )?;
        let (own, open): (Money, Money) = tx.query_row(
            "SELECT (SELECT amount FROM installment WHERE id = ?2), sum(amount)
             FROM installment WHERE contract = ?1 AND document IS NULL",
            [contract.id, installment],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if open.is_zero() {
            return Ok(left);
        }
        left.scaled(own.bani(), open.bani())
    }

    /// Two lines that leave the invoice at its value and move the share of the advance from
    /// its account to the income.
    fn take_advance_off(
        &self,
        tx: &Transaction<'_>,
        invoice: &Document,
        contract: &Contract,
        kind: &ContractType,
        share: Money,
    ) -> Result<()> {
        for (name, quantity, account) in [
            (
                "Avans facturat contract",
                1_000,
                kind.income_account.clone(),
            ),
            ("Stornare avans contract", -1_000, kind.advance_account()?),
        ] {
            let new = NewLine {
                name: format!("{name} {}", contract.number),
                unit: kind.unit.clone(),
                rate: kind.vat,
                quantity: Quantity::from_units(quantity),
                price: Price::from_units(share.bani() * 100),
                account: Some(account),
                ..NewLine::default()
            };
            let line = self.complete_line(invoice, &new)?;
            self.insert_line(tx, invoice.id, None, &line, None)?;
        }
        Ok(())
    }

    pub fn mark_printed(&mut self, actor: &Actor, installments: &[i64]) -> Result<()> {
        let tx = self.write()?;
        for id in installments {
            tx.execute("UPDATE installment SET printed = 1 WHERE id = ?1", [id])?;
        }
        log(
            &tx,
            actor,
            "facturi tipărite",
            &installments.len().to_string(),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The label settings and other choices of the screens, kept as text.
    pub fn screen_setting(&self, key: &str) -> Result<Option<String>> {
        self.setting(&format!("screen_{key}"))
    }

    pub fn save_screen_setting(&mut self, actor: &Actor, key: &str, value: &str) -> Result<()> {
        if value.len() > 100_000 {
            return Err(Error::TooLarge);
        }
        // The screens read it as an object before they show anything.
        if serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(value).is_err() {
            return Err(Error::Invalid("Setările nu sunt valide".to_owned()));
        }
        let tx = self.write()?;
        crate::ledger::put_setting(&tx, &format!("screen_{key}"), value)?;
        log(&tx, actor, "setări ecran", key)?;
        tx.commit()?;
        Ok(())
    }
}
