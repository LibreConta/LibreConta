//! Opened company files that wait for the next request. To open one means to read its whole
//! schema again, and a screen asks some twenty times.
//!
//! A file waits only when nothing of its last user is left in it: no restriction, no open
//! transaction, no panic. Its writes are in the main file by then, as when it was closed, so
//! a copy of the folder is whole at any moment without a request.

use std::cell::Cell;
use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rusqlite::Connection;

/// How many of one company, and of all.
const EACH: usize = 6;
const ALL: usize = 24;

#[derive(Default)]
struct Waiting {
    /// Counts how often the files of a company were taken away, as for a restored archive.
    turn: u64,
    files: Vec<Connection>,
}

#[derive(Default)]
pub(crate) struct Idle(Mutex<HashMap<PathBuf, Waiting>>);

impl Idle {
    fn lock(&self) -> MutexGuard<'_, HashMap<PathBuf, Waiting>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn take(&self, books: &Path) -> Option<Connection> {
        self.lock().get_mut(books)?.files.pop()
    }

    /// Before the file of a company is replaced or moved: those that wait are closed, and
    /// those in use do not come back.
    pub(crate) fn forget(&self, books: &Path) {
        let closed = {
            let mut all = self.lock();
            let waiting = all.entry(books.to_owned()).or_default();
            waiting.turn += 1;
            std::mem::take(&mut waiting.files)
        };
        drop(closed);
    }

    fn turn(&self, books: &Path) -> u64 {
        self.lock().get(books).map_or(0, |w| w.turn)
    }

    fn put(&self, books: PathBuf, turn: u64, conn: Connection) {
        let mut all = self.lock();
        let count: usize = all.values().map(|w| w.files.len()).sum();
        let waiting = all.entry(books).or_default();
        if waiting.turn == turn && waiting.files.len() < EACH && count < ALL {
            waiting.files.push(conn);
        }
    }
}

struct Home {
    idle: Arc<Idle>,
    books: PathBuf,
    turn: u64,
}

/// A connection that goes back to wait when it is dropped, if it has a place to.
pub(crate) struct Held {
    conn: Option<Connection>,
    home: Option<Home>,
    /// Something of its user stays in the connection.
    marked: Cell<bool>,
}

impl Held {
    pub(crate) fn alone(conn: Connection) -> Self {
        Held {
            conn: Some(conn),
            home: None,
            marked: Cell::new(false),
        }
    }

    pub(crate) fn belongs_to(&mut self, idle: &Arc<Idle>, books: &Path) {
        self.home = Some(Home {
            idle: idle.clone(),
            books: books.to_owned(),
            turn: idle.turn(books),
        });
    }

    /// The connection is closed after its use.
    pub(crate) fn mark(&self) {
        self.marked.set(true);
    }
}

impl Deref for Held {
    type Target = Connection;

    #[allow(clippy::expect_used)]
    fn deref(&self) -> &Connection {
        self.conn.as_ref().expect("only drop takes the connection")
    }
}

impl DerefMut for Held {
    #[allow(clippy::expect_used)]
    fn deref_mut(&mut self) -> &mut Connection {
        self.conn.as_mut().expect("only drop takes the connection")
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let (Some(conn), Some(home)) = (self.conn.take(), self.home.take()) else {
            return;
        };
        if self.marked.get() || std::thread::panicking() || !conn.is_autocommit() {
            return;
        }
        // What a user was denied stands in the temporary schema.
        let clean = conn.query_row(
            "SELECT NOT EXISTS (SELECT 1 FROM sqlite_temp_schema)",
            [],
            |r| r.get::<_, bool>(0),
        );
        if clean.is_ok_and(|clean| clean) && settled(&conn, &home.books) {
            home.idle.put(home.books, home.turn, conn);
        }
    }
}

