//! Brings into the books here what changed in SAGA C, and only that. The books of the other
//! side come from a whole takeover of its database; of them, the records that changed there
//! take the place of those here, under the numbers that they have here.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use super::script::letters;
use crate::{Error, Result};

/// A part of the books that SAGA keeps apart from the documents and the journal: it goes over
/// as a whole.
pub(super) struct Area {
    pub name: &'static str,
    /// Tables here.
    pub here: &'static [&'static str],
    /// Tables there.
    pub there: &'static [&'static str],
}

pub(super) const AREAS: [Area; 12] = [
    Area {
        name: "salariați și salarii",
        here: &[
            "work_point",
            "hour_kind",
            "award_kind",
            "bonus",
            "bonus_rule",
            "rest_hour_base",
            "employee",
            "employee_detail",
            "employee_activity",
            "employee_bonus",
            "employee_bonus_term",
            "dependant",
            "leave",
            "retention",
            "sick_leave",
            "sick_payer",
            "sick_initial",
            "payroll",
            "payroll_line",
            "payroll_item",
            "payroll_part",
            "payroll_activity",
            "payroll_overtime",
            "payroll_retention",
            "payroll_hour",
            "payroll_entry",
            "payroll_ticket",
            "payroll_conditions",
            "payroll_declared",
            "payroll_extra",
            "payroll_sick",
            "award",
            "income_payroll",
            "income_line",
            "payroll_income",
            "income_entry",
            "income_record",
            "work_norm",
            "work_record",
            "per_diem",
            "per_diem_payment",
        ],
        there: &[
            "SPORURI",
            "SPORURI_CONF",
            "SALARIATI",
            "SAL_GR",
            "INTRETINUTI",
            "CON_O",
            "RETINERI",
            "CONCEDII",
            "STATE",
            "CALCULE",
            "OSUP_C",
            "PRIME_C",
            "PONTAJ",
            "OSUP_ST",
            "PRIME_S",
            "TICHETE",
            "CALCULE_COL",
            "ZILIERI",
            "NORME",
            "NORME_CAL",
            "DIURNE",
        ],
    },
    Area {
        name: "efecte de plată",
        here: &["instrument", "instrument_settlement"],
        there: &["CEC", "NOTE_CECURI"],
    },
    Area {
        name: "mașini și foi de parcurs",
        here: &["vehicle", "vehicle_paper", "trip", "trip_leg"],
        there: &["MASINI", "ASIGURARI", "FOI"],
    },
    Area {
        name: "comenzi și contracte",
        here: &[
            "contract_type",
            "contract",
            "contract_line",
            "installment",
            "trade_order",
            "order_line",
            "order_line_tag",
            "order_consumption",
            "order_link",
            "production_order",
            "production_handover",
        ],
        there: &[
            "COM_M",
            "COMENZI",
            "COMENZI_DET",
            "FACT_COMENZI",
            "CONTRACTE_TIP",
            "CONTRACTE",
            "CONTRACTE_DET",
            "CONTR_DET",
            "C_FACTURI",
        ],
    },
    Area {
        name: "alerte",
        here: &["reminder", "permanent_alert"],
        there: &["ALARME", "ALARME_CONF"],
    },
    Area {
        name: "acționari și filiale",
        here: &["shareholder", "branch"],
        there: &["B_ACT", "FILIALE"],
    },
    Area {
        name: "articole alternative în rețete",
        here: &["recipe_alternative"],
        there: &["ART_A_DET"],
    },
    Area {
        name: "prețuri și coduri pe clienți",
        here: &["item_code", "item_price"],
        there: &["ART_CL", "ART_CLG"],
    },
    Area {
        name: "adrese de livrare",
        here: &["delivery_place"],
        there: &["CL_ADR"],
    },
    Area {
        name: "tipuri de articole",
        here: &["item_type"],
        there: &["ART_TIP"],
    },
    Area {
        name: "conturi SAF-T și istoricul e-Factura",
        here: &["saft_account_code", "efactura_event"],
        there: &["SAFT_CONTURI", "EFACT_IST"],
    },
    Area {
        name: "reevaluări",
        here: &["revalued_document"],
        there: &["DC", "DC_DET"],
    },
];

/// Lists that only grow: a record of SAGA that is not here is added.
/// The way goods leave the stock is a setting that has a table of its own.
pub(super) const METHOD: &str = "stock_method";

const LISTS: [&str; 4] = ["grp", "agent", "lot", "asset_class"];

