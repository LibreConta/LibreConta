//! What the link with SAGA C must never do, tried with everything that can go wrong on the way:
//! an engine that lies, a full disk, SAGA at work in the same file, and the program cut off
//! between any two steps. The engine here is a small one that knows only typed entries, so
//! these tests need the test databases (`SAGA_DB_DIR`) but no Firebird.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use common::{day, lei, sym, user};
use libreconta_core::company::Companies;
use libreconta_core::ledger::NewEntry;
use libreconta_core::saga::{Firebird, Keep, LinkMode, SagaSync};
use libreconta_core::{Error, Result};
use rusqlite::Connection;

/// The explanation of the entry in the test database that the small engine copies.
const TEXT: &str = "ALTE CHELT. CU SERVICIILE EXECUTATE DE TERTI";
const PAGE: usize = 4096;

fn u16_at(bytes: &[u8], at: usize) -> usize {
    usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}

fn put_u16(bytes: &mut [u8], at: usize, value: usize) {
    bytes[at..at + 2].copy_from_slice(&u16::try_from(value).unwrap().to_le_bytes());
}

fn find(bytes: &[u8], part: &[u8]) -> Option<usize> {
    bytes.windows(part.len()).position(|w| w == part)
}

/// A typed entry of 628 = 401, as a record of `REGISTRU`.
#[derive(Clone, Copy)]
struct Typed<'a> {
    number: u16,
    bani: u16,
    date: &'a str,
    /// Two letters.
    document: &'a str,
}

/// The pages of `REGISTRU` in the database file.
struct Journal {
    file: PathBuf,
    all: Vec<u8>,
    pages: Vec<usize>,
}

impl Journal {
    fn open(file: &Path) -> Journal {
        let all = fs::read(file).unwrap();
        // The amount 50.00, then the explanation with its length.
        let mut known = b"\x02\x88\x13\xca\x00\x2e\xfa\x00".to_vec();
        known.extend(TEXT.as_bytes());
        let at = find(&all, &known).expect("the typed entry of the test database") / PAGE * PAGE;
        let table = |page: usize| (all[page], u16_at(&all, page + 20));
        let pages = (0..all.len() / PAGE).map(|n| n * PAGE);
        let pages = pages.filter(|page| table(*page) == table(at)).collect();
        Journal {
            file: file.to_owned(),
            pages,
            all,
        }
    }

    /// The place in the list of a page, the place in the file and the length of each record.
    fn slots(&self, page: usize) -> Vec<(usize, usize, usize)> {
        (0..u16_at(&self.all, page + 22))
            .map(|n| page + 24 + 4 * n)
            .map(|slot| {
                (
                    slot,
                    page + u16_at(&self.all, slot),
                    u16_at(&self.all, slot + 2),
                )
            })
            .filter(|s| s.2 > 0)
            .collect()
    }

    /// The typed entries: their place in the list of their page, their row number, their content.
    fn typed(&self) -> Vec<(usize, u8, Vec<u8>)> {
        let mut found = Vec::new();
        for (slot, at, length) in self.pages.iter().flat_map(|page| self.slots(*page)) {
            let record = self.all[at..at + length].to_vec();
            if let Some(text) = find(&record, TEXT.as_bytes()) {
                // After the text: spaces, then the day and the row number.
                let after = text + TEXT.len() + 4;
                assert_eq!(record[after], 5);
                found.push((slot, record[after + 5], record));
            }
        }
        found
    }

    fn add(&mut self, entry: Typed) {
        let typed = self.typed();
        let row = typed.iter().map(|t| t.1).max().unwrap().max(199) + 1;
        let january = typed.iter().find(|t| find(&t.2, b"\x12\x00T1").is_some());
        let mut record = january.unwrap().2.clone();
        let days = (day(entry.date) - day("1858-11-17")).num_days();
        let after = find(&record, TEXT.as_bytes()).unwrap() + TEXT.len() + 5;
        record[after..after + 2].copy_from_slice(&u16::try_from(days).unwrap().to_le_bytes());
        record[after + 4] = row;
        let name = find(&record, b"\x12\x00T1").unwrap() + 2;
        record[name..name + 2].copy_from_slice(entry.document.as_bytes());
        let amount = find(&record, b"\x02\x88\x13\xca").unwrap() + 1;
        record[amount..amount + 2].copy_from_slice(&entry.bani.to_le_bytes());
        // The number has one byte and seven zeros there; it gets two and six.
        let number = find(&record, b"\x01\x0b\xf9\x00").unwrap();
        let [low, high] = entry.number.to_le_bytes();
        record.splice(number..number + 4, [2, low, high, 0xfa, 0]);

        // The page with the most room between its list and its lowest record.
        let room = |page: &usize| {
            let lowest = self.slots(*page).iter().map(|s| s.1).min().unwrap_or(*page);
            (lowest - page).saturating_sub(24 + 4 * u16_at(&self.all, page + 22))
        };
        let page = *self.pages.iter().max_by_key(|page| room(page)).unwrap();
        assert!(room(&page) >= record.len() + 8, "the pages are full");
        let count = u16_at(&self.all, page + 22);
        let at = (24 + 4 * count + room(&page) - record.len()) / 4 * 4;
        self.all[page + at..page + at + record.len()].copy_from_slice(&record);
        put_u16(&mut self.all, page + 24 + 4 * count, at);
        put_u16(&mut self.all, page + 26 + 4 * count, record.len());
        put_u16(&mut self.all, page + 22, count + 1);
    }

    fn remove(&mut self, row: u8) {
        let typed = self.typed();
        let slot = typed
            .iter()
            .find(|t| t.1 == row)
            .expect("the row to delete")
            .0;
        self.all[slot..slot + 4].fill(0);
    }

    fn save(&self) {
        fs::write(&self.file, &self.all).unwrap();
    }
}

/// Somebody types an entry in SAGA.
fn typed_in_saga(file: &Path, number: u16, bani: u16, document: &str) {
    let mut journal = Journal::open(file);
    journal.add(Typed {
        number,
        bani,
        date: "2026-03-21",
        document,
    });
    journal.save();
}

/// The name of the account 1012 in the test database, and another one as long.
const CAPITAL: [&str; 2] = ["CAPITAL SUBSCRIS VARSAT", "CAPITAL SUBSCRIS LA ZI "];

