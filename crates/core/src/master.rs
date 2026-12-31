//! What the master lists share: codes, saving, deletion and analytic accounts.

use rusqlite::{OptionalExtension, Params, ToSql, Transaction, TransactionBehavior, ffi, params};
use serde::Deserialize;

use crate::account::Symbol;
use crate::ledger::{Actor, Ledger, log};
use crate::{Error, Result};

/// Codes up to this length keep the next number inside 64 bits.
const CODE_LENGTH: usize = 18;
const SYMBOL_LENGTH: usize = 32;

/// The lists whose codes the program can give.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum List {
    Suppliers,
    Customers,
    Agents,
    Warehouses,
    Items,
    ItemTypes,
    Employees,
}

impl List {
    /// The query for the codes in use and the digits of a new one.
    const fn codes(self) -> (&'static str, usize) {
        match self {
            List::Suppliers => ("SELECT code FROM partner WHERE kind = 'S'", 5),
            List::Customers => ("SELECT code FROM partner WHERE kind = 'C'", 5),
            List::Agents => ("SELECT code FROM agent", 5),
            List::Warehouses => ("SELECT code FROM warehouse", 4),
            List::Items => ("SELECT code FROM item", 8),
            List::ItemTypes => ("SELECT code FROM item_type", 2),
            List::Employees => ("SELECT code FROM employee", 6),
        }
    }
}

impl Ledger {
    /// The branch index of the codes of a list; empty where it does not apply.
    pub(crate) fn branch_index_of(&self, list: List) -> Result<String> {
        let options = self.options()?;
        let applies = match list {
            List::Suppliers => options.branch_suppliers,
            List::Customers => options.branch_customers,
            List::Warehouses => options.branch_warehouses,
            List::Items => options.branch_items,
            List::Agents | List::ItemTypes | List::Employees => false,
        };
        Ok(if applies {
            options.branch_index
        } else {
            String::new()
        })
    }

    /// The highest numeric code in use, plus one.
    pub fn next_code(&self, list: List) -> Result<String> {
        let (sql, width) = list.codes();
        let index = self.branch_index_of(list)?;
        let mut statement = self.conn.prepare(sql)?;
        let mut highest = 0;
        for code in statement.query_map([], |r| r.get::<_, String>(0))? {
            let code = code?;
            let code = code.strip_suffix(&index).unwrap_or(&code);
            if code.len() <= CODE_LENGTH && code.bytes().all(|b| b.is_ascii_digit()) {
                highest = highest.max(code.parse::<u64>().unwrap_or(0));
            }
        }
        Ok(format!("{:0width$}{index}", highest + 1))
    }

    /// The code of a new record: the one typed, or else the next free one.
    pub(crate) fn new_code(&self, list: List, typed: &str) -> Result<String> {
        let code = typed.trim();
        if code.is_empty() {
            return self.next_code(list);
        }
        let allowed = |b: u8| b.is_ascii_alphanumeric() || b"-_./".contains(&b);
        if code.len() <= CODE_LENGTH && code.bytes().all(allowed) {
            Ok(code.to_owned())
        } else {
            Err(Error::InvalidCode(code.to_owned()))
        }
    }

    /// A transaction that holds the database from its first read, so checks stay true.
    pub(crate) fn write(&self) -> Result<Transaction<'_>> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        // Record changes written after the log line of the previous operation are its own.
        tx.execute(
            "UPDATE record_history SET log = (SELECT max(id) FROM operation_log)
             WHERE log IS NULL",
            [],
        )?;
        Ok(tx)
    }

    /// Code and name of a record that must exist.
    pub(crate) fn find(
        &self,
        sql: &str,
        key: impl Params,
        what: &'static str,
    ) -> Result<(String, String)> {
        self.conn
            .query_row(sql, key, |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?
            .ok_or(Error::UnknownRecord(what))
    }

    /// Creates the account and its missing analytic parents, each with the type of
    /// its parent. The synthetic account must be in the chart.
    pub(crate) fn ensure_account(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        symbol: &Symbol,
        name: &str,
    ) -> Result<()> {
        if symbol.as_str().len() > SYMBOL_LENGTH {
            return Err(Error::InvalidSymbol(symbol.to_string()));
        }
        match self.account(symbol) {
            Ok(_) => return Ok(()),
            Err(Error::UnknownAccount(_)) => {}
            Err(other) => return Err(other),
        }
        let Some((parent, _)) = symbol.as_str().rsplit_once('.') else {
            return Err(Error::UnknownAccount(symbol.to_string()));
        };
        let parent: Symbol = parent.parse()?;
        self.ensure_account(tx, actor, &parent, name)?;
        let function = self.account(&parent)?.function;
        tx.execute(
            "INSERT INTO account (symbol, name, function) VALUES (?1, ?2, ?3)",
            params![symbol, name, function.code()],
        )?;
        log(tx, actor, "adăugare cont", symbol.as_str())
    }
}

pub(crate) fn required(text: &str, field: &'static str) -> Result<String> {
    match text.trim() {
        "" => Err(Error::MissingField(field)),
        text => Ok(text.to_owned()),
    }
}

/// Deletes one record. A foreign key that still points to it refuses the deletion.
pub(crate) fn delete_record(
    tx: &Transaction<'_>,
    actor: &Actor,
    sql: &str,
    key: impl ToSql,
    action: &str,
    label: String,
) -> Result<()> {
    match tx.execute(sql, [key]) {
        Ok(_) => log(tx, actor, action, &label),
        Err(e) if violates(&e, ffi::SQLITE_CONSTRAINT_FOREIGNKEY) => Err(Error::InUse(label)),
        Err(e) => Err(e.into()),
    }
}

/// Names the code when a save runs into the unique code of its list.
pub(crate) fn taken(code: &str) -> impl FnOnce(rusqlite::Error) -> Error {
    move |e| {
        if violates(&e, ffi::SQLITE_CONSTRAINT_UNIQUE) {
            Error::DuplicateCode(code.to_owned())
        } else {
            e.into()
        }
    }
}

pub(crate) fn violates(error: &rusqlite::Error, constraint: i32) -> bool {
    error
        .sqlite_error()
        .is_some_and(|e| e.extended_code == constraint)
}