/// The rows that belong to a record, by the column that names it. The first column that is not
/// empty counts.
const PARTS: [(&str, &[(&str, &str)]); 53] = [
    ("opening", &[("account", "account")]),
    ("cash_vat_partner", &[("partner", "partner")]),
    ("item_flag", &[("item", "item")]),
    ("document_line", &[("document", "document")]),
    ("document_fx", &[("document", "document")]),
    ("associated_document", &[("document", "document")]),
    ("sale_extra", &[("document", "document")]),
    ("sale_excise", &[("document", "document")]),
    ("tariff_position", &[("document", "document")]),
    ("tariff_vat", &[("position", "tariff_position")]),
    ("line_fx", &[("line", "document_line")]),
    ("line_activity", &[("line", "document_line")]),
    ("line_project", &[("line", "document_line")]),
    ("line_lot", &[("line", "document_line")]),
    ("line_part", &[("line", "document_line")]),
    ("line_pick", &[("line", "document_line")]),
    ("line_serial", &[("line", "document_line")]),
    ("note_link", &[("line", "document_line")]),
    ("sgr_line", &[("line", "document_line")]),
    ("stock_line", &[("doc", "stock_doc")]),
    ("stock_line_activity", &[("line", "stock_line")]),
    ("stock_line_project", &[("line", "stock_line")]),
    ("stock_line_lot", &[("line", "stock_line")]),
    ("stock_line_part", &[("line", "stock_line")]),
    ("stock_line_pick", &[("line", "stock_line")]),
    ("stock_serial", &[("line", "stock_line")]),
    ("production_line", &[("line", "stock_line")]),
    ("transfer_price", &[("line", "stock_line")]),
    ("production_long", &[("doc", "stock_doc")]),
    ("count_type", &[("doc", "stock_doc")]),
    ("stock_doc_lot", &[("doc", "stock_doc")]),
    ("stock_doc_part", &[("line", "stock_doc")]),
    ("stock_doc_serial", &[("doc", "stock_doc")]),
    ("stock_doc_employee", &[("doc", "stock_doc")]),
    ("sale_production", &[("doc", "stock_doc")]),
    ("entry_fx", &[("entry", "entry")]),
    ("document_entry", &[("entry", "entry")]),
    ("stock_entry_sale", &[("entry", "entry")]),
    ("payment", &[("entry", "entry"), ("other", "document")]),
    ("payment_fx", &[("payment", "payment")]),
    ("payment_vat", &[("payment", "payment")]),
    ("closing_entry", &[("entry", "entry")]),
    ("trade_step_entry", &[("entry", "entry")]),
    ("recipe", &[("item", "item")]),
    ("recipe_place", &[("item", "item")]),
    ("asset_flag", &[("asset", "asset")]),
    ("asset_depreciation", &[("entry", "entry")]),
    ("asset_revaluation", &[("event", "asset_event")]),
    ("asset_event_entry", &[("entry", "entry")]),
    ("deferral_posting", &[("deferral", "deferral")]),
    ("d300_row", &[("period", "d300_saved")]),
    ("closing_step", &[]),
    ("trade_step", &[]),
];

/// The tables with the records themselves.
const HEADS: [&str; 11] = [
    "account",
    "partner",
    "warehouse",
    "item",
    "document",
    "stock_doc",
    "entry",
    "asset",
    "asset_event",
    "deferral",
    "d300_saved",
];

/// The records that change, by table and number (the symbol of an account).
pub(super) type Heads = HashMap<&'static str, HashSet<Value2>>;

/// A value that can be looked up.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Value2 {
    Nothing,
    Number(i64),
    Text(String),
}

impl From<&Value> for Value2 {
    fn from(value: &Value) -> Self {
        match value {
            Value::Integer(n) => Value2::Number(*n),
            Value::Text(t) => Value2::Text(t.clone()),
            #[allow(clippy::cast_possible_truncation)]
            Value::Real(r) => Value2::Number((r * 1e6) as i64),
            Value::Blob(b) => Value2::Text(format!("{b:?}")),
            Value::Null => Value2::Nothing,
        }
    }
}

/// Columns that SAGA has no place for: they stay as they are here when the record comes.
const ONLY_HERE: [(&str, &[&str]); 15] = [
    ("sale_extra", &["receipt_made", "mailed"]),
    ("employee", &["id_card_by", "id_card_date"]),
    (
        "employee_detail",
        &["previous_years", "previous_months", "previous_days"],
    ),
    ("employee_activity", &["share"]),
    (
        "work_point",
        &["siruta", "tax_code", "county", "city", "address"],
    ),
    ("hour_kind", &["percent", "at_night", "blocked"]),
    (
        "award_kind",
        &["cas", "cass", "tax", "cam", "percent", "blocked"],
    ),
    ("contract_type", &["penalty_net"]),
    ("payroll", &["minimum_wage"]),
    ("payroll_ticket", &["occasion", "note"]),
    ("order_line_tag", &["activity", "sale_price"]),
    ("sick_leave", &["national_programme"]),
    ("instrument", &["notes"]),
    ("asset_event", &["months"]),
    ("d300_saved", &["refund"]),
];

