//! Old books hold what nobody thought of. Here every field that the takeover reads is changed,
//! one at a time, to values that a real company could have in it. The company must come over,
//! or the refusal must say in plain words what is wrong; never an error of the database.
#![allow(clippy::unwrap_used)]

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use chrono::NaiveDate;

use super::read::Source;
use super::{Found, LEDGER_FILE};
use crate::Error;
use crate::company::Companies;
use crate::firebird::{Row, Value};
use crate::ledger::Actor;

/// The columns of one table that were asked for, with what each held.
#[derive(Default)]
pub(super) struct Asked(RefCell<BTreeMap<String, Held>>, RefCell<BTreeSet<String>>);

/// What a column holds in the rows that are changed.
type Held = BTreeMap<usize, Value>;

impl Asked {
    /// Every column that was asked for, also an empty one.
    pub fn names(&self) -> BTreeSet<String> {
        self.1.borrow().clone()
    }

    pub fn note(&self, column: &str, row: usize, value: &Value) {
        if !self.1.borrow().contains(column) {
            self.1.borrow_mut().insert(column.to_owned());
        }
        if *value != Value::Null && ROWS.contains(&row) {
            let mut asked = self.0.borrow_mut();
            asked
                .entry(column.to_owned())
                .or_default()
                .insert(row, value.clone());
        }
    }
}

/// The one change of a run, and what the run asked for.
#[derive(Default)]
pub(super) struct Odd {
    pub change: RefCell<Option<Change>>,
    pub hit: Cell<bool>,
    asked: RefCell<BTreeMap<String, &'static Asked>>,
}

/// Table, column, what happens to the value, and in which row.
pub(super) type Change = (String, String, Way, usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Way {
    Nothing,
    Zero,
    Negative,
    Large,
    Words,
    /// The value of the row before it: two records with the same name or code.
    Twice,
    Early,
    Late,
}

/// The rows that are changed: the first of a table is often a special one.
const ROWS: [usize; 3] = [1, 4, 19];
const WAYS: [Way; 8] = [
    Way::Nothing,
    Way::Zero,
    Way::Negative,
    Way::Large,
    Way::Words,
    Way::Twice,
    Way::Early,
    Way::Late,
];

impl Odd {
    pub fn asked(&self, table: &str) -> &'static Asked {
        self.asked
            .borrow_mut()
            .entry(table.to_owned())
            .or_insert_with(|| Box::leak(Box::default()))
    }

    /// The first row, or the second for a repeated value, with the change in it.
    pub fn changed(
        &self,
        table: &str,
        columns: &HashMap<&str, usize>,
        row: usize,
        mut data: Row,
    ) -> Row {
        thread_local! {
            static FIRST: RefCell<Value> = const { RefCell::new(Value::Null) };
        }
        let change = self.change.borrow();
        let Some((_, column, way, at_row)) = change.as_ref().filter(|(t, ..)| t == table) else {
            return data;
        };
        let Some(value) = columns
            .get(column.as_str())
            .and_then(|at| data.values.get_mut(*at))
        else {
            return data;
        };
        if *way == Way::Twice {
            if row == *at_row {
                FIRST.set(value.clone());
            } else if row == at_row + 1 {
                self.hit.set(true);
                *value = FIRST.with_borrow(Clone::clone);
            }
            return data;
        }
        if row != *at_row {
            return data;
        }
        let new = changed_value(value, *way);
        if let Some(new) = new {
            self.hit.set(true);
            *value = new;
        }
        data
    }
}

/// The other value, when this way means something for it.
fn changed_value(value: &Value, way: Way) -> Option<Value> {
    match (value, way) {
        (Value::Null, _) => None,
        (_, Way::Nothing) => Some(Value::Null),
        (Value::Number(_, scale), Way::Zero) => Some(Value::Number(0, *scale)),
        (Value::Number(n, scale), Way::Negative) => Some(Value::Number(-n.abs().max(1), *scale)),
        (Value::Number(n, scale), Way::Large) => {
            Some(Value::Number(n.abs().max(1).saturating_mul(1013), *scale))
        }
        (Value::Real(_), Way::Zero) => Some(Value::Real(0.0)),
        (Value::Real(n), Way::Negative) => Some(Value::Real(-n.abs().max(1.0))),
        (Value::Real(n), Way::Large) => Some(Value::Real(n.abs().max(1.0) * 1013.0)),
        (Value::Text(_), Way::Zero) => Some(Value::Text(String::new())),
        (Value::Text(_), Way::Words) => Some(Value::Text("Altceva, \u{21b}ară 'nouă'".to_owned())),
        (Value::Text(_), Way::Large) => Some(Value::Text("X".repeat(250))),
        (Value::Date(_), Way::Early) => NaiveDate::from_ymd_opt(1998, 2, 3).map(Value::Date),
        (Value::Date(_), Way::Late) => NaiveDate::from_ymd_opt(2055, 12, 31).map(Value::Date),
        (Value::Bool(on), Way::Zero) => Some(Value::Bool(!on)),
        _ => None,
    }
}

