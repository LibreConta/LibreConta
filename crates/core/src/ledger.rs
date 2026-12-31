use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use chrono::{Datelike, NaiveDate};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::account::{Account, Function, Sides, Symbol};
use crate::asset::insert_asset_classes;
use crate::closing::is_vat_account;
use crate::decimal::Decimal;
use crate::guard::Restriction;
use crate::idle::Held;
use crate::money::Money;
use crate::payroll_setup::insert_minimum_wages;
use crate::period::Month;
use crate::versions::{FIRST, STEPS, make_tables, version_of};
use crate::{Error, Result};

pub(crate) const STATUTORY_CHART: &str = include_str!("../data/chart-omfp-1802.tsv");
const ITEM_TYPES: &str = include_str!("../data/item-types.tsv");
/// The version of the books that this program writes.
pub(crate) const SCHEMA_VERSION: i64 = FIRST + STEPS.len() as i64;
/// The most lines of one compound entry.
const COMPOUND_LINES: usize = 1000;
/// The tables of version 25. Later parts refer to those of the first one. What changes after
/// it is a step of [`crate::versions`].
pub(crate) const SCHEMA: &[&str] = &[
    include_str!("schema/base.sql"),
    include_str!("schema/taxes.sql"),
    include_str!("schema/goods.sql"),
    include_str!("schema/sales.sql"),
    include_str!("schema/einvoice.sql"),
    include_str!("schema/office.sql"),
    include_str!("schema/staff.sql"),
    include_str!("schema/fixacc.sql"),
    include_str!("schema/fixstock.sql"),
    include_str!("schema/differs.sql"),
    include_str!("schema/online.sql"),
    include_str!("schema/small.sql"),
    include_str!("schema/pay.sql"),
];

impl ToSql for Money {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.bani().into())
    }
}

impl FromSql for Money {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        i64::column_result(value).map(Money::from_bani)
    }
}

impl<const PLACES: u32> ToSql for Decimal<PLACES> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.units().into())
    }
}

impl<const PLACES: u32> FromSql for Decimal<PLACES> {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        i64::column_result(value).map(Decimal::from_units)
    }
}

impl ToSql for Symbol {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

impl FromSql for Symbol {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()?
            .parse()
            .map_err(|e: Error| FromSqlError::Other(Box::new(e)))
    }
}

impl FromSql for Function {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        Function::from_code(value.as_str()?).ok_or(FromSqlError::InvalidType)
    }
}

/// Refuses a date far from now, which is a typing mistake. What walks the days or the months
/// from such a date does not end, and the books compare dates as text with a year of four
/// digits.
pub fn check_day(day: NaiveDate) -> Result<()> {
    if (1900..=2199).contains(&day.year()) {
        Ok(())
    } else {
        Err(Error::Invalid(
            "Data trebuie să fie între anii 1900 și 2199".to_owned(),
        ))
    }
}

/// The user who performs an operation. Only an Admin may work in closed months.
#[derive(Debug, Clone)]
pub struct Actor {
    pub name: String,
    pub admin: bool,
    /// The user has answered yes, to the questions that [`crate::question`] knows.
    pub confirmed: bool,
}