/// Records that no synchronization takes away on its own, only because something that they
/// name is gone.
const RECORDS: [&str; 11] = [
    "document",
    "document_line",
    "stock_doc",
    "stock_line",
    "entry",
    "payment",
    "partner",
    "item",
    "asset",
    "asset_event",
    "deferral",
];

/// What is to change here.
#[derive(Default)]
pub(super) struct Selection {
    /// Everything that SAGA keeps.
    pub all: bool,
    /// The months up to which the books are locked.
    pub lock: bool,
    /// Records here that go, or are replaced.
    pub gone: Heads,
    /// Records of the takeover that come.
    pub come: Heads,
    /// Months whose closing changed.
    pub months: HashSet<String>,
    pub areas: HashSet<&'static str>,
    pub settings: Vec<(String, String)>,
    /// How goods leave the stock, month by month.
    pub method: bool,
    /// The lengths of the texts there, by the table and the column here, each with the kind of
    /// record that it is for (empty: for all).
    pub lengths: HashMap<(&'static str, &'static str), Vec<(&'static str, usize)>>,
    /// Documents of which only the sum to pay and its corrections come from there: their
    /// numbers here, with those in the takeover.
    pub corrected: BTreeMap<i64, i64>,
    /// The records of the takeover that are already here, by table: number there, number here.
    pub known: HashMap<&'static str, HashMap<i64, i64>>,
}

impl Selection {
    /// Is this document of ours replaced as a whole?
    pub fn takes_document(&self, id: i64) -> bool {
        let gone = self.gone.get("document");
        self.all || gone.is_some_and(|all| all.contains(&Value2::Number(id)))
    }
}

struct Shape {
    name: String,
    columns: Vec<String>,
    keys: Vec<usize>,
    /// The one numeric key, which the program gives.
    id: Option<usize>,
    parents: HashMap<usize, String>,
    unique: Vec<Vec<usize>>,
}

struct Content {
    rows: Vec<Vec<Value>>,
}

fn quoted(columns: &[String]) -> String {
    columns
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(", ")
}

fn shape(conn: &Connection, table: &str) -> Result<Shape> {
    let mut columns = Vec::new();
    let mut keys: Vec<(i64, usize)> = Vec::new();
    let mut number = false;
    let mut read = conn.prepare(&format!("PRAGMA table_info(\"{table}\")"))?;
    let mut rows = read.query([])?;
    while let Some(r) = rows.next()? {
        let at: i64 = r.get(5)?;
        if at > 0 {
            keys.push((at, columns.len()));
            number = r.get::<_, String>(2)? == "INTEGER";
        }
        columns.push(r.get(1)?);
    }
    keys.sort_unstable();
    let keys: Vec<usize> = keys.into_iter().map(|k| k.1).collect();
    let mut parents = HashMap::new();
    let mut read = conn.prepare(&format!("PRAGMA foreign_key_list(\"{table}\")"))?;
    let mut rows = read.query([])?;
    while let Some(r) = rows.next()? {
        let (parent, from): (String, String) = (r.get(2)?, r.get(3)?);
        // The rows of a payroll are named by payroll and employee together.
        let parent = match (parent.as_str(), from.as_str()) {
            ("payroll_line", "payroll") => "payroll".to_owned(),
            ("payroll_line", "employee") => "employee".to_owned(),
            _ => parent,
        };
        if let Some(at) = columns.iter().position(|c| *c == from) {
            parents.insert(at, parent);
        }
    }
    let mut unique = Vec::new();
    let mut read = conn.prepare(&format!("PRAGMA index_list(\"{table}\")"))?;
    let mut rows = read.query([])?;
    while let Some(r) = rows.next()? {
        let (index, only, origin, partial): (String, bool, String, bool) =
            (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?);
        if !only || partial || origin == "pk" {
            continue;
        }
        let mut names = conn.prepare(&format!("PRAGMA index_info(\"{index}\")"))?;
        let names: Vec<Option<String>> = names
            .query_map([], |r| r.get(2))?
            .collect::<rusqlite::Result<_>>()?;
        let places: Option<Vec<usize>> = names
            .iter()
            .map(|n| columns.iter().position(|c| Some(c) == n.as_ref()))
            .collect();
        unique.extend(places);
    }
    Ok(Shape {
        id: match keys.as_slice() {
            [only] if number && !parents.contains_key(only) => Some(*only),
            _ => None,
        },
        name: table.to_owned(),
        columns,
        keys,
        parents,
        unique,
    })
}

fn content(conn: &Connection, shape: &Shape) -> Result<Content> {
    let mut read = conn.prepare(&format!(
        "SELECT {} FROM \"{}\"",
        quoted(&shape.columns),
        shape.name
    ))?;
    let width = shape.columns.len();
    let rows = read.query_map([], |r| (0..width).map(|at| r.get(at)).collect())?;
    Ok(Content {
        rows: rows.collect::<rusqlite::Result<_>>()?,
    })
}

/// A sum over the rows of the tables of an area, whatever their order.
pub(super) fn seal_of(conn: &Connection, tables: &[&str]) -> Result<String> {
    let mut all: u128 = 0;
    for table in tables {
        let shape = shape(conn, table)?;
        for row in content(conn, &shape)?.rows {
            all = all.wrapping_add(super::link::sum(&format!("{table} {row:?}")));
        }
    }
    Ok(format!("{all:032x}"))
}

/// The numbers here of the records of the takeover.
#[derive(Default)]
pub(super) struct Merged {
    pub maps: HashMap<String, HashMap<i64, i64>>,
    /// Rows here that named a record that SAGA took away.
    pub dropped: BTreeMap<String, usize>,
}

struct Work<'a> {
    here: &'a Connection,
    selection: &'a Selection,
    merged: Merged,
    /// Ids of the rows that go and that come, for the tables that others stand under.
    gone: HashMap<String, HashSet<Value2>>,
    come: HashMap<String, HashSet<Value2>>,
    /// The months of the returns 300 that SAGA has.
    returns: HashSet<Value2>,
}

