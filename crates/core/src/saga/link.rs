//! The link with the database that SAGA C works in: what changed there comes here, and what
//! changed here goes there. SAGA is never touched in place. A copy of its database gets the
//! changes, the copy is taken over again as a whole and compared with the books here, and
//! only a copy that says the same takes the place of the database.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::books::month_of;
use super::merge::{self, AREAS, Merged, Selection, Value2};
use super::read::{Record, Source};
use super::rows::rows_books::{OPENING_NOTE, idle_accounts, opening_own};
use super::rows::{Cell, Maker, ONLY_HERE, Own, Row, Unit};
use super::script::{self, Books, Numbering, Writer, letters};
use super::versions::{Version, versions};
use super::{Found, Numbers, WORK, in_words};
use crate::company::{Companies, LEDGER_FILE};
use crate::firebird::Value;
use crate::ledger::{Actor, Ledger, log};
use crate::maintenance::{copy_database, replace_books};
use crate::{Error, Result};

/// The one version of the database of SAGA C whose rows are known well enough to write them.
pub(super) const VERSION: i64 = 3607;
/// Which records go over. A link of fewer kinds does not know the numbers of the others.
const ROWS: &str = "3";
const STATE: &str = "punte.db";
/// The state after a synchronization that is not finished yet.
const NEXT: &str = "punte-nou.db";
/// The state when the books here are changed already and the database of SAGA never was.
const UNSENT: &str = "punte-rezerva.db";
/// The databases of SAGA as they were before the first change of each day.
pub(super) const BEFORE: &str = "punte";
const DAYS: usize = 14;
/// The most records that a report names.
const NAMED: usize = 300;
/// So many records that are gone at once are asked about.
const MANY: usize = 10;

/// Runs a script on a Firebird database with the tool that comes with SAGA C, and gives what
/// the tool printed.
pub trait Firebird: Sync {
    fn run(&self, database: &Path, script: &[u8]) -> Result<String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkMode {
    Off,
    Read,
    Write,
}

impl LinkMode {
    fn code(self) -> &'static str {
        match self {
            LinkMode::Off => "off",
            LinkMode::Read => "read",
            LinkMode::Write => "write",
        }
    }

    fn of(code: &str) -> Self {
        match code {
            "read" => LinkMode::Read,
            "write" => LinkMode::Write,
            _ => LinkMode::Off,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SagaLink {
    pub mode: LinkMode,
    pub file: String,
    /// When the two sides were last brought together.
    pub last: String,
}

/// Whose record stays when both sides changed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Keep {
    Here,
    Saga,
}

/// A record that goes over.
#[derive(Debug, Clone, Serialize)]
pub struct Moved {
    pub what: String,
    /// `nou`, `schimbat` or `șters`.
    pub how: &'static str,
}

/// A record that both sides changed since the last time.
#[derive(Debug, Clone, Serialize)]
pub struct Conflict {
    pub key: String,
    pub what: String,
    pub here: &'static str,
    pub there: &'static str,
    /// In what the two differ.
    pub versions: Vec<Version>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SagaSync {
    /// The first of them, and how many they are.
    pub to_saga: Vec<Moved>,
    pub to_saga_count: usize,
    pub from_saga: Vec<Moved>,
    pub from_saga_count: usize,
    pub conflicts: Vec<Conflict>,
    /// Why nothing can go over now.
    pub blocked: Vec<String>,
    /// What stays only here.
    pub only_here: Vec<String>,
    pub notes: Vec<String>,
    pub done: bool,
    pub seconds: f64,
}

/// The start of the names under which the settings of this side are kept.
const OURS: &str = "aici:";

/// The names of the records in the state.
const KINDS: [&str; 20] = [
    "account",
    "partner",
    "warehouse",
    "item",
    "document",
    "line",
    "stock",
    "stock line",
    "stock line out",
    "note",
    "payroll",
    "project",
    "step",
    "month",
    "opening",
    "asset",
    "asset event",
    "deferral",
    RETURN,
    "lock",
];
/// A saved return 300, by its month. It only comes from SAGA, which makes its own again.
pub(super) const RETURN: &str = "return";
const LOCK: &str = "lock";

/// What links of SAGA to notes that book something else took off a document, as it came here
/// with the last synchronization, by the number of the document there: the sum, and the
/// payments here that hold it.
const CORRECTED: &str = "corectat ";
/// Such links are there that did not come, because the document was changed here.
const LEFT: &str = "corecturi rămase";

/// The documents with something to pay: their number and what is unpaid.
const HEADS: [(&str, &str, &str); 5] = [
    ("INTRARI", "ID_INTRARE", "NEACHITAT"),
    ("IESIRI", "ID_IESIRE", "NEACHITAT"),
    ("INTRD", "ID_INTRARE", "NEACHITAT_VAL"),
    ("EXPORT", "ID_IESIRE", "NEACHITAT"),
    ("INTRARI_ASOC", "ID_INTRARE", "NEACHITAT_VAL"),
];

fn kind_of(name: &str) -> &'static str {
    KINDS.iter().find(|k| **k == name).copied().unwrap_or(LOCK)
}

/// A sum of a text, to see whether it changed.
pub(super) fn sum(text: &str) -> u128 {
    let mut sum: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    for byte in text.as_bytes() {
        sum = (sum ^ u128::from(*byte)).wrapping_mul(0x0100_0000_0000_0000_0000_013b);
    }
    // Sums are added up, so near texts must not give near sums.
    sum ^= sum >> 67;
    sum = sum.wrapping_mul(0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c835);
    sum ^ (sum >> 61)
}

fn file_sum(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut buffer = vec![0; 1 << 20];
    let mut sums: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    let mut size = 0;
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        size += count;
        for part in buffer[..count].chunks(16) {
            let mut word = [0; 16];
            word[..part.len()].copy_from_slice(part);
            sums = (sums ^ u128::from_le_bytes(word))
                .wrapping_mul(0x0100_0000_0000_0000_0000_013b)
                .rotate_left(29);
        }
    }
    Ok(format!("{size}-{sums:032x}"))
}

/// Columns that SAGA works out again by itself: a change in them is not one of the user.
fn worked_out(table: &str, column: &str) -> bool {
    match column {
        "PK" | "D_LOCK" | "TIPARIT" | "OK" | "STOC" | "ADAOS" | "ADAOS_PROC" | "NEACHITAT"
        | "NEACHITAT_VAL" | "CANT_NESTI" | "SUMA_DESC" => true,
        "PRET" => matches!(
            table,
            "MISCARI" | "TRAN_DET" | "BON_DET" | "PRED_DET" | "CASARE_DET"
        ),
        "VALOARE" => matches!(
            table,
            "TRAN_DET" | "BON_DET" | "TRANSFERURI" | "BONURI" | "CASARE" | "CASARE_DET"
        ),
        "DIFERENTE" => table == "PV_PV",
        "AMORTLUNA" => matches!(table, "PVR" | "CV_AVANS"),
        "AMORTPL" | "DATA_IES" => table == "CV_AVANS",
        _ => false,
    }
}

fn by_code(table: &str) -> Option<(&'static str, &'static str)> {
    Some(match table {
        "CONTURI" => ("cont", "CONT"),
        "FURNIZORI" => ("furnizor", "COD"),
        "CLIENTI" => ("client", "COD"),
        "ARTICOLE" => ("articol", "COD"),
        // The recipe goes with its product.
        "ART_ANTE" => ("articol", "COD_ART"),
        "GESTIUNI" | "GESTIUNI_GV" => ("gestiune", "COD"),
        _ => return None,
    })
}

const BY_ID: [&str; 15] = [
    "TRANSFERURI",
    "TRAN_DET",
    "BONURI",
    "BON_DET",
    "PRED_DET",
    "INVENTAR",
    "INV_DET",
    "SPECIAL",
    "REGLARI",
    "PV_PV",
    "MISCARI",
    "CASARE",
    "CASARE_DET",
    "PVR",
    "CV_AVANS",
];

fn code_key(kind: &str, code: &str) -> String {
    format!("{kind} {}", letters(code.trim()).to_uppercase())
}

/// The mark of the record that a row of SAGA belongs to.
fn key_of(table: &str, r: &Record) -> Option<String> {
    if let Some((kind, column)) = by_code(table) {
        return Some(code_key(kind, &r.text(column)));
    }
    let number = match table {
        "INCHIDERI" => {
            return Some(format!("luna {:04}-{:02}", r.int("AN_I"), r.int("LUNA_I")));
        }
        "INCH_CV" => {
            return Some(format!("luna {:04}-{:02}", r.int("an"), r.int("LUNA")));
        }
        "D300" => return month_of(r, "LUNA", "an").map(|month| format!("decont {month}")),
        "PVR_DET" => r.int("ID_U"),
        "REGISTRU" => {
            let mark = if r.text("TIP") == "S" { "S" } else { "" };
            return Some(format!("{mark}{}", r.int("ID_NOTA")));
        }
        "INTRARI_ASOC" | "INTRD_PT" => r.int("ID_FACT"),
        _ if BY_ID.contains(&table) => r.int("ID"),
        _ if AREAS.iter().any(|a| a.there.contains(&table)) => 0,
        _ => ["ID_INTRARE", "ID_IESIRE", "ID_NOTA"]
            .iter()
            .map(|c| r.int(c))
            .find(|n| *n != 0)
            .unwrap_or(0),
    };
    (number != 0).then(|| number.to_string())
}

fn day(r: &Record, column: &str) -> String {
    r.date(column)
        .map(|d| d.format("%d.%m.%Y").to_string())
        .unwrap_or_default()
}

/// How a row names its record, and how well it does.
fn title_of(table: &str, r: &Record) -> Option<(u8, String)> {
    let text = |c: &str| r.text(c);
    Some(match table {
        "INTRARI" | "INTRD" => (
            3,
            format!(
                "Intrarea {} din {}, {}",
                text("NR_INTRARE"),
                day(r, "DATA"),
                text("DENUMIRE")
            ),
        ),
        "IESIRI" | "EXPORT" => (
            3,
            format!(
                "Ieșirea {} din {}, {}",
                text("NR_IESIRE"),
                day(r, "DATA"),
                text("DENUMIRE")
            ),
        ),
        "CONTURI" => (3, format!("Contul {} {}", text("CONT"), text("DENUMIRE"))),
        "FURNIZORI" => (3, format!("Furnizorul {}", text("DENUMIRE"))),
        "CLIENTI" => (3, format!("Clientul {}", text("DENUMIRE"))),
        "ARTICOLE" => (3, format!("Articolul {} {}", text("COD"), text("DENUMIRE"))),
        "GESTIUNI" => (3, format!("Gestiunea {} {}", text("COD"), text("DENUMIRE"))),
        "TRANSFERURI" => (
            3,
            format!("Transferul {} din {}", text("NR"), day(r, "DATA")),
        ),
        "BONURI" => (
            3,
            format!("Bonul de consum {} din {}", text("NR"), day(r, "DATA")),
        ),
        "PRED_DET" => (
            3,
            format!("Producția {} din {}", text("NR"), day(r, "DATA")),
        ),
        "INVENTAR" => (
            3,
            format!("Inventarul {} din {}", text("NR"), day(r, "DATA")),
        ),
        "PV_PV" => (
            3,
            format!(
                "Modificarea de preț {} din {}, {}",
                text("NR_INT"),
                day(r, "DATA"),
                text("DENUMIRE")
            ),
        ),
        "CASARE" => (3, format!("Casarea {} din {}", text("NR"), day(r, "DATA"))),
        "PVR" => (
            3,
            format!("Imobilizarea {} {}", text("NRINV"), text("DENUMIRE")),
        ),
        "PVR_DET" => (
            3,
            format!(
                "Operația imobilizării {} {} din {}",
                text("TIP"),
                text("NR"),
                day(r, "DATA")
            ),
        ),
        "CV_AVANS" => (
            3,
            format!(
                "{} {} {}",
                text("TIP_OP"),
                text("NR_DOC"),
                text("EXPLICATIE")
            ),
        ),
        "REGISTRU" if r.int("ID_NOTA") == OPENING_NOTE => (3, "Soldurile inițiale".to_owned()),
        "D300" => (
            3,
            format!("Declarația 300 din {:02}.{}", r.int("LUNA"), r.int("an")),
        ),
        "INCHIDERI" => (
            3,
            format!("Închiderea lunii {:02}.{}", r.int("LUNA_I"), r.int("AN_I")),
        ),
        "REGISTRU" => (
            if text("TIP") == "S" { 1 } else { 2 },
            format!(
                "Articolul contabil {} din {}, {}",
                text("NDP"),
                day(r, "DATA"),
                text("EXPLICATIE")
            ),
        ),
        _ => return None,
    })
}

/// The document, article, warehouse and quantity of a movement.
type Moved4 = (i64, String, String, i64);

/// The database of SAGA as it is now, by its records.
#[derive(Default)]
pub(super) struct Raw {
    keys: HashMap<String, (String, String)>,
    tables: HashMap<String, String>,
    /// The notes of the steps of each month.
    steps: HashMap<Own, i64>,
    /// The month of each entry of a stock step, by its mark.
    stock_months: HashMap<String, String>,
    /// The numbers of the projects by their codes.
    projects: HashMap<Own, i64>,
    /// The numbers of the assets by their inventory numbers.
    inventory: HashMap<String, i64>,
    /// The numbers of the movements, by document, article, warehouse and quantity.
    moves: HashMap<Moved4, Vec<i64>>,
    pub version: i64,
    pub last: i64,
    tax_code: String,
}

impl Raw {
    pub fn read(source: &Source) -> Result<Raw> {
        const STEPS: [(&str, &str); 7] = [
            ("ID_GEST", "stock"),
            ("ID_371", "discharge"),
            ("ID_TVA", "vat"),
            ("ID_MF", "depreciation"),
            ("ID_IMP", "tax"),
            ("ID_CV", "result"),
            ("ID_AVANS", "deferral"),
        ];
        let mut raw = Raw::default();
        let settled = settled(source)?;
        let mut keys: HashMap<String, (u128, u8, String)> = HashMap::new();
        for table in source.table_names() {
            // From which receipts an issue took is worked out again by both programs.
            if !Source::is_data(&table) || matches!(table.as_str(), "HISTDOWN" | "HD_T") {
                continue;
            }
            let mut whole: u128 = 0;
            let mut rows = 0_u32;
            source.read(&table, |r| {
                let mut text = table.clone();
                for (name, value) in r.all() {
                    let empty = match &value {
                        Value::Text(t) => t.trim().is_empty(),
                        Value::Number(n, _) => *n == 0,
                        _ => false,
                    };
                    if empty
                        || worked_out(&table, &name)
                        || (table == "SOCIET" && name == "DATA_INCH")
                    {
                        continue;
                    }
                    text.push_str(&format!("|{name}={value:?}"));
                }
                // A payment does not change what is owed; a correction by hand does.
                if let Some((_, key, unpaid)) = HEADS.iter().find(|h| h.0 == table)
                    && !r.text("VALIDAT").is_empty()
                {
                    let paid = settled.get(&r.int(key)).copied().unwrap_or(0);
                    let owed = r.money(unpaid)?.bani() + paid;
                    text.push_str(&format!("|datorat={owed}"));
                }
                if table == "SOCIET" {
                    raw.version = r.int("VE");
                    raw.tax_code = super::digits(&r.text("CODF_S"));
                    let until = r.date("DATA_INCH");
                    let title = "Blocarea lunilor".to_owned();
                    keys.insert("blocare".to_owned(), (sum(&format!("{until:?}")), 3, title));
                }
                if table == "INCHIDERI" {
                    let month = format!("{:04}-{:02}", r.int("AN_I"), r.int("LUNA_I"));
                    for (column, step) in STEPS {
                        let note = r.int(column);
                        if note != 0 {
                            raw.steps
                                .insert(Own("step", format!("{month} {step}")), note);
                        }
                    }
                }
                if table == "PVR" {
                    raw.inventory.insert(r.text("NRINV"), r.int("ID"));
                }
                if table == "BUG_PLANURI" {
                    raw.projects
                        .insert(Own("project", r.text("COD")), r.int("PK"));
                }
                if table == "REGISTRU"
                    && r.text("TIP") == "S"
                    && let Some(day) = r.date("DATA")
                {
                    let month = day.format("%Y-%m").to_string();
                    raw.stock_months
                        .insert(format!("S{}", r.int("ID_NOTA")), month);
                }
                if table == "MISCARI" {
                    let of = (
                        r.int("ID"),
                        letters(&r.text("COD_ART")),
                        letters(&r.text("GESTIUNE")),
                        r.scaled("CANTITATE", 3)?,
                    );
                    raw.moves.entry(of).or_default().push(r.int("ID_U"));
                }
                for column in ["ID_NOTA", "ID_INTRARE", "ID_IESIRE", "ID_U", "ID"] {
                    raw.last = raw.last.max(r.int(column));
                }
                match key_of(&table, r) {
                    Some(key) => {
                        let at = keys.entry(key).or_default();
                        at.0 = at.0.wrapping_add(sum(&text));
                        if let Some((rank, title)) = title_of(&table, r)
                            && rank > at.1
                        {
                            (at.1, at.2) = (rank, title);
                        }
                    }
                    None => {
                        rows += 1;
                        whole = whole.wrapping_add(sum(&text));
                    }
                }
                Ok(())
            })?;
            if rows > 0 {
                raw.tables.insert(table, format!("{rows}-{whole:032x}"));
            }
        }
        raw.keys = keys
            .into_iter()
            .map(|(key, (sum, _, title))| (key, (format!("{sum:032x}"), title)))
            .collect();
        Ok(raw)
    }