/// The record of the account 1012 up to its name, which is one of the two above. The older
/// versions of the record stand behind it on the page.
fn capital(all: &mut [u8]) -> &mut [u8] {
    let conturi = |page: usize| all[page] == 5 && u16_at(all, page + 20) == 158;
    let pages: Vec<usize> = (0..all.len())
        .step_by(PAGE)
        .filter(|p| conturi(*p))
        .collect();
    let at = pages.iter().find_map(|page| {
        let names = CAPITAL.map(|name| find(&all[*page..page + PAGE], name.as_bytes()));
        names.into_iter().flatten().min().map(|at| page + at)
    });
    let at = at.expect("the account 1012");
    &mut all[at - 80..at + CAPITAL[0].len()]
}

type Meanwhile = Box<dyn Fn(&Path) + Send + Sync>;

/// The small engine, and what is wrong with it.
struct Small {
    /// Said instead of the good answer.
    answer: Option<&'static str>,
    fails: bool,
    /// It says that all is well and has done nothing.
    idle: bool,
    /// Added to each amount.
    more: u16,
    /// What happens while it works, with the copy that it works on.
    meanwhile: Option<Meanwhile>,
    asked: Mutex<Vec<PathBuf>>,
}

fn good() -> Small {
    Small {
        answer: None,
        fails: false,
        idle: false,
        more: 0,
        meanwhile: None,
        asked: Mutex::default(),
    }
}

impl Firebird for Small {
    fn run(&self, database: &Path, script: &[u8]) -> Result<String> {
        self.asked.lock().unwrap().push(database.to_owned());
        let script = String::from_utf8(script.to_vec()).unwrap();
        if script.contains("GEN_ID(") {
            return Ok("NR=0.\n".into());
        }
        if !self.idle {
            let mut journal = Journal::open(database);
            let renamed = format!("UPDATE CONTURI SET DENUMIRE = '{}'", CAPITAL[1].trim());
            for command in script.lines() {
                if let Some(rest) = command.strip_prefix("INSERT INTO REGISTRU (") {
                    let (names, values) = rest.split_once(") VALUES (").unwrap();
                    let values = values.strip_suffix(");").unwrap();
                    let row: HashMap<&str, &str> =
                        names.split(", ").zip(values.split(", ")).collect();
                    assert_eq!((row["CONT_D"], row["CONT_C"]), ("'628'", "'401'"));
                    let bani: u16 = row["SUMA"].replace('.', "").parse().unwrap();
                    journal.add(Typed {
                        number: row["ID_NOTA"].parse().unwrap(),
                        bani: bani + self.more,
                        date: row["DATA"].trim_start_matches("DATE ").trim_matches('\''),
                        document: row["NDP"].trim_matches('\''),
                    });
                } else if let Some(rest) = command.strip_prefix("DELETE FROM REGISTRU WHERE PK = ")
                {
                    journal.remove(rest.trim_end_matches(';').parse().unwrap());
                } else if command.starts_with(&renamed) {
                    let record = capital(&mut journal.all);
                    let at = record.len() - CAPITAL[1].len();
                    record[at..].copy_from_slice(CAPITAL[1].as_bytes());
                } else {
                    let known = ["SET ", "COMMIT;", "SELECT 'GA'"];
                    assert!(known.iter().any(|k| command.starts_with(k)), "{command}");
                }
            }
            journal.save();
        }
        if let Some(meanwhile) = &self.meanwhile {
            meanwhile(database);
        }
        if self.fails {
            return Err(Error::Refused("motorul nu pornește"));
        }
        Ok(self.answer.unwrap_or("STARE\nGATA\n").to_owned())
    }
}

/// An engine that must not be asked.
struct Never;

impl Firebird for Never {
    fn run(&self, database: &Path, _: &[u8]) -> Result<String> {
        panic!("asked to write in {}", database.display());
    }
}

struct Both {
    folder: tempfile::TempDir,
    companies: Option<Companies>,
    code: String,
    file: PathBuf,
}

fn database() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("SAGA_DB_DIR")?).join("tools-1/0001.fdb"))
}

/// The files that a cut can leave in any mix.
struct Pieces {
    books: Vec<u8>,
    state: Vec<u8>,
    saga: Vec<u8>,
    mark: Option<Vec<u8>>,
}

/// What a synchronization puts beside before it changes anything.
const BESIDE: [&str; 2] = ["punte-nou.db", "punte-rezerva.db"];

impl Both {
    fn linked(database: &Path, mode: LinkMode) -> Both {
        let folder = tempfile::tempdir().unwrap();
        let saga = folder.path().join("saga").join("0001");
        fs::create_dir_all(&saga).unwrap();
        let file = saga.join("cont_baza.fdb");
        fs::copy(database, &file).unwrap();
        let mut companies = Companies::open(&folder.path().join("date")).unwrap();
        let mut found = companies.saga_companies(&file).unwrap().remove(0);
        found.name = "Exemplu SRL".into();
        let code = companies
            .take_from_saga(&user(), &found, None)
            .unwrap()
            .code;
        let mut both = Both {
            folder,
            companies: Some(companies),
            code,
            file,
        };
        let done = both.link(mode, &Never).unwrap();
        assert!(done.done, "{done:?}");
        both
    }

    fn link(&mut self, mode: LinkMode, engine: &dyn Firebird) -> Result<SagaSync> {
        let file = self.file.clone();
        let companies = self.companies.as_mut().unwrap();
        companies.link_to_saga(&user(), &self.code, mode, Some(&file), Some(engine))
    }

    fn sync(&mut self, engine: &dyn Firebird) -> Result<SagaSync> {
        let companies = self.companies.as_mut().unwrap();
        companies.sync_with_saga(&user(), &self.code, Some(engine), &HashMap::new(), false)
    }

    fn mode(&self) -> LinkMode {
        self.companies
            .as_ref()
            .unwrap()
            .saga_link(&self.code)
            .unwrap()
            .unwrap()
            .mode
    }

    fn own(&self, name: &str) -> PathBuf {
        self.folder.path().join("date").join(&self.code).join(name)
    }

    fn waiting(&self) -> PathBuf {
        self.file.with_file_name("cont_baza.fdb.nou")
    }

    fn today(&self) -> PathBuf {
        let day = chrono::Local::now().format("%Y-%m-%d");
        self.own("punte").join(format!("cont_baza-{day}.fdb"))
    }

    fn post(&self, document: &str, amount: &str) -> i64 {
        let mut ledger = self.companies.as_ref().unwrap().ledger(&self.code).unwrap();
        ledger.post(&user(), &entry(document, amount)).unwrap()
    }

    /// The program ends, and its files are as they stand then.
    fn pieces(&mut self) -> Pieces {
        self.companies = None;
        assert!(!self.own("registre.db-wal").exists());
        let pieces = Pieces {
            books: fs::read(self.own("registre.db")).unwrap(),
            state: fs::read(self.own("punte.db")).unwrap(),
            saga: fs::read(&self.file).unwrap(),
            mark: fs::read(self.file.with_file_name("cont_baza.fdb.libreconta")).ok(),
        };
        self.start();
        pieces
    }