fn databases() -> Vec<PathBuf> {
    let folder = std::env::var("SAGA_DB_DIR").map_or_else(
        |_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../saga-reference/db"),
        PathBuf::from,
    );
    let mut files = Vec::new();
    for moment in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        for number in 1..=9 {
            files.push(moment.path().join(format!("{number:04}.fdb")));
        }
    }
    files.retain(|f| f.is_file());
    files.sort();
    files
}

/// A table, a column and what it holds.
type Field = (String, String, Held);

/// One takeover into a scratch folder. `None` when the field was not there to change.
fn run(file: &Path, change: Option<Change>) -> (Option<String>, bool, Vec<Field>) {
    let folder = tempfile::tempdir().unwrap();
    let companies = Companies::open(folder.path()).unwrap();
    let actor = Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: true,
    };
    let source = Source::open(file).unwrap();
    *source.odd.change.borrow_mut() = change;
    let found = Found {
        code: "0001".to_owned(),
        name: "PROBA SRL".to_owned(),
        tax_code: "1235".to_owned(),
        file: file.to_owned(),
        origin: file.to_owned(),
        size: 0,
        here: None,
        taken: None,
        problem: None,
        nameless: false,
    };
    let filled = std::panic::AssertUnwindSafe(|| {
        companies
            .fill(&actor, &source, &found, folder.path())
            .map_err(super::in_words)
    });
    // An answer of its own for a fault of ours, so that the other fields are still tried.
    let done = std::panic::catch_unwind(filled)
        .unwrap_or_else(|_| Err(Error::Invalid("Eroare la baza de date: PANIC".to_owned())));
    let _ = std::fs::remove_file(folder.path().join(LEDGER_FILE));
    let asked = source
        .odd
        .asked
        .borrow()
        .iter()
        .flat_map(|(table, asked)| {
            asked
                .0
                .borrow()
                .iter()
                .map(|(c, rows)| (table.clone(), c.clone(), rows.clone()))
                .collect::<Vec<_>>()
        })
        .collect();
    (
        done.err().map(|e| e.to_string()),
        source.odd.hit.get(),
        asked,
    )
}

/// Takes long, so it is run by name: `cargo test --release -p libreconta-core --lib odd -- --ignored`.
#[test]
#[ignore = "takes minutes; needs databases of SAGA C"]
fn every_field_can_hold_something_odd() {
    let files = databases();
    assert!(!files.is_empty(), "no databases of SAGA C in SAGA_DB_DIR");
    let only = std::env::var("ODD_TABLE").ok();
    let mut work: Vec<(PathBuf, Field)> = Vec::new();
    let mut known = BTreeSet::new();
    for file in &files {
        let (refused, _, asked) = run(file, None);
        assert_eq!(refused, None, "{}", file.display());
        for (table, column, rows) in asked {
            if only.as_ref().is_some_and(|t| *t != table) {
                continue;
            }
            if known.insert((file.clone(), table.clone(), column.clone())) {
                work.push((file.clone(), (table, column, rows)));
            }
        }
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    // Each field once for each way, in the first database that has a value there.
    let done = std::sync::Mutex::new(BTreeSet::new());
    let raw = std::sync::Mutex::new(BTreeMap::new());
    let refused = std::sync::Mutex::new(BTreeMap::new());
    let threads = std::env::var("ODD_THREADS").map_or(4, |n| n.parse().unwrap());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some((file, (table, column, rows))) = work.get(at) else {
                        return;
                    };
                    for (way, row) in WAYS.iter().flat_map(|w| ROWS.map(|r| (*w, r))) {
                        let field = (table.clone(), column.clone(), way, row);
                        let some = rows
                            .get(&row)
                            .is_some_and(|v| way == Way::Twice || changed_value(v, way).is_some());
                        if !some || done.lock().unwrap().contains(&field) {
                            continue;
                        }
                        let (error, hit, _) = run(file, Some(field.clone()));
                        if !hit {
                            continue;
                        }
                        done.lock().unwrap().insert(field.clone());
                        if let Some(error) = error {
                            let place = if error.contains("Eroare la baza de date") {
                                &raw
                            } else {
                                &refused
                            };
                            let moment = file
                                .parent()
                                .unwrap()
                                .file_name()
                                .unwrap()
                                .to_string_lossy();
                            place
                                .lock()
                                .unwrap()
                                .insert(field, format!("{moment}: {error}"));
                        }
                    }
                }
            });
        }
    });
    let (raw, refused) = (raw.into_inner().unwrap(), refused.into_inner().unwrap());
    println!(
        "{} changes, {} plain refusals",
        done.into_inner().unwrap().len(),
        refused.len()
    );
    for ((table, column, way, row), error) in &refused {
        println!(
            "refused {table}.{column} {way:?} in row {row}: {}",
            error.replace('\n', " / ")
        );
    }
    for ((table, column, way, row), error) in &raw {
        println!(
            "RAW {table}.{column} {way:?} in row {row}: {}",
            error.replace('\n', " / ")
        );
    }
    assert!(raw.is_empty(), "{} errors of the database", raw.len());
}