    /// The parts that are kept as a whole, with a sum of each.
    fn area(&self, area: &merge::Area) -> String {
        let of = |t: &&str| self.tables.get(*t).cloned().unwrap_or_default();
        area.there.iter().map(of).collect::<Vec<_>>().join(" ")
    }
}

/// What is kept of a record here since the last time.
#[derive(Clone, PartialEq, Eq)]
struct Seal {
    whole: String,
    /// Without what the programs work out by themselves.
    core: String,
    title: String,
    keys: Vec<String>,
    only_here: bool,
}

/// The marks of a record in the database of SAGA, as far as it has them.
fn keys_of(unit: &Unit, numbers: &HashMap<Own, i64>) -> BTreeSet<String> {
    let own = numbers.get(&unit.own);
    let number = |cell: &Cell| match cell {
        Cell::Of(own) => numbers.get(own).map(ToString::to_string),
        Cell::Number(n, 0) => Some(n.to_string()),
        _ => None,
    };
    let mut keys = BTreeSet::new();
    if unit.own.0 == RETURN {
        keys.insert(format!("decont {}", unit.own.1));
    }
    for row in &unit.rows {
        let text = |c: &str| match row.cell(c) {
            Cell::Text(t) => t.clone(),
            _ => String::new(),
        };
        if let Some((kind, column)) = by_code(row.table) {
            keys.insert(code_key(kind, &text(column)));
            continue;
        }
        let key = match row.table {
            "SOCIET" => Some("blocare".to_owned()),
            "INCHIDERI" => match unit.own.0 {
                "month" => Some(format!("luna {}", unit.own.1)),
                _ => None,
            },
            "REGISTRU" => {
                let mark = if text("TIP") == "S" { "S" } else { "" };
                number(row.cell("ID_NOTA")).map(|n| format!("{mark}{n}"))
            }
            "NOTE_FACTURI" | "NOTE_FACTURI_VAL" => number(row.cell("ID_NOTA")),
            "FACT_AVIZ" => None,
            _ => own.map(ToString::to_string),
        };
        keys.extend(key);
    }
    keys
}

fn seal(unit: &Unit, numbers: &HashMap<Own, i64>) -> Seal {
    let (mut whole, mut core) = (0_u128, 0_u128);
    for row in unit.rows.iter().filter(|r| !r.cells.is_empty()) {
        let write = |all: bool| {
            let mut text = row.table.to_owned();
            for (name, cell) in &row.cells {
                if *cell != Cell::Null && (all || !worked_out(row.table, name)) {
                    text.push_str(&format!("|{name}={cell:?}"));
                }
            }
            sum(&text)
        };
        whole = whole.wrapping_add(write(true));
        if row.table != "HISTDOWN" {
            core = core.wrapping_add(write(false));
        }
    }
    Seal {
        whole: format!("{whole:032x}"),
        core: format!("{core:032x}"),
        title: unit.title.clone(),
        keys: keys_of(unit, numbers).into_iter().collect(),
        only_here: unit.rows.iter().any(|r| r.table == ONLY_HERE),
    }
}

/// What the two sides said when they were last the same.
#[derive(Default, Clone)]
struct State {
    info: BTreeMap<String, String>,
    numbers: HashMap<Own, i64>,
    own: HashMap<Own, Seal>,
    theirs: HashMap<String, (String, String)>,
    /// The parts that are kept as a whole: their sums here and there.
    areas: HashMap<String, (String, String)>,
    settings: HashMap<String, String>,
}

impl State {
    fn read(path: &Path) -> Result<Option<State>> {
        if !path.is_file() {
            return Ok(None);
        }
        let conn = Connection::open(path)?;
        let mut state = State::default();
        let mut read = conn.prepare("SELECT key, value FROM info")?;
        for row in read.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (key, value) = row?;
            state.info.insert(key, value);
        }
        let own = |r: &rusqlite::Row<'_>| -> rusqlite::Result<Own> {
            Ok(Own(kind_of(&r.get::<_, String>(0)?), r.get(1)?))
        };
        let mut read = conn.prepare("SELECT kind, own, number FROM number")?;
        for row in read.query_map([], |r| Ok((own(r)?, r.get(2)?)))? {
            let (own, number) = row?;
            state.numbers.insert(own, number);
        }
        let mut read =
            conn.prepare("SELECT kind, own, whole, core, title, keys, only_here FROM own")?;
        for row in read.query_map([], |r| {
            let keys: String = r.get(5)?;
            Ok((
                own(r)?,
                Seal {
                    whole: r.get(2)?,
                    core: r.get(3)?,
                    title: r.get(4)?,
                    keys: keys
                        .split('\n')
                        .filter(|k| !k.is_empty())
                        .map(str::to_owned)
                        .collect(),
                    only_here: r.get(6)?,
                },
            ))
        })? {
            let (own, seal) = row?;
            state.own.insert(own, seal);
        }
        let mut read = conn.prepare("SELECT key, sum, title FROM theirs")?;
        for row in read.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))? {
            let (key, value) = row?;
            state.theirs.insert(key, value);
        }
        let mut read = conn.prepare("SELECT name, here, there FROM area")?;
        for row in read.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))? {
            let (key, value) = row?;
            state.areas.insert(key, value);
        }
        let mut read = conn.prepare("SELECT key, value FROM setting")?;
        for row in read.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (key, value) = row?;
            state.settings.insert(key, value);
        }
        Ok(Some(state))
    }

    /// Whole or not at all: it is written beside and then takes the place of the one before.
    fn write(&self, path: &Path) -> Result<()> {
        let part = path.with_extension("lucru");
        let _ = fs::remove_file(&part);
        self.write_new(&part)?;
        fs::File::open(&part)?.sync_all().or_else(|e| {
            // Windows syncs only what is open for writing.
            if cfg!(windows) { Ok(()) } else { Err(e) }
        })?;
        fs::rename(&part, path)?;
        Ok(())
    }

    /// The state in a file, or nothing when there is none that is whole.
    fn found(path: &Path) -> Option<State> {
        State::read(path)
            .unwrap_or_else(|error| {
                eprintln!("legătura cu SAGA C: {}: {error}", path.display());
                None
            })
            .filter(|state| !state.info("file").is_empty() && !state.info("mark").is_empty())
    }

    fn write_new(&self, path: &Path) -> Result<()> {
        let mut conn = Connection::open(path)?;
        conn.execute_batch(
            "CREATE TABLE info (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
             CREATE TABLE number (kind TEXT NOT NULL, own TEXT NOT NULL, number INTEGER NOT NULL,
                 PRIMARY KEY (kind, own)) STRICT, WITHOUT ROWID;
             CREATE TABLE own (kind TEXT NOT NULL, own TEXT NOT NULL, whole TEXT NOT NULL,
                 core TEXT NOT NULL, title TEXT NOT NULL, keys TEXT NOT NULL,
                 only_here INTEGER NOT NULL, PRIMARY KEY (kind, own)) STRICT, WITHOUT ROWID;
             CREATE TABLE theirs (key TEXT PRIMARY KEY, sum TEXT NOT NULL, title TEXT NOT NULL)
                 STRICT, WITHOUT ROWID;
             CREATE TABLE area (name TEXT PRIMARY KEY, here TEXT NOT NULL, there TEXT NOT NULL)
                 STRICT;
             CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;",
        )?;
        let tx = conn.transaction()?;
        for (key, value) in &self.info {
            tx.execute("INSERT INTO info VALUES (?1, ?2)", [key, value])?;
        }
        {
            let mut put = tx.prepare("INSERT INTO number VALUES (?1, ?2, ?3)")?;
            for (own, number) in &self.numbers {
                put.execute(rusqlite::params![own.0, own.1, number])?;
            }
            let mut put = tx.prepare("INSERT INTO own VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?;
            for (own, s) in &self.own {
                put.execute(rusqlite::params![
                    own.0,
                    own.1,
                    s.whole,
                    s.core,
                    s.title,
                    s.keys.join("\n"),
                    s.only_here
                ])?;
            }
            let mut put = tx.prepare("INSERT INTO theirs VALUES (?1, ?2, ?3)")?;
            for (key, (sum, title)) in &self.theirs {
                put.execute([key, sum, title])?;
            }
            for (name, (here, there)) in &self.areas {
                tx.execute("INSERT INTO area VALUES (?1, ?2, ?3)", [name, here, there])?;
            }
            for (key, value) in &self.settings {
                tx.execute("INSERT INTO setting VALUES (?1, ?2)", [key, value])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    fn info(&self, key: &str) -> &str {
        self.info.get(key).map_or("", String::as_str)
    }

    fn corrected(&self, number: i64) -> i64 {
        let kept = self.info(&format!("{CORRECTED}{number}"));
        let sum = kept.split(' ').next().unwrap_or_default();
        sum.parse().unwrap_or(0)
    }

    /// What of it does not stand here any more: a document that was validated again has lost it.
    fn lost_corrections(&self, conn: &Connection) -> Result<HashMap<i64, i64>> {
        let mut lost = HashMap::new();
        for (name, kept) in &self.info {
            let Some(Ok(number)) = name.strip_prefix(CORRECTED).map(str::parse::<i64>) else {
                continue;
            };
            let mut left = self.corrected(number);
            for payment in kept.split(' ').skip(1) {
                left -= conn.query_row(
                    "SELECT coalesce(sum(coalesce(f.amount, y.amount)), 0)
                     FROM payment y LEFT JOIN payment_fx f ON f.payment = y.id
                     WHERE y.id = ?1 AND y.entry IS NULL AND y.other = y.document",
                    [payment.parse::<i64>().unwrap_or(0)],
                    |r| r.get::<_, i64>(0),
                )?;
            }
            if left != 0 {
                lost.insert(number, left);
            }
        }
        Ok(lost)
    }

    fn put(&mut self, key: &str, value: impl Into<String>) {
        self.info.insert(key.to_owned(), value.into());
    }
}

/// The books still have the line that the last synchronization left in them.
fn has_mark(conn: &Connection, mark: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM operation_log WHERE instr(detail, ?1) > 0)",
        [mark],
        |r| r.get(0),
    )?)
}