    fn archive(&self) -> PathBuf {
        let companies = self.companies.as_ref().unwrap();
        let made = companies.backup(&self.code, None).unwrap();
        companies.archive_path(&self.code, &made.name).unwrap()
    }

    fn restore(&self, archive: &Path) {
        self.companies
            .as_ref()
            .unwrap()
            .restore(&user(), &self.code, archive)
            .unwrap();
    }

    fn start(&mut self) {
        self.companies = Some(Companies::open(&self.folder.path().join("date")).unwrap());
    }

    /// Every file of SAGA with what is in it and when it was written.
    fn saga_folder(&self) -> BTreeMap<PathBuf, (Vec<u8>, std::time::SystemTime)> {
        fs::read_dir(self.file.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().path())
            .map(|p| {
                (
                    p.clone(),
                    (
                        fs::read(&p).unwrap(),
                        fs::metadata(&p).unwrap().modified().unwrap(),
                    ),
                )
            })
            .collect()
    }

    /// The books here, and those that a new takeover of the database of SAGA gives.
    fn sides(&self) -> [Books; 2] {
        let folder = self.folder.path().join(format!("alt-{:?}", Instant::now()));
        let mut companies = Companies::open(&folder).unwrap();
        let mut found = companies.saga_companies(&self.file).unwrap().remove(0);
        found.name = "Exemplu SRL".into();
        let code = companies
            .take_from_saga(&user(), &found, None)
            .unwrap()
            .code;
        drop(companies);
        let there = Books::read(&folder.join(code).join("registre.db"));
        fs::remove_dir_all(&folder).unwrap();
        [Books::read(&self.own("registre.db")), there]
    }

    /// Nothing waits any more, each of these documents stands once on each side, and the two
    /// sides have the same balances.
    fn assert_settled(&mut self, documents: &[(&str, i64)]) {
        assert!(!self.own("punte-nou.db").exists(), "the state still waits");
        assert!(
            !self.waiting().exists(),
            "a copy still waits beside the database"
        );
        let [here, there] = self.sides();
        for (document, bani) in documents {
            assert_eq!(
                here.documents.get(*document),
                Some(&vec![*bani]),
                "here: {document}"
            );
            assert_eq!(
                there.documents.get(*document),
                Some(&vec![*bani]),
                "in SAGA: {document}"
            );
        }
        assert_eq!(here.balances, there.balances);
        let again = self.sync(&Never).unwrap();
        assert!(
            again.done && again.to_saga_count + again.from_saga_count == 0,
            "{again:?}"
        );
    }
}

fn entry(document: &str, amount: &str) -> NewEntry {
    NewEntry {
        date: day("2026-03-20"),
        document: document.into(),
        debit: sym("628"),
        credit: sym("401"),
        amount: lei(amount),
        explanation: TEXT.into(),
        kind: String::new(),
    }
}

/// Read from the file itself, not through the program.
#[derive(Debug, PartialEq, Eq)]
struct Books {
    /// The opening and the balance of each account, in bani.
    balances: BTreeMap<String, (i64, i64)>,
    documents: BTreeMap<String, Vec<i64>>,
}

impl Books {
    fn read(file: &Path) -> Books {
        let conn = Connection::open(file).unwrap();
        let mut books = Books {
            balances: BTreeMap::new(),
            documents: BTreeMap::new(),
        };
        let mut read = conn
            .prepare(
                "SELECT account, sum(start), sum(moved) FROM (
                     SELECT account, debit_prior - credit_prior AS start, 0 AS moved FROM opening
                     UNION ALL SELECT debit, 0, amount FROM entry
                     UNION ALL SELECT credit, 0, -amount FROM entry) GROUP BY account",
            )
            .unwrap();
        let mut rows = read.query([]).unwrap();
        while let Some(r) = rows.next().unwrap() {
            let (start, moved): (i64, i64) = (r.get(1).unwrap(), r.get(2).unwrap());
            if (start, moved) != (0, 0) {
                books
                    .balances
                    .insert(r.get(0).unwrap(), (start, start + moved));
            }
        }
        let mut read = conn
            .prepare("SELECT document, amount FROM entry WHERE debit = '628' AND credit = '401'")
            .unwrap();
        let mut rows = read.query([]).unwrap();
        while let Some(r) = rows.next().unwrap() {
            books
                .documents
                .entry(r.get(0).unwrap())
                .or_default()
                .push(r.get(1).unwrap());
        }
        books
    }
}

/// Runs a synchronization that stands still after its new state is written and before the
/// books are replaced. `meanwhile` happens there.
fn stopped_before_the_books(
    both: &mut Both,
    engine: &Small,
    meanwhile: impl FnOnce(),
) -> Result<SagaSync> {
    let (books, next) = (both.own("registre.db"), both.own("punte-nou.db"));
    let holder = Connection::open(books).unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    std::thread::scope(|scope| {
        let running = scope.spawn(|| both.sync(engine));
        let started = Instant::now();
        let written = || {
            let conn =
                Connection::open_with_flags(&next, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .ok()?;
            conn.query_row("SELECT count(*) FROM theirs", [], |r| r.get::<_, i64>(0))
                .ok()
        };
        while written().unwrap_or(0) == 0 {
            assert!(!running.is_finished() && started.elapsed() < Duration::from_secs(120));
            std::thread::sleep(Duration::from_millis(5));
        }
        meanwhile();
        holder.execute_batch("ROLLBACK").unwrap();
        running.join().unwrap()
    })
}

fn set_folder_writable(folder: &Path, on: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if on { 0o755 } else { 0o555 };
    fs::set_permissions(folder, fs::Permissions::from_mode(mode)).unwrap();
}

/// Where the program is cut off.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Cut {
    /// While the copy is put beside the database.
    HalfCopy,
    /// Before the new state is written.
    Copy,
    /// Before the books are replaced.
    State,
    /// Before the mark of the write is left beside the database.
    Books,
    /// Before the copy takes the place of the database.
    Mark,
    /// Before the new state takes the place of the old one.
    Database,
    /// Before the rest is cleared away.
    Rest,
}

/// The files of one synchronization: before it, what it had put beside when it was about to
/// change the books, and after it.
struct Course {
    before: Pieces,
    beside: [Vec<u8>; 2],
    copy: Vec<u8>,
    after: Pieces,
}

