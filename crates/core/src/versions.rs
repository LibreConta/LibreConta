//! Books made by an earlier version of the program.
//!
//! The tables of version 25 are the fixed start. Every later version is one step that changes
//! them, and new books take the same steps, so renewed books and new ones have exactly the
//! same schema. A step does not change any more once a program with it was given out.

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use rusqlite::{Connection, TransactionBehavior};

use crate::company::{Companies, Company, LEDGER_FILE};
use crate::ledger::{Actor, SCHEMA, SCHEMA_VERSION, log};
use crate::{Error, Result};

/// The oldest books that still open.
pub(crate) const FIRST: i64 = 25;
/// `STEPS[0]` turns books of version 25 into version 26, and so on.
pub(crate) const STEPS: &[&str] = &[
    include_str!("schema/to-26.sql"),
    include_str!("schema/to-27.sql"),
    include_str!("schema/to-28.sql"),
];

/// Makes the tables of a version in an empty database.
pub(crate) fn make_tables(conn: &Connection, version: i64) -> Result<()> {
    for part in SCHEMA {
        conn.execute_batch(part)?;
    }
    for (_, step) in (FIRST..version).zip(STEPS) {
        conn.execute_batch(step)?;
    }
    Ok(())
}

pub(crate) fn version_of(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

/// Whether the program can bring books of this version up to its own.
pub(crate) fn renewable(version: i64) -> bool {
    (FIRST..SCHEMA_VERSION).contains(&version)
}

/// Brings books up to the last step: all of it, or nothing. Says from which version.
pub(crate) fn renew(conn: &mut Connection, steps: &[&str], by: &str) -> Result<Option<i64>> {
    let last = FIRST + i64::try_from(steps.len()).unwrap_or(0);
    // A step may make a table again under its old name, and others refer to it.
    conn.pragma_update(None, "foreign_keys", false)?;
    let renewed = (|| {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Exclusive)?;
        let version = version_of(&tx)?;
        if version == last {
            return Ok(None);
        }
        let Some(taken) = usize::try_from(version - FIRST)
            .ok()
            .filter(|_| version < last)
        else {
            return Err(Error::OtherVersion(version));
        };
        for step in &steps[taken..] {
            tx.execute_batch(step)?;
        }
        if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {
            return Err(Error::Invalid(format!(
                "Datele versiunii {version} nu pot fi trecute la versiunea {last}. Au rămas cum erau"
            )));
        }
        let actor = Actor {
            name: by.to_owned(),
            admin: true,
            confirmed: false,
        };
        log(
            &tx,
            &actor,
            "actualizare date",
            &format!("de la versiunea {version} la {last}"),
        )?;
        tx.pragma_update(None, "user_version", last)?;
        tx.commit()?;
        Ok(Some(version))
    })();
    conn.pragma_update(None, "foreign_keys", true)?;
    renewed
}

/// Two requests at once must not both keep and renew the same books.
static ONE: Mutex<()> = Mutex::new(());

impl Companies {
    /// Keeps an archive of books of an earlier version and brings them up to this one.
    pub(crate) fn renew_books(&self, company: &Company, steps: &[&str]) -> Result<()> {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let books = self.folder.join(&company.code).join(LEDGER_FILE);
        let mut conn = Self::connect_books(&books)?;
        let version = version_of(&conn)?;
        if version == FIRST + i64::try_from(steps.len()).unwrap_or(0) {
            return Ok(());
        }
        let stem = chrono::Local::now()
            .format(&format!(
                "inainte-de-actualizare-versiunea-{version}-%d-%m-%Y"
            ))
            .to_string();
        self.write_archive_of(company, &conn, &stem)?;
        renew(&mut conn, steps, "program")?;
        Ok(())
    }