/// How far the books have come: it changes with everything that is done in them.
pub(super) fn progress(conn: &Connection) -> Result<(i64, i64)> {
    Ok(conn.query_row(
        "SELECT (SELECT coalesce(max(id), 0) FROM operation_log),
             (SELECT coalesce(max(id), 0) FROM record_history)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

pub(super) fn settings_of(conn: &Connection) -> Result<HashMap<String, String>> {
    let mut read = conn.prepare("SELECT key, value FROM setting")?;
    let rows = read.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The numbers of SAGA for the records of a takeover.
pub(super) fn numbers_of(units: &[Unit], numbers: &Numbers, raw: &Raw) -> HashMap<Own, i64> {
    let mut all = HashMap::new();
    all.insert(opening_own(), OPENING_NOTE);
    for (kind, map) in numbers.by_kind() {
        for (own, theirs) in map {
            all.insert(Own::of(kind, *own), *theirs);
        }
    }
    for unit in units {
        if let Some(note) = unit.entries.first().and_then(|e| numbers.entries.get(e)) {
            all.entry(unit.own.clone()).or_insert(*note);
        }
    }
    all.extend(raw.steps.iter().map(|(own, note)| (own.clone(), *note)));
    all.extend(raw.projects.clone());
    // Some rows of the stock have numbers that nothing else names.
    let mut moves = raw.moves.clone();
    for unit in units {
        let Some(document) = all.get(&unit.own).copied() else {
            continue;
        };
        for row in unit.rows.iter().filter(|r| r.table == "MISCARI") {
            let text = |c: &str| match row.cell(c) {
                Cell::Text(t) => letters(t),
                _ => String::new(),
            };
            let quantity = match row.cell("CANTITATE") {
                Cell::Number(n, _) => *n,
                _ => 0,
            };
            if let Cell::Of(own) = row.cell("ID_U")
                && !all.contains_key(own)
                && let Some(numbers) =
                    moves.get_mut(&(document, text("COD_ART"), text("GESTIUNE"), quantity))
                && !numbers.is_empty()
            {
                all.insert(own.clone(), numbers.remove(0));
            }
        }
    }
    all
}

fn unique_moment() -> String {
    chrono::Local::now()
        .format("%d.%m.%Y %H:%M:%S%.3f")
        .to_string()
}

/// The company of a folder of SAGA that is this one.
fn its_own(all: Vec<Found>, company: &crate::company::Company) -> Result<Found> {
    let code = super::digits(&company.tax_code);
    let several = all.len() > 1;
    let mut same = all
        .into_iter()
        .filter(|f| !several || super::digits(&f.tax_code) == code);
    match (same.next(), same.next()) {
        (Some(found), None) => Ok(found),
        _ => Err(Error::Refused(
            "În dosar sunt mai multe societăți. Alegeți dosarul celei cu care se face legătura \
             (de exemplu C:\\SAGA C.3.0\\0001)",
        )),
    }
}

/// A link made when fewer kinds of records went over.
fn older_link() -> Error {
    Error::Refused(
        "Programul trece acum în SAGA C și alte feluri de înregistrări. Alegeți din nou baza de \
         date, ca legătura să pornească de la ce este acum în SAGA C",
    )
}

fn older_books() -> Error {
    Error::Refused(
        "Registrele de aici nu sunt cele de la ultima sincronizare cu această bază de date (au \
         fost înlocuite cu o arhivă, sau în ea a scris altă copie LibreConta). Alegeți din nou \
         baza de date, ca legătura să pornească de la ce este acum în SAGA C",
    )
}

/// The file beside the database that says which synchronization wrote into it last.
fn mark_file(file: &Path) -> PathBuf {
    let mut name = file.file_name().unwrap_or_default().to_owned();
    name.push(".libreconta");
    file.with_file_name(name)
}

fn read_mark(file: &Path) -> String {
    fs::read_to_string(mark_file(file)).unwrap_or_default()
}

fn leave_mark(file: &Path, mark: &str) {
    let place = mark_file(file);
    let left = if mark.is_empty() && place.is_file() {
        fs::remove_file(&place)
    } else if mark.is_empty() {
        Ok(())
    } else {
        fs::write(&place, mark)
    };
    if let Err(error) = left {
        eprintln!("legătura cu SAGA C: {}: {error}", mark_file(file).display());
    }
}

fn stamp(file: &Path) -> Result<(u64, std::time::SystemTime)> {
    let facts = fs::metadata(file).map_err(|_| {
        Error::Rule(format!(
            "Baza de date a programului SAGA C nu mai este la locul ei: {}",
            file.display()
        ))
    })?;
    Ok((facts.len(), facts.modified()?))
}

fn beside(file: &Path) -> PathBuf {
    let mut name = file.file_name().unwrap_or_default().to_owned();
    name.push(".nou");
    file.with_file_name(name)
}

/// What the tool of Firebird answered, when it is not what was asked for.
pub(super) fn run_script(engine: &dyn Firebird, copy: &Path, script: &[u8]) -> Result<()> {
    let answer = engine.run(copy, script)?;
    if answer.contains("GATA") && !answer.contains("Statement failed") {
        return Ok(());
    }
    let reason: Vec<&str> = answer
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(4)
        .collect();
    Err(Error::Rule(format!(
        "Baza de date SAGA C nu a primit modificările, deci nu s-a schimbat nimic în ea: {}",
        reason.join(" ")
    )))
}

/// The last number that SAGA gave.
pub(super) fn last_number(engine: &dyn Firebird, copy: &Path) -> Result<i64> {
    let answer = engine.run(
        copy,
        b"SET HEADING OFF;\nSELECT 'NR=' || GEN_ID(GEN_DB, 0) || '.' FROM RDB$DATABASE;\n",
    )?;
    answer
        .rsplit("NR=")
        .next()
        .and_then(|rest| rest.split('.').next())
        .and_then(|n| n.trim().parse().ok())
        .ok_or_else(|| {
            let answer: String = answer.trim().chars().take(300).collect();
            Error::Rule(format!(
                "Motorul Firebird al programului SAGA C nu a răspuns: {answer}"
            ))
        })
}

/// What changed on each side since the last time.
#[derive(Default)]
struct Differences {
    /// Records here that go over, by their place in the list.
    own: Vec<usize>,
    own_gone: Vec<Own>,
    keys: BTreeSet<String>,
    areas: HashSet<&'static str>,
    /// Records here that go, though nothing of theirs is in SAGA: payments of a document that
    /// was deleted there.
    dropped: BTreeSet<usize>,
}

impl Companies {
    fn link_folder(&self, code: &str) -> Result<PathBuf> {
        Ok(self.folder.join(self.get(code)?.code))
    }

    /// Finishes, or forgets, a synchronization that was cut off. The database of SAGA changes
    /// only when the link `may_write`.
    fn link_state(&self, code: &str, may_write: bool) -> Result<Option<State>> {
        let folder = self.link_folder(code)?;
        let (path, next, unsent) = (folder.join(STATE), folder.join(NEXT), folder.join(UNSENT));
        if let Some(state) = State::found(&next) {
            let file = PathBuf::from(state.info("file"));
            let ready = beside(&file);
            let sent = state.info("before") != state.info("after");
            let written =
                State::found(&path).map_or_else(String::new, |s| s.info("written").to_owned());
            if !has_mark(&self.ledger(code)?.conn, state.info("mark"))? {
                if sent && file_sum(&file).is_ok_and(|now| now == state.info("after")) {
                    return Err(older_books());
                }
                if sent {
                    leave_mark(&file, &written);
                }
            } else if !sent {
                fs::rename(&next, &path)?;
            } else {
                stamp(&file)?;
                let now = file_sum(&file)?;
                let whole = ready.is_file() && file_sum(&ready)? == state.info("after");
                if now == state.info("before") && may_write && whole {
                    leave_mark(&file, state.info("mark"));
                    swap(&ready, &file)?;
                    fs::rename(&next, &path)?;
                } else if now == state.info("after") {
                    leave_mark(&file, state.info("mark"));
                    fs::rename(&next, &path)?;
                } else {
                    // SAGA went on working before the change could take its place, or nothing
                    // may be written any more: what was worked here waits as if it had never
                    // been sent.
                    // Without a reserve it stands in its place already.
                    if unsent.is_file() {
                        fs::rename(&unsent, &path)?;
                    }
                    leave_mark(&file, &written);
                }
            }
            forget_unfinished(&folder, &file);
        } else {
            // A copy or a reserve without a state that waits belongs to a run that has ended.
            if let Some(state) = State::found(&path) {
                remove(&beside(Path::new(state.info("file"))));
            }
            for left in [&next, &unsent] {
                let _ = fs::remove_file(left);
            }
        }
        Ok(State::found(&path))
    }

    pub fn saga_link(&self, code: &str) -> Result<Option<SagaLink>> {
        Ok(
            State::found(&self.link_folder(code)?.join(STATE)).map(|state| SagaLink {
                mode: LinkMode::of(state.info("mode")),
                file: state.info("file").to_owned(),
                last: state.info("last").to_owned(),
            }),
        )
    }

    /// Sets the link of a company with the database of SAGA C. A new link starts from what is
    /// in SAGA: the books here are brought to it, and an archive keeps them as they were.
    pub fn link_to_saga(
        &mut self,
        actor: &Actor,
        code: &str,
        mode: LinkMode,
        file: Option<&Path>,
        engine: Option<&dyn Firebird>,
    ) -> Result<SagaSync> {
        if !actor.admin {
            return Err(Error::AdminOnly);
        }
        let folder = self.link_folder(code)?;
        let path = folder.join(STATE);
        // Whatever a cut left behind does not stand in the way of a new start.
        let known = match self.link_state(code, mode == LinkMode::Write) {
            Ok(known) => known,
            Err(_) if file.is_some() || mode == LinkMode::Off => {
                if let Some(state) = State::found(&folder.join(NEXT)) {
                    forget_unfinished(&folder, Path::new(state.info("file")));
                }
                // Turning it off must always work.
                (mode == LinkMode::Off)
                    .then(|| State::found(&path))
                    .flatten()
            }
            Err(error) => return Err(error),
        };
        if mode == LinkMode::Off {
            if let Some(mut state) = known {
                state.put("mode", mode.code());
                state.write(&path)?;
            }
            return Ok(SagaSync {
                done: true,
                ..SagaSync::default()
            });
        }
        if mode == LinkMode::Write && engine.is_none() {
            return Err(Error::Refused(
                "Scrierea în SAGA C are nevoie de motorul Firebird care se instalează cu SAGA C, \
                 iar el nu este pe acest calculator. Citirea merge și fără el",
            ));
        }
        let file = match (file, &known) {
            (Some(file), _) => file.to_owned(),
            (None, Some(state)) => PathBuf::from(state.info("file")),
            (None, None) => return Err(Error::MissingField("Baza de date SAGA C")),
        };
        if super::archive::is_archive(&file) {
            return Err(Error::Refused(
                "Legătura are nevoie de baza de date în care lucrează SAGA C (cont_baza.fdb), nu \
                 de o arhivă",
            ));
        }
        let company = self.get(code)?;
        let found = its_own(self.saga_companies(&file)?, &company)?;
        let raw = Raw::read(&Source::open(&found.file)?)?;
        if mode == LinkMode::Write && raw.version != VERSION {
            return Err(Error::Rule(format!(
                "Baza de date este a versiunii {} a programului SAGA C, iar scrierea este \
                 verificată numai pentru versiunea 3.0.607. Alegeți „Numai citire”",
                version_name(raw.version)
            )));
        }
        if let Some(mut state) = known
            && state.info("file") == found.file.display().to_string()
            && read_mark(&found.file) == state.info("written")
            && state.info("rows") == ROWS
            && has_mark(&self.ledger(code)?.conn, state.info("mark"))?
        {
            // The same books and the same database: the link goes on from where it was.
            state.put("mode", mode.code());
            state.write(&path)?;
            return self.sync_with_saga(actor, code, engine, &HashMap::new(), true);
        }
        let there = super::digits(&found.tax_code);
        if !there.is_empty() && there != super::digits(&company.tax_code) {
            return Err(Error::Rule(format!(
                "Baza de date este a societății cu codul fiscal {there}, nu a societății {}",
                company.name
            )));
        }
        let which = if there.is_empty() {
            format!(
                "Baza de date aleasă ({}) nu spune al cui este codul fiscal: verificați că este a \
                 societății {}. ",
                found.file.display(),
                company.name
            )
        } else {
            String::new()
        };
        actor.confirm(format!(
            "{which}Legătura pornește de la ce este acum în SAGA C: societatea {} din \
             LibreConta va fi făcută la fel. Ce ați lucrat numai în LibreConta iese din registre \
             și rămâne doar în arhiva de siguranță făcută înainte. Continuați?",
            company.name
        ))?;
        let mut state = State::default();
        state.put("mode", mode.code());
        state.put("file", found.file.display().to_string());
        state.put("written", read_mark(&found.file));
        self.synchronize(actor, code, state, None, &HashMap::new(), false)
    }

    /// Brings the two sides together. With `look` it only says what would go over.
    pub fn sync_with_saga(
        &mut self,
        actor: &Actor,
        code: &str,
        engine: Option<&dyn Firebird>,
        keep: &HashMap<String, Keep>,
        look: bool,
    ) -> Result<SagaSync> {
        if !actor.admin {
            return Err(Error::AdminOnly);
        }
        let state = self
            .link_state(code, true)?
            .filter(|s| LinkMode::of(s.info("mode")) != LinkMode::Off)
            .ok_or(Error::Refused("Societatea nu are legătură cu SAGA C"))?;
        // The books came back from an archive, or the whole data from a copy, or another
        // LibreConta wrote into the same database: what is new here may stand there already.
        if !has_mark(&self.ledger(code)?.conn, state.info("mark"))?
            || read_mark(Path::new(state.info("file"))) != state.info("written")
        {
            return Err(older_books());
        }
        if state.info("rows") != ROWS {
            return Err(older_link());
        }
        self.synchronize(actor, code, state, engine, keep, look)
    }

    fn synchronize(
        &mut self,
        actor: &Actor,
        code: &str,
        state: State,
        engine: Option<&dyn Firebird>,
        keep: &HashMap<String, Keep>,
        look: bool,
    ) -> Result<SagaSync> {
        self.remove_unfinished()?;
        let work = self.folder.join(format!("{WORK}punte-{code}"));
        fs::create_dir(&work)?;
        let done = self
            .bring_together(actor, code, state, engine, keep, look, &work)
            .map_err(in_words);
        let _ = fs::remove_dir_all(&work);
        done
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn bring_together(
        &mut self,
        actor: &Actor,
        code: &str,
        state: State,
        engine: Option<&dyn Firebird>,
        keep: &HashMap<String, Keep>,
        look: bool,
        work: &Path,
    ) -> Result<SagaSync> {
        let started = Instant::now();
        let first = state.theirs.is_empty();
        let writes = LinkMode::of(state.info("mode")) == LinkMode::Write && !first;
        let file = PathBuf::from(state.info("file"));
        let before = stamp(&file)?;
        let sum_before = file_sum(&file)?;
        // A tool that copies files can leave the size and the time as they were.
        let untouched =
            || -> Result<bool> { Ok(stamp(&file)? == before && file_sum(&file)? == sum_before) };
        let source = Source::open(&file)?;
        let raw = Raw::read(&source)?;
        if writes && raw.version != VERSION {
            return Err(Error::Rule(format!(
                "SAGA C a fost actualizat la versiunea {}, pentru care scrierea nu este \
                 verificată încă. Puneți legătura pe „Numai citire”",
                version_name(raw.version)
            )));
        }
        let mut state = state;
        state.numbers.extend(raw.projects.clone());
        let ledger = self.ledger(code)?;
        let reached = progress(&ledger.conn)?;
        let mut maker = Maker::new(&ledger)?;
        let mut units = maker.units()?;
        let idle = idle_accounts(&ledger, &units, |symbol| {
            raw.keys.contains_key(&code_key("cont", symbol))
        })?;
        units.retain(|u| !idle.contains(&u.own));
        let mut report = SagaSync::default();
        let twins = if first {
            HashMap::new()
        } else {
            twins(&state, &raw, &source, &units)?
        };
        if !twins.is_empty() {
            report.notes.push(
                "O înregistrare nouă în amândouă programele, cu același număr, aceeași dată și \
                 același terț sau același conținut, este luată drept una singură: orice ați \
                 alege, rămâne numai una dintre ele. Dacă sunt două înregistrări diferite, \
                 schimbați numărul la una dintre ele și reluați"
                    .to_owned(),
            );
        }
        state.numbers.extend(twins.clone());
        let lost = state.lost_corrections(&ledger.conn)?;
        let mut restored = false;
        for unit in &mut units {
            for row in &mut unit.rows {
                restored |= put_back(row, &state.numbers, &lost);
            }
        }

        let mut areas_here = HashMap::new();
        for area in &AREAS {
            areas_here.insert(area.name, merge::seal_of(&ledger.conn, area.here)?);
        }
        let mut replaced = Vec::new();
        if first {
            let returns = returns_of(&source)?;
            for unit in units.iter().filter(|u| u.own.0 == RETURN) {
                if let Some(there) = returns.get(&unit.own.1)
                    && !different_rows(&unit.rows[0], there).is_empty()
                {
                    replaced.push(format!(
                        "{} era salvată aici cu alte sume. A rămas cea din SAGA C, iar cea de aici \
                         este în arhiva de dinainte de legătură",
                        unit.title
                    ));
                }
            }
        }
        let mut differences = if first {
            Differences {
                keys: raw.keys.keys().cloned().collect(),
                areas: AREAS.iter().map(|a| a.name).collect(),
                ..Differences::default()
            }
        } else {
            let found = self.differences(
                &state,
                &raw,
                &source,
                &units,
                &areas_here,
                &twins,
                keep,
                &mut report,
            )?;
            if writes {
                report.only_here = maker
                    .left
                    .iter()
                    .map(|(what, n)| format!("{what}: {n}"))
                    .collect();
            }
            found
        };
        // The months say how goods left the stock in each of them.
        let settings_moved =
            first || raw.tables.get("SOCIET").cloned() != state.their_table("SOCIET");
        self.describe(&state, &raw, &units, &differences, &mut report);
        if !writes && !first && report.to_saga_count > 0 {
            let how_many = match report.to_saga_count {
                1 => "O înregistrare lucrată aici rămâne".to_owned(),
                n if n % 100 == 0 || n % 100 > 19 => {
                    format!("{n} de înregistrări lucrate aici rămân")
                }
                n => format!("{n} înregistrări lucrate aici rămân"),
            };
            report.notes.push(format!(
                "{how_many} numai aici: legătura este pe „Numai citire”"
            ));
            report.to_saga.clear();
            report.to_saga_count = 0;
        }
        if look || !report.conflicts.is_empty() || !report.blocked.is_empty() {
            report.seconds = started.elapsed().as_secs_f64();
            return Ok(report);
        }
        let vanished = differences
            .keys
            .iter()
            .filter(|k| !k.starts_with('S') && !raw.keys.contains_key(*k))
            .count();
        if vanished >= MANY {
            actor.confirm(format!(
                "Din SAGA C lipsesc înregistrări ({vanished}) care erau acolo la ultima \
                 sincronizare. Dacă în SAGA C s-a restaurat o arhivă mai veche, renunțați: ele se \
                 șterg și de aici. Continuați?"
            ))?;
        }
        let sends = writes && !(differences.own.is_empty() && differences.own_gone.is_empty());
        // An answer that changes nothing is kept all the same, or it would be asked for again.
        let takes = !differences.keys.is_empty()
            || restored
            || !differences.areas.is_empty()
            || !keep.is_empty()
            || settings_moved
            || !state.info(LEFT).is_empty();
        if !sends && !takes {
            state.put(
                "last",
                chrono::Local::now().format("%d.%m.%Y %H:%M").to_string(),
            );
            state.write(&self.link_folder(code)?.join(STATE))?;
            report.done = true;
            report.seconds = started.elapsed().as_secs_f64();
            return Ok(report);
        }

        // What changed here goes into a copy.
        let mut numbers = Numbering::new(state.numbers.clone(), raw.last);
        let mut first_free = raw.last;
        let copy = work.join("cont_baza.fdb");
        if sends {
            let engine = engine.ok_or(Error::Refused(
                "Motorul Firebird al programului SAGA C nu este pe acest calculator",
            ))?;
            if fs::metadata(&file)?.permissions().readonly() {
                return Err(Error::Refused(
                    "Baza de date din SAGA C este marcată numai pentru citire. Scoateți acest \
                     semn din proprietățile fișierului cont_baza.fdb și reluați",
                ));
            }
            own_copy(&file, &copy)?;
            numbers = Numbering::new(
                state.numbers.clone(),
                raw.last.max(last_number(engine, &copy)?),
            );
            first_free = numbers.last();
            let mut books = Books::new(&source);
            let mut writer = Writer::new(&mut books, &mut numbers);
            writer.claim(&units);
            for own in &differences.own_gone {
                let title = state.own.get(own).map_or("", |s| s.title.as_str());
                writer.remove(own, title)?;
            }
            for at in &differences.own {
                writer.write(&units[*at])?;
            }
            let commands = writer.finish();
            if books.cut > 0 {
                report.notes.push(format!(
                    "{} texte sunt mai lungi decât încap în SAGA C și au fost scurtate acolo",
                    books.cut
                ));
            }
            run_script(engine, &copy, &script::script(&commands, numbers.last()))?;
            // A payment that was sent, or that SAGA has and we have not, changes what is unpaid
            // of a document that was not sent itself.
            let sent: HashSet<&Own> = differences.own.iter().map(|at| &units[*at].own).collect();
            let commands = unpaid(
                &source,
                &Source::open(&copy)?,
                &units,
                &sent,
                &numbers.known,
                &state,
            )?;
            if !commands.is_empty() {
                run_script(engine, &copy, &script::script(&commands, numbers.last()))?;
            }
        }
        let merged = if sends {
            Source::open(&copy)?
        } else {
            Source::open(&file)?
        };

        // The other side as a whole, read the way every takeover is.
        let company = self.get(code)?;
        let found = Found {
            code: company.code.clone(),
            name: company.name.clone(),
            tax_code: company.tax_code.clone(),
            file: file.clone(),
            origin: file.clone(),
            size: before.0,
            here: None,
            taken: None,
            problem: None,
            nameless: false,
        };
        let taken = work.join("t");
        fs::create_dir(&taken)?;
        let (_, takeover, their_numbers) = self.fill(actor, &merged, &found, &taken)?;
        let mut raw_after = Raw::read(&merged)?;
        let their_ledger = Ledger::open(&taken.join(LEDGER_FILE))?;
        let their_units = Maker::new(&their_ledger)?.units()?;
        let their_numbers_all = numbers_of(&their_units, &their_numbers, &raw_after);
        let mut their_settings = settings_of(&their_ledger.conn)?;
        // Not a setting there either, but it changes like one.
        let method = merge::seal_of(&their_ledger.conn, &[merge::METHOD])?;
        their_settings.insert(merge::METHOD.to_owned(), method);

        let mut settings_here = settings_of(&ledger.conn)?;
        let method = merge::seal_of(&ledger.conn, &[merge::METHOD])?;
        settings_here.insert(merge::METHOD.to_owned(), method);
        let moved = self.moved_settings(&state, &settings_here, &their_settings, keep, &mut report);
        if !report.conflicts.is_empty() {
            report.seconds = started.elapsed().as_secs_f64();
            return Ok(report);
        }
        if sends {
            only_ours_changed(
                &raw,
                &raw_after,
                &state,
                &differences,
                &units,
                &numbers.known,
            )?;
        }

        // What changed there comes into a copy of the books.
        let owed_there = owed(&their_ledger.conn, &their_numbers_all)?;
        let unsent: HashSet<Own> = if sends || first {
            HashSet::new()
        } else {
            let own = differences.own.iter().map(|at| units[*at].own.clone());
            own.chain(differences.own_gone.iter().cloned()).collect()
        };
        // A document changed here that SAGA does not get keeps its own sums.
        let mut kept: HashSet<i64> = HashSet::new();
        for unit in units.iter().filter(|u| unsent.contains(&u.own)) {
            let own = std::iter::once(unit.own.clone()).chain(unit.typed());
            kept.extend(own.filter_map(|own| numbers.known.get(&own)));
        }
        let mark = format!("{} {}", file.display(), unique_moment());
        let mut known = numbers.known.clone();
        let result = work.join("r.db");
        let result_units;
        if takes {
            let mut target = Connection::open(&result)?;
            copy_database(&ledger.conn, &mut target)?;
            let mut selection = select(
                &differences,
                &units,
                &known,
                &their_units,
                &their_numbers_all,
                first,
                moved.clone(),
                &merged,
            );
            for (number, here) in owed(&ledger.conn, &known)? {
                if let Some(there) = owed_there.get(&number)
                    && here.net != there.net
                    && !first
                    && !kept.contains(&number)
                    && !selection.takes_document(here.id)
                {
                    selection.corrected.insert(here.id, there.id);
                }
            }
            let done = bring(&mut target, &their_ledger.conn, &selection, actor, &mark)?;
            for (table, count) in &done.dropped {
                if *count > 0 && !first {
                    report.notes.push(format!(
                        "{count} rânduri din „{table}” nu mai au de ce să stea"
                    ));
                }
            }
            drop(target);
            let ledger = Ledger::open(&result)?;
            let broken: Vec<String> = ledger
                .verify()?
                .into_iter()
                .filter(|p| super::BROKEN.iter().any(|b| p.starts_with(b)))
                .collect();
            if !broken.is_empty() {
                return Err(super::stopped(broken));
            }
            let mut all = Maker::new(&ledger)?.units()?;
            let idle = idle_accounts(&ledger, &all, |symbol| {
                raw_after.keys.contains_key(&code_key("cont", symbol))
            })?;
            all.retain(|u| !idle.contains(&u.own));
            result_units = all;
            renumber(
                &mut known,
                &result_units,
                &their_numbers_all,
                &their_numbers,
                &raw_after,
                &done,
            );
        } else {
            known.extend(raw_after.steps.iter().map(|(own, n)| (own.clone(), *n)));
            result_units = units.clone();
        }

        // What both sides work out together, such as what is still unpaid.
        if sends
            && takes
            && let Some(engine) = engine
        {
            let sent: HashSet<&Own> = differences.own.iter().map(|at| &units[*at].own).collect();
            let mut numbering = Numbering::new(known.clone(), numbers.last());
            let mut books = Books::new(&merged);
            let mut writer = Writer::new(&mut books, &mut numbering);
            for unit in result_units.iter().filter(|u| sent.contains(&u.own)) {
                writer.work_out(unit)?;
            }
            let commands = writer.finish();
            if !commands.is_empty() {
                run_script(engine, &copy, &script::script(&commands, numbering.last()))?;
                raw_after = Raw::read(&Source::open(&copy)?)?;
            }
        }

        let mut free = BTreeSet::new();
        for own in &unsent {
            if let Some(was) = state.own.get(own) {
                free.extend(was.keys.iter().cloned());
            }
            if let Some(number) = state.numbers.get(own) {
                known.entry(own.clone()).or_insert(*number);
            }
        }
        compare(
            &result_units,
            &known,
            &their_units,
            &their_numbers_all,
            &unsent,
            free,
        )?;
        report.notes.append(&mut replaced);
        // What was said before is not said again.
        let said: Vec<&str> = state.info("said").split('\n').collect();
        let new = takeover
            .differs
            .iter()
            .filter(|d| !said.contains(&d.as_str()));
        report.notes.extend(new.cloned());

        // The new state, whole, before anything changes.
        let mut next = State {
            info: state.info.clone(),
            numbers: known.clone(),
            own: result_units
                .iter()
                .map(|u| (u.own.clone(), seal(u, &known)))
                .collect(),
            theirs: raw_after.keys.clone(),
            areas: HashMap::new(),
            settings: their_settings.clone(),
        };
        for (key, value) in &settings_here {
            // Asked again as long as only this side changed it.
            let taken = first || moved.iter().any(|(k, _)| k == key);
            let name = format!("{OURS}{key}");
            let kept = match state.settings.get(&name) {
                Some(was) if !taken => was,
                _ if taken => their_settings.get(key).unwrap_or(value),
                _ => value,
            };
            next.settings.insert(name, kept.clone());
        }
        for own in &unsent {
            match state.own.get(own) {
                Some(old) => next.own.insert(own.clone(), old.clone()),
                None => next.own.remove(own),
            };
        }
        // A return never goes there: what differs from the one of SAGA was saved here.
        next.own.retain(|own, _| own.0 != RETURN);
        for unit in their_units.iter().filter(|u| u.own.0 == RETURN) {
            next.own.insert(unit.own.clone(), seal(unit, &known));
        }
        {
            let result = if takes {
                Some(Ledger::open(&result)?)
            } else {
                None
            };
            let conn = result.as_ref().map_or(&ledger.conn, |r| &r.conn);
            next.info.retain(|key, _| !key.starts_with(CORRECTED));
            next.put(LEFT, "");
            let owed_here = owed(conn, &known)?;
            for (number, there) in &owed_there {
                let name = format!("{CORRECTED}{number}");
                if kept.contains(number) {
                    if state.corrected(*number) != there.corrected {
                        next.put(LEFT, "1");
                    }
                    next.put(&name, state.info(&name));
                } else if there.corrected != 0
                    && let Some(here) = owed_here.get(number)
                {
                    let mut came = there.corrected.to_string();
                    for payment in same_corrections(conn, here.id, &their_ledger.conn, there.id)? {
                        came.push_str(&format!(" {payment}"));
                    }
                    next.put(&name, came);
                }
            }
            for area in &AREAS {
                // The sum from when both sides were the same: what changed only here since then
                // is asked about when SAGA changes the same part.
                let here = match state.areas.get(area.name) {
                    Some((here, _)) if !differences.areas.contains(area.name) => here.clone(),
                    _ => merge::seal_of(conn, area.here)?,
                };
                next.areas
                    .insert(area.name.to_owned(), (here, raw_after.area(area)));
            }
        }
        for (table, sum) in &raw_after.tables {
            next.put(&format!("tabela {table}"), sum.clone());
        }
        next.put("said", takeover.differs.join("\n"));
        next.put("mark", mark.clone());
        next.put("rows", ROWS);
        next.put(
            "last",
            chrono::Local::now().format("%d.%m.%Y %H:%M").to_string(),
        );
        drop(merged);
        drop(source);

        let folder = self.link_folder(code)?;
        let ready = beside(&file);
        if sends {
            // The numbers that only the copy has are not given yet, and what was sent is not there.
            let given = |own: &Own, number: &i64| {
                *number <= first_free || state.numbers.get(own) == Some(number)
            };
            let mut waiting = next.clone();
            waiting.numbers.retain(|own, number| given(own, number));
            waiting.theirs.clone_from(&raw.keys);
            for area in &AREAS {
                if let Some(kept) = waiting.areas.get_mut(area.name) {
                    kept.1 = raw.area(area);
                }
            }
            for (table, sum) in &raw.tables {
                waiting.put(&format!("tabela {table}"), sum.clone());
            }
            let sent = differences.own.iter().map(|at| &units[*at].own);
            for own in sent.chain(&differences.own_gone) {
                match state.own.get(own) {
                    Some(old) => waiting.own.insert(own.clone(), old.clone()),
                    None => waiting.own.remove(own),
                };
                if let Some(number) = state.numbers.get(own) {
                    waiting.numbers.insert(own.clone(), *number);
                }
            }
            waiting.put("written", state.info("written"));
            waiting.write(&folder.join(UNSENT))?;
            next.put("before", sum_before.clone());
            next.put("after", file_sum(&copy)?);
            next.put("written", mark.clone());
            if !untouched()? {
                return Err(changed_meanwhile());
            }
            self.keep_before(&folder, &file)?;
            place(&copy, &ready, &file)?;
            if file_sum(&ready)? != next.info("after") {
                remove(&ready);
                return Err(Error::Refused(
                    "Copia bazei de date nu s-a scris întreagă lângă cea din SAGA C. Nu s-a \
                     schimbat nimic în ea. Verificați discul și reluați",
                ));
            }
        } else {
            next.put("before", sum_before.clone());
            next.put("after", sum_before.clone());
            if !untouched()? {
                return Err(changed_meanwhile());
            }
        }
        next.write(&folder.join(NEXT))?;
        let swapped = (|| {
            if takes {
                drop(ledger);
                let staged = Connection::open(&result)?;
                self.idle.forget(&self.books_path(code));
                let mut live = Connection::open(self.books_path(code))?;
                live.busy_timeout(std::time::Duration::from_secs(10))?;
                let stem = chrono::Local::now()
                    .format("inainte-de-sincronizare-%d-%m-%Y")
                    .to_string();
                replace_books(&staged, &mut live, || {
                    if progress(&self.ledger(code)?.conn)? != reached {
                        return Err(Error::Refused(
                            "S-a lucrat în societate în timpul sincronizării. Reluați",
                        ));
                    }
                    if first {
                        self.write_archive(&company, &stem)?;
                    }
                    Ok(())
                })?;
                // The books are the new ones now: nothing after this may send them back.
                let _ = live.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()));
            } else {
                let tx = ledger.write()?;
                log(&tx, actor, "sincronizare cu SAGA C", &mark)?;
                tx.commit()?;
            }
            Ok(())
        })();
        if let Err(error) = swapped {
            forget_unfinished(&folder, &file);
            return Err(error);
        }
        if sends {
            if !untouched()? {
                return Err(changed_meanwhile());
            }
            leave_mark(&file, &mark);
            swap(&ready, &file)?;
        }
        fs::rename(folder.join(NEXT), folder.join(STATE))?;
        forget_unfinished(&folder, &file);
        differences.keys.clear();
        report.done = true;
        report.seconds = started.elapsed().as_secs_f64();
        Ok(report)
    }

    /// What changed on each side, without what the user must decide first.
    #[allow(clippy::too_many_arguments)]
    fn differences(
        &self,
        state: &State,
        raw: &Raw,
        source: &Source,
        units: &[Unit],
        areas_here: &HashMap<&'static str, String>,
        twins: &HashMap<Own, i64>,
        keep: &HashMap<String, Keep>,
        report: &mut SagaSync,
    ) -> Result<Differences> {
        let mut found = Differences::default();
        let sums = |keys: &HashMap<String, (String, String)>, key: &String| {
            keys.get(key).map(|k| k.0.clone())
        };
        for key in raw.keys.keys().chain(state.theirs.keys()) {
            if sums(&raw.keys, key) != sums(&state.theirs, key) {
                found.keys.insert(key.clone());
            }
        }
        let how_there =
            |key: &str| match (state.theirs.contains_key(key), raw.keys.contains_key(key)) {
                (true, false) => "șters",
                (false, _) => "nou",
                _ => "schimbat",
            };
        // The stock step of a month is one record, also when its entries there have new numbers.
        let of_step = |own: &Own, keys: &BTreeSet<String>| -> Vec<String> {
            let Some(month) = own.1.strip_suffix(" stock").filter(|_| own.0 == "step") else {
                return Vec::new();
            };
            keys.iter()
                .filter(|k| raw.stock_months.get(*k).is_some_and(|m| m == month))
                .cloned()
                .collect()
        };
        let writes = LinkMode::of(state.info("mode")) == LinkMode::Write;
        if writes {
            self.same_codes(units, report);
        }
        // Both programs give the next inventory number, and here no two assets share one.
        for unit in units.iter().filter(|u| u.own.0 == "asset") {
            let Cell::Text(number) = unit.rows[0].cell("NRINV") else {
                continue;
            };
            let theirs = raw.inventory.get(letters(number).trim());
            if theirs.is_some_and(|n| Some(n) != state.numbers.get(&unit.own)) {
                report.blocked.push(format!(
                    "Nr. inv. {number} este în SAGA C al altei imobilizări decât {}. Schimbați \
                     numărul aici și reluați",
                    unit.title
                ));
            }
        }
        let mut numbers = Numbering::new(state.numbers.clone(), raw.last);
        let mut books = Books::new(source);
        let returns = returns_of(source)?;
        let mut seen: HashSet<&Own> = HashSet::new();
        for (at, unit) in units.iter().enumerate() {
            seen.insert(&unit.own);
            let now = seal(unit, &state.numbers);
            let was = state.own.get(&unit.own);
            let same = was.is_some_and(|w| w.whole == now.whole);
            // Only its entries stand there: SAGA cannot give the document back.
            let bare = unit.own.0 == "document" && unit.rows.iter().all(|r| r.table == "REGISTRU");
            if same && !bare {
                continue;
            }
            let mut theirs: BTreeSet<String> = now
                .keys
                .iter()
                .chain(was.map_or(&[][..], |w| &w.keys))
                .filter(|k| found.keys.contains(*k))
                .cloned()
                .collect();
            theirs.extend(of_step(&unit.own, &found.keys));
            if same && theirs.is_empty() {
                continue;
            }
            if let Some(key) = theirs.first() {
                // Only what the programs work out changed here: theirs comes, and it is worked
                // out again after that.
                if !bare && was.is_some_and(|w| w.core == now.core) {
                    continue;
                }
                // Both may have done the same.
                let known = numbers.known.len();
                let mut writer = Writer::new(&mut books, &mut numbers);
                writer.claim(units);
                writer.write(unit)?;
                let saved = (unit.own.0 == RETURN).then(|| {
                    let there = returns.get(&unit.own.1).cloned().unwrap_or_default();
                    different_rows(&unit.rows[0], &there)
                });
                // One that was typed in both programs is asked about even when nothing differs.
                let equal = writer.commands.is_empty()
                    && !twins.contains_key(&unit.own)
                    && saved.as_ref().is_none_or(Vec::is_empty);
                if equal && numbers.known.len() == known {
                    continue;
                }
                numbers = Numbering::new(state.numbers.clone(), raw.last);
                let mut differ = versions(&mut Writer::new(&mut books, &mut numbers), unit)?;
                differ.extend(saved.unwrap_or_default());
                if same && bare {
                    differ.insert(
                        0,
                        Version {
                            what: "Ce este".to_owned(),
                            here: "documentul întreg, cu liniile lui".to_owned(),
                            there: "numai articolele lui contabile".to_owned(),
                        },
                    );
                }
                let there = how_there(key);
                if was.is_none() && there == "nou" && matches!(unit.own.0, "partner" | "item") {
                    let title = &raw.keys[key].1;
                    let name =
                        |title: &str| title.split_once(' ').map(|t| letters(t.1).to_lowercase());
                    if name(title) != name(&unit.title) {
                        let code = key.split_once(' ').map_or("", |k| k.1);
                        report.blocked.push(format!(
                            "Codul {code} este nou în amândouă programele: aici „{}”, în SAGA C \
                             „{title}”. Schimbați codul aici și reluați",
                            unit.title
                        ));
                        continue;
                    }
                }
                let mark = format!("{} {}", unit.own.0, unit.own.1);
                match keep.get(&mark) {
                    Some(Keep::Here) => {
                        found.keys.retain(|k| !theirs.contains(k));
                        if !writes {
                            report.notes.push(format!(
                                "{} rămâne aici cum este, iar în SAGA C cum este acolo: legătura \
                                 este pe „Numai citire”",
                                unit.title
                            ));
                        }
                    }
                    Some(Keep::Saga) => continue,
                    None => {
                        report.conflicts.push(Conflict {
                            key: mark,
                            what: unit.title.clone(),
                            here: match was {
                                None => "nou",
                                Some(_) if same => "document întreg",
                                Some(_) => "schimbat",
                            },
                            there,
                            versions: differ,
                        });
                        continue;
                    }
                }
            }
            if now.only_here {
                let cells = &unit.rows[0].cells;
                let validated = cells.iter().any(|c| c.0 == "VALIDAT" && c.1 != Cell::Null);
                if writes && unit.own == opening_own() && was.is_some() {
                    report.blocked.push(
                        "Soldurile preluate în cursul anului au fost schimbate aici, iar ele nu \
                         pot trece în SAGA C. Schimbați-le și acolo, în „Preluare date contabile”, \
                         sau puneți legătura pe „Numai citire”"
                            .to_owned(),
                    );
                } else if writes && (validated || state.numbers.contains_key(&unit.own)) {
                    report.blocked.push(format!(
                        "{} nu poate trece în SAGA C. Devalidați documentul aici și faceți-l în \
                         SAGA C, sau puneți legătura pe „Numai citire”",
                        unit.title
                    ));
                }
                continue;
            }
            found.own.push(at);
        }
        let mut gone: Vec<(&Own, &Seal)> = state
            .own
            .iter()
            .filter(|(own, _)| !seen.contains(own))
            .collect();
        gone.sort_by(|a, b| a.0.cmp(b.0));
        for (own, was) in gone {
            let mut theirs: BTreeSet<String> = was
                .keys
                .iter()
                .filter(|k| found.keys.contains(*k))
                .cloned()
                .collect();
            theirs.extend(of_step(own, &found.keys));
            if !theirs.is_empty() {
                if theirs.iter().all(|k| how_there(k) == "șters") {
                    continue;
                }
                let mark = format!("{} {}", own.0, own.1);
                match keep.get(&mark) {
                    Some(Keep::Here) => found.keys.retain(|k| !theirs.contains(k)),
                    Some(Keep::Saga) => continue,
                    None => {
                        report.conflicts.push(Conflict {
                            key: mark,
                            what: was.title.clone(),
                            here: "șters",
                            there: "schimbat",
                            versions: Vec::new(),
                        });
                        continue;
                    }
                }
            }
            if was.only_here && !state.numbers.contains_key(own) {
                // It was never there.
                continue;
            }
            if was.only_here && writes {
                report.blocked.push(format!(
                    "{} a fost șters aici, dar ștergerea lui nu poate trece în SAGA C. \
                     Ștergeți-l și acolo",
                    was.title
                ));
                continue;
            }
            found.own_gone.push(own.clone());
        }
        self.still_used(state, raw, units, keep, &mut found, report);
        for area in &AREAS {
            let Some((here, there)) = state.areas.get(area.name) else {
                continue;
            };
            if raw.area(area) == *there {
                continue;
            }
            if areas_here.get(area.name) != Some(here) {
                let mark = format!("parte {}", area.name);
                match keep.get(&mark) {
                    Some(Keep::Here) => continue,
                    Some(Keep::Saga) => (),
                    None => {
                        report.conflicts.push(Conflict {
                            key: mark,
                            what: capital(area.name),
                            here: "schimbat",
                            there: "schimbat",
                            versions: Vec::new(),
                        });
                        continue;
                    }
                }
            }
            found.areas.insert(area.name);
        }
        Ok(found)
    }

    /// Two codes that SAGA cannot tell apart would be one record there.
    fn same_codes(&self, units: &[Unit], report: &mut SagaSync) {
        let mut codes: HashMap<String, &Unit> = HashMap::new();
        for unit in units {
            let Some(row) = unit.rows.first() else {
                continue;
            };
            let Some((kind, column)) = by_code(row.table) else {
                continue;
            };
            let Cell::Text(code) = row.cell(column) else {
                continue;
            };
            if let Some(other) = codes.insert(code_key(kind, code), unit)
                && other.own.0 == unit.own.0
            {
                report.blocked.push(format!(
                    "„{}” și „{}” au coduri pe care SAGA C nu le deosebește (literele mari și \
                     diacriticele). Schimbați unul dintre ele",
                    other.title, unit.title
                ));
            }
        }
    }

    /// What SAGA took away and records that stay here still name.
    fn still_used(
        &self,
        state: &State,
        raw: &Raw,
        units: &[Unit],
        keep: &HashMap<String, Keep>,
        found: &mut Differences,
        report: &mut SagaSync,
    ) {
        let taken = |key: &str| state.theirs.contains_key(key) && !raw.keys.contains_key(key);
        let gone: BTreeSet<String> = found.keys.iter().filter(|k| taken(k)).cloned().collect();
        if gone.is_empty() {
            return;
        }
        let writes = LinkMode::of(state.info("mode")) == LinkMode::Write;
        let mut used: BTreeSet<String> = BTreeSet::new();
        let mut paid: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (at, unit) in units.iter().enumerate() {
            let own = keys_of(unit, &state.numbers);
            if own.iter().any(|k| found.keys.contains(k)) {
                continue;
            }
            for row in &unit.rows {
                used.extend(codes_in(row));
                if matches!(row.table, "NOTE_FACTURI" | "NOTE_FACTURI_VAL")
                    && let Cell::Of(document) = row.cell("ID_FACTURA")
                    && let Some(number) = state.numbers.get(document)
                    && gone.contains(&number.to_string())
                {
                    paid.entry(number.to_string()).or_default().push(at);
                }
            }
        }
        for (at, unit) in units.iter().enumerate() {
            let own = keys_of(unit, &state.numbers);
            if by_code(unit.rows.first().map_or("", |r| r.table)).is_some() {
                if let Some(key) = own.iter().find(|k| gone.contains(*k) && used.contains(*k)) {
                    found.keys.remove(key);
                    report.notes.push(format!(
                        "{} a fost șters în SAGA C, dar înregistrări de aici îl folosesc: rămâne",
                        unit.title
                    ));
                    if writes && !found.own.contains(&at) {
                        found.own.push(at);
                    }
                }
                continue;
            }
            let Some((_, payments)) = own.iter().find_map(|k| paid.get_key_value(k)) else {
                continue;
            };
            // Only a payment of this document alone can go with it. A storno, or a payment of
            // several documents, is a record that the user has to undo himself.
            let other = payments.iter().map(|at| &units[*at]).find(|payment| {
                let settles = |row: &&Row| matches!(row.table, "NOTE_FACTURI" | "NOTE_FACTURI_VAL");
                payment.own.0 != "note"
                    || !payment
                        .rows
                        .iter()
                        .filter(settles)
                        .all(|row| *row.cell("ID_FACTURA") == Cell::Of(unit.own.clone()))
            });
            let mark = format!("{} {}", unit.own.0, unit.own.1);
            match (keep.get(&mark), other) {
                (Some(Keep::Here), _) => {
                    found.keys.retain(|k| !own.contains(k));
                    if writes && !found.own.contains(&at) {
                        found.own.push(at);
                    }
                }
                (Some(Keep::Saga), Some(other)) => report.blocked.push(format!(
                    "{} a fost șters în SAGA C, dar aici îl stinge {}. Desfaceți întâi această \
                     legătură aici și reluați, sau alegeți „Rămâne cea de aici”",
                    unit.title, other.title
                )),
                (Some(Keep::Saga), None) => {
                    // The payment goes with the document that it paid.
                    found.own.retain(|own| !payments.contains(own));
                    found.dropped.extend(payments);
                }
                (None, _) => {
                    // One question for one document.
                    report.conflicts.retain(|c| c.key != mark);
                    report.conflicts.push(Conflict {
                        key: mark,
                        what: unit.title.clone(),
                        here: "plătit",
                        there: "șters",
                        versions: payments
                            .iter()
                            .map(|at| Version {
                                what: "Stins de".to_owned(),
                                here: units[*at].title.clone(),
                                there: String::new(),
                            })
                            .collect(),
                    });
                }
            }
        }
        found.own.sort_unstable();
    }

    fn describe(
        &self,
        state: &State,
        raw: &Raw,
        units: &[Unit],
        differences: &Differences,
        report: &mut SagaSync,
    ) {
        let first = state.theirs.is_empty();
        for at in &differences.own {
            let unit = &units[*at];
            let how = if state.own.contains_key(&unit.own) {
                "schimbat"
            } else {
                "nou"
            };
            report.to_saga.push(Moved {
                what: unit.title.clone(),
                how,
            });
        }
        let mut stay = 0;
        for own in &differences.own_gone {
            // A code in the lists can stand in other rows of SAGA: it stays there.
            if matches!(own.0, "account" | "partner" | "warehouse" | "item") {
                stay += 1;
                continue;
            }
            let what = state
                .own
                .get(own)
                .map_or_else(String::new, |s| s.title.clone());
            report.to_saga.push(Moved {
                what, how: "șters"
            });
        }
        report.to_saga_count = report.to_saga.len();
        report.to_saga.truncate(NAMED);
        if stay > 0 {
            report.notes.push(format!(
                "Coduri șterse aici, care rămân în listele din SAGA C: {stay}"
            ));
        }
        if first {
            report.from_saga_count = raw.keys.len();
            return;
        }
        let mut stock = 0;
        for key in &differences.keys {
            let (how, title) = match (state.theirs.get(key), raw.keys.get(key)) {
                (None, Some(now)) => ("nou", &now.1),
                (Some(was), None) => ("șters", &was.1),
                (_, Some(now)) => ("schimbat", &now.1),
                (None, None) => continue,
            };
            if key.starts_with('S') {
                stock += 1;
                continue;
            }
            let what = if title.is_empty() {
                format!("Înregistrarea {key}")
            } else {
                title.clone()
            };
            report.from_saga.push(Moved { what, how });
        }
        if stock > 0 {
            report.from_saga.push(Moved {
                what: format!("Descărcarea stocului: {stock} documente"),
                how: "schimbat",
            });
        }
        let mut areas: Vec<_> = differences.areas.iter().collect();
        areas.sort_unstable();
        for area in areas {
            report.from_saga.push(Moved {
                what: capital(area),
                how: "schimbat",
            });
        }
        report.from_saga_count = report.from_saga.len();
        report.from_saga.truncate(NAMED);
    }

    fn moved_settings(
        &self,
        state: &State,
        here: &HashMap<String, String>,
        theirs: &HashMap<String, String>,
        keep: &HashMap<String, Keep>,
        report: &mut SagaSync,
    ) -> Vec<(String, String)> {
        let first = state.theirs.is_empty();
        let mut moved: Vec<(String, String)> = Vec::new();
        let mut only_here = 0;
        for (key, value) in theirs {
            // The settings that no database of SAGA carries stay as they are.
            if key != merge::METHOD && !super::rest::carries(key) {
                continue;
            }
            let own = here.get(key);
            if first {
                moved.push((key.clone(), value.clone()));
                continue;
            }
            let changed_here = own != state.settings.get(&format!("{OURS}{key}"));
            if state.settings.get(key).is_none_or(|was| was == value) {
                only_here += usize::from(changed_here && own != Some(value));
                continue;
            }
            if changed_here && own != Some(value) {
                let mark = format!("setare {key}");
                match keep.get(&mark) {
                    Some(Keep::Here) => continue,
                    Some(Keep::Saga) => (),
                    None => {
                        report.conflicts.push(Conflict {
                            key: mark,
                            what: format!("Setarea „{}”", setting_name(key)),
                            here: "schimbat",
                            there: "schimbat",
                            versions: vec![Version {
                                what: "Valoare".to_owned(),
                                here: setting_value(own.map_or("", String::as_str)),
                                there: setting_value(value),
                            }],
                        });
                        continue;
                    }
                }
            }
            moved.push((key.clone(), value.clone()));
        }
        if only_here > 0 {
            report
                .only_here
                .push(format!("setări schimbate numai aici: {only_here}"));
        }
        moved.sort_unstable();
        moved
    }

    /// Keeps the database of SAGA as it was before the first change of the day.
    fn keep_before(&self, folder: &Path, file: &Path) -> Result<()> {
        let kept = folder.join(BEFORE);
        fs::create_dir_all(&kept)?;
        // The first of the day stays; the one from just before the write is always the last.
        let part = kept.join("lucru.fdb");
        own_copy(file, &part)?;
        fs::rename(&part, kept.join("ultima.fdb"))?;
        let today = kept.join(format!(
            "cont_baza-{}.fdb",
            chrono::Local::now().format("%Y-%m-%d")
        ));
        if !today.is_file() {
            own_copy(file, &part)?;
            fs::rename(&part, &today)?;
        }
        let mut days: Vec<PathBuf> = fs::read_dir(&kept)?
            .flatten()
            .map(|e| e.path())
            // The one of today stays, whatever the clock said on other days.
            .filter(|p| p.extension().is_some_and(|e| e == "fdb") && *p != today)
            .filter(|p| p.file_name().is_some_and(|n| n != "ultima.fdb"))
            .collect();
        days.sort();
        while days.len() >= DAYS {
            fs::remove_file(days.remove(0))?;
        }
        Ok(())
    }
}

impl State {
    fn their_table(&self, table: &str) -> Option<String> {
        self.info.get(&format!("tabela {table}")).cloned()
    }
}

fn changed_meanwhile() -> Error {
    Error::Refused(
        "Baza de date s-a schimbat în timpul sincronizării. Închideți SAGA C și reluați: nu s-a \
         scris nimic în ea",
    )
}

/// `3607` is version 3.0.607.
pub(super) fn version_name(version: i64) -> String {
    if version == 0 {
        return "necunoscută".to_owned();
    }
    format!("{}.0.{}", version / 1000, version % 1000)
}

#[cfg(test)]
thread_local! {
    /// The next change of the database fails, as when SAGA holds it.
    pub(super) static CUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The step that changes the database of SAGA: the finished copy takes its place whole.
fn swap(ready: &Path, file: &Path) -> Result<()> {
    #[cfg(test)]
    if CUT.take() {
        return Err(Error::Refused("tăiat"));
    }
    fs::rename(ready, file).map_err(|_| {
        Error::Refused(
            "Baza de date este folosită de SAGA C. Închideți programul SAGA C și reluați \
             sincronizarea: modificările de aici așteaptă",
        )
    })
}

/// Removes what a synchronization keeps only until it is finished.
fn forget_unfinished(folder: &Path, file: &Path) {
    for left in [folder.join(NEXT), folder.join(UNSENT), beside(file)] {
        remove(&left);
    }
}

/// Removes a file of ours. Windows does not remove one that is marked as read only.
fn remove(file: &Path) {
    if file.is_file() {
        let _ = unlock(file);
        let _ = fs::remove_file(file);
    }
}

/// A copy that this program can write, whatever the file is marked as.
fn own_copy(from: &Path, to: &Path) -> Result<()> {
    remove(to);
    fs::copy(from, to)?;
    unlock(to)
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(letters).collect())
}

pub(super) fn unlock(file: &Path) -> Result<()> {
    let mut rights = fs::metadata(file)?.permissions();
    if rights.readonly() {
        #[allow(clippy::permissions_set_readonly_false)]
        rights.set_readonly(false);
        fs::set_permissions(file, rights)?;
    }
    Ok(())
}

/// Puts the finished copy beside the database, with its rights, so that the change itself is
/// one step.
fn place(copy: &Path, ready: &Path, file: &Path) -> Result<()> {
    remove(ready);
    let placed = (|| {
        fs::copy(copy, ready)?;
        fs::set_permissions(ready, fs::metadata(file)?.permissions())?;
        fs::File::open(ready)?.sync_all().or_else(|e| {
            // Windows syncs only what is open for writing; the copy is whole there already.
            if cfg!(windows) { Ok(()) } else { Err(e) }
        })
    })();
    placed.map_err(|error: std::io::Error| {
        remove(ready);
        if error.kind() == std::io::ErrorKind::StorageFull {
            Error::Refused(
                "Nu mai este loc pe discul pe care este SAGA C. Faceți loc pe el și reluați: \
                 nu s-a schimbat nimic în SAGA C",
            )
        } else {
            Error::Refused("Dosarul societății din SAGA C nu poate fi scris de acest program")
        }
    })
}

/// Records that are new in both programs and are the same one: a document with the same number,
/// date and partner, or an entry with the same number, date, accounts and sums. Gives the
/// number that SAGA has for each of ours.
fn twins(state: &State, raw: &Raw, source: &Source, units: &[Unit]) -> Result<HashMap<Own, i64>> {
    let fold = |text: &str| letters(text).trim().to_lowercase();
    let mut titles: HashMap<String, Vec<i64>> = HashMap::new();
    let mut notes: HashMap<i64, Vec<String>> = HashMap::new();
    for (key, (_, title)) in &raw.keys {
        let Ok(number) = key.parse::<i64>() else {
            continue;
        };
        if state.theirs.contains_key(key) {
            continue;
        }
        if title.starts_with("Articolul contabil") {
            notes.insert(number, Vec::new());
        } else if !title.is_empty() {
            titles.entry(fold(title)).or_default().push(number);
        }
    }
    let mut found = HashMap::new();
    let new: Vec<&Unit> = units
        .iter()
        .filter(|u| !state.numbers.contains_key(&u.own) && !state.own.contains_key(&u.own))
        .collect();
    if new.is_empty() {
        return Ok(found);
    }
    let fact =
        |day: String, number: String, debit: String, credit: String, bani: i64, text: String| {
            // Without a number, what it says has to be the same too.
            let text = if number.is_empty() {
                text
            } else {
                String::new()
            };
            format!("{day}|{number}|{debit}|{credit}|{bani}|{text}")
        };
    source.read("REGISTRU", |r| {
        if r.text("TIP") != "S"
            && let Some(facts) = notes.get_mut(&r.int("ID_NOTA"))
        {
            facts.push(fact(
                r.date("DATA").map(|d| d.to_string()).unwrap_or_default(),
                fold(&r.text("NDP")),
                r.text("CONT_D"),
                r.text("CONT_C"),
                r.money("SUMA")?.bani(),
                fold(&r.text("EXPLICATIE")),
            ));
        }
        Ok(())
    })?;
    let mut by_facts: HashMap<Vec<String>, Vec<i64>> = HashMap::new();
    for (number, mut facts) in notes {
        facts.sort_unstable();
        by_facts.entry(facts).or_default().push(number);
    }
    for unit in new {
        let place = match unit.own.0 {
            "document" | "stock" => titles.get_mut(&fold(&unit.title)),
            "note" => {
                let mut facts: Vec<String> = unit
                    .rows
                    .iter()
                    .filter(|r| r.table == "REGISTRU")
                    .map(|row| {
                        let text = |column: &str| match row.cell(column) {
                            Cell::Text(text) => letters(text).trim().to_owned(),
                            Cell::Day(day) => day.to_string(),
                            _ => String::new(),
                        };
                        let bani = match row.cell("SUMA") {
                            Cell::Number(n, _) => *n,
                            _ => 0,
                        };
                        fact(
                            text("DATA"),
                            text("NDP").to_lowercase(),
                            text("CONT_D"),
                            text("CONT_C"),
                            bani,
                            text("EXPLICATIE").to_lowercase(),
                        )
                    })
                    .collect();
                facts.sort_unstable();
                by_facts.get_mut(&facts)
            }
            _ => None,
        };
        if let Some(number) = place.and_then(Vec::pop) {
            found.insert(unit.own.clone(), number);
        }
    }
    Ok(found)
}

/// What settles each document of SAGA.
fn settled(source: &Source) -> Result<HashMap<i64, i64>> {
    let mut sums: HashMap<i64, i64> = HashMap::new();
    for table in ["NOTE_FACTURI", "NOTE_FACTURI_VAL"] {
        source.read(table, |r| {
            *sums.entry(r.int("ID_FACTURA")).or_default() += r.money("SUMA")?.bani();
            Ok(())
        })?;
    }
    Ok(sums)
}

/// A document with something to pay.
struct Owed {
    id: i64,
    /// What is owed without the corrections, before any payment.
    net: i64,
    /// What is taken off without an entry on the account of the document: by hand, or by a
    /// link of SAGA to a note that books something else.
    corrected: i64,
}

/// By the numbers of SAGA.
fn owed(conn: &Connection, numbers: &HashMap<Own, i64>) -> Result<BTreeMap<i64, Owed>> {
    let mut read = conn.prepare(
        "SELECT d.id, coalesce(x.owed, d.owed),
             (SELECT coalesce(sum(coalesce(f.amount, y.amount)), 0)
              FROM payment y LEFT JOIN payment_fx f ON f.payment = y.id
              WHERE y.document = d.id AND y.entry IS NULL AND y.other = d.id)
         FROM document d LEFT JOIN document_fx x ON x.document = d.id
         WHERE d.owed IS NOT NULL",
    )?;
    let rows = read.query_map([], |r| {
        let (owed, corrected): (i64, i64) = (r.get(1)?, r.get(2)?);
        Ok(Owed {
            id: r.get(0)?,
            net: owed - corrected,
            corrected,
        })
    })?;
    let mut all = BTreeMap::new();
    for row in rows {
        let row = row?;
        if let Some(number) = numbers.get(&Own::of("document", row.id)) {
            all.insert(*number, row);
        }
    }
    Ok(all)
}

/// Takes off again what a document has lost of the corrections of SAGA, so that only what the
/// user changed counts as a change.
fn put_back(row: &mut Row, numbers: &HashMap<Own, i64>, lost: &HashMap<i64, i64>) -> bool {
    let Some((_, key, unpaid)) = HEADS.iter().find(|h| h.0 == row.table) else {
        return false;
    };
    let sum = match row.cell(key) {
        Cell::Of(own) => numbers.get(own).and_then(|number| lost.get(number)),
        _ => None,
    };
    let Some(sum) = sum else { return false };
    let mut any = false;
    for (name, cell) in &mut row.cells {
        if (name == unpaid || *name == "DATORAT")
            && let Cell::Number(n, _) = cell
        {
            *n -= sum;
            any = true;
        }
    }
    any
}

/// The rows of a return that are not the same in both programs, the first ones.
fn different_rows(row: &Row, there: &BTreeMap<String, String>) -> Vec<Version> {
    let here: BTreeMap<&str, &str> = row
        .cells
        .iter()
        .filter_map(|(_, cell)| match cell {
            Cell::Text(text) => text.split_once(": "),
            _ => None,
        })
        .collect();
    // A row without sums is kept there and not here.
    let shown = |sums: Option<&str>| {
        sums.filter(|s| *s != "0 / 0")
            .unwrap_or_default()
            .to_owned()
    };
    let names: BTreeSet<&str> = here
        .keys()
        .copied()
        .chain(there.keys().map(String::as_str))
        .collect();
    names
        .into_iter()
        .map(|name| Version {
            what: format!("Rândul {name}, valoare / TVA"),
            here: shown(here.get(name).copied()),
            there: shown(there.get(name).map(String::as_str)),
        })
        .filter(|v| v.here != v.there)
        .take(10)
        .collect()
}

/// The corrections of a document here that stand in the takeover too.
fn same_corrections(
    here: &Connection,
    id: i64,
    there: &Connection,
    other: i64,
) -> Result<Vec<i64>> {
    let rows = |conn: &Connection, document: i64| -> Result<Vec<(i64, String, i64)>> {
        let mut read = conn.prepare_cached(
            "SELECT id, date, amount FROM payment
             WHERE document = ?1 AND entry IS NULL AND other = ?1 ORDER BY id",
        )?;
        let rows = read.query_map([document], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    };
    let mut own = rows(here, id)?;
    let mut same = Vec::new();
    for (_, date, amount) in rows(there, other)? {
        if let Some(at) = own.iter().position(|o| (&o.1, o.2) == (&date, amount)) {
            same.push(own.remove(at).0);
        }
    }
    Ok(same)
}

/// The rows of the returns 300 of SAGA, by month, as [`Maker`] writes ours.
fn returns_of(source: &Source) -> Result<HashMap<String, BTreeMap<String, String>>> {
    let mut all: HashMap<String, BTreeMap<String, String>> = HashMap::new();
    source.read("D300", |r| {
        if let Some(month) = month_of(r, "LUNA", "an") {
            let whole = |sum: crate::money::Money| sum.bani() / 100;
            let sums = format!(
                "{} / {}",
                whole(r.money("VALOARE")?),
                whole(r.money("TVA")?)
            );
            let rows = all.entry(month.to_string()).or_default();
            rows.entry(r.text("RAND")).or_insert(sums);
        }
        Ok(())
    })?;
    Ok(all)
}

/// The commands that set what is unpaid of each document in the copy: what is owed, without
/// all that settles it there.
fn unpaid(
    before: &Source,
    copy: &Source,
    units: &[Unit],
    sent: &HashSet<&Own>,
    numbers: &HashMap<Own, i64>,
    state: &State,
) -> Result<Vec<String>> {
    let (was, is) = (settled(before)?, settled(copy)?);
    // What our own books say of the documents that were sent.
    let bani = |cell: &Cell| match cell {
        Cell::Number(n, _) => *n,
        _ => 0,
    };
    let mut ours: HashMap<i64, i64> = HashMap::new();
    let rows = |all: bool| {
        let units = units.iter().filter(move |u| all || sent.contains(&u.own));
        units.flat_map(|u| &u.rows)
    };
    for row in rows(false) {
        // A transport invoice stands with the goods, under a number of its own.
        if let Some((_, key, column)) = HEADS.iter().find(|h| h.0 == row.table)
            && let Cell::Of(own) = row.cell(key)
            && let Some(number) = numbers.get(own)
        {
            ours.insert(*number, bani(row.cell(column)));
        }
    }
    for row in rows(true) {
        if matches!(row.table, "NOTE_FACTURI" | "NOTE_FACTURI_VAL")
            && let Cell::Of(own) = row.cell("ID_FACTURA")
            && let Some(number) = numbers.get(own)
            && let Some(owed) = ours.get_mut(number)
        {
            *owed += bani(row.cell("SUMA"));
        }
    }
    // What is unpaid here is already without the links that came as corrections.
    for (number, owed) in &mut ours {
        *owed += state.corrected(*number);
    }
    let of = |sums: &HashMap<i64, i64>, number: i64| sums.get(&number).copied().unwrap_or(0);
    let mut commands = Vec::new();
    for (table, key, column) in HEADS {
        let mut earlier: HashMap<i64, i64> = HashMap::new();
        before.read(table, |r| {
            earlier.insert(r.int(key), r.money(column)?.bani());
            Ok(())
        })?;
        copy.read(table, |r| {
            let number = r.int(key);
            let owed = match (ours.get(&number), earlier.get(&number)) {
                (Some(owed), _) => *owed,
                (None, Some(unpaid)) => unpaid + of(&was, number),
                (None, None) => return Ok(()),
            };
            let right = owed - of(&is, number);
            if !r.text("VALIDAT").is_empty() && right != r.money(column)?.bani() {
                let sign = if right < 0 { "-" } else { "" };
                let (whole, part) = (right.unsigned_abs() / 100, right.unsigned_abs() % 100);
                commands.push(format!(
                    "UPDATE {table} SET {column} = {sign}{whole}.{part:02} WHERE {key} = {number};"
                ));
            }
            Ok(())
        })?;
    }
    Ok(commands)
}

/// The codes of the lists that a row names.
fn codes_in(row: &Row) -> Vec<String> {
    let mut codes = Vec::new();
    for (name, cell) in &row.cells {
        let Cell::Text(text) = cell else { continue };
        let kinds: &[&str] = match (*name, row.table) {
            ("CONT", "CONTURI") | ("COD", "FURNIZORI" | "CLIENTI" | "ARTICOLE") => &[],
            ("COD", "GESTIUNI" | "GESTIUNI_GV") => &[],
            ("COD", "INTRARI" | "INTRD" | "INTRARI_ASOC") => &["furnizor"],
            ("COD", "IESIRI" | "EXPORT") => &["client"],
            ("COD", "REGISTRU") => &["furnizor", "client"],
            ("COD" | "COD_ART" | "COD_ART2", _) => &["articol"],
            ("OPERATIE", "ART_ANTE") => &["articol"],
            ("GESTIUNE" | "GESTIUNE1" | "GESTIUNE2", _) | ("LOCATIE", "PVR") => &["gestiune"],
            ("CONT_INCH" | "ANALITIC", _) => &["cont"],
            (name, _) if name.starts_with("CONT") || name.starts_with("ID_CONT") => &["cont"],
            (name, _) if name.starts_with("GLOB_") => &["cont"],
            _ => &[],
        };
        codes.extend(kinds.iter().map(|kind| code_key(kind, text)));
    }
    codes
}

/// How a setting is called on the screens.
fn setting_name(key: &str) -> &str {
    match key {
        "vat" => "Perioada fiscală TVA",
        "result_closing" => "Închiderea cheltuielilor și veniturilor",
        "result_account" => "Contul de închidere a cheltuielilor și veniturilor",
        "cumulated_markup" => "Formula cu rulaje cumulate pentru gestiunile global-valorice",
        "treasury" => "Conturi de casă, bancă și deconturi",
        "start_month" => "Luna de început",
        merge::METHOD => "Metoda de descărcare din stoc",
        "payroll.accounts" | "payroll.bases" | "payroll.kinds" => "Configurare salarii",
        key => key.strip_prefix("option.").unwrap_or(key),
    }
}

fn setting_value(value: &str) -> String {
    match value {
        "monthly" => "lunar",
        "quarterly" => "trimestrial",
        "none" => "neplătitor",
        "1" => "da",
        "0" => "nu",
        other => other,
    }
    .to_owned()
}

/// How long the texts of SAGA can be, for the columns here that hold them. A text that was
/// cut there is still the one from here. Accounts, codes and tax codes are never cut: a shorter
/// one there is another one.
fn lengths(theirs: &Source) -> HashMap<(&'static str, &'static str), Vec<(&'static str, usize)>> {
    /// The table and the column here; the kind of record, the table and the column there.
    type Kept = (
        &'static str,
        &'static str,
        &'static [(&'static str, &'static str, &'static str)],
    );
    const TEXTS: [Kept; 38] = [
        ("account", "name", &[("", "CONTURI", "DENUMIRE")]),
        ("agent", "name", &[("", "IESIRI", "DEN_AGENT")]),
        (
            "partner",
            "name",
            &[("S", "FURNIZORI", "DENUMIRE"), ("C", "CLIENTI", "DENUMIRE")],
        ),
        (
            "partner",
            "address",
            &[("S", "FURNIZORI", "ADRESA"), ("C", "CLIENTI", "ADRESA")],
        ),
        (
            "partner",
            "city",
            &[
                ("S", "FURNIZORI", "LOCALITATE"),
                ("C", "CLIENTI", "LOCALITATE"),
            ],
        ),
        (
            "partner",
            "county",
            &[("S", "FURNIZORI", "JUDET"), ("C", "CLIENTI", "JUDET")],
        ),
        (
            "partner",
            "bank",
            &[("S", "FURNIZORI", "BANCA"), ("C", "CLIENTI", "BANCA")],
        ),
        (
            "partner",
            "phone",
            &[("S", "FURNIZORI", "TEL"), ("C", "CLIENTI", "TEL")],
        ),
        (
            "partner",
            "email",
            &[("S", "FURNIZORI", "EMAIL"), ("C", "CLIENTI", "EMAIL")],
        ),
        (
            "partner",
            "trade_register",
            &[("S", "FURNIZORI", "REG_COM"), ("C", "CLIENTI", "REG_COM")],
        ),
        (
            "partner",
            "notes",
            &[("S", "FURNIZORI", "INF_SUPL"), ("C", "CLIENTI", "INF_SUPL")],
        ),
        ("partner", "delegate", &[("C", "CLIENTI", "DELEGAT")]),
        ("partner", "id_series", &[("C", "CLIENTI", "BI_SERIE")]),
        ("partner", "id_number", &[("C", "CLIENTI", "BI_NUMAR")]),
        ("partner", "id_issuer", &[("C", "CLIENTI", "BI_POL")]),
        ("partner", "vehicle", &[("C", "CLIENTI", "MASINA")]),
        ("item", "name", &[("", "ARTICOLE", "DENUMIRE")]),
        ("item", "unit", &[("", "ARTICOLE", "UM")]),
        ("item", "notes", &[("", "ARTICOLE", "TEXT_SUPL")]),
        (
            "warehouse",
            "name",
            &[
                ("", "GESTIUNI", "DENUMIRE"),
                ("", "GESTIUNI_GV", "DENUMIRE"),
            ],
        ),
        (
            "warehouse",
            "keeper",
            &[
                ("", "GESTIUNI", "GESTIONAR"),
                ("", "GESTIUNI_GV", "GESTIONAR"),
            ],
        ),
        (
            "document",
            "number",
            &[
                ("in", "INTRARI", "NR_INTRARE"),
                ("out", "IESIRI", "NR_IESIRE"),
            ],
        ),
        (
            "document",
            "notes",
            &[
                ("in", "INTRARI", "INF_SUPLM"),
                ("out", "IESIRI", "INF_SUPLM"),
            ],
        ),
        ("document_line", "name", &[("", "INTR_DET", "DENUMIRE")]),
        ("document_line", "unit", &[("", "INTR_DET", "UM")]),
        (
            "document_line",
            "notes",
            &[("", "INTR_DET", "TEXT_SUPL"), ("", "IES_DET", "TEXT_SUPL")],
        ),
        (
            "stock_doc",
            "number",
            &[
                ("transfer", "TRANSFERURI", "NR"),
                ("consumption", "BONURI", "NR"),
                ("use", "BONURI", "NR"),
                ("production", "PRED_DET", "NR"),
                ("count", "INVENTAR", "NR"),
                ("scrap", "CASARE", "NR"),
                ("price", "PV_PV", "NR_INT"),
            ],
        ),
        (
            "stock_doc",
            "notes",
            &[
                ("transfer", "TRANSFERURI", "EXPLICATIE"),
                ("consumption", "BONURI", "EXPLICATIE"),
                ("use", "BONURI", "EXPLICATIE"),
                ("production", "PRED_DET", "EXPLICATIE"),
                ("count", "INVENTAR", "EXPLICATIE"),
                ("scrap", "CASARE", "EXPLICATIE"),
            ],
        ),
        ("stock_line", "notes", &[("", "BON_DET", "EXPLICATIE")]),
        ("entry", "document", &[("", "REGISTRU", "NDP")]),
        ("entry", "explanation", &[("", "REGISTRU", "EXPLICATIE")]),
        (
            "entry",
            "header_explanation",
            &[("", "REGISTRU", "EXPLICATIE")],
        ),
        ("asset", "name", &[("", "PVR", "DENUMIRE")]),
        ("asset", "document", &[("", "PVR", "NR")]),
        ("asset_event", "document", &[("", "PVR_DET", "NR")]),
        ("asset_event", "note", &[("", "PVR_DET", "DENUMIRE")]),
        ("deferral", "number", &[("", "CV_AVANS", "NR_DOC")]),
        ("deferral", "notes", &[("", "CV_AVANS", "EXPLICATIE")]),
    ];
    let of = |there: &[(&'static str, &'static str, &'static str)]| {
        let lengths = there.iter();
        lengths
            .filter_map(|(kind, table, column)| Some((*kind, theirs.text_length(table, column)?)))
            .collect()
    };
    TEXTS
        .iter()
        .map(|(table, column, there)| ((*table, *column), of(there)))
        .collect()
}

/// Refuses when the copy changed anywhere but in the records that were sent.
fn only_ours_changed(
    before: &Raw,
    after: &Raw,
    state: &State,
    differences: &Differences,
    units: &[Unit],
    numbers: &HashMap<Own, i64>,
) -> Result<()> {
    let mut ours: BTreeSet<String> = BTreeSet::new();
    let mut months: BTreeSet<&str> = BTreeSet::new();
    for at in &differences.own {
        ours.extend(keys_of(&units[*at], numbers));
        months.extend(units[*at].own.1.strip_suffix(" stock"));
        if let Some(was) = state.own.get(&units[*at].own) {
            ours.extend(was.keys.iter().cloned());
        }
    }
    for own in &differences.own_gone {
        months.extend(own.1.strip_suffix(" stock"));
        if let Some(was) = state.own.get(own) {
            ours.extend(was.keys.iter().cloned());
        }
    }
    let changed: BTreeSet<&String> = before
        .keys
        .keys()
        .chain(after.keys.keys())
        .filter(|key| before.keys.get(*key).map(|k| &k.0) != after.keys.get(*key).map(|k| &k.0))
        .filter(|key| !ours.contains(*key))
        .filter(|key| {
            let month = before
                .stock_months
                .get(*key)
                .or(after.stock_months.get(*key));
            !month.is_some_and(|m| months.contains(m.as_str()))
        })
        .collect();
    if let Some(key) = changed.first() {
        let title = before.keys.get(*key).or(after.keys.get(*key));
        return Err(Error::Rule(format!(
            "Sincronizarea s-a oprit și nu a schimbat nimic: scrierea ar fi atins și altceva în \
             SAGA C ({})",
            title.map_or(key.as_str(), |t| t.1.as_str())
        )));
    }
    let tables = before.tables.keys().chain(after.tables.keys());
    for table in tables {
        if before.tables.get(table) != after.tables.get(table) {
            return Err(Error::Rule(format!(
                "Sincronizarea s-a oprit și nu a schimbat nimic: scrierea ar fi atins și tabela \
                 {table} din SAGA C"
            )));
        }
    }
    Ok(())
}

/// The records behind the marks that changed, on both sides. Records that share a mark go
/// together.
#[allow(clippy::too_many_arguments)]
fn select(
    differences: &Differences,
    units: &[Unit],
    known: &HashMap<Own, i64>,
    their_units: &[Unit],
    their_numbers: &HashMap<Own, i64>,
    first: bool,
    settings: Vec<(String, String)>,
    theirs: &Source,
) -> Selection {
    let mut selection = Selection {
        all: first,
        areas: differences.areas.clone(),
        method: first || settings.iter().any(|(key, _)| key == merge::METHOD),
        settings: settings
            .into_iter()
            .filter(|(key, _)| key != merge::METHOD)
            .collect(),
        lengths: lengths(theirs),
        ..Selection::default()
    };
    let here: Vec<(&Unit, BTreeSet<String>)> =
        units.iter().map(|u| (u, keys_of(u, known))).collect();
    let there: Vec<(&Unit, BTreeSet<String>)> = their_units
        .iter()
        .map(|u| (u, keys_of(u, their_numbers)))
        .collect();
    let mut keys = differences.keys.clone();
    loop {
        let before = keys.len();
        for (_, own) in here.iter().chain(&there) {
            if own.iter().any(|k| keys.contains(k)) {
                keys.extend(own.iter().cloned());
            }
        }
        if keys.len() == before {
            break;
        }
    }
    let dropped: HashSet<&Own> = differences
        .dropped
        .iter()
        .map(|at| &units[*at].own)
        .collect();
    for (side, heads, ours) in [
        (&here, &mut selection.gone, true),
        (&there, &mut selection.come, false),
    ] {
        for (unit, own) in side {
            if !own.iter().any(|k| keys.contains(k)) && !(ours && dropped.contains(&unit.own)) {
                continue;
            }
            let table = match unit.own.0 {
                "document" => Some("document"),
                "stock" => Some("stock_doc"),
                "partner" => Some("partner"),
                "warehouse" => Some("warehouse"),
                "item" => Some("item"),
                "account" => Some("account"),
                "asset" => Some("asset"),
                "asset event" => Some("asset_event"),
                "deferral" => Some("deferral"),
                RETURN => Some("d300_saved"),
                "month" => {
                    selection.months.insert(unit.own.1.clone());
                    None
                }
                LOCK => {
                    selection.lock = true;
                    None
                }
                _ => None,
            };
            if let Some(table) = table {
                let value = match unit.own.1.parse() {
                    Ok(number) if table != "account" => Value2::Number(number),
                    _ => Value2::Text(unit.own.1.clone()),
                };
                heads.entry(table).or_default().insert(value);
                // The transport invoices typed in a purchase go with it.
                let typed = unit.typed();
                let typed = typed.iter().filter_map(|own| own.1.parse().ok());
                heads
                    .entry(table)
                    .or_default()
                    .extend(typed.map(Value2::Number));
            }
            let entries = unit.entries.iter().map(|e| Value2::Number(*e));
            heads.entry("entry").or_default().extend(entries);
        }
    }
    for key in &keys {
        if let Some(month) = key.strip_prefix("luna ") {
            selection.months.insert(month.to_owned());
        }
        selection.lock |= key == "blocare";
    }
    let mut ours: HashMap<(&str, i64), i64> = HashMap::new();
    for (own, number) in known {
        if let Ok(id) = own.1.parse() {
            ours.insert((own.0, *number), id);
        }
    }
    for (kind, table) in [
        ("document", "document"),
        ("line", "document_line"),
        ("stock", "stock_doc"),
        ("stock line", "stock_line"),
        ("asset", "asset"),
        ("asset event", "asset_event"),
        ("deferral", "deferral"),
    ] {
        let map = their_numbers
            .iter()
            .filter(|(own, _)| own.0 == kind)
            .filter_map(|(own, number)| Some((own.1.parse().ok()?, *ours.get(&(kind, *number))?)))
            .collect();
        selection.known.insert(table, map);
    }
    selection
}

/// Does the merge in one transaction, and leaves the mark of the synchronization.
fn bring(
    target: &mut Connection,
    theirs: &Connection,
    selection: &Selection,
    actor: &Actor,
    mark: &str,
) -> Result<Merged> {
    target.pragma_update(None, "foreign_keys", false)?;
    let tx = target.transaction()?;
    let triggers = super::books::pause_history(&tx)?;
    let done = merge::merge(&tx, theirs, selection)?;
    for trigger in triggers {
        tx.execute_batch(&trigger)?;
    }
    log(&tx, actor, "sincronizare cu SAGA C", mark)?;
    tx.commit()?;
    let broken: Option<String> = target
        .query_row("PRAGMA foreign_key_check", [], |r| r.get(0))
        .optional()?;
    if let Some(table) = broken {
        return Err(Error::Invalid(format!("Legături rupte în tabela {table}")));
    }
    target.pragma_update(None, "foreign_keys", true)?;
    Ok(done)
}

/// The numbers of SAGA for the records of the merged books.
fn renumber(
    known: &mut HashMap<Own, i64>,
    units: &[Unit],
    their_numbers: &HashMap<Own, i64>,
    their_entries: &Numbers,
    raw: &Raw,
    merged: &Merged,
) {
    for (own, number) in their_numbers {
        let table = match own.0 {
            "document" => "document",
            "line" => "document_line",
            "stock" => "stock_doc",
            "stock line" | "stock line out" => "stock_line",
            "asset" => "asset",
            "asset event" => "asset_event",
            "deferral" => "deferral",
            _ => continue,
        };
        if let (Ok(old), Some(map)) = (own.1.parse::<i64>(), merged.maps.get(table))
            && let Some(new) = map.get(&old)
        {
            known.insert(Own::of(own.0, *new), *number);
        }
    }
    let mut notes: HashMap<i64, i64> = HashMap::new();
    if let Some(map) = merged.maps.get("entry") {
        for (entry, note) in &their_entries.entries {
            if let Some(new) = map.get(entry) {
                notes.insert(*new, *note);
            }
        }
    }
    for unit in units {
        if matches!(unit.own.0, "note" | "payroll" | "step")
            && let Some(note) = unit.entries.iter().find_map(|e| notes.get(e))
        {
            known.insert(unit.own.clone(), *note);
        }
    }
    let typed: Vec<Own> = units.iter().flat_map(Unit::typed).collect();
    let present: HashSet<&Own> = units.iter().map(|u| &u.own).chain(&typed).collect();
    known.retain(|own, _| {
        let apart = ["asset", "asset event", "deferral"].contains(&own.0);
        !(apart || matches!(own.0, "note" | "payroll" | "step" | "document" | "stock"))
            || present.contains(own)
    });
    known.extend(raw.steps.iter().map(|(own, n)| (own.clone(), *n)));
}

/// The facts of the rows of a record that both programs must agree on.
fn facts(
    units: &[Unit],
    numbers: &HashMap<Own, i64>,
    skipped: &HashSet<Own>,
) -> (BTreeMap<String, Vec<String>>, BTreeSet<String>) {
    let mut all: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut free = BTreeSet::new();
    // The entries of the stock are compared month by month: the two programs do not put them
    // under the same documents.
    let stock = |row: &Row| match (row.table, row.cell("TIP"), row.cell("DATA")) {
        ("REGISTRU", Cell::Text(mark), Cell::Day(day)) if mark == "S" => {
            Some(format!("stocul din {}", day.format("%m.%Y")))
        }
        _ => None,
    };
    for unit in units {
        if skipped.contains(&unit.own) {
            free.extend(keys_of(unit, numbers));
            free.extend(unit.rows.iter().filter_map(stock));
            continue;
        }
        for row in &unit.rows {
            let columns: &[&str] = match row.table {
                "REGISTRU" => &["DATA", "CONT_D", "CONT_C", "SUMA"],
                "MISCARI" => &["DATA", "COD_ART", "GESTIUNE", "CANTITATE"],
                "INTRARI" | "IESIRI" => &["DATA", "TOTAL", "NEACHITAT"],
                "INTRD" => &["DATA", "TOTAL", "VAL_VAL", "NEACHITAT_VAL"],
                "EXPORT" => &["DATA", "BAZA_TVA", "TVA", "VAL_VAL", "NEACHITAT"],
                "INTRARI_ASOC" => &["DATA", "TOTAL", "NEACHITAT_VAL"],
                "CONTURI" => &["DEB_INIT", "CRED_INIT", "DEB_PREC", "CRED_PREC"],
                "PV_PV" => &["DATA", "COD", "PV_VECHI", "PV_NOU"],
                "CASARE" => &["DATA", "VALOARE"],
                "CASARE_DET" => &["COD", "CANTITATE"],
                "PVR" => &["DATA", "NRINV", "VAL", "VAL_ZI", "VALRAM", "DUR_RAM"],
                "PVR_DET" => &["DATA", "TIP", "VALOARE"],
                "CV_AVANS" => &["DATA", "VALOARE", "VAL_RAM", "DUR_RAM"],
                "ART_ANTE" => &["COD_ART", "OPERATIE", "CANTITATE"],
                _ => continue,
            };
            if row.table == "CONTURI" && columns.iter().all(|c| *row.cell(c) == Cell::Null) {
                continue;
            }
            let own = match row.table {
                "CONTURI" | "ART_ANTE" => keys_of(unit, numbers).pop_first(),
                _ => numbers.get(&unit.own).map(ToString::to_string),
            };
            let key = match (row.table, row.cell("ID_NOTA")) {
                ("REGISTRU", Cell::Of(note)) => {
                    stock(row).or_else(|| numbers.get(note).map(ToString::to_string))
                }
                _ => own,
            };
            let text: Vec<String> = columns
                .iter()
                .map(|c| match row.cell(c) {
                    Cell::Null => "0".to_owned(),
                    Cell::Text(t) => letters(t).trim().to_uppercase(),
                    Cell::Number(n, places) => {
                        let ten = 10_u64.pow(u32::from(*places));
                        format!(
                            "{}{}.{:0w$}",
                            if *n < 0 { "-" } else { "" },
                            n.unsigned_abs() / ten,
                            n.unsigned_abs() % ten,
                            w = usize::from(*places)
                        )
                    }
                    Cell::Day(day) => day.to_string(),
                    Cell::Of(own) => format!("{own:?}"),
                })
                .collect();
            all.entry(key.unwrap_or_else(|| format!("fără număr: {}", unit.title)))
                .or_default()
                .push(format!("{} {}", row.table, text.join(" ")));
        }
    }
    for rows in all.values_mut() {
        rows.sort_unstable();
    }
    (all, free)
}

/// Refuses when an entry, a movement of the stock or the sum of a document is not the same on
/// both sides.
pub(super) fn compare(
    units: &[Unit],
    numbers: &HashMap<Own, i64>,
    their_units: &[Unit],
    their_numbers: &HashMap<Own, i64>,
    unsent: &HashSet<Own>,
    mut free: BTreeSet<String>,
) -> Result<()> {
    let (here, own) = facts(units, numbers, unsent);
    free.extend(own);
    let (there, _) = facts(their_units, their_numbers, &HashSet::new());
    let titles = |key: &str| {
        let named = |(units, numbers): (&[Unit], &HashMap<Own, i64>)| {
            units
                .iter()
                .find(|u| keys_of(u, numbers).contains(key))
                .map(|u| u.title.clone())
        };
        named((units, numbers))
            .or_else(|| named((their_units, their_numbers)))
            .unwrap_or_else(|| key.to_owned())
    };
    let mut different = Vec::new();
    for key in here.keys().chain(there.keys()).collect::<BTreeSet<_>>() {
        if free.contains(key) || here.get(key) == there.get(key) {
            continue;
        }
        // Without a payment that stays here, a document is unpaid in the other program.
        if !unsent.is_empty() && only_unpaid(here.get(key), there.get(key)) {
            continue;
        }
        let shown = |rows: Option<&Vec<String>>, other: Option<&Vec<String>>| {
            let rows: Vec<&str> = rows
                .into_iter()
                .flatten()
                .filter(|r| !other.is_some_and(|o| o.contains(r)))
                .take(3)
                .map(String::as_str)
                .collect();
            if rows.is_empty() {
                "nimic".to_owned()
            } else {
                rows.join("; ")
            }
        };
        different.push(format!(
            "{}: aici {}, în SAGA C {}",
            titles(key),
            shown(here.get(key), there.get(key)),
            shown(there.get(key), here.get(key))
        ));
    }
    if different.is_empty() {
        return Ok(());
    }
    let more = different.len().saturating_sub(10);
    different.truncate(10);
    if more > 0 {
        different.push(format!("și încă {more}"));
    }
    different.insert(
        0,
        "Sincronizarea s-a oprit și nu a schimbat nimic: registrele nu ar fi fost la fel după ea"
            .to_owned(),
    );
    Err(super::stopped(different))
}

fn only_unpaid(here: Option<&Vec<String>>, there: Option<&Vec<String>>) -> bool {
    let cut = |rows: Option<&Vec<String>>| -> Vec<String> {
        rows.into_iter()
            .flatten()
            .map(|r| {
                let head = r.split(' ').next().unwrap_or_default();
                if ["INTRARI", "IESIRI", "INTRD", "EXPORT", "INTRARI_ASOC"].contains(&head) {
                    r.rsplit_once(' ').map_or(r.as_str(), |p| p.0).to_owned()
                } else {
                    r.clone()
                }
            })
            .collect()
    };
    cut(here) == cut(there)
}
