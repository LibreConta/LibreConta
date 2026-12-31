//! What a synchronization leaves behind when it is cut off, and what it asks before it takes
//! something. The databases of SAGA are not part of the program: without `SAGA_DB_DIR` there
//! is nothing to try, and without `LIBRECONTA_ISQL` nothing can be written.
#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::link::CUT;
use super::*;
use crate::ledger::NewEntry;

struct Tool(PathBuf);

impl Firebird for Tool {
    fn run(&self, database: &Path, script: &[u8]) -> Result<String> {
        let mut child = Command::new(&self.0)
            .arg(database)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        // It answers while it still reads: both at once, or both wait for ever.
        let mut input = child.stdin.take().unwrap();
        let done = std::thread::scope(|scope| {
            scope.spawn(move || input.write_all(script));
            child.wait_with_output()
        })?;
        Ok(String::from_utf8_lossy(&done.stdout).into_owned()
            + &String::from_utf8_lossy(&done.stderr))
    }
}

fn admin() -> Actor {
    Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: true,
    }
}

fn database(moment: &str) -> Option<PathBuf> {
    let folder = std::env::var_os("SAGA_DB_DIR")?;
    Some(Path::new(&folder).join(moment).join("0001.fdb"))
}

struct Both {
    _folder: tempfile::TempDir,
    companies: Companies,
    code: String,
    file: PathBuf,
}

fn linked(moment: &str, mode: LinkMode, tool: Option<&Tool>) -> Option<Both> {
    let database = database(moment)?;
    let folder = tempfile::tempdir().unwrap();
    let saga = folder.path().join("saga").join("0001");
    fs::create_dir_all(&saga).unwrap();
    let file = saga.join("cont_baza.fdb");
    fs::copy(database, &file).unwrap();
    let mut companies = Companies::open(&folder.path().join("date")).unwrap();
    let mut found = companies.saga_companies(&file).unwrap().remove(0);
    found.name = "Probă SRL".into();
    let code = companies
        .take_from_saga(&admin(), &found, None)
        .unwrap()
        .code;
    let engine = tool.map(|t| t as &dyn Firebird);
    companies
        .link_to_saga(&admin(), &code, mode, Some(&file), engine)
        .unwrap();
    Some(Both {
        _folder: folder,
        companies,
        code,
        file,
    })
}

impl Both {
    fn sync(&mut self, tool: Option<&Tool>) -> Result<SagaSync> {
        let engine = tool.map(|t| t as &dyn Firebird);
        self.companies
            .sync_with_saga(&admin(), &self.code, engine, &HashMap::new(), false)
    }

    fn post(&self, document: &str) {
        let entry = NewEntry {
            date: "2026-12-05".parse().unwrap(),
            document: document.into(),
            debit: "628".parse().unwrap(),
            credit: "5121".parse().unwrap(),
            amount: "12.34".parse().unwrap(),
            explanation: String::new(),
            kind: String::new(),
        };
        let mut ledger = self.companies.ledger(&self.code).unwrap();
        ledger.post(&admin(), &entry).unwrap();
    }

    fn post_there(&self, tool: &Tool, document: &str) {
        let sql = format!(
            "INSERT INTO REGISTRU (ID_NOTA, SUMA, EXPLICATIE, DATA, NDP, CONT_D, CONT_C, ID_CONT_D, ID_CONT_C, VALIDAT)
             VALUES (GEN_ID(GEN_DB, 1), 77.70, 'Scris in SAGA', DATE '2026-12-15', '{document}', '628', '5121', '628', '5121', 'l'); COMMIT;"
        );
        let answer = tool.run(&self.file, sql.as_bytes()).unwrap();
        assert!(!answer.contains("Statement failed"), "{answer}");
    }