/// One table with what changes in it.
struct Change {
    shape: Shape,
    /// Keys of the rows that are taken out.
    out: Vec<Vec<Value>>,
    into: Vec<Vec<Value>>,
}

/// Puts the changed records of `there` in the place of those of `here`. The caller has a
/// transaction open, with the foreign keys off.
pub(super) fn merge(
    here: &Connection,
    there: &Connection,
    selection: &Selection,
) -> Result<Merged> {
    let mut returns = there.prepare("SELECT period FROM d300_saved")?;
    let returns = returns.query_map([], |r| r.get(0).map(Value2::Text))?;
    let mut work = Work {
        here,
        selection,
        merged: Merged::default(),
        gone: HashMap::new(),
        come: HashMap::new(),
        returns: returns.collect::<rusqlite::Result<_>>()?,
    };
    let mut changes = Vec::new();
    for table in order(here)? {
        changes.extend(work.table(there, &table)?);
    }
    for change in &changes {
        let keys: Vec<String> = change
            .shape
            .keys
            .iter()
            .enumerate()
            .map(|(n, at)| format!("\"{}\" IS ?{}", change.shape.columns[*at], n + 1))
            .collect();
        if change.shape.keys.is_empty() {
            // Such a table goes over as a whole.
            here.execute(&format!("DELETE FROM \"{}\"", change.shape.name), [])?;
            continue;
        }
        let mut delete = here.prepare(&format!(
            "DELETE FROM \"{}\" WHERE {}",
            change.shape.name,
            keys.join(" AND ")
        ))?;
        for key in &change.out {
            delete.execute(params_from_iter(key))?;
        }
    }
    for change in &changes {
        let marks: Vec<String> = (1..=change.shape.columns.len())
            .map(|n| format!("?{n}"))
            .collect();
        let mut insert = here.prepare(&format!(
            "INSERT INTO \"{}\" ({}) VALUES ({})",
            change.shape.name,
            quoted(&change.shape.columns),
            marks.join(", ")
        ))?;
        for row in &change.into {
            insert.execute(params_from_iter(row)).map_err(|error| {
                Error::Invalid(format!("Tabela {}: {error}", change.shape.name))
            })?;
        }
    }
    for (key, value) in &selection.settings {
        here.execute(
            "INSERT OR REPLACE INTO setting (key, value) VALUES (?1, ?2)",
            [key, value],
        )?;
    }
    for (own, other) in &selection.corrected {
        for (table, key) in [("document", "id"), ("document_fx", "document")] {
            let owed: Option<Option<i64>> = there
                .query_row(
                    &format!("SELECT owed FROM {table} WHERE {key} = ?1"),
                    [other],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(owed) = owed {
                here.execute(
                    &format!("UPDATE {table} SET owed = ?2 WHERE {key} = ?1"),
                    params![own, owed],
                )?;
            }
        }
    }
    work.tidy()?;
    Ok(work.merged)
}

/// Every table that a takeover fills, the parents before what stands under them.
fn order(conn: &Connection) -> Result<Vec<String>> {
    let mut names: Vec<&str> = LISTS.to_vec();
    names.extend(HEADS);
    names.push(METHOD);
    names.extend(PARTS.iter().map(|p| p.0));
    names.extend(AREAS.iter().flat_map(|a| a.here));
    let mut left: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for name in &names {
        let parents = shape(conn, name)?.parents.into_values();
        left.insert(
            (*name).to_owned(),
            parents
                .filter(|p| p != name && names.contains(&p.as_str()))
                .collect(),
        );
    }
    let mut order: Vec<String> = Vec::new();
    while !left.is_empty() {
        let next = left
            .iter()
            .find(|(_, parents)| parents.is_empty())
            .or_else(|| left.iter().next())
            .map(|(name, _)| name.clone())
            .unwrap_or_default();
        left.remove(&next);
        for parents in left.values_mut() {
            parents.remove(&next);
        }
        order.push(next);
    }
    Ok(order)
}

impl Work<'_> {
    fn table(&mut self, there: &Connection, table: &str) -> Result<Option<Change>> {
        let shape = shape(self.here, table)?;
        let own = content(self.here, &shape)?;
        let theirs = content(there, &shape)?;
        let area = AREAS
            .iter()
            .find(|a| a.here.contains(&table))
            .map(|a| self.selection.areas.contains(a.name));
        let mut mapped: Vec<Vec<Value>> = Vec::with_capacity(theirs.rows.len());
        // A row that names a record nobody knows here cannot stand here.
        let mut lost: HashSet<usize> = HashSet::new();
        for (at, row) in theirs.rows.iter().enumerate() {
            let mut row = row.clone();
            for (column, parent) in &shape.parents {
                if parent == table {
                    continue;
                }
                if let (Value::Integer(old), Some(map)) =
                    (&row[*column], self.merged.maps.get(parent))
                {
                    match map.get(old) {
                        Some(new) => row[*column] = Value::Integer(*new),
                        None => {
                            lost.insert(at);
                        }
                    }
                }
            }
            mapped.push(row);
        }
        let gone = self.chosen(&shape, &own, area, true);
        let mut come = self.chosen(&shape, &theirs, area, false);
        let ids = self.ids(&shape, &own, &theirs, &mapped, &gone, &come)?;
        if LISTS.contains(&table) {
            // What a list lacks here is added; the rest of it stays.
            let present: HashSet<Vec<Value2>> = own
                .rows
                .iter()
                .map(|r| shape.keys.iter().map(|k| Value2::from(&r[*k])).collect())
                .collect();
            come = (0..theirs.rows.len())
                .filter(|at| match (shape.id, ids.get(at)) {
                    (Some(_), Some(id)) => !present.contains(&vec![Value2::Number(*id)]),
                    _ => {
                        let row = &theirs.rows[*at];
                        let key = shape.keys.iter().map(|k| Value2::from(&row[*k])).collect();
                        !present.contains::<Vec<Value2>>(&key)
                    }
                })
                .collect();
        }
        if let Some(id) = shape.id {
            let mut map = HashMap::new();
            for (at, row) in theirs.rows.iter().enumerate() {
                if let (Value::Integer(old), Some(new)) = (&row[id], ids.get(&at)) {
                    map.insert(*old, *new);
                }
            }
            // The rows of a table can stand under each other.
            for (at, row) in mapped.iter_mut().enumerate() {
                for (column, parent) in &shape.parents {
                    if parent == table
                        && let Value::Integer(old) = row[*column]
                    {
                        row[*column] = map.get(&old).map_or(Value::Null, |n| Value::Integer(*n));
                    }
                }
                if table == "entry"
                    && let Some(column) = shape.columns.iter().position(|c| c == "compound")
                    && let Value::Integer(old) = row[column]
                {
                    match map.get(&old) {
                        Some(new) => row[column] = Value::Integer(*new),
                        None if come.contains(&at) => {
                            return Err(Error::Invalid("Articol compus fără cap".to_owned()));
                        }
                        None => (),
                    }
                }
                if let Some(new) = ids.get(&at) {
                    row[id] = Value::Integer(*new);
                }
            }
            self.merged.maps.insert(table.to_owned(), map);
        }
        // What stands under these rows goes and comes with them.
        if let [key] = shape.keys.as_slice() {
            let keys = |rows: &[Vec<Value>], which: &HashSet<usize>| {
                which
                    .iter()
                    .map(|at| Value2::from(&rows[*at][*key]))
                    .collect()
            };
            self.gone.insert(table.to_owned(), keys(&own.rows, &gone));
            self.come
                .insert(table.to_owned(), keys(&theirs.rows, &come));
        }
        if gone.is_empty() && come.is_empty() {
            return Ok(None);
        }
        self.change(shape, &own, &mapped, &gone, &come, &lost)
            .map(Some)
    }

    /// The rows of a table that go, or those that come.
    fn chosen(
        &self,
        shape: &Shape,
        content: &Content,
        area: Option<bool>,
        going: bool,
    ) -> HashSet<usize> {
        let table = shape.name.as_str();
        let all = 0..content.rows.len();
        if let Some(changed) = area {
            return if changed {
                all.collect()
            } else {
                HashSet::new()
            };
        }
        if LISTS.contains(&table) {
            return HashSet::new();
        }
        if going && self.selection.all && table.starts_with("d300_") {
            // A return that only stands here is not replaced by any other.
            let period = shape.columns.iter().position(|c| c == "period");
            return all
                .filter(|at| {
                    period.is_some_and(|p| {
                        self.returns.contains(&Value2::from(&content.rows[*at][p]))
                    })
                })
                .collect();
        }
        if self.selection.all || table == METHOD && self.selection.method {
            return all.collect();
        }
        if table == "closing_step" || table == "trade_step" {
            let place = |name: &str| shape.columns.iter().position(|c| c == name).unwrap_or(0);
            let (month, step) = (place("month"), place("step"));
            return all
                .filter(
                    |at| match (&content.rows[*at][month], &content.rows[*at][step]) {
                        (_, Value::Text(step)) if step == "month" => self.selection.lock,
                        (Value::Text(month), _) => self.selection.months.contains(month),
                        _ => false,
                    },
                )
                .collect();
        }
        let selection = self.selection;
        let heads = if going {
            &selection.gone
        } else {
            &selection.come
        };
        if HEADS.contains(&table) {
            let (Some(wanted), [key]) = (heads.get(table), shape.keys.as_slice()) else {
                return HashSet::new();
            };
            return all
                .filter(|at| wanted.contains(&Value2::from(&content.rows[*at][*key])))
                .collect();
        }
        let under = if going { &self.gone } else { &self.come };
        let Some((_, paths)) = PARTS.iter().find(|p| p.0 == table) else {
            return HashSet::new();
        };
        let place = |name: &str| shape.columns.iter().position(|c| c == name);
        let paths: Vec<(usize, &str)> = paths
            .iter()
            .filter_map(|(column, parent)| Some((place(column)?, *parent)))
            .collect();
        let corrected: HashSet<i64> = if going {
            selection.corrected.keys().copied().collect()
        } else {
            selection.corrected.values().copied().collect()
        };
        let correction = |row: &[Value]| {
            let (Some(document), Some(other), Some(entry)) =
                (place("document"), place("other"), place("entry"))
            else {
                return false;
            };
            row[entry] == Value::Null
                && row[other] == row[document]
                && matches!(row[document], Value::Integer(id) if corrected.contains(&id))
        };
        all.filter(|at| {
            let row = &content.rows[*at];
            if table == "payment" && correction(row) {
                return true;
            }
            paths
                .iter()
                .find(|(column, _)| row[*column] != Value::Null)
                .is_some_and(|(column, parent)| {
                    under
                        .get(*parent)
                        .is_some_and(|w| w.contains(&Value2::from(&row[*column])))
                })
        })
        .collect()
    }

    /// The number here of each row of the takeover: the one it has already, or a new one when
    /// it comes.
    fn ids(
        &self,
        shape: &Shape,
        own: &Content,
        theirs: &Content,
        mapped: &[Vec<Value>],
        gone: &HashSet<usize>,
        come: &HashSet<usize>,
    ) -> Result<HashMap<usize, i64>> {
        let Some(id) = shape.id else {
            return Ok(HashMap::new());
        };
        let table = shape.name.as_str();
        let number = |row: &[Value]| match row[id] {
            Value::Integer(n) => Some(n),
            _ => None,
        };
        let mut found: HashMap<usize, i64> = HashMap::new();
        let mut used: HashSet<i64> = HashSet::new();
        let present: HashSet<i64> = own.rows.iter().filter_map(|r| number(r)).collect();
        if let Some(known) = self.selection.known.get(table) {
            for (at, row) in theirs.rows.iter().enumerate() {
                if let Some(new) = number(row).and_then(|n| known.get(&n))
                    && present.contains(new)
                    && used.insert(*new)
                {
                    found.insert(at, *new);
                }
            }
        }
        // By what no two rows share, then by the whole content, and what is changed in part.
        let whole: Vec<usize> = (0..shape.columns.len()).filter(|c| *c != id).collect();
        let mut ways: Vec<Vec<usize>> = shape.unique.clone();
        ways.push(whole);
        ways.extend(near(shape));
        let certain = shape.unique.len();
        for (way, columns) in ways.into_iter().enumerate() {
            // Without a key, a record that comes can only be one of those that go.
            let facts = |row: &[Value], moves: bool| -> Vec<Value2> {
                let side = Value2::Number(i64::from(moves && way >= certain));
                let facts = columns.iter().map(|c| match &row[*c] {
                    Value::Text(t) => Value2::Text(letters(t).trim().to_lowercase()),
                    other => Value2::from(other),
                });
                std::iter::once(side).chain(facts).collect()
            };
            let mut free: HashMap<Vec<Value2>, Vec<i64>> = HashMap::new();
            for (at, row) in own.rows.iter().enumerate().rev() {
                if let Some(n) = number(row)
                    && !used.contains(&n)
                {
                    free.entry(facts(row, gone.contains(&at)))
                        .or_default()
                        .push(n);
                }
            }
            for (at, row) in mapped.iter().enumerate() {
                if found.contains_key(&at) {
                    continue;
                }
                if let Some(n) = free
                    .get_mut(&facts(row, come.contains(&at)))
                    .and_then(Vec::pop)
                {
                    used.insert(n);
                    found.insert(at, n);
                }
            }
        }
        let mut next = present.iter().max().copied().unwrap_or(0);
        let last: Option<i64> = self
            .here
            .query_row(
                "SELECT seq FROM sqlite_sequence WHERE name = ?1",
                [table],
                |r| r.get(0),
            )
            .ok();
        next = next.max(last.unwrap_or(0));
        let list = LISTS.contains(&table);
        for at in 0..theirs.rows.len() {
            if (come.contains(&at) || list) && !found.contains_key(&at) {
                next += 1;
                found.insert(at, next);
            }
        }
        Ok(found)
    }

    #[allow(clippy::too_many_arguments)]
    fn change(
        &mut self,
        shape: Shape,
        own: &Content,
        mapped: &[Vec<Value>],
        gone: &HashSet<usize>,
        come: &HashSet<usize>,
        lost: &HashSet<usize>,
    ) -> Result<Change> {
        let only_here = ONLY_HERE
            .iter()
            .find(|o| o.0 == shape.name)
            .map_or(&[][..], |o| o.1);
        let stays: Vec<bool> = shape
            .columns
            .iter()
            .map(|c| only_here.contains(&c.as_str()))
            .collect();
        let lengths: Vec<&[(&str, usize)]> = shape
            .columns
            .iter()
            .map(|c| {
                let all = self.selection.lengths.iter();
                let mut of = all.filter(|(k, _)| k.0 == shape.name && k.1 == c);
                of.next().map_or(&[][..], |(_, lengths)| lengths)
            })
            .collect();
        let kind = shape
            .columns
            .iter()
            .position(|c| c == "kind" || c == "direction");
        let key = |row: &[Value]| -> Vec<Value2> {
            shape.keys.iter().map(|k| Value2::from(&row[*k])).collect()
        };
        let before: HashMap<Vec<Value2>, &Vec<Value>> =
            own.rows.iter().map(|r| (key(r), r)).collect();
        let mut out: BTreeMap<Vec<Value2>, Vec<Value>> = BTreeMap::new();
        for at in gone {
            let row = &own.rows[*at];
            let values = shape.keys.iter().map(|k| row[*k].clone()).collect();
            out.insert(key(row), values);
        }
        let mut into = Vec::new();
        let mut order: Vec<usize> = come.iter().copied().collect();
        order.sort_unstable();
        for at in order {
            if lost.contains(&at) {
                if RECORDS.contains(&shape.name.as_str()) {
                    return Err(Error::Invalid(format!(
                        "Un rând nou din „{}” numește o înregistrare care nu există aici",
                        shape.name
                    )));
                }
                *self.merged.dropped.entry(shape.name.clone()).or_default() += 1;
                continue;
            }
            let mut row = mapped[at].clone();
            if !shape.keys.is_empty()
                && let Some(old) = before.get(&key(&row))
            {
                let kind = match kind.map(|k| &old[k]) {
                    Some(Value::Text(kind)) => kind.as_str(),
                    _ => "",
                };
                for (column, value) in row.iter_mut().enumerate() {
                    let was = &old[column];
                    let same = match (&*value, was) {
                        // The marks of the Romanian letters are lost there, and a text is cut
                        // where its column ends.
                        (Value::Text(new), Value::Text(was)) => {
                            let was = letters(was);
                            let cut = |(of, length): &(&str, usize)| {
                                let part: String = was.chars().take(*length).collect();
                                (of.is_empty() || *of == kind)
                                    && part.len() < was.len()
                                    && part.trim() == new.trim()
                            };
                            was.trim() == new.trim()
                                || !new.trim().is_empty() && lengths[column].iter().any(cut)
                        }
                        _ => false,
                    };
                    if same || stays[column] {
                        *value = was.clone();
                    }
                }
                let values = shape.keys.iter().map(|k| row[*k].clone()).collect();
                out.insert(key(&row), values);
            }
            into.push(row);
        }
        Ok(Change {
            shape,
            out: out.into_values().collect(),
            into,
        })
    }

    /// Takes away what still names a record that is not here any more.
    fn tidy(&mut self) -> Result<()> {
        for _ in 0..20 {
            let mut broken: BTreeSet<(String, i64)> = BTreeSet::new();
            {
                let mut read = self.here.prepare("PRAGMA foreign_key_check")?;
                let mut rows = read.query([])?;
                while let Some(r) = rows.next()? {
                    broken.insert((r.get(0)?, r.get(3)?));
                }
            }
            if broken.is_empty() {
                return Ok(());
            }
            for (table, number) in broken {
                self.unlink(&table, number)?;
            }
        }
        Err(Error::Invalid(
            "Legăturile dintre înregistrări nu au putut fi refăcute".to_owned(),
        ))
    }

    fn unlink(&mut self, table: &str, number: i64) -> Result<()> {
        let mut read = self
            .here
            .prepare(&format!("PRAGMA foreign_key_list(\"{table}\")"))?;
        let rows = read.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, String>(6)?,
            ))
        })?;
        let mut parent = String::new();
        let mut pairs = Vec::new();
        let mut cascade = false;
        for row in rows {
            let (id, to, from, key, action) = row?;
            if id == number {
                cascade = action == "CASCADE";
                pairs.push((from, key));
                parent = to;
            }
        }
        let keys = shape(self.here, &parent)?;
        let mut conditions = Vec::new();
        let mut set = Vec::new();
        let mut filled = Vec::new();
        for (n, (from, to)) in pairs.iter().enumerate() {
            let to = match to {
                Some(to) => to.clone(),
                None => keys
                    .keys
                    .get(n)
                    .map(|k| keys.columns[*k].clone())
                    .unwrap_or_default(),
            };
            filled.push(format!("c.\"{from}\" IS NOT NULL"));
            conditions.push(format!("p.\"{to}\" = c.\"{from}\""));
            set.push(from.clone());
        }
        let optional = {
            let mut read = self
                .here
                .prepare(&format!("PRAGMA table_info(\"{table}\")"))?;
            let required: Vec<String> = read
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(1)?,
                        r.get::<_, bool>(3)?,
                        r.get::<_, i64>(5)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .into_iter()
                .filter(|(_, not_null, key)| *not_null || *key > 0)
                .map(|(name, _, _)| name)
                .collect();
            !set.iter().any(|c| required.contains(c))
        };
        let orphan = format!(
            "{} AND NOT EXISTS (SELECT 1 FROM \"{parent}\" p WHERE {})",
            filled.join(" AND "),
            conditions.join(" AND ")
        );
        let count = if cascade || !optional {
            self.here
                .execute(&format!("DELETE FROM \"{table}\" AS c WHERE {orphan}"), [])?
        } else {
            let empty: Vec<String> = set.iter().map(|c| format!("\"{c}\" = NULL")).collect();
            self.here.execute(
                &format!(
                    "UPDATE \"{table}\" AS c SET {} WHERE {orphan}",
                    empty.join(", ")
                ),
                [],
            )?
        };
        if count > 0 && !self.selection.all && (RECORDS.contains(&table) || !optional && !cascade) {
            return Err(Error::Rule(format!(
                "În SAGA C a fost ștearsă o înregistrare din „{parent}” pe care o folosesc aici {count} \
                 rânduri din „{table}”. Schimbați întâi aceste înregistrări aici, sau refaceți-o în \
                 SAGA C. Nu s-a schimbat nimic"
            )));
        }
        *self.merged.dropped.entry(table.to_owned()).or_default() += count;
        Ok(())
    }
}