/// Brings what was written into the main file, as closing the last connection does. When
/// others still work with the file, the last of them does it.
fn settled(conn: &Connection, books: &Path) -> bool {
    let mut log = books.as_os_str().to_owned();
    log.push("-wal");
    let written = std::fs::metadata(log).is_ok_and(|m| m.len() > 0);
    !written
        || conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .is_ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::company::{Companies, Company};
    use crate::guard::{Restriction, restricted};
    use crate::guard::{through, tried, would_be_kept};
    use crate::ledger::Actor;

    fn admin() -> Actor {
        Actor {
            name: "ADMIN".into(),
            admin: true,
            confirmed: true,
        }
    }

    fn companies(folder: &Path) -> (Companies, String, PathBuf) {
        let mut companies = Companies::open(folder).unwrap();
        let company = Company {
            name: "Exemplu SRL".into(),
            tax_code: "1235".into(),
            ..Company::default()
        };
        let code = companies.create(&admin(), &company).unwrap().code;
        let books = folder.join(&code).join("registre.db");
        (companies, code, books)
    }

    fn waiting(companies: &Companies, books: &Path) -> usize {
        companies
            .idle
            .lock()
            .get(books)
            .map_or(0, |w| w.files.len())
    }

    #[test]
    fn a_clean_file_waits_and_its_writes_are_in_place() {
        let folder = tempfile::tempdir().unwrap();
        let (companies, code, books) = companies(folder.path());
        let mut ledger = companies.ledger(&code).unwrap();
        ledger.note(&admin(), "probă", "scrisă").unwrap();
        drop(ledger);
        assert_eq!(waiting(&companies, &books), 1);
        // The main file alone has everything.
        let copy = folder.path().join("copie.db");
        std::fs::copy(&books, &copy).unwrap();
        let there: i64 = Connection::open(&copy)
            .unwrap()
            .query_row(
                "SELECT count(*) FROM operation_log WHERE detail = 'scrisă'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(there, 1);
        let held: Vec<_> = (0..9).map(|_| companies.ledger(&code).unwrap()).collect();
        assert_eq!(waiting(&companies, &books), 0);
        drop(held);
        assert_eq!(waiting(&companies, &books), EACH);
    }

    #[test]
    fn nothing_of_a_restricted_user_is_left_for_the_next() {
        let folder = tempfile::tempdir().unwrap();
        let (companies, code, books) = companies(folder.path());
        let narrow = Restriction {
            user: "AGENT".into(),
            own_only: true,
            no_price_change: true,
            ..Restriction::default()
        };
        restricted(Some(narrow), || drop(companies.ledger(&code).unwrap()));
        assert_eq!(waiting(&companies, &books), 0);
        // And a file that waited gets the restriction of the one who takes it.
        drop(companies.ledger(&code).unwrap());
        let other = Restriction {
            user: "VANZATOR".into(),
            no_price_change: true,
            ..Restriction::default()
        };
        restricted(Some(other.clone()), || {
            let ledger = companies.ledger(&code).unwrap();
            assert_eq!(*ledger.restriction.borrow(), other);
        });
        let next = companies.ledger(&code).unwrap();
        assert!(next.restriction.borrow().is_empty());
        let denied: i64 = next
            .conn
            .query_row("SELECT count(*) FROM sqlite_temp_schema", [], |r| r.get(0))
            .unwrap();
        assert_eq!(denied, 0);
    }

    #[test]
    fn an_unfinished_write_and_a_replaced_file_do_not_wait() {
        let folder = tempfile::tempdir().unwrap();
        let (mut companies, code, books) = companies(folder.path());
        let ledger = companies.ledger(&code).unwrap();
        ledger.conn.execute_batch("BEGIN").unwrap();
        drop(ledger);
        assert_eq!(waiting(&companies, &books), 0);

        drop(companies.ledger(&code).unwrap());
        let in_use = companies.ledger(&code).unwrap();
        companies.idle.forget(&books);
        drop(in_use);
        assert_eq!(waiting(&companies, &books), 0);

        // A second handle knows the same files.
        drop(companies.ledger(&code).unwrap());
        companies.beside().unwrap().idle.forget(&books);
        assert_eq!(waiting(&companies, &books), 0);

        drop(companies.ledger(&code).unwrap());
        companies.delete(&admin(), &code).unwrap();
        assert_eq!(waiting(&companies, &books), 0);
        assert!(companies.ledger(&code).is_err());
    }

    #[test]
    fn a_trial_runs_every_check_and_keeps_nothing_also_not_in_the_next_connection() {
        let folder = tempfile::tempdir().unwrap();
        let (companies, code, _) = companies(folder.path());
        let account = |symbol: &str| crate::account::Account {
            symbol: symbol.parse().unwrap(),
            name: "Probă".to_owned(),
            ..companies.ledger(&code).unwrap().accounts().unwrap()[0].clone()
        };
        let count = || companies.ledger(&code).unwrap().accounts().unwrap().len();
        let before = count();
        let add = |symbol: &str| {
            let new = account(symbol);
            companies.ledger(&code).unwrap().add_account(&admin(), &new)
        };
        let kept = tried(true, || add("101.77")).unwrap_err();
        assert!(would_be_kept(&kept), "{kept}");
        let wrong = tried(true, || add("9999.1")).unwrap_err();
        assert!(
            !would_be_kept(&wrong),
            "a mistake is still a mistake: {wrong}"
        );
        assert_eq!(count(), before);
        through(Some("cheia magazin".to_owned()), || add("101.77")).unwrap();
        assert_eq!(count(), before + 1, "the connection of the trial is gone");
        let log = companies
            .ledger(&code)
            .unwrap()
            .operations(&crate::users::LogFilter::default(), 5)
            .unwrap();
        assert!(
            log[0].detail.ends_with("[cheia magazin]"),
            "{}",
            log[0].detail
        );
    }
}