impl Actor {
    pub fn confirm(&self, question: String) -> Result<()> {
        if self.confirmed && crate::question::covers(&question) {
            Ok(())
        } else {
            Err(Error::Confirm(question))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Interval {
    #[default]
    Monthly,
    Quarterly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VatMode {
    #[default]
    Monthly,
    Quarterly,
    None,
}

/// Which lots an issue takes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StockMethod {
    #[default]
    Fifo,
    Lifo,
    Average,
    /// The user picks the receipt that each issue takes from.
    Manual,
    /// Only receipts and stocktakings are followed; purchases go to expense.
    Intermittent,
}

impl StockMethod {
    pub(crate) const fn code(self) -> &'static str {
        match self {
            StockMethod::Fifo => "fifo",
            StockMethod::Lifo => "lifo",
            StockMethod::Average => "average",
            StockMethod::Manual => "manual",
            StockMethod::Intermittent => "intermittent",
        }
    }
}

impl FromSql for StockMethod {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "fifo" => Ok(StockMethod::Fifo),
            "lifo" => Ok(StockMethod::Lifo),
            "average" => Ok(StockMethod::Average),
            "manual" => Ok(StockMethod::Manual),
            "intermittent" => Ok(StockMethod::Intermittent),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub result_closing: Interval,
    pub vat: VatMode,
    /// Closes income and expenses when the account has no closing account of its own.
    pub result_account: Symbol,
    /// Synthetic accounts that behave as cash, bank or settlement accounts.
    pub treasury: Vec<Symbol>,
    pub stock_method: StockMethod,
    /// The K coefficient of global-value warehouses uses the sums of the whole year.
    pub cumulated_markup: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let symbol = |text: &str| Symbol::try_from(text.to_owned());
        Settings {
            result_closing: Interval::default(),
            vat: VatMode::default(),
            result_account: symbol("121").expect("valid constant"),
            treasury: ["5311", "5314", "5121", "5124", "542", "581"]
                .into_iter()
                .filter_map(|s| symbol(s).ok())
                .collect(),
            stock_method: StockMethod::default(),
            cumulated_markup: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opening {
    pub account: Symbol,
    /// Balance on 1 January of the starting year.
    pub initial: Sides,
    /// Total sums up to the starting month, including the initial balance.
    pub prior: Sides,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    #[serde(rename = "D")]
    Debit,
    #[serde(rename = "C")]
    Credit,
}

impl Side {
    const fn code(self) -> &'static str {
        match self {
            Side::Debit => "D",
            Side::Credit => "C",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewEntry {
    pub date: NaiveDate,
    #[serde(default)]
    pub document: String,
    pub debit: Symbol,
    pub credit: Symbol,
    pub amount: Money,
    #[serde(default)]
    pub explanation: String,
    #[serde(default)]
    pub kind: String,
}

/// A compound entry: one account against several, shown with `%` on the header line.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewCompound {
    pub date: NaiveDate,
    #[serde(default)]
    pub document: String,
    pub side: Side,
    pub account: Symbol,
    pub total: Money,
    #[serde(default)]
    pub explanation: String,
    #[serde(default)]
    pub kind: String,
    pub lines: Vec<CompoundLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompoundLine {
    pub account: Symbol,
    pub amount: Money,
    #[serde(default)]
    pub explanation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub id: i64,
    pub compound: Option<i64>,
    pub header_side: Option<Side>,
    pub header_explanation: Option<String>,
    pub date: NaiveDate,
    pub document: String,
    pub debit: Symbol,
    pub credit: Symbol,
    pub amount: Money,
    pub explanation: String,
    pub kind: String,
}

impl Entry {
    pub(crate) fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let side: Option<String> = row.get("header_side")?;
        Ok(Entry {
            id: row.get("id")?,
            compound: row.get("compound")?,
            header_side: side.map(|s| if s == "D" { Side::Debit } else { Side::Credit }),
            header_explanation: row.get("header_explanation")?,
            date: row.get("date")?,
            document: row.get("document")?,
            debit: row.get("debit")?,
            credit: row.get("credit")?,
            amount: row.get("amount")?,
            explanation: row.get("explanation")?,
            kind: row.get("kind")?,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct LogLine {
    pub at: String,
    pub user: String,
    pub action: String,
    pub detail: String,
}

/// The books of one company.
pub struct Ledger {
    pub(crate) conn: Held,
    /// What [`Ledger::restrict`] set, for the checks that a trigger cannot make.
    pub(crate) restriction: RefCell<Restriction>,
    /// The tax code of the company, when the books were opened for one.
    pub(crate) own_tax_code: String,
}

impl Ledger {
    pub fn create(path: &Path) -> Result<Self> {
        let mut ledger = Self::connect(Connection::open(path)?)?;
        ledger.initialise()?;
        Ok(ledger)
    }

    pub fn open(path: &Path) -> Result<Self> {
        let flags =
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let ledger = Self::connect(Connection::open_with_flags(path, flags)?)?;
        let version = version_of(&ledger.conn)?;
        if version == SCHEMA_VERSION {
            Ok(ledger)
        } else {
            Err(Error::OtherVersion(version))
        }
    }

    pub fn in_memory() -> Result<Self> {
        let mut ledger = Self::connect(Connection::open_in_memory()?)?;
        ledger.initialise()?;
        Ok(ledger)
    }

    fn connect(conn: Connection) -> Result<Self> {
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        Ok(Self::around(conn))
    }

    /// The books behind a connection that is set up already.
    pub(crate) fn around(conn: Connection) -> Self {
        Ledger {
            conn: Held::alone(conn),
            restriction: RefCell::default(),
            own_tax_code: String::new(),
        }
    }

    fn initialise(&mut self) -> Result<()> {
        let tx = self.conn.transaction()?;
        make_tables(&tx, SCHEMA_VERSION)?;
        for line in STATUTORY_CHART.lines().filter(|l| !l.starts_with('#')) {
            let mut fields = line.split('\t');
            if let (Some(symbol), Some(function), Some(name)) =
                (fields.next(), fields.next(), fields.next())
            {
                tx.execute(
                    "INSERT INTO account (symbol, function, name) VALUES (?1, ?2, ?3)",
                    params![symbol, function, name],
                )?;
            }
        }
        insert_item_types(&tx, ITEM_TYPES)?;
        insert_minimum_wages(&tx)?;
        insert_asset_classes(&tx)?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        tx.commit()?;
        Ok(())
    }

    pub fn settings(&self) -> Result<Settings> {
        let defaults = Settings::default();
        let interval = |v: String| match v.as_str() {
            "quarterly" => Interval::Quarterly,
            _ => Interval::Monthly,
        };
        Ok(Settings {
            result_closing: self
                .setting("result_closing")?
                .map_or(defaults.result_closing, interval),
            vat: self
                .setting("vat")?
                .map_or(defaults.vat, |v| match v.as_str() {
                    "quarterly" => VatMode::Quarterly,
                    "none" => VatMode::None,
                    _ => VatMode::Monthly,
                }),
            result_account: match self.setting("result_account")? {
                Some(text) => text.parse()?,
                None => defaults.result_account,
            },
            treasury: match self.setting("treasury")? {
                Some(text) => text
                    .split_whitespace()
                    .map(str::parse)
                    .collect::<Result<_>>()?,
                None => defaults.treasury,
            },
            stock_method: self
                .stock_methods()?
                .last()
                .map_or(defaults.stock_method, |(_, method)| *method),
            cumulated_markup: self
                .setting("cumulated_markup")?
                .map_or(defaults.cumulated_markup, |v| v == "1"),
        })
    }

    pub fn save_settings(&mut self, actor: &Actor, settings: &Settings) -> Result<()> {
        let tx = self.write()?;
        self.account(&settings.result_account)?;
        let changed = settings.stock_method != self.settings()?.stock_method;
        let since = self.first_unbooked_stock_day()?;
        if changed {
            tx.execute("DELETE FROM stock_method WHERE since >= ?1", [since])?;
            tx.execute(
                "INSERT INTO stock_method VALUES (?1, ?2)",
                params![since, settings.stock_method.code()],
            )?;
        }
        let interval = match settings.result_closing {
            Interval::Monthly => "monthly",
            Interval::Quarterly => "quarterly",
        };
        let vat = match settings.vat {
            VatMode::Monthly => "monthly",
            VatMode::Quarterly => "quarterly",
            VatMode::None => "none",
        };
        let treasury: Vec<&str> = settings.treasury.iter().map(Symbol::as_str).collect();
        put_setting(&tx, "result_closing", interval)?;
        put_setting(&tx, "vat", vat)?;
        put_setting(&tx, "result_account", settings.result_account.as_str())?;
        put_setting(&tx, "treasury", &treasury.join(" "))?;
        let cumulated = if settings.cumulated_markup { "1" } else { "0" };
        put_setting(&tx, "cumulated_markup", cumulated)?;
        log(&tx, actor, "setări", "")?;
        tx.commit()?;
        Ok(())
    }

    /// The stock methods in the order in which they came into force.
    pub(crate) fn stock_methods(&self) -> Result<Vec<(NaiveDate, StockMethod)>> {
        let mut statement = self
            .conn
            .prepare("SELECT since, method FROM stock_method ORDER BY since")?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A new stock method counts from here, so the costs already booked stay.
    fn first_unbooked_stock_day(&self) -> Result<NaiveDate> {
        let booked: Option<String> = self.conn.query_row(
            "SELECT max(month) FROM closing_step WHERE step = 'stock'",
            [],
            |r| r.get(0),
        )?;
        booked.map_or(Ok(NaiveDate::default()), |month| {
            Ok(month.parse::<Month>()?.next().first_day())
        })
    }

    pub(crate) fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM setting WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn accounts(&self) -> Result<Vec<Account>> {
        let mut statement = self.conn.prepare(
            "SELECT symbol, name, function, blocked, closing_account FROM account ORDER BY symbol",
        )?;
        let rows = statement.query_map([], account_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn account(&self, symbol: &Symbol) -> Result<Account> {
        self.conn
            .query_row(
                "SELECT symbol, name, function, blocked, closing_account FROM account WHERE symbol = ?1",
                [symbol],
                account_from_row,
            )
            .optional()?
            .ok_or_else(|| Error::UnknownAccount(symbol.to_string()))
    }

    pub fn add_account(&mut self, actor: &Actor, account: &Account) -> Result<()> {
        let tx = self.write()?;
        self.put_new_account(&tx, account)?;
        log(&tx, actor, "adăugare cont", account.symbol.as_str())?;
        tx.commit()?;
        Ok(())
    }

    /// Gives an account that nothing uses yet another symbol, with the rest as typed.
    pub fn rename_account(&mut self, actor: &Actor, was: &Symbol, account: &Account) -> Result<()> {
        let tx = self.write()?;
        self.drop_unused_account(&tx, was)
            .map_err(|error| match error {
                Error::AccountInUse(_) | Error::InUse(_) | Error::HasAnalytics(_) => {
                    Error::Rule(format!(
                        "Contul {was} are înregistrări sau analitice; simbolul nu se mai poate \
                         schimba"
                    ))
                }
                other => other,
            })?;
        self.put_new_account(&tx, account)?;
        let detail = format!("{was} în {}", account.symbol);
        log(&tx, actor, "modificare cont", &detail)?;
        tx.commit()?;
        Ok(())
    }

    fn put_new_account(&self, tx: &Transaction<'_>, account: &Account) -> Result<()> {
        let symbol = &account.symbol;
        if account.name.trim().is_empty() {
            return Err(Error::MissingField("Denumire"));
        }
        // The limits of the reference program.
        if symbol.as_str().len() > 20 {
            return Err(Error::OutOfRange("Cont (cel mult 20 de caractere)"));
        }
        if account.name.trim().chars().count() > 100 {
            return Err(Error::OutOfRange("Denumire (cel mult 100 de caractere)"));
        }
        if self.exists("SELECT 1 FROM account WHERE symbol = ?1", symbol.as_str())? {
            return Err(Error::DuplicateAccount(symbol.to_string()));
        }
        // The synthetic account must be there; a level between may be left out, as in the reference program.
        if let Some((synthetic, _)) = symbol.as_str().split_once('.') {
            self.account(&synthetic.parse()?)?;
        }
        tx.execute(
            "INSERT INTO account (symbol, name, function, blocked, closing_account)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                symbol,
                account.name.trim(),
                account.function.code(),
                account.blocked,
                account.closing_account
            ],
        )?;
        Ok(())
    }

    /// Changes everything except the symbol, which stays fixed.
    pub fn update_account(&mut self, actor: &Actor, account: &Account) -> Result<()> {
        let tx = self.write()?;
        self.account(&account.symbol)?;
        if account.name.trim().is_empty() {
            return Err(Error::MissingField("Denumire"));
        }
        if let Some(closing) = &account.closing_account {
            self.account(closing)?;
        }
        tx.execute(
            "UPDATE account SET name = ?2, function = ?3, blocked = ?4, closing_account = ?5
             WHERE symbol = ?1",
            params![
                account.symbol,
                account.name.trim(),
                account.function.code(),
                account.blocked,
                account.closing_account
            ],
        )?;
        log(&tx, actor, "modificare cont", account.symbol.as_str())?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_account(&mut self, actor: &Actor, symbol: &Symbol) -> Result<()> {
        let tx = self.write()?;
        self.drop_unused_account(&tx, symbol)?;
        log(&tx, actor, "ștergere cont", symbol.as_str())?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn drop_unused_account(&self, tx: &Transaction<'_>, symbol: &Symbol) -> Result<()> {
        self.account(symbol)?;
        self.require_unused_account(symbol)?;
        tx.execute("DELETE FROM account WHERE symbol = ?1", [symbol])?;
        Ok(())
    }

    /// Refuses with the reason when anything stands on the account.
    pub(crate) fn require_unused_account(&self, symbol: &Symbol) -> Result<()> {
        if self.has_children(symbol)? {
            return Err(Error::HasAnalytics(symbol.to_string()));
        }
        let used = "SELECT 1 FROM entry WHERE ?1 IN (debit, credit)
                    UNION ALL SELECT 1 FROM opening WHERE account = ?1
                    UNION ALL SELECT 1 FROM opening_currency WHERE account = ?1
                    UNION ALL SELECT 1 FROM account WHERE closing_account = ?1";
        if self.exists(used, symbol.as_str())? {
            return Err(Error::AccountInUse(symbol.to_string()));
        }
        let listed = "SELECT 1 FROM partner WHERE account = ?1
                      UNION ALL SELECT 1 FROM warehouse WHERE ?1 IN
                          (analytic_371, analytic_378, analytic_4428, analytic_607, analytic_707)
                      UNION ALL SELECT 1 FROM item_type WHERE ?1 IN
                          (account, difference_account, vat_account, expense_account, income_account)
                      UNION ALL SELECT 1 FROM document WHERE account = ?1
                      UNION ALL SELECT 1 FROM document_line WHERE account = ?1
                      UNION ALL SELECT 1 FROM stock_line WHERE account = ?1
                      UNION ALL SELECT 1 FROM payment WHERE account = ?1
                      UNION ALL SELECT 1 FROM retention WHERE account = ?1
                      UNION ALL SELECT 1 FROM payroll_retention WHERE account = ?1
                      UNION ALL SELECT 1 FROM asset
                          WHERE ?1 IN (account, depreciation_account, expense_account)
                      UNION ALL SELECT 1 FROM shareholder WHERE dividend_account = ?1
                      UNION ALL SELECT 1 FROM per_diem WHERE account = ?1
                      UNION ALL SELECT 1 FROM trade_account_use WHERE symbol = ?1";
        if self.exists(listed, symbol.as_str())? {
            return Err(Error::InUse(format!("contul {symbol}")));
        }
        Ok(())
    }

    /// Analytics of the account, or grade 2 accounts of a grade 1 account.
    fn has_children(&self, symbol: &Symbol) -> Result<bool> {
        let analytic = "SELECT 1 FROM account WHERE symbol GLOB ?1 || '.*'";
        let grade2 = "SELECT 1 FROM account WHERE length(?1) = 3 AND symbol GLOB ?1 || '[0-9]'";
        Ok(self.exists(analytic, symbol.as_str())? || self.exists(grade2, symbol.as_str())?)
    }

    fn exists(&self, sql: &str, value: &str) -> Result<bool> {
        Ok(self.conn.prepare_cached(sql)?.exists([value])?)
    }

    pub fn opening(&self) -> Result<Vec<Opening>> {
        let mut statement = self.conn.prepare(
            "SELECT account, debit_initial, credit_initial, debit_prior, credit_prior
             FROM opening ORDER BY account",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(Opening {
                account: r.get(0)?,
                initial: Sides::new(r.get(1)?, r.get(2)?),
                prior: Sides::new(r.get(3)?, r.get(4)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_opening(&mut self, actor: &Actor, line: &Opening) -> Result<()> {
        let tx = self.write()?;
        if self.start_month()?.is_some() {
            return Err(Error::AlreadyStarted);
        }
        self.account(&line.account)?;
        tx.execute("DELETE FROM opening WHERE account = ?1", [&line.account])?;
        if !(line.initial.is_zero() && line.prior.is_zero()) {
            tx.execute(
                "INSERT INTO opening VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    line.account,
                    line.initial.debit,
                    line.initial.credit,
                    line.prior.debit,
                    line.prior.credit
                ],
            )?;
        }
        log(&tx, actor, "preluare sold", line.account.as_str())?;
        tx.commit()?;
        Ok(())
    }

    /// Validates the opening balances. Operations are possible only after this.
    /// When the books start in January, the prior sums are the initial balances.
    pub fn validate_opening(&mut self, actor: &Actor, start: Month) -> Result<()> {
        let tx = self.write()?;
        if self.start_month()?.is_some() {
            return Err(Error::AlreadyStarted);
        }
        let mut lines = self.opening()?;
        if start.is_january() {
            for line in &mut lines {
                if line.prior.is_zero() {
                    line.prior = line.initial;
                } else if line.prior != line.initial {
                    return Err(Error::PriorInJanuary(line.account.to_string()));
                }
            }
        }
        for pick in [|l: &Opening| l.initial, |l: &Opening| l.prior] {
            let mut total = Sides::default();
            for line in lines.iter().filter(|l| !l.account.is_off_balance()) {
                total += pick(line);
            }
            if !total.is_balanced() {
                return Err(Error::Unbalanced {
                    debit: total.debit,
                    credit: total.credit,
                });
            }
        }
        for line in &lines {
            tx.execute(
                "UPDATE opening SET debit_prior = ?2, credit_prior = ?3 WHERE account = ?1",
                params![line.account, line.prior.debit, line.prior.credit],
            )?;
        }
        self.validate_opening_currency(&tx, actor, start, &lines)?;
        put_setting(&tx, "start_month", &start.to_string())?;
        log(&tx, actor, "validare preluare date", &start.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// Unlocks the opening balances, as long as nothing has been posted.
    pub fn reopen_opening(&mut self, actor: &Actor) -> Result<()> {
        let tx = self.write()?;
        if !actor.admin {
            return Err(Error::AdminOnly);
        }
        self.require_start()?;
        if let Some(symbol) = self
            .conn
            .query_row("SELECT debit FROM entry LIMIT 1", [], |r| r.get(0))
            .optional()?
        {
            return Err(Error::AccountInUse(symbol));
        }
        tx.execute("DELETE FROM setting WHERE key = 'start_month'", [])?;
        log(&tx, actor, "devalidare preluare date", "")?;
        tx.commit()?;
        Ok(())
    }

    fn account_names(&self) -> Result<BTreeMap<Symbol, String>> {
        let accounts = self.accounts()?;
        Ok(accounts.into_iter().map(|a| (a.symbol, a.name)).collect())
    }

    /// The opening balances as entries on the last day of the year before, with the name of
    /// the account, as in the reference program.
    pub fn opening_entries(&self) -> Result<Vec<NewEntry>> {
        let date = self
            .require_start()?
            .year_start()
            .pred_opt()
            .ok_or(Error::InvalidPeriod)?;
        let names = self.account_names()?;
        let mut entries = Vec::new();
        for line in self.opening()? {
            let against: Symbol = if line.account.is_off_balance() {
                "999".parse()?
            } else {
                "891".parse()?
            };
            let sides = [
                (&line.account, &against, line.initial.debit),
                (&against, &line.account, line.initial.credit),
            ];
            for (debit, credit, amount) in sides {
                if !amount.is_zero() {
                    entries.push(NewEntry {
                        date,
                        document: String::new(),
                        debit: debit.clone(),
                        credit: credit.clone(),
                        amount,
                        explanation: names.get(&line.account).cloned().unwrap_or_default(),
                        kind: "Preluare".to_owned(),
                    });
                }
            }
        }
        Ok(entries)
    }

    /// The entries of the sums taken over for the months of the year before the start,
    /// dated the day before it. Empty when the books start in January.
    pub fn turnover_entries(&self) -> Result<Vec<NewEntry>> {
        let date = self
            .require_start()?
            .first_day()
            .pred_opt()
            .ok_or(Error::InvalidPeriod)?;
        let mut entries = Vec::new();
        for line in self.opening()? {
            let against: Symbol = if line.account.is_off_balance() {
                "999".parse()?
            } else {
                "891".parse()?
            };
            let sides = [
                (
                    &line.account,
                    &against,
                    line.prior.debit - line.initial.debit,
                ),
                (
                    &against,
                    &line.account,
                    line.prior.credit - line.initial.credit,
                ),
            ];
            for (debit, credit, amount) in sides {
                if !amount.is_zero() {
                    entries.push(NewEntry {
                        date,
                        document: String::new(),
                        debit: debit.clone(),
                        credit: credit.clone(),
                        amount,
                        explanation: "Rulaj preluat".to_owned(),
                        kind: "Preluare".to_owned(),
                    });
                }
            }
        }
        Ok(entries)
    }

    pub fn start_month(&self) -> Result<Option<Month>> {
        self.setting("start_month")?.map(|m| m.parse()).transpose()
    }

    pub(crate) fn require_start(&self) -> Result<Month> {
        self.start_month()?.ok_or(Error::NotStarted)
    }

    pub fn closed_through(&self) -> Result<Option<Month>> {
        let month: Option<String> = self.conn.query_row(
            "SELECT max(month) FROM closing_step WHERE step = 'month'",
            [],
            |r| r.get(0),
        )?;
        month.map(|m| m.parse()).transpose()
    }

    pub(crate) fn check_date(&self, actor: &Actor, date: NaiveDate) -> Result<()> {
        check_day(date)?;
        if date < self.require_start()?.first_day() {
            return Err(Error::BeforeStart(date));
        }
        let month = Month::of(date);
        if self.closed_through()?.is_some_and(|closed| month <= closed) {
            if !actor.admin {
                return Err(Error::MonthClosed(month.to_string()));
            }
            actor.confirm(format!(
                "Data este înaintea ultimei închideri contabile: luna {} este închisă. Operația \
                 schimbă soldurile ei și ale lunilor următoare. Puteți continua numai pentru că \
                 aveți drepturi de Admin. Continuați?",
                month.title()
            ))?;
        }
        Ok(())
    }

    pub(crate) fn check_pair(&self, debit: &Symbol, credit: &Symbol) -> Result<()> {
        if debit == credit {
            return Err(Error::SameAccount(debit.to_string()));
        }
        self.account(debit)?;
        self.account(credit)?;
        Ok(())
    }

    /// The accounts of an entry that is typed by hand. The reference program lets one account stand on both
    /// sides; here the user is asked.
    fn check_typed(&self, actor: &Actor, debit: &Symbol, credit: &Symbol) -> Result<()> {
        if debit == credit {
            self.account(debit)?;
            actor.confirm(format!(
                "Contul {debit} este și pe debit, și pe credit. Continuați?"
            ))?;
        } else {
            self.check_pair(debit, credit)?;
        }
        confirm_sides(actor, debit, credit)
    }

    pub fn post(&mut self, actor: &Actor, new: &NewEntry) -> Result<i64> {
        let tx = self.write()?;
        self.check_date(actor, new.date)?;
        self.check_typed(actor, &new.debit, &new.credit)?;
        confirm_vat(actor, [&new.debit, &new.credit])?;
        let id = insert_entry(&tx, new, None)?;
        log(&tx, actor, "adăugare articol", &describe(id, new))?;
        tx.commit()?;
        Ok(id)
    }

    pub fn post_compound(&mut self, actor: &Actor, new: &NewCompound) -> Result<i64> {
        let tx = self.write()?;
        self.check_date(actor, new.date)?;
        let entries = self.expand(new)?;
        confirm_vat(actor, entries.iter().flat_map(|e| [&e.debit, &e.credit]))?;
        let mut group = None;
        for entry in &entries {
            let header = Header {
                compound: group,
                side: new.side,
                explanation: &new.explanation,
            };
            let id = insert_entry(&tx, entry, Some(header))?;
            group.get_or_insert(id);
        }
        let id = group.ok_or(Error::EmptyCompound)?;
        log(
            &tx,
            actor,
            "adăugare articol compus",
            &format!("#{id} {}", new.document),
        )?;
        tx.commit()?;
        Ok(id)
    }

    fn expand(&self, new: &NewCompound) -> Result<Vec<NewEntry>> {
        if new.lines.is_empty() {
            return Err(Error::EmptyCompound);
        }
        if new.lines.len() > COMPOUND_LINES {
            return Err(Error::OutOfRange("Numărul de rânduri"));
        }
        let treasury = self.settings()?.treasury;
        let accounts = std::iter::once(&new.account).chain(new.lines.iter().map(|l| &l.account));
        for account in accounts {
            if treasury.iter().any(|t| account.belongs_to(t.as_str())) {
                return Err(Error::TreasuryInCompound(account.to_string()));
            }
        }
        let lines: Money = new.lines.iter().map(|l| l.amount).sum();
        if lines != new.total {
            return Err(Error::CompoundTotal {
                header: new.total,
                lines,
            });
        }
        let mut entries = Vec::with_capacity(new.lines.len());
        for line in &new.lines {
            let (debit, credit) = match new.side {
                Side::Debit => (&new.account, &line.account),
                Side::Credit => (&line.account, &new.account),
            };
            self.check_pair(debit, credit)?;
            let explanation = if line.explanation.is_empty() {
                &new.explanation
            } else {
                &line.explanation
            };
            entries.push(NewEntry {
                date: new.date,
                document: new.document.clone(),
                debit: debit.clone(),
                credit: credit.clone(),
                amount: line.amount,
                explanation: explanation.clone(),
                kind: new.kind.clone(),
            });
        }
        Ok(entries)
    }

    pub fn entry(&self, id: i64) -> Result<Entry> {
        self.conn
            .query_row("SELECT * FROM entry WHERE id = ?1", [id], Entry::from_row)
            .optional()?
            .ok_or(Error::UnknownEntry(id))
    }

    /// Replaces a simple entry. A compound entry is deleted and posted again.
    pub fn update_entry(&mut self, actor: &Actor, id: i64, new: &NewEntry) -> Result<()> {
        let tx = self.write()?;
        let old = self.entry(id)?;
        self.check_date(actor, old.date)?;
        self.check_date(actor, new.date)?;
        self.check_typed(actor, &new.debit, &new.credit)?;
        match self.require_free_entry(id) {
            Ok(()) => {}
            Err(error @ (Error::Database(_) | Error::Io(_))) => return Err(error),
            Err(owner) => return self.update_generated_entry(tx, actor, &old, new, owner),
        }
        confirm_vat(actor, [&new.debit, &new.credit])?;
        tx.execute(
            "UPDATE entry SET date = ?2, document = ?3, debit = ?4, credit = ?5, amount = ?6,
                    explanation = ?7, kind = ?8, compound = NULL, header_side = NULL,
                    header_explanation = NULL
             WHERE id = ?1",
            params![
                id,
                new.date,
                new.document,
                new.debit,
                new.credit,
                new.amount,
                new.explanation,
                new.kind
            ],
        )?;
        log(&tx, actor, "modificare articol", &describe(id, new))?;
        tx.commit()?;
        Ok(())
    }

    /// Deletes the entry, or the whole compound entry it belongs to.
    pub fn delete_entry(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let entry = self.entry(id)?;
        self.require_free_entry(id)?;
        self.check_date(actor, entry.date)?;
        match entry.compound {
            Some(compound) => tx.execute("DELETE FROM entry WHERE compound = ?1", [compound])?,
            None => tx.execute("DELETE FROM entry WHERE id = ?1", [id])?,
        };
        let detail = format!(
            "#{id} {} {}={} {}",
            entry.date, entry.debit, entry.credit, entry.amount
        );
        log(&tx, actor, "ștergere articol", &detail)?;
        tx.commit()?;
        Ok(())
    }

    pub fn entries(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<Entry>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT * FROM entry WHERE date BETWEEN ?1 AND ?2 ORDER BY date, coalesce(compound, id), id",
        )?;
        let rows = statement.query_map([from, to], Entry::from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn operation_log(&self, limit: u32) -> Result<Vec<LogLine>> {
        let mut statement = self.conn.prepare(
            "SELECT at, user, action, detail FROM operation_log ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = statement.query_map([limit], |r| {
            Ok(LogLine {
                at: r.get(0)?,
                user: r.get(1)?,
                action: r.get(2)?,
                detail: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn insert_item_types(tx: &Transaction<'_>, data: &str) -> Result<()> {
    let mut insert = tx.prepare(
        "INSERT INTO item_type VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?;
    for line in data.lines().filter(|l| !l.starts_with('#')) {
        let fields: Vec<&str> = line.split('\t').collect();
        if let [code, name, account, difference, vat, expense, income, flags] = fields[..] {
            insert.execute(params![
                code,
                name,
                account,
                filled(difference),
                filled(vat),
                filled(expense),
                filled(income),
                flags.contains('A'),
                flags.contains('C'),
                flags.contains('V'),
                flags.contains('P'),
                flags.contains('N'),
            ])?;
        }
    }
    Ok(())
}

fn filled(text: &str) -> Option<&str> {
    Some(text).filter(|t| !t.is_empty())
}

/// Entries made directly on VAT accounts do not reach the purchase and sales journals.
pub(crate) fn confirm_vat<'a>(
    actor: &Actor,
    accounts: impl IntoIterator<Item = &'a Symbol>,
) -> Result<()> {
    match accounts.into_iter().find(|s| is_vat_account(s)) {
        Some(symbol) => actor.confirm(format!(
            "Contul {symbol} este cont de TVA. O înregistrare directă apare în jurnale și în \
             decont cu baza calculată la cota standard. Continuați?"
        )),
        None => Ok(()),
    }
}

/// The closing takes expenses from the debit side and income from the credit side, so the other
/// way round is asked about, in the words of the reference program.
fn confirm_sides(actor: &Actor, debit: &Symbol, credit: &Symbol) -> Result<()> {
    if credit.as_str().starts_with('6') && !credit.belongs_to("609") {
        actor.confirm(
            "S-a înregistrat o cheltuială pe credit. Acest lucru va genera diferențe între \
             totalul cheltuielilor și închiderea acestora. Sunteți sigur că doriți acest lucru?"
                .to_owned(),
        )?;
    }
    if debit.as_str().starts_with('7') && !debit.belongs_to("709") {
        actor.confirm(
            "S-a înregistrat un venit pe debit. Acest lucru va genera diferențe între totalul \
             veniturilor și închiderea acestora. Sunteți sigur că doriți acest lucru?"
                .to_owned(),
        )?;
    }
    Ok(())
}

fn account_from_row(row: &Row<'_>) -> rusqlite::Result<Account> {
    Ok(Account {
        symbol: row.get(0)?,
        name: row.get(1)?,
        function: row.get(2)?,
        blocked: row.get(3)?,
        closing_account: row.get(4)?,
    })
}

pub(crate) fn put_setting(tx: &Transaction<'_>, key: &str, value: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO setting VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        [key, value],
    )?;
    Ok(())
}

/// The `%` row of a compound entry. `compound` is empty for its first line.
#[derive(Clone, Copy)]
pub(crate) struct Header<'a> {
    pub compound: Option<i64>,
    pub side: Side,
    pub explanation: &'a str,
}

pub(crate) fn insert_entry(
    tx: &Transaction<'_>,
    new: &NewEntry,
    header: Option<Header<'_>>,
) -> Result<i64> {
    let next: i64 = tx.query_row(
        "SELECT coalesce((SELECT seq FROM sqlite_sequence WHERE name = 'entry'), 0) + 1",
        [],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO entry (id, compound, header_side, header_explanation, date, document,
                            debit, credit, amount, explanation, kind)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            next,
            header.map(|h| h.compound.unwrap_or(next)),
            header.map(|h| h.side.code()),
            header.map(|h| h.explanation),
            new.date,
            new.document,
            new.debit,
            new.credit,
            new.amount,
            new.explanation,
            new.kind
        ],
    )?;
    Ok(next)
}

pub(crate) fn log(tx: &Transaction<'_>, actor: &Actor, action: &str, detail: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO operation_log (user, action, detail) VALUES (?1, ?2, ?3)",
        [&actor.name, action, &crate::guard::told(detail)],
    )?;
    // The record changes of this operation now have their author.
    tx.execute(
        "UPDATE record_history SET log = ?1 WHERE log IS NULL",
        [tx.last_insert_rowid()],
    )?;
    Ok(())
}

fn describe(id: i64, new: &NewEntry) -> String {
    format!(
        "#{id} {} {}={} {}",
        new.date, new.debit, new.credit, new.amount
    )
}
