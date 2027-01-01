//! "Forțare reparare bază de date": for books that a crash left damaged. Nobody else reads or
//! writes them meanwhile, and the other companies go on. A copy of the files is saved first. The
//! indexes are rebuilt. When the books are still not sound, a new file is made and every row
//! that can still be read is copied into it, so rows in damaged pages are lost, and the report
//! says where.

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use chrono::Local;
use rusqlite::backup::Backup;
use rusqlite::types::Value;
use rusqlite::{Connection, ErrorCode, OpenFlags, params_from_iter};
use serde::Serialize;

use crate::company::Companies;
use crate::ledger::{Actor, Ledger, SCHEMA_VERSION};
use crate::maintenance::{ARCHIVES, stop_sending};
use crate::{Error, Result};

/// The most read errors of one table before its copy stops.
const FAILURES: u32 = 100_000;
/// How long the repair waits for the others to leave the books.
const PATIENCE: Duration = Duration::from_secs(5);
/// Where SQLite locks a database file (`PENDING_BYTE`).
const LOCKED: u64 = 1 << 30;
/// How long a statement of the repair waits for a lock.
const BUSY: Duration = Duration::from_secs(10);

/// The books in repair. Who wants to open them is refused at once: a wait for the lock of the
/// file would hold the list of the companies, and with it everybody.
static CLOSED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn closed() -> MutexGuard<'static, Vec<PathBuf>> {
    CLOSED.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn require_not_in_repair(books: &Path) -> Result<()> {
    if closed().iter().any(|b| b == books) {
        return Err(Error::Refused(
            "Datele societății se repară acum. Încercați din nou peste câteva minute",
        ));
    }
    Ok(())
}

/// Keeps the books closed until it is dropped, however the repair ends.
struct Closed(PathBuf);

impl Closed {
    fn new(books: &Path) -> Result<Self> {
        let mut all = closed();
        if all.iter().any(|b| b == books) {
            return Err(Error::Refused("Datele societății se repară deja"));
        }
        all.push(books.to_owned());
        Ok(Closed(books.to_owned()))
    }
}