/// The columns that say which row it still is after a small change, for the rows whose number
/// other rows here name.
fn near(shape: &Shape) -> Vec<Vec<usize>> {
    let ways: &[&[&str]] = match shape.name.as_str() {
        "document" => &[&["direction", "number", "date", "partner"]],
        "stock_doc" => &[&["kind", "number", "date"]],
        "document_line" => &[
            &["document", "item", "name"],
            &["document", "name"],
            &["document"],
        ],
        "stock_line" => &[&["doc", "item"], &["doc"]],
        "entry" => &[
            &["date", "document", "debit", "credit", "amount"],
            &["date", "document", "debit", "credit"],
        ],
        "payment" => &[&["document", "entry"], &["document", "date", "amount"]],
        "reminder" | "instrument" | "contract" | "trade_order" | "deferral" => &[],
        _ => &[],
    };
    ways.iter()
        .filter_map(|names| {
            names
                .iter()
                .map(|n| shape.columns.iter().position(|c| c == n))
                .collect()
        })
        .collect()
}

/// Has this table a place in the merge?
#[cfg(test)]
pub(super) fn known(table: &str) -> bool {
    table == METHOD
        || LISTS.contains(&table)
        || HEADS.contains(&table)
        || PARTS.iter().any(|p| p.0 == table)
        || AREAS.iter().any(|a| a.here.contains(&table))
}