    /// How often each document stands here and there.
    fn counts(&self, documents: &[&str]) -> Vec<(i64, i64)> {
        let ledger = self.companies.ledger(&self.code).unwrap();
        documents
            .iter()
            .map(|document| {
                let sql = "SELECT count(*) FROM entry WHERE document = ?1";
                let here = ledger
                    .conn
                    .query_row(sql, [document], |r| r.get(0))
                    .unwrap();
                let mut there = 0;
                Source::open(&self.file)
                    .unwrap()
                    .read("REGISTRU", |r| {
                        there += i64::from(r.text("NDP") == *document);
                        Ok(())
                    })
                    .unwrap();
                (here, there)
            })
            .collect()
    }

    fn leftovers(&self) -> usize {
        let folder = self.companies.folder().join(&self.code);
        let own = ["punte-nou.db", "punte-rezerva.db"];
        own.iter().filter(|f| folder.join(f).exists()).count()
            + usize::from(self.file.with_file_name("cont_baza.fdb.nou").exists())
    }
}

#[test]
fn a_change_that_could_not_take_its_place_goes_over_once() {
    let Some(tool) = std::env::var_os("LIBRECONTA_ISQL").map(|p| Tool(p.into())) else {
        return;
    };
    // Only one side worked, or both; then SAGA works on after the cut, or not.
    for (both_worked, works_on) in [(false, false), (false, true), (true, false), (true, true)] {
        let Some(mut both) = linked("sales-1", LinkMode::Write, Some(&tool)) else {
            return;
        };
        both.post("AICI");
        if both_worked {
            both.post_there(&tool, "ACOLO");
        }
        let before = fs::read(&both.file).unwrap();
        CUT.set(true);
        assert!(both.sync(Some(&tool)).is_err());
        assert_eq!(fs::read(&both.file).unwrap(), before);
        if works_on {
            both.post_there(&tool, "DUPA");
        }
        let done = both.sync(Some(&tool)).unwrap();
        assert!(done.done, "{done:?}");
        let there = |stands: bool| (i64::from(stands), i64::from(stands));
        assert_eq!(
            both.counts(&["AICI", "ACOLO", "DUPA"]),
            [(1, 1), there(both_worked), there(works_on)],
            "both worked: {both_worked}, works on: {works_on}"
        );
        let again = both.sync(Some(&tool)).unwrap();
        assert_eq!((again.to_saga_count, again.from_saga_count), (0, 0));
        assert_eq!(both.leftovers(), 0);
    }
}

/// The books read from one database, and something that stands only here.
fn read_with(sql: &str) -> Option<Both> {
    let both = linked("march-2", LinkMode::Read, None)?;
    let ledger = both.companies.ledger(&both.code).unwrap();
    ledger.conn.execute_batch(sql).unwrap();
    drop(ledger);
    Some(both)
}