    fn connect_books(books: &Path) -> Result<Connection> {
        let flags =
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(books, flags)?;
        conn.busy_timeout(std::time::Duration::from_secs(10))?;
        Ok(conn)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::ledger::Ledger;
    use crate::maintenance::schema;
    use crate::md5::md5;

    /// What a later version could bring: a new column, and a new table with a row.
    const LATER: [&str; 2] = [
        "ALTER TABLE account ADD COLUMN remark TEXT NOT NULL DEFAULT '';",
        "CREATE TABLE remark_kind (name TEXT PRIMARY KEY) STRICT;
         INSERT INTO remark_kind VALUES ('nou');
         UPDATE account SET remark = 'nou' WHERE symbol = '5311';",
    ];

    /// The steps of today and those after them.
    fn further(later: &[&'static str]) -> Vec<&'static str> {
        [STEPS, later].concat()
    }

    /// The tables of version 25 went out with the first program. To change them means a step.
    #[test]
    fn the_first_tables_stay_as_they_are() {
        assert_eq!(
            md5(SCHEMA.concat().as_bytes())
                .map(|b| format!("{b:02x}"))
                .concat(),
            "14550a813c82db174d66b3ad2065df0c"
        );
        assert_eq!(SCHEMA_VERSION, FIRST + STEPS.len() as i64);
    }

    fn firm() -> Company {
        Company {
            name: "Firma de proba SRL".to_owned(),
            tax_code: "1235".to_owned(),
            ..Company::default()
        }
    }

    #[test]
    fn older_books_get_the_later_tables_and_an_archive_is_kept() {
        let folder =
            std::env::temp_dir().join(format!("libreconta-versions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let mut companies = Companies::open(&folder).unwrap();
        let actor = Actor {
            name: "ADMIN".to_owned(),
            admin: true,
            confirmed: true,
        };
        let company = companies.create(&actor, &firm()).unwrap();
        let before = companies.archives(&company.code).unwrap().len();
        let steps = further(&LATER);
        companies.renew_books(&company, &steps).unwrap();

        let books = folder.join(&company.code).join(LEDGER_FILE);
        let conn = Connection::open(&books).unwrap();
        assert_eq!(version_of(&conn).unwrap(), SCHEMA_VERSION + 2);
        let fresh = Connection::open_in_memory().unwrap();
        make_tables(&fresh, FIRST).unwrap();
        for step in &steps {
            fresh.execute_batch(step).unwrap();
        }
        assert_eq!(schema(&conn).unwrap(), schema(&fresh).unwrap());
        let remark: String = conn
            .query_row(
                "SELECT remark FROM account WHERE symbol = '5311'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(remark, "nou");
        let archives = companies.archives(&company.code).unwrap();
        assert_eq!(archives.len(), before + 1);
        let stem = format!("inainte-de-actualizare-versiunea-{SCHEMA_VERSION}-");
        assert!(archives[0].name.starts_with(&stem));

        // The books are now of a later version than this program: they do not open, and say so.
        companies.idle.forget(&books);
        let refused = companies.ledger(&company.code).err().unwrap().to_string();
        assert!(refused.contains("mai nouă"), "{refused}");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// Version 26 gives a formula of the statements its column; the old ones have the first.
    #[test]
    fn formulas_of_the_statements_stay_when_they_get_a_column() {
        let mut conn = Connection::open_in_memory().unwrap();
        make_tables(&conn, FIRST).unwrap();
        conn.pragma_update(None, "user_version", FIRST).unwrap();
        conn.execute(
            "INSERT INTO statement_formula VALUES ('micro', 'F10', '008', '5121,d + r009')",
            [],
        )
        .unwrap();
        assert_eq!(renew(&mut conn, STEPS, "program").unwrap(), Some(FIRST));
        let kept: (String, i64, String) = conn
            .query_row(
                "SELECT code, col, formula FROM statement_formula",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(kept, ("008".to_owned(), 0, "5121,d + r009".to_owned()));
    }

    #[test]
    fn a_step_that_fails_leaves_the_books_as_they_were() {
        let mut ledger = Ledger::in_memory().unwrap();
        let before = schema(&ledger.conn).unwrap();
        let wrong = further(&[LATER[0], "ALTER TABLE nothing ADD COLUMN x TEXT;"]);
        assert!(renew(&mut ledger.conn, &wrong, "program").is_err());
        assert_eq!(version_of(&ledger.conn).unwrap(), SCHEMA_VERSION);
        assert_eq!(schema(&ledger.conn).unwrap(), before);
    }
}