impl Both {
    fn course(&mut self) -> Course {
        let before = self.pieces();
        let paths = BESIDE.map(|name| self.own(name));
        let waiting = self.waiting();
        let mut seen = None;
        let done = stopped_before_the_books(self, &good(), || {
            let read = |path: &PathBuf| fs::read(path).unwrap_or_default();
            seen = Some((paths.each_ref().map(read), read(&waiting)));
        });
        assert!(done.unwrap().done);
        let (beside, copy) = seen.unwrap();
        Course {
            before,
            beside,
            copy,
            after: self.pieces(),
        }
    }

    /// Puts the files as a cut leaves them.
    fn cut(&mut self, at: Cut, course: &Course) {
        self.companies = None;
        for name in [
            "punte-nou.db",
            "punte-rezerva.db",
            "registre.db-wal",
            "registre.db-shm",
        ] {
            let _ = fs::remove_file(self.own(name));
        }
        let _ = fs::remove_file(self.waiting());
        let from = |after: bool| if after { &course.after } else { &course.before };
        // The mark of a write is left beside the database just before it is replaced.
        let mark = self.file.with_file_name("cont_baza.fdb.libreconta");
        match &from(matches!(at, Cut::Mark | Cut::Database | Cut::Rest)).mark {
            Some(content) => fs::write(mark, content).unwrap(),
            None => {
                let _ = fs::remove_file(mark);
            }
        }
        let changed = !matches!(at, Cut::HalfCopy | Cut::Copy | Cut::State);
        fs::write(self.own("registre.db"), &from(changed).books).unwrap();
        fs::write(self.own("punte.db"), &from(at == Cut::Rest).state).unwrap();
        fs::write(
            &self.file,
            &from(matches!(at, Cut::Database | Cut::Rest)).saga,
        )
        .unwrap();
        // A file that was not there is empty here.
        let put = |path: PathBuf, content: &[u8]| {
            if !content.is_empty() {
                fs::write(path, content).unwrap();
            }
        };
        match at {
            Cut::HalfCopy => put(self.waiting(), &course.copy[..course.copy.len() / 2]),
            Cut::Database | Cut::Rest => {}
            _ => put(self.waiting(), &course.copy),
        }
        if matches!(at, Cut::State | Cut::Books | Cut::Mark | Cut::Database) {
            put(self.own(BESIDE[0]), &course.beside[0]);
        }
        put(self.own(BESIDE[1]), &course.beside[1]);
        self.start();
    }
}

/// The three ways of a link.
mod three_ways {
    use super::*;

    #[test]
    fn only_the_link_that_writes_changes_a_file_of_saga() {
        let Some(database) = database() else { return };
        let mut both = Both::linked(&database, LinkMode::Read);
        both.post("N1", "123.45");
        typed_in_saga(&both.file, 900, 7770, "S1");
        let before = both.saga_folder();
        let done = both.sync(&Never).unwrap();
        assert!(
            done.done && done.from_saga_count == 1 && done.to_saga_count == 0,
            "{done:?}"
        );
        let [here, _] = both.sides();
        assert_eq!(here.documents["S1"], [7770], "reading brings what SAGA has");
        assert_eq!(
            here.documents["N1"],
            [12345],
            "and leaves what is worked here"
        );
        assert!(both.saga_folder() == before);

        let companies = both.companies.as_mut().unwrap();
        companies
            .link_to_saga(&user(), &both.code, LinkMode::Off, None, None)
            .unwrap();
        assert_eq!(both.mode(), LinkMode::Off);
        both.sync(&Never).unwrap_err();
        assert!(both.saga_folder() == before);

        // Also the third way writes nothing when it begins, and nothing for a look.
        let begun = both.link(LinkMode::Write, &Never).unwrap();
        assert!(!begun.done && both.saga_folder() == before, "{begun:?}");
        let code = both.code.clone();
        let companies = both.companies.as_mut().unwrap();
        let look = companies
            .sync_with_saga(&user(), &code, Some(&Never), &HashMap::new(), true)
            .unwrap();
        assert!(!look.done && look.to_saga_count == 1, "{look:?}");
        assert!(both.saga_folder() == before);
        let done = both.sync(&good()).unwrap();
        assert!(done.done && both.saga_folder() != before);
        both.assert_settled(&[("N1", 12345), ("S1", 7770)]);
    }

    #[test]
    fn a_write_that_waits_is_not_finished_once_the_link_may_not_write() {
        let Some(database) = database() else { return };
        let mut changed = Vec::new();
        for mode in [LinkMode::Off, LinkMode::Read] {
            let mut both = Both::linked(&database, LinkMode::Write);
            let folder = both.file.parent().unwrap().to_owned();
            both.post("N1", "123.45");
            let before = fs::read(&both.file).unwrap();
            // SAGA holds the file, so the write waits.
            stopped_before_the_books(&mut both, &good(), || set_folder_writable(&folder, false))
                .unwrap_err();
            set_folder_writable(&folder, true);
            assert!(fs::read(&both.file).unwrap() == before);
            let _ = both.link(mode, &Never);
            let _ = both.sync(&Never);
            if fs::read(&both.file).unwrap() != before {
                changed.push(mode);
            }
        }
        assert!(
            changed.is_empty(),
            "the database of SAGA was changed by a link that is {changed:?}"
        );
    }
}

/// A write is a whole file, also when it is cut off.
mod whole_file {
    use super::*;

    #[test]
    fn the_database_of_before_is_kept_once_a_day_and_first() {
        let Some(database) = database() else { return };
        let mut both = Both::linked(&database, LinkMode::Write);
        both.post("N1", "123.45");
        let before = fs::read(&both.file).unwrap();
        // No archive, no write.
        fs::write(both.own("punte"), "").unwrap();
        both.sync(&good()).unwrap_err();
        assert!(fs::read(&both.file).unwrap() == before);
        fs::remove_file(both.own("punte")).unwrap();
        fs::create_dir(both.own("punte")).unwrap();
        // The disk is full.
        std::os::unix::fs::symlink("/dev/full", both.own("punte/lucru.fdb")).unwrap();
        both.sync(&good()).unwrap_err();
        assert!(fs::read(&both.file).unwrap() == before);
        assert!(!both.today().exists() && !both.waiting().exists());
        fs::remove_file(both.own("punte/lucru.fdb")).unwrap();

        assert!(both.sync(&good()).unwrap().done);
        assert!(fs::read(both.today()).unwrap() == before);
        assert!(fs::read(&both.file).unwrap() != before);
        both.post("N2", "10");
        assert!(both.sync(&good()).unwrap().done);
        assert!(
            fs::read(both.today()).unwrap() == before,
            "the first of the day stays"
        );
        both.assert_settled(&[("N1", 12345), ("N2", 1000)]);
    }

