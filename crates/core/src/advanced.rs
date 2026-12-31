//! The page "Avansat" of the maintenance screen: a box that reads the books with SQL, and
//! the removal of diacritics from names. The box only reads, so that no command of it can
//! change or damage the books, and its sizes are limited, so that none takes the computer.

use std::collections::HashSet;
use std::thread;
use std::time::Duration;

use rusqlite::limits::Limit;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, ErrorCode};
use serde::Serialize;

use crate::ledger::{Actor, Ledger, log};
use crate::{Error, Result};

/// The most rows that a query shows.
const ROWS: usize = 1000;
/// The longest text of one cell.
const CELL: usize = 500;
/// The most bytes of the cells of one result.
const RESULT: usize = 4_000_000;
/// The limits of SQLite while a query runs. The longest value also keeps short what one
/// function does, which no interrupt stops; the widest table of the books has 47 columns.
const LIMITS: [(Limit, i32); 4] = [
    (Limit::SQLITE_LIMIT_LENGTH, 20_000),
    (Limit::SQLITE_LIMIT_COLUMN, 200),
    (Limit::SQLITE_LIMIT_LIKE_PATTERN_LENGTH, 100),
    (Limit::SQLITE_LIMIT_VDBE_OP, 5_000),
];
const PATIENCE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Serialize)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// There are more rows than the ones shown.
    pub cut: bool,
}

/// Names and addresses of the lists, with the columns that hold them.
const NAMES: [(&str, &[&str]); 4] = [
    ("partner", &["name", "county", "city", "address", "bank"]),
    ("item", &["name"]),
    ("warehouse", &["name"]),
    ("account", &["name"]),
];

fn plain(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'ă' | 'â' => 'a',
            'Ă' | 'Â' => 'A',
            'î' => 'i',
            'Î' => 'I',
            'ș' | 'ş' => 's',
            'Ș' | 'Ş' => 'S',
            'ț' | 'ţ' => 't',
            'Ț' | 'Ţ' => 'T',
            other => other,
        })
        .collect()
}

fn refused(text: impl Into<String>) -> Error {
    Error::Invalid(text.into())
}

/// Sets the limits and gives what they were.
fn limit(conn: &Connection, wanted: &[(Limit, i32)]) -> Result<Vec<(Limit, i32)>> {
    let mut before = Vec::new();
    for &(which, value) in wanted {
        before.push((which, conn.set_limit(which, value)?));
    }
    Ok(before)
}

impl Ledger {
    /// Runs one `SELECT` and gives its rows as text.
    pub fn advanced_query(&mut self, actor: &Actor, sql: &str) -> Result<QueryResult> {
        let sql = sql.trim().trim_end_matches(';').trim();
        let first: String = sql
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .collect::<String>()
            .to_ascii_lowercase();
        if first != "select" && first != "with" {
            return Err(refused(
                "Aici se pot doar citi date: comanda începe cu SELECT sau WITH",
            ));
        }
        if sql.len() > 10_000 {
            return Err(Error::OutOfRange("Comanda"));
        }
        // A second lock besides the check of the statement below.
        self.conn.pragma_update(None, "query_only", true)?;
        let before = limit(&self.conn, &LIMITS)?;
        let stop = self.conn.get_interrupt_handle();
        let (done, waited) = std::sync::mpsc::channel::<()>();
        let watch = thread::spawn(move || {
            if waited
                .recv_timeout(PATIENCE)
                .is_err_and(|e| matches!(e, std::sync::mpsc::RecvTimeoutError::Timeout))
            {
                stop.interrupt();
            }
        });
        let read = self.read_rows(sql);
        drop(done);
        // The thread only waits and interrupts; it cannot panic.
        let _ = watch.join();
        limit(&self.conn, &before)?;
        self.conn.pragma_update(None, "query_only", false)?;
        let result = read?;
        let detail = format!(
            "{} rânduri; tabele: {}",
            result.rows.len(),
            self.tables_of(sql)?
        );
        let tx = self.write()?;
        log(&tx, actor, "comandă în pagina Avansat", &detail)?;
        tx.commit()?;
        Ok(result)
    }

