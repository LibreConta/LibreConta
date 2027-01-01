//! Backup, restore, copy and deletion of companies, checks of the books, compacting.
//! A file that comes back is checked before it replaces anything, and what it replaces
//! is saved first.

use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDate};
use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::Serialize;

use crate::company::{Companies, Company};
use crate::ledger::{Actor, Ledger, SCHEMA_VERSION, log};
use crate::versions::{STEPS, make_tables, renew, renewable, version_of};
use crate::{Error, Result};

pub(crate) const ARCHIVES: &str = "salv_bd";
pub(crate) const DELETED: &str = "sterse";
const LEDGER_FILE: &str = "registre.db";
/// What a backup says about the company it was made from.
const INFO: &str = "backup_info";

#[derive(Debug, Clone, Serialize)]
pub struct Archive {
    pub name: String,
    pub size: u64,
    /// Local time, `YYYY-MM-DD HH:MM`.
    pub made: String,
}

/// What a checked archive says about itself. Empty for a plain copy of the books.
#[derive(Debug, Clone, Default)]
pub struct ArchiveInfo {
    /// The company in the installation that made the archive.
    pub code: String,
    pub name: String,
    pub tax_code: String,
}

fn refused(text: &str) -> Error {
    Error::Invalid(text.to_owned())
}

pub(crate) fn copy_database(from: &Connection, to: &mut Connection) -> Result<()> {
    let backup = Backup::new(from, to)?;
    // All pages in one step: between two steps a write of another connection makes the copy
    // start again, for as long as somebody works in the books.
    backup.run_to_completion(i32::MAX, Duration::from_millis(20), None)?;
    Ok(())
}

fn open_untrusted(path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)?;
    // The file may come from anywhere, so nothing in its schema is trusted.
    conn.pragma_update(None, "trusted_schema", false)?;
    conn.pragma_update(None, "cell_size_check", true)?;
    conn.pragma_update(None, "mmap_size", 0)?;
    Ok(conn)
}