    #[test]
    fn the_archive_of_the_day_stays_also_when_the_clock_went_back() {
        let Some(database) = database() else { return };
        let mut both = Both::linked(&database, LinkMode::Write);
        // Two weeks of work before the battery of the clock died.
        fs::create_dir(both.own("punte")).unwrap();
        for day in 1..=14 {
            fs::write(
                both.own("punte")
                    .join(format!("cont_baza-2099-01-{day:02}.fdb")),
                "",
            )
            .unwrap();
        }
        both.post("N1", "123.45");
        let before = fs::read(&both.file).unwrap();
        assert!(both.sync(&good()).unwrap().done);
        assert!(
            fs::read(both.today()).is_ok_and(|kept| kept == before),
            "the database was replaced and the one of before is not in the archive"
        );
    }

    #[test]
    fn a_full_disk_beside_the_database_changes_nothing() {
        let Some(database) = database() else { return };
        let mut both = Both::linked(&database, LinkMode::Write);
        both.post("N1", "123.45");
        let before = both.pieces();
        let waiting = both.waiting();
        let full = Small {
            // Each synchronization clears that place when it begins, so the disk fills up later.
            meanwhile: Some(Box::new(move |_| {
                std::os::unix::fs::symlink("/dev/full", &waiting).unwrap();
            })),
            ..good()
        };
        both.sync(&full).unwrap_err();
        let after = both.pieces();
        assert!(
            after.saga == before.saga && after.books == before.books && after.state == before.state
        );
        // The program clears only files of its own there.
        fs::remove_file(both.waiting()).unwrap();
        assert!(both.sync(&good()).unwrap().done);
        both.assert_settled(&[("N1", 12345)]);
    }

    #[test]
    fn a_cut_between_any_two_steps_ends_right_at_the_next_synchronization() {
        let Some(database) = database() else { return };
        // With work only here, and with work on both sides, which replaces the books as a whole.
        for from_saga in [false, true] {
            let mut both = Both::linked(&database, LinkMode::Write);
            both.post("N1", "123.45");
            let mut documents = vec![("N1", 12345)];
            if from_saga {
                typed_in_saga(&both.file, 900, 7770, "S1");
                documents.push(("S1", 7770));
            }
            let course = both.course();
            assert!(
                course.before.saga != course.after.saga
                    && course.before.books != course.after.books
                    && course.before.state != course.after.state
            );
            both.assert_settled(&documents);
            for at in [
                Cut::HalfCopy,
                Cut::Copy,
                Cut::State,
                Cut::Books,
                Cut::Mark,
                Cut::Database,
                Cut::Rest,
            ] {
                both.cut(at, &course);
                let done = both.sync(&good()).unwrap_or_else(|e| panic!("{at:?}: {e}"));
                assert!(done.done, "{at:?}: {done:?}");
                both.assert_settled(&documents);
                // What stood ready is taken as it is, not written a second time.
                if !matches!(at, Cut::HalfCopy | Cut::Copy | Cut::State) {
                    assert!(fs::read(&both.file).unwrap() == course.after.saga, "{at:?}");
                }
            }
        }
    }

    #[test]
    fn an_archive_that_comes_back_does_not_send_its_records_again() {
        let Some(database) = database() else { return };
        let mut both = Both::linked(&database, LinkMode::Write);
        both.post("N1", "123.45");
        let archive = both.archive();
        assert!(both.sync(&good()).unwrap().done);
        let before = both.saga_folder();
        both.restore(&archive);
        let error = both.sync(&Never).unwrap_err().to_string();
        assert!(error.contains("au fost înlocuite"), "{error}");
        assert!(both.saga_folder() == before);
        // As the program says: the database is chosen again, and the link starts from it.
        assert!(both.link(LinkMode::Write, &Never).unwrap().done);
        both.assert_settled(&[("N1", 12345)]);
    }