    /// What the log keeps of a query: the tables that it names. Never its text, which can
    /// hold the name or the CNP that was looked for.
    fn tables_of(&self, sql: &str) -> Result<String> {
        let words: HashSet<String> = sql
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .map(str::to_ascii_lowercase)
            .collect();
        let mut statement = self.conn.prepare(
            "SELECT name FROM sqlite_schema WHERE type IN ('table', 'view') ORDER BY name",
        )?;
        let names = statement.query_map([], |r| r.get::<_, String>(0))?;
        let mut named = Vec::new();
        for name in names {
            let name = name?;
            if words.contains(&name) {
                named.push(name);
            }
        }
        Ok(named.join(", "))
    }

    fn read_rows(&self, sql: &str) -> Result<QueryResult> {
        let failed = |e: rusqlite::Error| match e {
            rusqlite::Error::MultipleStatement => refused("Scrieți o singură comandă"),
            rusqlite::Error::SqliteFailure(error, _) if error.code == ErrorCode::TooBig => {
                refused("Comanda citește sau face un text ori un fișier mai mare de 100 KB")
            }
            other => refused(format!("Comanda nu poate fi rulată: {other}")),
        };
        let mut statement = self.conn.prepare(sql).map_err(failed)?;
        if !statement.readonly() {
            return Err(refused("Comanda ar modifica datele"));
        }
        let columns: Vec<String> = statement.column_names().map(str::to_owned).collect();
        let width = columns.len();
        let mut rows = Vec::new();
        let mut cut = false;
        let mut size = 0;
        let mut found = statement.query([]).map_err(failed)?;
        while let Some(row) = found.next().map_err(failed)? {
            if rows.len() == ROWS || size >= RESULT {
                cut = true;
                break;
            }
            let mut cells = Vec::with_capacity(width);
            for at in 0..width {
                cells.push(match row.get_ref(at).map_err(failed)? {
                    ValueRef::Null => String::new(),
                    ValueRef::Integer(n) => n.to_string(),
                    ValueRef::Real(n) => n.to_string(),
                    ValueRef::Text(t) => String::from_utf8_lossy(t).chars().take(CELL).collect(),
                    ValueRef::Blob(b) => format!("<{} octeți>", b.len()),
                });
                size += cells.last().map_or(0, String::len);
            }
            rows.push(cells);
        }
        Ok(QueryResult { columns, rows, cut })
    }

    /// "Eliminare diacritice" from the names and addresses of the lists. Returns the number
    /// of texts that changed.
    pub fn remove_diacritics(&mut self, actor: &Actor) -> Result<usize> {
        let tx = self.write()?;
        let mut changes = Vec::new();
        for (table, columns) in NAMES {
            let id = if table == "account" {
                "symbol"
            } else {
                "rowid"
            };
            for column in columns {
                // The names of the tables and columns are the constants above.
                let mut statement = tx.prepare(&format!("SELECT {id}, {column} FROM {table}"))?;
                let mut rows = statement.query([])?;
                while let Some(row) = rows.next()? {
                    let key: rusqlite::types::Value = row.get(0)?;
                    let text: String = row.get(1)?;
                    let new = plain(&text);
                    if new != text {
                        changes.push((table, *column, id, key, new));
                    }
                }
            }
        }
        if changes.is_empty() {
            return Ok(0);
        }
        actor.confirm(format!(
            "Se elimină diacriticele din {} denumiri și adrese. Operația nu se poate anula. \
             Continuați?",
            changes.len()
        ))?;
        for (table, column, id, key, new) in &changes {
            tx.execute(
                &format!("UPDATE {table} SET {column} = ?2 WHERE {id} = ?1"),
                rusqlite::params![key, new],
            )?;
        }
        log(
            &tx,
            actor,
            "eliminare diacritice",
            &changes.len().to_string(),
        )?;
        tx.commit()?;
        Ok(changes.len())
    }
}