/// Puts `from` in place of the books in `to`. `before` runs when nobody else can write in them
/// any more, and reads them as they were.
pub(crate) fn replace_books<T>(
    from: &Connection,
    to: &mut Connection,
    before: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let backup = Backup::new(from, to)?;
    // The first page takes the books for writing, until the last one.
    let started = Instant::now();
    while matches!(backup.step(1)?, StepResult::Busy | StepResult::Locked) {
        if started.elapsed() > Duration::from_secs(10) {
            return Err(Error::Refused(
                "Datele societății sunt în lucru acum. Închideți celelalte operațiuni și \
                 încercați din nou",
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let done = before()?;
    backup.run_to_completion(i32::MAX, Duration::from_millis(20), None)?;
    Ok(done)
}

/// Books that come back, are copied or are repaired do not know what was sent meanwhile: they
/// send nothing by themselves until an Admin decides it again.
pub(crate) fn stop_sending(books: &Connection) -> Result<()> {
    books.execute(
        "UPDATE setting SET value = '0' WHERE key = 'efactura.auto_send'",
        [],
    )?;
    Ok(())
}

/// Every table, index, view and trigger with its definition.
pub(crate) fn schema(conn: &Connection) -> Result<Vec<(String, String, String)>> {
    let mut statement = conn.prepare(
        "SELECT type, name, coalesce(sql, '') FROM sqlite_schema WHERE tbl_name <> ?1
         ORDER BY type, name",
    )?;
    let rows = statement.query_map([INFO], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The largest books that an archive may unpack to.
const UNPACKED_LIMIT: u64 = 4 * 1024 * 1024 * 1024;

/// The database of an archive: the file itself, or what a ZIP archive holds, unpacked
/// beside it and removed again.
struct Database {
    path: PathBuf,
    temporary: bool,
}

impl Drop for Database {
    fn drop(&mut self) {
        if self.temporary {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn unpacked(path: &Path) -> Result<Database> {
    let damaged = || refused("Fișierul nu este o arhivă validă a unei societăți");
    let mut head = [0u8; 4];
    File::open(path)?
        .read_exact(&mut head)
        .map_err(|_| damaged())?;
    if &head != b"PK\x03\x04" {
        return Ok(Database {
            path: path.to_owned(),
            temporary: false,
        });
    }
    let mut archive = zip::ZipArchive::new(File::open(path)?).map_err(|_| damaged())?;
    if archive.len() != 1 {
        return Err(damaged());
    }
    let entry = archive.by_name(LEDGER_FILE).map_err(|_| damaged())?;
    if entry.size() > UNPACKED_LIMIT {
        return Err(damaged());
    }
    let folder = path.parent().ok_or_else(damaged)?;
    let stamp = Local::now().format("%H%M%S%f");
    let (work, _) = reserve(folder, &format!("despachetare-{stamp}"), "tmp")?;
    let database = Database {
        path: work,
        temporary: true,
    };
    let mut target = OpenOptions::new().write(true).open(&database.path)?;
    // The declared size is not trusted.
    let copied =
        std::io::copy(&mut entry.take(UNPACKED_LIMIT + 1), &mut target).map_err(|_| damaged())?;
    if copied > UNPACKED_LIMIT {
        return Err(damaged());
    }
    Ok(database)
}

/// Writes the database into the reserved ZIP file.
fn pack(database: &Path, archive: &Path) -> Result<()> {
    let failed = |_| refused("Arhiva nu poate fi scrisă");
    let file = OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(archive)?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default().large_file(true);
    zip.start_file(LEDGER_FILE, options).map_err(failed)?;
    std::io::copy(&mut File::open(database)?, &mut zip)?;
    zip.finish().map_err(failed)?.sync_all()?;
    Ok(())
}

/// Accepts only a whole, consistent company database of this version of the program or of an
/// earlier one, with exactly its tables: an added trigger or view would run with later changes.
pub fn check_archive(path: &Path) -> Result<ArchiveInfo> {
    check_database(&unpacked(path)?.path)
}

fn check_database(path: &Path) -> Result<ArchiveInfo> {
    let damaged = || refused("Fișierul nu este o arhivă validă a unei societăți");
    let mut head = [0u8; 16];
    File::open(path)?
        .read_exact(&mut head)
        .map_err(|_| damaged())?;
    if &head != b"SQLite format 3\0" {
        return Err(damaged());
    }
    let conn = open_untrusted(path).map_err(|_| damaged())?;
    let check = |conn: &Connection| -> Result<ArchiveInfo> {
        let version = version_of(conn)?;
        if version != SCHEMA_VERSION && !renewable(version) {
            return Err(Error::OtherVersion(version));
        }
        // The definitions come first: reading rows can run what a schema contains.
        let expected = Connection::open_in_memory()?;
        make_tables(&expected, version)?;
        if schema(conn)? != schema(&expected)? {
            return Err(refused(
                "Structura arhivei nu corespunde acestei versiuni a programului",
            ));
        }
        let sound: String = conn.query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))?;
        if sound != "ok" || conn.prepare("PRAGMA foreign_key_check")?.exists([])? {
            return Err(damaged());
        }
        let has_info = conn
            .prepare("SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?1")?
            .exists([INFO])?;
        let value = |key: &str| -> Result<String> {
            if !has_info {
                return Ok(String::new());
            }
            Ok(conn
                .query_row("SELECT value FROM backup_info WHERE key = ?1", [key], |r| {
                    r.get(0)
                })
                .optional()?
                .unwrap_or_default())
        };
        Ok(ArchiveInfo {
            code: value("code")?,
            name: value("name")?,
            tax_code: value("tax_code")?,
        })
    };
    check(&conn).map_err(|error| match error {
        Error::Database(_) => damaged(),
        other => other,
    })
}

/// Creates a new file and never overwrites one.
fn reserve(folder: &Path, stem: &str, extension: &str) -> Result<(PathBuf, String)> {
    for n in 0..10_000 {
        let name = format!("{stem}_{n}.{extension}");
        let path = folder.join(&name);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        // The second place of an archive can be outside the private data folder.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        match options.open(&path) {
            Ok(_) => return Ok((path, name)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(refused("Prea multe arhive cu același nume"))
}

fn archive_of(path: &Path, name: String) -> Result<Archive> {
    let meta = fs::metadata(path)?;
    let made: DateTime<Local> = meta.modified()?.into();
    Ok(Archive {
        name,
        size: meta.len(),
        made: made.format("%Y-%m-%d %H:%M").to_string(),
    })
}

impl Companies {
    pub(crate) fn books_path(&self, code: &str) -> PathBuf {
        self.folder.join(code).join(LEDGER_FILE)
    }

    /// Where the archives of a company stand.
    pub fn archive_folder(&self, code: &str) -> Result<PathBuf> {
        // The company is looked up first, so the code is one the program gave.
        let company = self.get(code)?;
        let folder = self.folder.join(ARCHIVES).join(company.code);
        fs::create_dir_all(&folder)?;
        Ok(folder)
    }

    pub(crate) fn write_archive(&self, company: &Company, stem: &str) -> Result<(PathBuf, String)> {
        self.write_archive_of(company, &self.ledger(&company.code)?.conn, stem)
    }

    /// An archive of the books behind a connection, which may be of an earlier version.
    pub(crate) fn write_archive_of(
        &self,
        company: &Company,
        source: &Connection,
        stem: &str,
    ) -> Result<(PathBuf, String)> {
        let folder = self.archive_folder(&company.code)?;
        let (path, name) = reserve(&folder, stem, "zip")?;
        let lucru = format!("lucru-{}", company.code);
        let (database, _) = reserve(&folder.join(".."), &lucru, "db")?;
        let written = (|| {
            let mut target = Connection::open(&database)?;
            copy_database(source, &mut target)?;
            // One file, without a journal beside it.
            target.query_row("PRAGMA journal_mode = DELETE", [], |_| Ok(()))?;
            target.execute_batch(
                "CREATE TABLE IF NOT EXISTS backup_info (key TEXT PRIMARY KEY, value TEXT NOT NULL)
                 STRICT",
            )?;
            for (key, value) in [
                ("code", company.code.as_str()),
                ("name", company.name.as_str()),
                ("tax_code", company.tax_code.as_str()),
            ] {
                target.execute(
                    "INSERT OR REPLACE INTO backup_info VALUES (?1, ?2)",
                    [key, value],
                )?;
            }
            drop(target);
            pack(&database, &path)
        })();
        let _ = fs::remove_file(&database);
        if let Err(error) = written {
            let _ = fs::remove_file(&path);
            return Err(error);
        }
        Ok((path, name))
    }

    /// Saves the books into a dated file, and a second copy into `second` when given.
    pub fn backup(&self, code: &str, second: Option<&Path>) -> Result<Archive> {
        if let Some(second) = second
            && !(second.is_absolute() && second.is_dir())
        {
            return Err(refused(
                "A doua locație trebuie să fie un folder existent, cu calea completă",
            ));
        }
        let company = self.get(code)?;
        let today = Local::now().format("%d-%m-%Y").to_string();
        let (path, name) = self.write_archive(&company, &today)?;
        if let Some(second) = second {
            let (copy, _) = reserve(second, &format!("{code}-{today}"), "zip")?;
            fs::copy(&path, copy)?;
        }
        archive_of(&path, name)
    }

    /// The archives of a company, the newest first.
    pub fn archives(&self, code: &str) -> Result<Vec<Archive>> {
        let folder = self.archive_folder(code)?;
        let mut archives = Vec::new();
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            // Archives of before were plain databases.
            if (name.ends_with(".zip") || name.ends_with(".db")) && entry.file_type()?.is_file() {
                archives.push(archive_of(&entry.path(), name)?);
            }
        }
        archives.sort_by(|a, b| b.made.cmp(&a.made).then_with(|| b.name.cmp(&a.name)));
        Ok(archives)
    }

    /// The file of an archive named in the list. Nothing else can be reached by name.
    pub fn archive_path(&self, code: &str, name: &str) -> Result<PathBuf> {
        let listed = self.archives(code)?.into_iter().any(|a| a.name == name);
        if !listed {
            return Err(Error::UnknownRecord("Arhiva"));
        }
        Ok(self.archive_folder(code)?.join(name))
    }

    /// Replaces the books of a company with a checked archive. The books of before stay
    /// as an archive of their own.
    pub fn restore(&self, actor: &Actor, code: &str, source: &Path) -> Result<Archive> {
        let company = self.get(code)?;
        let source = unpacked(source)?;
        let info = check_database(&source.path)?;
        let other = if info.tax_code.is_empty() {
            "Fișierul nu spune de la ce societate provine. ".to_owned()
        } else if info.tax_code != company.tax_code {
            format!(
                "Arhiva este a societății {} (cod fiscal {}), nu a celei alese. ",
                info.name, info.tax_code
            )
        } else {
            String::new()
        };
        actor.confirm(format!(
            "{other}Datele societății {} vor fi înlocuite cu cele din arhivă. Ce s-a trimis \
             după data arhivei (e-Factura, e-Transport, REGES, declarații) și comenzile preluate \
             apoi din magazine nu mai apar ca trimise sau preluate: verificați înainte de a le trimite \
             sau prelua din nou. Transmiterea automată e-Factura rămâne oprită. Continuați?",
            company.name
        ))?;
        let folder = self.archive_folder(code)?;
        let (work, _) = reserve(&folder.join(".."), &format!("lucru-{code}"), "db")?;
        let restored = (|| {
            // The checked content is copied, so a later change of the source does not count.
            let mut staged = Connection::open(&work)?;
            copy_database(&open_untrusted(&source.path)?, &mut staged)?;
            drop(staged);
            check_archive(&work)?;
            let mut staged = Connection::open(&work)?;
            staged.pragma_update(None, "trusted_schema", false)?;
            staged.execute_batch("DROP TABLE IF EXISTS backup_info")?;
            renew(&mut staged, STEPS, &actor.name)?;
            stop_sending(&staged)?;
            self.idle.forget(&self.books_path(code));
            let mut live = Connection::open(self.books_path(code))?;
            let stamp = Local::now().format("inainte-de-restaurare-%d-%m-%Y");
            let (_, safety) = replace_books(&staged, &mut live, || {
                self.write_archive(&company, &stamp.to_string())
            })?;
            live.busy_timeout(Duration::from_secs(10))?;
            live.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
            Ok::<_, Error>(safety)
        })();
        let _ = fs::remove_file(&work);
        let safety = restored?;
        let mut ledger = self.ledger(code)?;
        ledger.note(
            actor,
            "restaurare",
            &format!("arhiva de dinainte: {safety}"),
        )?;
        let path = folder.join(&safety);
        archive_of(&path, safety)
    }

    /// A new file for an uploaded archive, removed by the caller.
    pub fn upload_path(&self, code: &str) -> Result<PathBuf> {
        let folder = self.archive_folder(code)?;
        Ok(reserve(&folder.join(".."), &format!("incarcat-{code}"), "db")?.0)
    }

    /// A new company with the same data and books.
    pub fn copy(&mut self, actor: &Actor, code: &str, name: &str) -> Result<Company> {
        let original = self.get(code)?;
        let company = Company {
            code: String::new(),
            name: name.to_owned(),
            ..original.clone()
        };
        // The same tax code was already accepted once.
        let actor = Actor {
            confirmed: true,
            ..actor.clone()
        };
        let made = self.create(&actor, &company)?;
        let copied = (|| {
            let source = self.ledger(&original.code)?;
            let mut target = Connection::open(self.books_path(&made.code))?;
            copy_database(&source.conn, &mut target)?;
            stop_sending(&target)?;
            drop(target);
            let mut ledger = self.ledger(&made.code)?;
            ledger.note(&actor, "copiere societate", &original.code)
        })();
        if let Err(error) = copied {
            // An empty company under the name of a copy would mislead.
            self.discard(&made.code)?;
            return Err(error);
        }
        Ok(made)
    }

    /// Takes back a company that was just made and could not be finished.
    pub fn discard(&mut self, code: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM company WHERE code = ?1", [code])?;
        self.conn
            .execute("DELETE FROM company_address WHERE code = ?1", [code])?;
        self.conn
            .execute("DELETE FROM company_origin WHERE code = ?1", [code])?;
        self.conn
            .execute("DELETE FROM takeover_report WHERE code = ?1", [code])?;
        self.idle.forget(&self.books_path(code));
        fs::remove_dir_all(self.folder.join(code))?;
        Ok(())
    }

    /// Removes a company from the list. Its folder is moved aside, not destroyed, and an
    /// archive is made first.
    pub fn delete(&mut self, actor: &Actor, code: &str) -> Result<()> {
        let company = self.get(code)?;
        actor.confirm(format!(
            "Ștergeți societatea {} {}? Se face întâi o salvare.",
            company.code, company.name
        ))?;
        self.write_archive(&company, "inainte-de-stergere")?;
        let trash = self.folder.join(DELETED);
        fs::create_dir_all(&trash)?;
        let stamp = Local::now().format("%Y%m%d-%H%M%S%.3f");
        let folder = self.folder.join(&company.code);
        let moved = trash.join(format!("{}-{stamp}", company.code));
        // The row goes only if the folder could be moved, and the other way round.
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM company WHERE code = ?1", [&company.code])?;
        tx.execute(
            "DELETE FROM company_address WHERE code = ?1",
            [&company.code],
        )?;
        tx.execute(
            "DELETE FROM company_origin WHERE code = ?1",
            [&company.code],
        )?;
        tx.execute(
            "DELETE FROM takeover_report WHERE code = ?1",
            [&company.code],
        )?;
        self.idle.forget(&self.books_path(&company.code));
        fs::rename(&folder, &moved)?;
        if let Err(error) = tx.commit() {
            fs::rename(&moved, &folder)?;
            return Err(error.into());
        }
        Ok(())
    }

    /// Whether the books hold data of a day more than `days` after the last archive.
    pub fn backup_due(&self, code: &str, days: i64) -> Result<bool> {
        let ledger = self.ledger(code)?;
        let latest: Option<NaiveDate> = ledger.conn.query_row(
            "SELECT max(date) FROM (SELECT date FROM entry UNION ALL SELECT date FROM document
                 UNION ALL SELECT date FROM stock_doc)",
            [],
            |r| r.get(0),
        )?;
        let Some(latest) = latest else {
            return Ok(false);
        };
        let last = self
            .archives(code)?
            .first()
            .and_then(|a| a.made.get(..10)?.parse::<NaiveDate>().ok());
        Ok(last.is_none_or(|last| (latest - last).num_days() > days))
    }
}

impl Ledger {
    /// A line of the operation log that belongs to no other change.
    pub fn note(&mut self, actor: &Actor, action: &str, detail: &str) -> Result<()> {
        let tx = self.write()?;
        log(&tx, actor, action, detail)?;
        tx.commit()?;
        Ok(())
    }

    /// Rebuilds the indexes and returns the unused space.
    pub fn compact(&mut self, actor: &Actor) -> Result<()> {
        self.conn.execute_batch("REINDEX; VACUUM;")?;
        self.note(actor, "compactare și indexare", "")
    }

    /// The documents in lei whose entries do not move the partner account by what they owe.
    fn unbalanced_documents(&self) -> Result<Vec<String>> {
        let mut statement = self.conn.prepare(
            "SELECT d.number || ' din ' || d.date || ' (' || d.account || ')'
             FROM document d
             WHERE d.account IS NOT NULL
                 AND d.id NOT IN (SELECT document FROM self_invoice)
                 AND d.id NOT IN (SELECT document FROM document_fx)
                 AND (d.owed <> 0 OR d.type <> 'T')
                 AND EXISTS (SELECT 1 FROM document_entry WHERE document = d.id)
                 AND abs(CASE WHEN d.owed <> 0 THEN d.owed ELSE
                         (SELECT coalesce(sum(total), 0) FROM document_line WHERE document = d.id)
                     END)
                 <> abs((SELECT coalesce(sum(CASE WHEN e.debit = d.account THEN e.amount
                             ELSE -e.amount END), 0)
                         FROM document_entry x JOIN entry e ON e.id = x.entry
                         WHERE x.document = d.id AND d.account IN (e.debit, e.credit)))",
        )?;
        let rows = statement.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Rows that point to a record that is gone, and counters behind their table.
    pub(crate) fn identifier_faults(&self) -> Result<Vec<(String, &'static str)>> {
        let mut found = Vec::new();
        for (table, what, condition) in [
            (
                "external_code",
                "cod extern",
                "what IN ('S', 'C') AND record NOT IN (SELECT id FROM partner)
                 OR what = 'item' AND record NOT IN (SELECT id FROM item)
                 OR what = 'document' AND record NOT IN (SELECT id FROM document)",
            ),
            (
                "attachment",
                "fișier atașat",
                "what = 'entry' AND record NOT IN (SELECT id FROM entry)",
            ),
        ] {
            let count: i64 = self.conn.query_row(
                &format!("SELECT count(*) FROM {table} WHERE {condition}"),
                [],
                |r| r.get(0),
            )?;
            if count > 0 {
                found.push((format!("{count} {what} fără înregistrarea lui"), condition));
            }
        }
        Ok(found)
    }

    /// The tables whose ids are never used again.
    pub(crate) fn counters_behind(&self) -> Result<Vec<String>> {
        let tables: Vec<String> = {
            let mut statement = self.conn.prepare(
                "SELECT name FROM sqlite_schema
                 WHERE type = 'table' AND sql LIKE '%AUTOINCREMENT%' ORDER BY name",
            )?;
            let rows = statement.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut behind = Vec::new();
        for table in tables {
            // The names come from the schema of this program.
            let late: bool = self.conn.query_row(
                &format!(
                    "SELECT coalesce((SELECT max(id) FROM \"{table}\"), 0)
                         > coalesce((SELECT seq FROM sqlite_sequence WHERE name = ?1), 0)"
                ),
                [&table],
                |r| r.get(0),
            )?;
            if late {
                behind.push(table);
            }
        }
        Ok(behind)
    }

    /// Puts the counters of the ids back and removes rows left without their record.
    /// Returns how many things were put right.
    pub fn repair_identifiers(&mut self, actor: &Actor) -> Result<usize> {
        let tx = self.write()?;
        let mut done = 0;
        for table in self.counters_behind()? {
            tx.execute("DELETE FROM sqlite_sequence WHERE name = ?1", [&table])?;
            tx.execute(
                &format!(
                    "INSERT INTO sqlite_sequence SELECT ?1, coalesce(max(id), 0) FROM \"{table}\""
                ),
                [&table],
            )?;
            done += 1;
        }
        for (_, condition) in self.identifier_faults()? {
            let table = if condition.contains("'entry'") {
                "attachment"
            } else {
                "external_code"
            };
            done += tx.execute(&format!("DELETE FROM {table} WHERE {condition}"), [])?;
        }
        log(&tx, actor, "reparare identificatori", &done.to_string())?;
        tx.commit()?;
        Ok(done)
    }

    /// The value of the assets still held against the balance of their accounts.
    pub(crate) fn asset_balance_faults(&self) -> Result<Vec<String>> {
        let mut found = Vec::new();
        let assets: Vec<(String, i64)> = {
            let mut statement = self.conn.prepare(
                "SELECT a.account, sum(a.value + (SELECT coalesce(sum(amount), 0)
                     FROM asset_event
                     WHERE asset = a.id AND kind = 'modernization' AND validated)
                     + (SELECT coalesce(sum(r.value_change), 0) FROM asset_revaluation r
                         JOIN asset_event e ON e.id = r.event
                         WHERE e.asset = a.id AND e.validated))
                 FROM asset a WHERE NOT EXISTS (SELECT 1 FROM asset_event
                     WHERE asset = a.id AND kind IN ('scrapping', 'sale') AND validated)
                 GROUP BY a.account",
            )?;
            let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (account, value) in assets {
            let balance: i64 = self.conn.query_row(
                "SELECT coalesce((SELECT sum(amount) FROM entry WHERE debit = ?1), 0)
                     - coalesce((SELECT sum(amount) FROM entry WHERE credit = ?1), 0)
                     + coalesce((SELECT debit_prior - credit_prior FROM opening
                         WHERE account = ?1), 0)",
                [&account],
                |r| r.get(0),
            )?;
            if balance != value {
                found.push(format!(
                    "Imobilizări: contul {account} are soldul {}, iar registrul {}",
                    crate::money::Money::from_bani(balance),
                    crate::money::Money::from_bani(value)
                ));
            }
        }
        Ok(found)
    }

    /// What does not fit together in the books. Empty when all is well.
    pub fn verify(&self) -> Result<Vec<String>> {
        let mut found = Vec::new();
        let mut list = |sql: &str, what: &str| -> Result<()> {
            let mut statement = self.conn.prepare(sql)?;
            for row in statement.query_map([], |r| r.get::<_, String>(0))? {
                found.push(format!("{what}: {}", row?));
            }
            Ok(())
        };
        let started = self.start_month()?.is_some();
        list(
            "SELECT integrity_check FROM pragma_integrity_check WHERE integrity_check <> 'ok'",
            "Baza de date",
        )?;
        list(
            "SELECT \"table\" || ', rândul ' || coalesce(rowid, '?') FROM pragma_foreign_key_check",
            "Legătură spre o înregistrare care lipsește",
        )?;
        list(
            "SELECT a.symbol FROM account a WHERE instr(a.symbol, '.') > 0 AND NOT EXISTS (
                 SELECT 1 FROM account p WHERE a.symbol GLOB p.symbol || '.*')",
            "Analitic fără cont sintetic",
        )?;
        list(
            "SELECT d.number || ' din ' || d.date FROM document d WHERE d.account IS NOT NULL
                 AND (SELECT coalesce(sum(total), 0) FROM document_line WHERE document = d.id) <> 0
                 AND NOT EXISTS (SELECT 1 FROM document_entry WHERE document = d.id)
                 AND d.date >= coalesce((SELECT value || '-01' FROM setting
                     WHERE key = 'start_month'), '0000')",
            "Document validat fără articole contabile",
        )?;
        list(
            "SELECT d.number FROM document d WHERE d.owed IS NOT NULL AND abs(d.owed) <
                 abs((SELECT coalesce(sum(amount), 0) FROM payment WHERE document = d.id))",
            "Plăți mai mari decât documentul",
        )?;
        list(
            "SELECT 'articolul compus ' || compound FROM entry WHERE compound IS NOT NULL
             GROUP BY compound HAVING count(DISTINCT date) > 1 OR count(DISTINCT header_side) > 1",
            "Articol compus cu date diferite",
        )?;
        list(
            "SELECT s.month || ' ' || s.step FROM closing_step s
             WHERE EXISTS (SELECT 1 FROM closing_entry c LEFT JOIN entry e ON e.id = c.entry
                 WHERE c.step = s.id AND e.id IS NULL)",
            "Închidere cu articole lipsă",
        )?;
        for document in self.unbalanced_documents()? {
            found.push(format!(
                "Articolele contabile nu corespund documentului: {document}"
            ));
        }
        match self.current_stock() {
            Ok(levels) => {
                let below = levels.iter().filter(|l| l.quantity.is_negative());
                for level in below.take(100) {
                    let (item, warehouse): (String, String) = self.conn.query_row(
                        "SELECT i.code || ' ' || i.name, w.name FROM item i, warehouse w
                         WHERE i.id = ?1 AND w.id = ?2",
                        [level.item, level.warehouse],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )?;
                    found.push(format!(
                        "Stoc negativ: {item} în {warehouse}: {}",
                        level.quantity
                    ));
                }
            }
            Err(error @ (Error::Database(_) | Error::Io(_))) => return Err(error),
            Err(error) => found.push(format!("Mișcări de stoc: {error}")),
        }
        for table in self.counters_behind()? {
            found.push(format!(
                "Numărătoarea identificatorilor din {table} a rămas în urmă"
            ));
        }
        for (fault, _) in self.identifier_faults()? {
            found.push(fault);
        }
        if started {
            found.extend(self.asset_balance_faults()?);
        }
        Ok(found)
    }
}