impl Drop for Closed {
    fn drop(&mut self) {
        closed().retain(|b| *b != self.0);
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct RepairReport {
    /// The copy of the damaged files, in the folder of the archives.
    pub safety: String,
    /// The books were made again from what could be read.
    pub rebuilt: bool,
    /// Tables with rows that could not be read or kept, with what happened.
    pub lost: Vec<String>,
    /// What is still wrong after the repair.
    pub problems: Vec<String>,
}

fn unreadable() -> Error {
    Error::Invalid("Fișierul societății nu poate fi citit. Restaurați o arhivă".to_owned())
}

fn sound(conn: &Connection) -> bool {
    conn.query_row("PRAGMA integrity_check(1)", [], |r| r.get::<_, String>(0))
        .is_ok_and(|answer| answer == "ok")
}

fn open_damaged(path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)?;
    conn.busy_timeout(BUSY)?;
    conn.pragma_update(None, "trusted_schema", false)?;
    conn.pragma_update(None, "cell_size_check", true)?;
    conn.pragma_update(None, "mmap_size", 0)?;
    Ok(conn)
}

/// Takes the books for this connection alone until it is closed: what another one writes
/// meanwhile would go with the replaced file. Waits a while for those that are at work.
fn keep_others_out(conn: &Connection) -> Result<()> {
    conn.query_row("PRAGMA locking_mode = EXCLUSIVE", [], |_| Ok(()))?;
    // The wait is counted here, also where SQLite does not wait by itself.
    conn.busy_timeout(Duration::ZERO)?;
    let started = Instant::now();
    loop {
        match conn.execute_batch("BEGIN EXCLUSIVE; COMMIT") {
            Err(rusqlite::Error::SqliteFailure(error, _))
                if error.code == ErrorCode::DatabaseBusy =>
            {
                if started.elapsed() >= PATIENCE {
                    return Err(Error::Refused(
                        "Datele societății sunt în lucru acum. Închideți celelalte operațiuni \
                         și încercați din nou",
                    ));
                }
                thread::sleep(Duration::from_millis(100));
            }
            // What cannot be read at all is found by what follows.
            _ => return Ok(conn.busy_timeout(BUSY)?),
        }
    }
}

/// The statements that make the books of this version, tables and indexes before the data,
/// triggers after it.
fn schema() -> Result<(Vec<String>, Vec<String>, Vec<String>)> {
    let empty = Ledger::in_memory()?;
    let mut tables = Vec::new();
    let mut triggers = Vec::new();
    let mut names = Vec::new();
    let mut statement = empty.conn.prepare(
        "SELECT type, name, sql FROM sqlite_schema WHERE sql IS NOT NULL
             AND name NOT LIKE 'sqlite_%' ORDER BY rowid",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let kind: String = row.get(0)?;
        let sql: String = row.get(2)?;
        if kind == "trigger" {
            triggers.push(sql);
            continue;
        }
        if kind == "table" {
            names.push(row.get(1)?);
        }
        tables.push(sql);
    }
    Ok((tables, triggers, names))
}

/// Copies what can be read of one table. Says how it went when something was lost.
fn copy_table(from: &Connection, to: &Connection, table: &str) -> Result<Option<String>> {
    let columns: Vec<String> = {
        let mut statement = to.prepare("SELECT name FROM pragma_table_info(?1)")?;
        let rows = statement.query_map([table], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let width = columns.len();
    let list = columns
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let marks = vec!["?"; width].join(", ");
    let mut insert = to.prepare(&format!(
        "INSERT OR IGNORE INTO \"{table}\" ({list}) VALUES ({marks})"
    ))?;
    let rowid: bool = to
        .prepare("SELECT 1 FROM sqlite_schema WHERE name = ?1 AND sql LIKE '%WITHOUT ROWID%'")?
        .exists([table])
        .map(|without| !without)?;
    let (mut copied, mut refused, mut failures) = (0u64, 0u64, 0u32);
    let mut after: i64 = i64::MIN;
    'table: loop {
        let sql = if rowid {
            format!("SELECT rowid, {list} FROM \"{table}\" WHERE rowid >= ?1 ORDER BY rowid")
        } else {
            format!("SELECT 0, {list} FROM \"{table}\" WHERE ?1 IS NOT NULL")
        };
        let mut statement = match from.prepare(&sql) {
            Ok(statement) => statement,
            Err(error) => return Ok(Some(format!("{table}: nu se poate citi ({error})"))),
        };
        let mut rows = statement.query([after])?;
        loop {
            match rows.next() {
                Ok(Some(row)) => {
                    let values = (1..=width)
                        .map(|at| row.get::<_, Value>(at))
                        .collect::<rusqlite::Result<Vec<_>>>();
                    let id: i64 = row.get(0).unwrap_or(after);
                    match values {
                        Ok(values) => match insert.execute(params_from_iter(values)) {
                            Ok(0) => refused += 1,
                            Ok(_) => copied += 1,
                            // A value of another type than its column: that row only.
                            Err(rusqlite::Error::SqliteFailure(error, _))
                                if matches!(
                                    error.code,
                                    ErrorCode::ConstraintViolation | ErrorCode::TypeMismatch
                                ) =>
                            {
                                refused += 1;
                            }
                            Err(error) => return Err(error.into()),
                        },
                        Err(_) => failures += 1,
                    }
                    if rowid {
                        after = id.saturating_add(1);
                    }
                }
                Ok(None) => break 'table,
                Err(_) => {
                    failures += 1;
                    // Past a damaged page the next rowid can still be found.
                    if !rowid || failures >= FAILURES || after == i64::MAX {
                        break 'table;
                    }
                    after = after.saturating_add(1).max(1);
                    continue 'table;
                }
            }
        }
    }
    Ok((failures > 0 || refused > 0).then(|| {
        format!(
            "{table}: {copied} rânduri păstrate, {refused} respinse, {failures} erori de citire"
        )
    }))
}

/// Makes new books in `target` from what can be read of `source`.
fn rebuild(source: &Connection, target: &Path) -> Result<Vec<String>> {
    let (tables, triggers, names) = schema()?;
    let mut to = Connection::open(target)?;
    // A link to a row that was lost is reported, not refused.
    to.pragma_update(None, "foreign_keys", false)?;
    let tx = to.transaction()?;
    for sql in &tables {
        tx.execute_batch(sql)?;
    }
    let mut lost = Vec::new();
    for table in names {
        if let Some(problem) = copy_table(source, &tx, &table)? {
            lost.push(problem);
        }
    }
    // The ids that were given once are never given again.
    let counters: rusqlite::Result<Vec<(String, i64)>> = source
        .prepare("SELECT name, seq FROM sqlite_sequence")
        .and_then(|mut s| {
            let rows = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect()
        });
    if let Ok(counters) = counters {
        tx.execute("DELETE FROM sqlite_sequence", [])?;
        for (name, seq) in counters {
            tx.execute("INSERT INTO sqlite_sequence VALUES (?1, ?2)", (name, seq))?;
        }
    }
    for sql in &triggers {
        tx.execute_batch(sql)?;
    }
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()?;
    Ok(lost)
}

/// Removes a database with the files beside it.
fn remove_database(path: &Path) -> Result<()> {
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        match fs::remove_file(file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    Ok(())
}

/// Copies what is in a file, without the 512 bytes that SQLite locks: Windows lets nobody read
/// them, and SQLite keeps nothing there.
fn copy_content(source: &mut fs::File, to: &mut fs::File) -> Result<()> {
    std::io::copy(&mut source.take(LOCKED), to)?;
    if source.metadata()?.len() > LOCKED + 512 {
        source.seek(SeekFrom::Start(LOCKED + 512))?;
        to.seek(SeekFrom::Start(LOCKED + 512))?;
        std::io::copy(source, to)?;
    }
    Ok(())
}

/// Copies the database and its journal under a new name. The sources stay open in `held`:
/// closing a file would drop the lock of this program that keeps the others out.
fn copy_files(books: &Path, folder: &Path, held: &mut Vec<fs::File>) -> Result<String> {
    let new_file = |path: &Path| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(path)
    };
    let stamp = Local::now().format("inainte-de-reparare-%d-%m-%Y-%H%M%S%.3f");
    let name = format!("{stamp}.db");
    for suffix in ["", "-wal"] {
        let mut from = books.to_path_buf().into_os_string();
        from.push(suffix);
        let from = PathBuf::from(from);
        if !from.exists() {
            continue;
        }
        let mut to = new_file(&folder.join(format!("{name}{suffix}")))?;
        let mut source = fs::File::open(from)?;
        copy_content(&mut source, &mut to)?;
        held.push(source);
    }
    Ok(name)
}

impl Companies {
    /// Repairs the books of a company. It can lose data that is in damaged pages. The books
    /// send nothing by themselves afterwards, as after a restore.
    pub fn force_repair(&self, actor: &Actor, code: &str) -> Result<RepairReport> {
        let company = self.get(code)?;
        let folder = self.folder.join(ARCHIVES).join(&company.code);
        fs::create_dir_all(&folder)?;
        let books = self.folder.join(&company.code).join("registre.db");
        actor.confirm(format!(
            "Repararea forțată a datelor societății {} poate pierde înregistrări din paginile \
             stricate. Se păstrează întâi o copie a fișierelor. Ce s-a trimis (e-Factura, \
             e-Transport, REGES, declarații) și comenzile preluate din magazine pot să nu mai apară ca \
             trimise sau preluate: verificați înainte de a le trimite sau prelua din nou. \
             Transmiterea automată e-Factura rămâne oprită. Continuați?",
            company.name
        ))?;
        let kept_closed = Closed::new(&books)?;
        self.idle.forget(&books);
        // Before the connection, so that the files are closed after it.
        let mut held = Vec::new();
        let mut conn = open_damaged(&books).map_err(|_| unreadable())?;
        keep_others_out(&conn)?;
        // A repair that was killed leaves its copy of the books behind.
        let work = self.folder.join(&company.code).join("reparare.db");
        remove_database(&work)?;
        let safety = copy_files(&books, &folder, &mut held)?;
        // The indexes come from the tables, so a damaged one can be made again.
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); REINDEX;");
        let mut report = RepairReport {
            safety,
            ..RepairReport::default()
        };
        if sound(&conn) {
            stop_sending(&conn)?;
        } else {
            // A file whose first page or schema is gone would give empty books.
            let version: i64 = conn
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .map_err(|_| unreadable())?;
            if version != SCHEMA_VERSION {
                return Err(Error::OtherVersion(version));
            }
            let replaced = rebuild(&conn, &work).and_then(|lost| {
                check_rebuilt(&work)?;
                let source = Connection::open(&work)?;
                stop_sending(&source)?;
                Backup::new(&source, &mut conn)?.run_to_completion(
                    256,
                    Duration::from_millis(20),
                    None,
                )?;
                conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
                Ok(lost)
            });
            let removed = remove_database(&work);
            report.lost = replaced?;
            removed?;
            report.rebuilt = true;
        }
        drop(conn);
        drop(held);
        drop(kept_closed);
        let mut ledger = self.ledger(&company.code)?;
        report.problems = ledger.verify()?;
        ledger.note(
            actor,
            "reparare forțată",
            &format!(
                "copie {}, {} tabele cu pierderi",
                report.safety,
                report.lost.len()
            ),
        )?;
        Ok(report)
    }
}

/// The new books must be whole and keep their chart of accounts. Links to lost rows are
/// allowed: `verify` names them.
fn check_rebuilt(path: &Path) -> Result<()> {
    let conn = Connection::open(path)?;
    let accounts: i64 = conn.query_row("SELECT count(*) FROM account", [], |r| r.get(0))?;
    if !sound(&conn) || accounts == 0 {
        return Err(Error::Invalid(
            "Prea puțin se poate recupera din fișier. Datele nu au fost schimbate. Restaurați o \
             arhivă"
                .to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The copy leaves out the bytes that SQLite locks, and is whole all the same.
    #[test]
    #[ignore = "writes 2.5 GB"]
    fn books_over_one_gibibyte_are_copied_while_locked() {
        let folder = tempfile::tempdir().unwrap();
        let books = folder.path().join("registre.db");
        let conn = Connection::open(&books).unwrap();
        conn.execute_batch(
            "CREATE TABLE part (content BLOB);
             INSERT INTO part SELECT randomblob(1000000) FROM (WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL
                 SELECT i + 1 FROM n WHERE i < 1200) SELECT i FROM n);",
        )
        .unwrap();
        keep_others_out(&conn).unwrap();
        conn.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let mut held = Vec::new();
        let name = copy_files(&books, folder.path(), &mut held).unwrap();
        let copy = Connection::open(folder.path().join(name)).unwrap();
        assert!(sound(&copy));
        let read = |c: &Connection| -> (i64, Vec<u8>) {
            let sql = "SELECT count(*), (SELECT content FROM part ORDER BY rowid DESC) FROM part";
            c.query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
        };
        assert_eq!(read(&copy), read(&conn));
        assert!(fs::metadata(&books).unwrap().len() > LOCKED + 512);
    }
}