impl Both {
    fn number(&self, sql: &str) -> i64 {
        let ledger = self.companies.ledger(&self.code).unwrap();
        ledger.conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

#[test]
fn what_stands_only_here_in_a_part_is_asked_about_before_saga_replaces_it() {
    let Some(mut both) = read_with(
        "INSERT INTO instrument (account, partner, number, date, due, amount, alert, entry, notes)
         SELECT account, id, 'PROBA-1', '2026-03-10', '2026-04-10', 500, 0,
             (SELECT min(id) FROM entry), ''
         FROM partner WHERE kind = 'S' LIMIT 1",
    ) else {
        return;
    };
    // SAGA works on: first without a change in its cheques, then with one.
    fs::copy(database("tools-1").unwrap(), &both.file).unwrap();
    let done = both.sync(None).unwrap();
    assert!(done.done, "{done:?}");
    fs::copy(database("year-1").unwrap(), &both.file).unwrap();
    let asked = both.sync(None).unwrap();
    assert!(!asked.done);
    assert!(
        asked
            .conflicts
            .iter()
            .any(|c| c.key == "parte efecte de plată"),
        "{asked:?}"
    );
    let own = "SELECT count(*) FROM instrument WHERE number = 'PROBA-1'";
    assert_eq!(both.number(own), 1);
}

#[test]
fn an_asset_of_saga_never_takes_the_place_of_one_with_its_number() {
    let asset = |number: &str| {
        format!(
            "INSERT INTO asset (number, name, document, class, date, value, months, method, opening,
                 opening_months, account, depreciation_account, expense_account)
             VALUES ('{number}', 'Numai aici', '', '2.2.9.', '2026-03-10', 500000, 36, 'linear',
                 0, 0, '2132', '2813', '6811')"
        )
    };
    let all = "SELECT count(*) FROM asset";
    let own = "SELECT count(*) FROM asset WHERE name = 'Numai aici'";
    // Both stay, each a record of its own.
    let Some(mut both) = read_with(&asset("PROBA-1")) else {
        return;
    };
    fs::copy(database("tools-1").unwrap(), &both.file).unwrap();
    let done = both.sync(None).unwrap();
    assert!(done.done, "{done:?}");
    assert_eq!((both.number(all), both.number(own)), (2, 1));
    // The same number on both sides: the user changes the one from here.
    let mut both = read_with(&asset("1")).unwrap();
    fs::copy(database("tools-1").unwrap(), &both.file).unwrap();
    let asked = both.sync(None).unwrap();
    assert!(!asked.done);
    assert_eq!(asked.blocked.len(), 1, "{asked:?}");
    assert_eq!((both.number(all), both.number(own)), (1, 1));
}

#[test]
fn opening_balances_and_a_new_account_change_in_saga_too() {
    let Some(tool) = std::env::var_os("LIBRECONTA_ISQL").map(|p| Tool(p.into())) else {
        return;
    };
    let Some(mut both) = linked("count-1", LinkMode::Write, Some(&tool)) else {
        return;
    };
    let there = |both: &Both| {
        let (mut opening, mut accounts) = (Vec::new(), 0);
        let source = Source::open(&both.file).unwrap();
        source
            .read("REGISTRU", |r| {
                if r.int("ID_NOTA") == -1 {
                    opening.push(format!(
                        "{}={} {} {}",
                        r.text("CONT_D"),
                        r.text("CONT_C"),
                        r.money("SUMA")?,
                        r.text("EXPLICATIE")
                    ));
                }
                Ok(())
            })
            .unwrap();
        source
            .read("CONTURI", |r| {
                accounts += usize::from(r.text("CONT") == "6351");
                Ok(())
            })
            .unwrap();
        (opening, accounts)
    };
    let was = there(&both);
    assert_eq!(was.1, 0);
    // Nothing goes over before something changes.
    assert_eq!(both.sync(Some(&tool)).unwrap().to_saga_count, 0);
    {
        let mut ledger = both.companies.ledger(&both.code).unwrap();
        ledger
            .conn
            .execute_batch(
                "UPDATE opening SET debit_initial = 160050, debit_prior = 160050 WHERE account = '5121';
                 UPDATE opening SET credit_initial = 160050, credit_prior = 160050 WHERE account = '1012'",
            )
            .unwrap();
        let entry = NewEntry {
            date: "2026-12-05".parse().unwrap(),
            document: "TX".into(),
            debit: "6351".parse().unwrap(),
            credit: "5121".parse().unwrap(),
            amount: "12.34".parse().unwrap(),
            explanation: String::new(),
            kind: String::new(),
        };
        ledger.post(&admin(), &entry).unwrap();
    }
    let done = both.sync(Some(&tool)).unwrap();
    assert!(done.done, "{done:?}");
    let sums: Vec<String> = was
        .0
        .iter()
        .map(|r| r.replace("1500.50", "1600.50"))
        .collect();
    assert_ne!(sums, was.0);
    assert_eq!(there(&both), (sums, 1));
    let again = both.sync(Some(&tool)).unwrap();
    assert_eq!((again.to_saga_count, again.from_saga_count), (0, 0));
}