    #[test]
    fn a_lost_mark_of_the_last_write_is_told_and_a_new_link_goes_on() {
        let Some(database) = database() else { return };
        let mark = |both: &Both| both.file.with_file_name("cont_baza.fdb.libreconta");
        let mut wrong = Vec::new();
        for left in [None, Some(""), Some("altceva")] {
            let mut both = Both::linked(&database, LinkMode::Write);
            both.post("N1", "123.45");
            assert!(both.sync(&good()).unwrap().done);
            match left {
                Some(content) => fs::write(mark(&both), content).unwrap(),
                None => fs::remove_file(mark(&both)).unwrap(),
            }
            both.post("N2", "10");
            let before = fs::read(&both.file).unwrap();
            let error = both.sync(&Never).unwrap_err().to_string();
            assert!(error.contains("Alegeți din nou"), "{left:?}: {error}");
            assert!(fs::read(&both.file).unwrap() == before);
            match both.link(LinkMode::Write, &Never) {
                Ok(done) if done.done => both.assert_settled(&[("N1", 12345)]),
                other => wrong.push(format!("the mark is {left:?}: {other:?}")),
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn books_from_before_a_finished_write_do_not_send_it_again() {
        let Some(database) = database() else { return };
        let mut both = Both::linked(&database, LinkMode::Write);
        both.post("N1", "123.45");
        let archive = both.archive();
        let course = both.course();
        let mut wrong = Vec::new();
        let mut count = |what: &str, both: &mut Both| {
            let done = both.sync(&good()).is_ok_and(|d| d.done);
            let [here, there] = both.sides();
            let times = (here.documents["N1"].len(), there.documents["N1"].len());
            if times != (1, 1) {
                wrong.push(format!(
                    "{what}: {times:?} times here and in SAGA, done: {done}"
                ));
            }
        };
        // Cut off just after the database was replaced, and then the archive of before comes back.
        both.cut(Cut::Database, &course);
        both.restore(&archive);
        count("the archive of before, after a cut", &mut both);
        // The same, and the database was not replaced yet.
        both.cut(Cut::Mark, &course);
        both.restore(&archive);
        count(
            "the archive of before, after a cut before the database",
            &mut both,
        );
        // The whole data folder comes back from a copy of before.
        both.cut(Cut::Database, &course);
        both.companies = None;
        for name in BESIDE {
            let _ = fs::remove_file(both.own(name));
        }
        fs::write(both.own("registre.db"), &course.before.books).unwrap();
        both.start();
        count("the data folder of before", &mut both);
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn what_is_worked_here_during_the_synchronization_is_not_lost() {
        let Some(database) = database() else { return };
        for from_saga in [false, true] {
            let mut both = Both::linked(&database, LinkMode::Write);
            both.post("N1", "123.45");
            let mut documents = vec![("N1", 12345), ("N2", 1000)];
            if from_saga {
                typed_in_saga(&both.file, 900, 7770, "S1");
                documents.push(("S1", 7770));
            }
            let (folder, code) = (both.folder.path().join("date"), both.code.clone());
            let engine = Small {
                meanwhile: Some(Box::new(move |_| {
                    let mut ledger = Companies::open(&folder).unwrap().ledger(&code).unwrap();
                    ledger.post(&user(), &entry("N2", "10")).unwrap();
                })),
                ..good()
            };
            let before = fs::read(&both.file).unwrap();
            let first = both.sync(&engine);
            assert!(
                first.is_ok() || fs::read(&both.file).unwrap() == before,
                "{first:?}"
            );
            assert!(both.sync(&good()).unwrap().done);
            both.assert_settled(&documents);
        }
    }

    #[test]
    fn a_state_that_was_cut_in_the_middle_of_its_writing_does_not_end_the_link() {
        let Some(database) = database() else { return };
        let mut both = Both::linked(&database, LinkMode::Write);
        both.post("N1", "123.45");
        let course = both.course();
        // The file is made first, then its tables, then its rows.
        let tables = both.folder.path().join("tabele.db");
        fs::write(&tables, &course.after.state).unwrap();
        let conn = Connection::open(&tables).unwrap();
        for table in ["info", "number", "own", "theirs", "area", "setting"] {
            conn.execute(&format!("DELETE FROM {table}"), []).unwrap();
        }
        drop(conn);
        let mut wrong = Vec::new();
        for (what, half) in [
            ("an empty file", Vec::new()),
            ("tables without rows", fs::read(&tables).unwrap()),
        ] {
            both.cut(Cut::Copy, &course);
            fs::write(both.own("punte-nou.db"), &half).unwrap();
            for _ in 0..2 {
                if let Err(error) = both.sync(&good()) {
                    wrong.push(format!("the new state is {what}: {error}"));
                }
            }
            both.cut(Cut::Copy, &course);
            fs::remove_file(both.waiting()).unwrap();
            fs::write(both.own("punte.db"), &half).unwrap();
            if let Err(error) = both.link(LinkMode::Write, &good()) {
                wrong.push(format!("the state is {what}, and a new link: {error}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn a_copy_that_was_damaged_while_it_waited_does_not_replace_the_database() {
        let Some(database) = database() else { return };
        let mut both = Both::linked(&database, LinkMode::Write);
        both.post("N1", "123.45");
        let course = both.course();
        both.cut(Cut::Books, &course);
        // After a power cut a file can have its length and not its content.
        let mut hollow = course.after.saga.clone();
        hollow[PAGE..].fill(0);
        fs::write(both.waiting(), &hollow).unwrap();
        let _ = both.sync(&good());
        let now = fs::read(&both.file).unwrap();
        assert!(
            now != hollow,
            "the database of SAGA was replaced by a damaged copy"
        );
    }
}

/// When nothing is written.
mod refuses {
    use super::*;

    #[test]
    fn a_file_that_saga_holds_waits_and_is_written_at_the_next_synchronization() {
        let Some(database) = database() else { return };
        for from_saga in [false, true] {
            let mut both = Both::linked(&database, LinkMode::Write);
            let folder = both.file.parent().unwrap().to_owned();
            both.post("N1", "123.45");
            let mut documents = vec![("N1", 12345)];
            if from_saga {
                typed_in_saga(&both.file, 900, 7770, "S1");
                documents.push(("S1", 7770));
            }
            let before = fs::read(&both.file).unwrap();
            let held = stopped_before_the_books(&mut both, &good(), || {
                set_folder_writable(&folder, false)
            });
            let error = held.unwrap_err().to_string();
            assert!(error.contains("Închideți programul SAGA C"), "{error}");
            assert!(fs::read(&both.file).unwrap() == before);
            // Still held: nothing changes, nothing is lost.
            both.sync(&Never).unwrap_err();
            assert!(fs::read(&both.file).unwrap() == before);
            set_folder_writable(&folder, true);
            assert!(both.sync(&Never).unwrap().done);
            both.assert_settled(&documents);
        }
    }

    #[test]
    fn a_database_that_is_marked_as_read_only_is_named_and_goes_over_after_that() {
        let Some(database) = database() else { return };
        let mut both = Both::linked(&database, LinkMode::Write);
        both.post("N1", "123.45");
        let before = fs::read(&both.file).unwrap();
        let mut rights = fs::metadata(&both.file).unwrap().permissions();
        rights.set_readonly(true);
        fs::set_permissions(&both.file, rights).unwrap();
        let refused = both.sync(&good()).unwrap_err().to_string();
        assert!(refused.contains("numai pentru citire"), "{refused}");
        assert_eq!(fs::read(&both.file).unwrap(), before);
        assert!(!both.waiting().exists());
        let mut rights = fs::metadata(&both.file).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        rights.set_readonly(false);
        fs::set_permissions(&both.file, rights).unwrap();
        assert!(both.sync(&good()).unwrap().done);
        assert!(!fs::metadata(&both.file).unwrap().permissions().readonly());
        both.assert_settled(&[("N1", 12345)]);
    }

    #[test]
    fn what_saga_writes_during_the_synchronization_stays() {
        let Some(database) = database() else { return };
        // While the engine works on the copy.
        let mut both = Both::linked(&database, LinkMode::Write);
        both.post("N1", "123.45");
        let books = both.pieces().books;
        let file = both.file.clone();
        let engine = Small {
            meanwhile: Some(Box::new(move |_| typed_in_saga(&file, 900, 7770, "S1"))),
            ..good()
        };
        let error = both.sync(&engine).unwrap_err().to_string();
        assert!(
            error.contains("s-a schimbat în timpul sincronizării"),
            "{error}"
        );
        assert_eq!(both.sides()[1].documents.get("S1"), Some(&vec![7770]));
        assert!(both.pieces().books == books);
        assert!(both.sync(&good()).unwrap().done);
        both.assert_settled(&[("N1", 12345), ("S1", 7770)]);

        // After the last look at it, before the copy takes its place.
        let mut both = Both::linked(&database, LinkMode::Write);
        both.post("N1", "123.45");
        let file = both.file.clone();
        let typed = || typed_in_saga(&file, 900, 7770, "S1");
        stopped_before_the_books(&mut both, &good(), typed).unwrap_err();
        let now = fs::read(&both.file).unwrap();
        assert_eq!(both.sides()[1].documents.get("S1"), Some(&vec![7770]));
        let _ = both.sync(&good());
        let there = both.sides()[1].documents.get("S1").cloned();
        assert_eq!(there, Some(vec![7770]), "the entry typed in SAGA is gone");
        assert!(
            fs::read(&both.file).unwrap() == now || both.sides()[1].documents.contains_key("N1")
        );
    }

    #[test]
    fn a_write_that_waited_while_saga_worked_on_goes_over_once() {
        let Some(database) = database() else { return };
        for (from_saga, at) in [(false, Cut::Books), (true, Cut::Books), (true, Cut::Mark)] {
            let mut both = Both::linked(&database, LinkMode::Write);
            both.post("N1", "123.45");
            let mut documents = vec![("N1", 12345), ("S2", 7770)];
            if from_saga {
                typed_in_saga(&both.file, 890, 5550, "S1");
                documents.push(("S1", 5550));
            }
            let course = both.course();
            both.cut(at, &course);
            typed_in_saga(&both.file, 900, 7770, "S2");
            assert!(both.sync(&good()).unwrap().done);
            both.assert_settled(&documents);
        }
    }

    #[test]
    fn a_reading_that_was_cut_while_saga_worked_on_goes_on() {
        let Some(database) = database() else { return };
        let mut wrong = Vec::new();
        for left_over in [false, true] {
            // An earlier write was cut off before its last files were cleared away.
            let mut both = Both::linked(&database, LinkMode::Write);
            both.post("N1", "123.45");
            let course = both.course();
            both.cut(Cut::Rest, &course);
            assert!(both.own("punte-rezerva.db").exists());
            assert!(
                both.link(LinkMode::Read, &Never)
                    .unwrap()
                    .blocked
                    .is_empty()
            );
            if !left_over {
                let _ = fs::remove_file(both.own("punte-rezerva.db"));
            }
            let old = fs::read(both.own("punte-rezerva.db")).unwrap_or_default();
            typed_in_saga(&both.file, 890, 5550, "S1");
            let mut course = both.course();
            course.beside[1] = old;
            both.cut(Cut::Books, &course);
            typed_in_saga(&both.file, 900, 7770, "S2");
            let before = both.saga_folder();
            let what = if left_over {
                "with an old reserve"
            } else {
                "without a reserve"
            };
            match both.sync(&good()) {
                Ok(done) if done.done => {}
                other => wrong.push(format!("{what}: {other:?}")),
            }
            let [here, _] = both.sides();
            for document in ["N1", "S1", "S2"] {
                let times = here.documents.get(document).map_or(0, Vec::len);
                if times != 1 {
                    wrong.push(format!("{what}: {document} stands {times} times here"));
                }
            }
            let changed = both.saga_folder() != before;
            if both.mode() != LinkMode::Read || changed {
                let mode = both.mode();
                wrong.push(format!(
                    "{what}: the link is {mode:?} now, SAGA changed: {changed}"
                ));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn a_change_that_left_the_size_and_the_time_of_the_file_is_seen() {
        let Some(database) = database() else { return };
        let mut both = Both::linked(&database, LinkMode::Write);
        both.post("N1", "123.45");
        let file = both.file.clone();
        let engine = Small {
            // As a tool that restores the time does it, or a share that tells the time late.
            meanwhile: Some(Box::new(move |_| {
                let time = fs::metadata(&file).unwrap().modified().unwrap();
                typed_in_saga(&file, 900, 7770, "S1");
                fs::File::options()
                    .write(true)
                    .open(&file)
                    .unwrap()
                    .set_modified(time)
                    .unwrap();
            })),
            ..good()
        };
        let _ = both.sync(&engine);
        let there = both.sides()[1].documents.get("S1").cloned();
        assert_eq!(there, Some(vec![7770]), "the entry typed in SAGA is gone");
    }

    /// Changes the version that the database of SAGA says it has.
    fn set_version(file: &Path, version: u16) {
        let mut all = fs::read(file).unwrap();
        let places: Vec<usize> = (0..all.len() - 4)
            .filter(|at| all[*at..*at + 4] == [0x17, 0x0e, 0, 0])
            .collect();
        let is = |all: &[u8]| {
            fs::write(file, all).unwrap();
            let mut said = 0;
            let db = libreconta_core::firebird::Database::open(file).unwrap();
            let table = db.table("SOCIET").unwrap();
            let at = table.columns.iter().find(|c| c.0 == "VE").unwrap().1;
            db.rows(table, &mut |row| {
                if let libreconta_core::firebird::Value::Number(n, _) = row.values[at] {
                    said = n;
                }
                Ok(())
            })
            .unwrap();
            said
        };
        for at in places {
            all[at..at + 2].copy_from_slice(&version.to_le_bytes());
            // Other numbers of the file look the same, and changing them can break it.
            let found = std::panic::catch_unwind(|| is(&all)).unwrap_or(3607);
            if found == i64::from(version) {
                return;
            }
            all[at..at + 2].copy_from_slice(&[0x17, 0x0e]);
        }
        panic!("the version of the database was not found");
    }

    #[test]
    fn another_version_of_saga_is_not_written() {
        let Some(database) = database() else { return };
        for version in [0, 3606, 3608] {
            // SAGA was brought up to date after the link was made.
            let mut both = Both::linked(&database, LinkMode::Write);
            both.post("N1", "123.45");
            set_version(&both.file, version);
            let before = both.saga_folder();
            let error = both.sync(&Never).unwrap_err().to_string();
            assert!(
                error.contains("nu este verificată încă"),
                "{version}: {error}"
            );
            assert!(both.saga_folder() == before);
            // And no new link of this kind begins.
            let error = both.link(LinkMode::Write, &Never).unwrap_err().to_string();
            assert!(
                error.contains("Alegeți „Numai citire”"),
                "{version}: {error}"
            );
            assert!(both.saga_folder() == before);
            let read = both.link(LinkMode::Read, &Never).unwrap();
            assert!(
                read.blocked.is_empty() && both.saga_folder() == before,
                "{read:?}"
            );
        }
    }

    #[test]
    fn a_record_changed_on_both_sides_waits_for_the_user() {
        let Some(database) = database() else { return };
        for keep in [Keep::Here, Keep::Saga] {
            let mut both = Both::linked(&database, LinkMode::Write);
            let id = both.post("N1", "123.45");
            assert!(both.sync(&good()).unwrap().done);
            let companies = both.companies.as_ref().unwrap();
            companies
                .ledger(&both.code)
                .unwrap()
                .update_entry(&user(), id, &entry("N1", "80"))
                .unwrap();
            let mut journal = Journal::open(&both.file);
            let at = find(&journal.all, b"\x02\x39\x30\xca\x00").unwrap() + 1;
            journal.all[at..at + 2].copy_from_slice(&9000_u16.to_le_bytes());
            journal.save();
            let before = both.saga_folder();
            let asked = both.sync(&Never).unwrap();
            assert!(!asked.done && asked.conflicts.len() == 1, "{asked:?}");
            assert!(both.saga_folder() == before);
            let answer = HashMap::from([(asked.conflicts[0].key.clone(), keep)]);
            let code = both.code.clone();
            let companies = both.companies.as_mut().unwrap();
            let done = companies
                .sync_with_saga(&user(), &code, Some(&good()), &answer, false)
                .unwrap();
            assert!(done.done, "{done:?}");
            both.assert_settled(&[("N1", if keep == Keep::Here { 8000 } else { 9000 })]);
        }
    }
}

/// The same balances, or the file of before.
mod equal {
    use super::*;

    #[test]
    fn an_engine_that_fails_or_lies_leaves_everything_as_it_was() {
        let Some(database) = database() else { return };
        let mut both = Both::linked(&database, LinkMode::Write);
        both.post("N1", "123.45");
        typed_in_saga(&both.file, 900, 7770, "S1");
        let before = both.pieces();
        let half = "Statement failed, SQLSTATE = 23000\nviolation of PRIMARY or UNIQUE KEY\n";
        let folder = both.file.parent().unwrap().to_owned();
        let engines = [
            (
                "answers nothing",
                Small {
                    answer: Some(""),
                    ..good()
                },
            ),
            (
                "answers something else",
                Small {
                    answer: Some("Use CONNECT or CREATE DATABASE"),
                    ..good()
                },
            ),
            (
                "stops half way",
                Small {
                    answer: Some(half),
                    ..good()
                },
            ),
            (
                "does not start",
                Small {
                    fails: true,
                    ..good()
                },
            ),
            (
                "says that it wrote and did not",
                Small {
                    idle: true,
                    ..good()
                },
            ),
            ("writes another amount", Small { more: 1, ..good() }),
            (
                "breaks the copy",
                Small {
                    meanwhile: Some(Box::new(|copy| {
                        let all = fs::read(copy).unwrap();
                        fs::write(copy, &all[..all.len() / 2]).unwrap();
                    })),
                    ..good()
                },
            ),
            (
                "loses the copy",
                Small {
                    meanwhile: Some(Box::new(|copy| fs::remove_file(copy).unwrap())),
                    ..good()
                },
            ),
            (
                "leaves the folder of SAGA without rights",
                Small {
                    meanwhile: Some(Box::new(move |_| set_folder_writable(&folder, false))),
                    ..good()
                },
            ),
        ];
        for (what, engine) in engines {
            let error = both.sync(&engine);
            set_folder_writable(both.file.parent().unwrap(), true);
            assert!(error.is_err(), "an engine that {what}: {error:?}");
            assert!(
                !engine.asked.lock().unwrap().contains(&both.file),
                "SAGA's own file was given to it"
            );
            let after = both.pieces();
            assert!(
                after.saga == before.saga,
                "an engine that {what} changed the database"
            );
            assert!(
                after.books == before.books,
                "an engine that {what} changed the books"
            );
            assert!(
                after.state == before.state,
                "an engine that {what} changed the state"
            );
            assert!(
                !both.own("punte-nou.db").exists() && !both.waiting().exists(),
                "{what}"
            );
        }
        assert!(both.sync(&good()).unwrap().done);
        both.assert_settled(&[("N1", 12345), ("S1", 7770)]);
    }

    #[test]
    fn an_opening_balance_that_is_not_the_same_stops_the_write() {
        let Some(database) = database() else { return };
        let mut both = Both::linked(&database, LinkMode::Write);
        both.post("N1", "123.45");
        let before = fs::read(&both.file).unwrap();
        let engine = Small {
            // 1500.50 becomes 1503.06 on both sides of the opening, so it still adds up.
            meanwhile: Some(Box::new(|copy| {
                let mut all = fs::read(copy).unwrap();
                for page in all.chunks_mut(PAGE) {
                    // The pages of CONTURI.
                    if page[0] != 5 || u16_at(page, 20) != 158 {
                        continue;
                    }
                    while let Some(at) = find(page, b"\x22\x4a\x02") {
                        page[at + 1] = 0x4b;
                    }
                }
                assert!(fs::read(copy).unwrap() != all);
                fs::write(copy, all).unwrap();
            })),
            ..good()
        };
        let done = both.sync(&engine);
        if fs::read(&both.file).unwrap() == before {
            done.unwrap_err();
            return;
        }
        let [here, there] = both.sides();
        assert_eq!(here.balances, there.balances, "the write was accepted");
    }

    /// The account itself was sent, so a change in its record alone is no surprise.
    #[test]
    fn a_sent_account_with_another_opening_stops_the_write() {
        let Some(database) = database() else { return };
        for wrong in [false, true] {
            let mut both = Both::linked(&database, LinkMode::Write);
            {
                let companies = both.companies.as_ref().unwrap();
                let mut ledger = companies.ledger(&both.code).unwrap();
                let mut account = ledger.account(&sym("1012")).unwrap();
                assert_eq!(account.name, CAPITAL[0]);
                account.name = CAPITAL[1].trim().into();
                ledger.update_account(&user(), &account).unwrap();
            }
            let before = fs::read(&both.file).unwrap();
            let engine = Small {
                // 1500.50 becomes 1503.06.
                meanwhile: wrong.then(|| -> Meanwhile {
                    Box::new(|copy| {
                        let mut all = fs::read(copy).unwrap();
                        let record = capital(&mut all);
                        let mut count = 0;
                        while let Some(at) = find(record, b"\x22\x4a\x02") {
                            record[at + 1] = 0x4b;
                            count += 1;
                        }
                        assert!(count > 0, "the opening of the account");
                        fs::write(copy, all).unwrap();
                    })
                }),
                ..good()
            };
            let done = both.sync(&engine);
            if wrong {
                let error = done.unwrap_err().to_string();
                assert!(error.contains("1012"), "{error}");
                assert!(fs::read(&both.file).unwrap() == before);
            } else {
                assert!(done.unwrap().done);
                both.assert_settled(&[]);
            }
        }
    }

    #[test]
    fn two_synchronizations_at_once_write_each_record_once() {
        let Some(database) = database() else { return };
        let mut both = Both::linked(&database, LinkMode::Write);
        both.post("N1", "123.45");
        let (folder, code) = (both.folder.path().join("date"), both.code.clone());
        let engine = Small {
            // Another window does the same while the engine works, and ends first.
            meanwhile: Some(Box::new(move |_| {
                let mut other = Companies::open(&folder).unwrap();
                let done =
                    other.sync_with_saga(&user(), &code, Some(&good()), &HashMap::new(), false);
                assert!(done.unwrap().done);
            })),
            ..good()
        };
        let _ = both.sync(&engine);
        both.start();
        assert!(both.sync(&good()).unwrap().done);
        both.assert_settled(&[("N1", 12345)]);
    }
}
