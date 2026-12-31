//! Turns the rows of a record into the commands that bring the database of SAGA C to them.
//! Only what differs is written: a row that is already right is not touched.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::Datelike;

use super::read::Source;
use super::rows::rows_books::{OPENING_NOTE, opening_own};
use super::rows::{Cell, Own, Row, Unit};
use crate::firebird::Value;
use crate::{Error, Result};

/// A row of SAGA, by the names of its columns, without the empty ones.
pub(super) type Present = BTreeMap<String, Value>;

/// How the rows of a table are found again.
enum Found {
    /// One row, by these columns.
    One(&'static [&'static str]),
    /// The rows under one record, each with a number of its own.
    Lines(&'static str, &'static str),
    /// The rows under one record, which only their content tells apart.
    Bag(&'static str),
    /// The rows of an article or of a month, which have no number of their record.
    Set,
}

const TABLES: [(&str, Found); 36] = [
    ("CONTURI", Found::One(&["CONT"])),
    ("FURNIZORI", Found::One(&["COD"])),
    ("CLIENTI", Found::One(&["COD"])),
    ("GESTIUNI", Found::One(&["COD"])),
    ("GESTIUNI_GV", Found::One(&["COD"])),
    ("ARTICOLE", Found::One(&["COD"])),
    ("INTRARI", Found::One(&["ID_INTRARE"])),
    ("IESIRI", Found::One(&["ID_IESIRE"])),
    ("INTRD", Found::One(&["ID_INTRARE"])),
    ("EXPORT", Found::One(&["ID_IESIRE"])),
    ("TRANSFERURI", Found::One(&["ID"])),
    ("BONURI", Found::One(&["ID"])),
    ("PRED_DET", Found::One(&["ID"])),
    ("INVENTAR", Found::One(&["ID"])),
    ("INCHIDERI", Found::One(&["LUNA_I", "AN_I"])),
    ("SOCIET", Found::One(&[])),
    ("INTR_DET", Found::Lines("ID_INTRARE", "ID_U")),
    ("IES_DET", Found::Lines("ID_IESIRE", "ID_U")),
    ("INTRD_DET", Found::Lines("ID_INTRARE", "ID_U")),
    ("EXPORT_DET", Found::Lines("ID_IESIRE", "ID_U")),
    ("INTRARI_ASOC", Found::Lines("ID_FACT", "ID_INTRARE")),
    ("INTRD_PT", Found::Bag("ID_FACT")),
    ("TRAN_DET", Found::Lines("ID", "ID_U")),
    ("BON_DET", Found::Lines("ID", "ID_U")),
    ("FACT_AVIZ", Found::Bag("ID_FACTURA")),
    ("REGISTRU", Found::Bag("ID_NOTA")),
    ("NOTE_FACTURI", Found::Bag("ID_NOTA")),
    ("NOTE_FACTURI_VAL", Found::Bag("ID_NOTA")),
    ("HISTDOWN", Found::Bag("ID_NEW")),
    ("CASARE", Found::One(&["ID"])),
    ("CASARE_DET", Found::Lines("ID", "ID_U")),
    ("PVR", Found::One(&["ID"])),
    ("PVR_DET", Found::One(&["ID_U"])),
    ("CV_AVANS", Found::One(&["ID"])),
    ("ART_ANTE", Found::Set),
    ("INCH_CV", Found::Set),
];
/// The heads of the stock documents. A price change is one row, with its mark on it.
const STOCK_HEADS: [(&str, &str); 6] = [
    ("TRANSFERURI", "ID"),
    ("BONURI", "ID"),
    ("PRED_DET", "ID"),
    ("INVENTAR", "ID"),
    ("CASARE", "ID"),
    ("PV_PV", "ID"),
];
/// Where the head of a document can stand, with the column of its number.
const DOCUMENTS: [(&str, &str); 4] = [
    ("INTRARI", "ID_INTRARE"),
    ("IESIRI", "ID_IESIRE"),
    ("INTRD", "ID_INTRARE"),
    ("EXPORT", "ID_IESIRE"),
];
/// `MISCARI` is a bag too, under the number of its document.
const MOVES: &str = "MISCARI";

fn found(table: &str) -> Found {
    for (name, found) in TABLES {
        if name == table {
            return found;
        }
    }
    Found::Bag("ID")
}

/// The letters of SAGA are those of Windows for western Europe: ș, ț and ă have no place in it.
pub(super) fn letters(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'ă' => 'a',
            'Ă' => 'A',
            'ș' | 'ş' => 's',
            'Ș' | 'Ş' => 'S',
            'ț' | 'ţ' => 't',
            'Ț' | 'Ţ' => 'T',
            '\r' | '\n' | '\t' => ' ',
            '–' | '—' => '-',
            '„' | '”' | '“' => '"',
            '’' | '‘' => '\'',
            c if c.is_ascii() && !c.is_ascii_control() => c,
            'â' | 'Â' | 'î' | 'Î' => c,
            c if ('\u{c0}'..='\u{ff}').contains(&c) => c,
            _ => '?',
        })
        .collect()
}

/// What is in the database now, table by table.
pub(super) struct Books<'a> {
    source: &'a Source,
    tables: HashMap<&'static str, Vec<Present>>,
    lengths: HashMap<(&'static str, &'static str), Option<usize>>,
    /// The places of the rows of a table by what stands in one column.
    places: HashMap<(&'static str, &'static str), HashMap<String, Vec<usize>>>,
    columns: HashMap<(&'static str, &'static str), bool>,
    /// Texts that were longer than their column.
    pub cut: usize,
}

impl<'a> Books<'a> {
    pub fn new(source: &'a Source) -> Self {
        Books {
            source,
            tables: HashMap::new(),
            lengths: HashMap::new(),
            places: HashMap::new(),
            columns: HashMap::new(),
            cut: 0,
        }
    }

    pub fn rows(&mut self, table: &'static str) -> Result<&Vec<Present>> {
        if !self.tables.contains_key(table) {
            let mut rows = Vec::new();
            self.source.read(table, |r| {
                rows.push(r.all().into_iter().collect());
                Ok(())
            })?;
            self.tables.insert(table, rows);
        }
        Ok(&self.tables[table])
    }

    /// The rows with this number or code in a column.
    fn with(
        &mut self,
        table: &'static str,
        column: &'static str,
        wanted: &str,
    ) -> Result<impl Iterator<Item = &Present>> {
        if !self.places.contains_key(&(table, column)) {
            let mut places: HashMap<String, Vec<usize>> = HashMap::new();
            for (at, row) in self.rows(table)?.iter().enumerate() {
                let key = match row.get(column) {
                    Some(Value::Number(n, 0)) => n.to_string(),
                    Some(Value::Text(text)) => text.trim().to_owned(),
                    _ => continue,
                };
                places.entry(key).or_default().push(at);
            }
            self.places.insert((table, column), places);
        }
        let places = self.places[&(table, column)].get(wanted);
        let rows = &self.tables[table];
        Ok(places.into_iter().flatten().map(|at| &rows[*at]))
    }

    /// A document of one kind has columns that another one lacks.
    fn has(&mut self, table: &'static str, column: &'static str) -> bool {
        let source = self.source;
        *self
            .columns
            .entry((table, column))
            .or_insert_with(|| source.has_column(table, column))
    }

    fn length(&mut self, table: &'static str, column: &'static str) -> Option<usize> {
        let source = self.source;
        *self
            .lengths
            .entry((table, column))
            .or_insert_with(|| source.text_length(table, column))
    }
}

/// The numbers that SAGA has for our records, and the next free one.
pub(super) struct Numbering {
    pub known: HashMap<Own, i64>,
    next: i64,
}

impl Numbering {
    pub fn new(mut known: HashMap<Own, i64>, last: i64) -> Self {
        known.insert(opening_own(), OPENING_NOTE);
        Numbering { known, next: last }
    }

    fn of(&mut self, own: &Own) -> i64 {
        if let Some(number) = self.known.get(own) {
            return *number;
        }
        self.next += 1;
        self.known.insert(own.clone(), self.next);
        self.next
    }

    pub fn last(&self) -> i64 {
        self.next
    }
}

/// The number of a cell or of a value in ten-thousandths, for a comparison without decimals.
fn units(number: i128, places: i32) -> i128 {
    let shift = 6 - places;
    if shift >= 0 {
        number * 10_i128.pow(shift.unsigned_abs())
    } else {
        number / 10_i128.pow(shift.unsigned_abs())
    }
}

/// Does the database already say this? Nothing, an empty text and zero are the same there.
fn same(cell: &Cell, number: Option<i64>, value: Option<&Value>, length: Option<usize>) -> bool {
    let empty = |v: Option<&Value>| match v {
        None | Some(Value::Null) => true,
        // An empty date is one of 1899 there.
        Some(Value::Date(day)) => day.year() < 1900,
        Some(Value::Moment(moment)) => moment.date().year() < 1900,
        Some(Value::Text(text)) => text.trim().is_empty(),
        Some(Value::Number(n, _)) => *n == 0,
        Some(Value::Real(r)) => *r == 0.0,
        _ => false,
    };
    match cell {
        Cell::Null => empty(value),
        Cell::Text(text) => {
            let text: String = match length {
                Some(length) => letters(text).chars().take(length).collect(),
                None => letters(text),
            };
            match value {
                Some(Value::Text(there)) => there.trim() == text.trim(),
                // A code that is a number there.
                Some(Value::Number(n, 0)) => text.trim() == n.to_string(),
                _ => text.trim().is_empty(),
            }
        }
        Cell::Number(..) | Cell::Of(_) => {
            let wanted = match (cell, number) {
                (Cell::Number(n, places), _) => units(i128::from(*n), i32::from(*places)),
                (_, Some(n)) => units(i128::from(n), 0),
                _ => return false,
            };
            match value {
                Some(Value::Number(n, scale)) => {
                    units(i128::from(*n), -i32::from(*scale)) == wanted
                }
                #[allow(clippy::cast_possible_truncation)]
                Some(Value::Real(r)) => ((r * 1e6).round() as i128 - wanted).abs() < 10,
                // A number that stands as text, as the index of a request at ANAF.
                Some(Value::Text(text)) => text
                    .trim()
                    .parse::<i64>()
                    .map_or(text.trim().is_empty() && wanted == 0, |n| {
                        units(i128::from(n), 0) == wanted
                    }),
                other => empty(other) && wanted == 0,
            }
        }
        Cell::Day(day) => match value {
            Some(Value::Date(there)) => there == day,
            Some(Value::Moment(there)) => there.date() == *day,
            _ => false,
        },
    }
}

fn text_literal(text: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || " .,:/()+-_%*=<>@#&!?[]{}|".contains(c);
    if text.chars().all(safe) {
        return format!("'{text}'");
    }
    // The bytes themselves: nothing in a text can end the command that it stands in.
    let bytes: String = text
        .chars()
        .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
        .map(|b| format!("{b:02X}"))
        .collect();
    format!(
        "CAST(x'{bytes}' AS VARCHAR({}) CHARACTER SET WIN1252)",
        text.chars().count().max(1)
    )
}

/// A few columns of SAGA have small letters, which only quotes keep.
fn quoted(column: &str) -> String {
    if column.chars().any(|c| c.is_ascii_lowercase()) {
        format!("\"{column}\"")
    } else {
        column.to_owned()
    }
}

/// Writes the commands of one or more records.
pub(super) struct Writer<'a, 'b> {
    pub books: &'a mut Books<'b>,
    pub numbers: &'a mut Numbering,
    pub commands: Vec<String>,
    /// Articles whose stock is counted again at the end.
    items: BTreeSet<String>,
    /// Numbers of the documents that carry their own entries of a stock step.
    claimed: HashSet<i64>,
}

impl<'a, 'b> Writer<'a, 'b> {
    pub fn new(books: &'a mut Books<'b>, numbers: &'a mut Numbering) -> Self {
        Writer {
            books,
            numbers,
            commands: Vec::new(),
            items: BTreeSet::new(),
            claimed: HashSet::new(),
        }
    }

    /// Learns which entries of the stock steps stand with their documents.
    pub fn claim(&mut self, units: &[Unit]) {
        let stock = Cell::Text("S".to_owned());
        self.claimed = units
            .iter()
            .filter(|u| u.own.0 == "document" && u.rows.iter().any(|r| *r.cell("TIP") == stock))
            .filter_map(|u| self.numbers.known.get(&u.own).copied())
            .collect();
    }

    /// Sets again what the program works out: what is unpaid, and what is left of a receipt.
    pub fn work_out(&mut self, unit: &Unit) -> Result<()> {
        for row in &unit.rows {
            let (key, column) = match row.table {
                "INTRARI" => ("ID_INTRARE", "NEACHITAT"),
                "IESIRI" => ("ID_IESIRE", "NEACHITAT"),
                "EXPORT" => ("ID_IESIRE", "NEACHITAT"),
                "INTRD" => ("ID_INTRARE", "NEACHITAT_VAL"),
                "INTRARI_ASOC" => ("ID_INTRARE", "NEACHITAT_VAL"),
                _ => continue,
            };
            if let Some(there) = self.present(row, &[key])? {
                let part = Row {
                    table: row.table,
                    cells: vec![(column, row.cell(column).clone())],
                    first: Vec::new(),
                };
                let condition = format!("{key} = {}", self.literal(row.table, key, row.cell(key)));
                self.update(&part, &there, &condition);
            }
        }
        Ok(())
    }

    fn literal(&mut self, table: &'static str, column: &'static str, cell: &Cell) -> String {
        match cell {
            Cell::Null => "NULL".to_owned(),
            Cell::Text(text) => {
                let mut text = letters(text);
                if let Some(length) = self.books.length(table, column)
                    && text.chars().count() > length
                {
                    text = text.chars().take(length).collect();
                    self.books.cut += 1;
                }
                text_literal(&text)
            }
            Cell::Number(n, 0) => n.to_string(),
            Cell::Number(n, places) => {
                let ten = 10_i64.pow(u32::from(*places));
                let sign = if *n < 0 { "-" } else { "" };
                let (whole, part) = (
                    n.unsigned_abs() / ten.unsigned_abs(),
                    n.unsigned_abs() % ten.unsigned_abs(),
                );
                format!("{sign}{whole}.{part:0width$}", width = usize::from(*places))
            }
            Cell::Day(day) => format!("DATE '{day}'"),
            // The numbers of the projects come from the list of SAGA alone.
            Cell::Of(own) if own.0 == "project" => self
                .numbers
                .known
                .get(own)
                .copied()
                .unwrap_or(0)
                .to_string(),
            Cell::Of(own) => self.numbers.of(own).to_string(),
        }
    }

    /// An empty value as the table itself would have it.
    fn emptied(&mut self, table: &'static str, column: &'static str) -> &'static str {
        if column.starts_with("DATA") || column == "SCADENT" {
            "NULL"
        } else if self.books.length(table, column).is_some() {
            "''"
        } else {
            "0"
        }
    }

    fn insert(&mut self, row: &Row) {
        let filled: Vec<&(&'static str, Cell)> = row
            .cells
            .iter()
            .chain(&row.first)
            .filter(|(name, cell)| *cell != Cell::Null && self.books.has(row.table, name))
            .collect();
        let names: Vec<String> = filled.iter().map(|(name, _)| quoted(name)).collect();
        let values: Vec<String> = filled
            .iter()
            .map(|(name, cell)| self.literal(row.table, name, cell))
            .collect();
        self.commands.push(format!(
            "INSERT INTO {} ({}) VALUES ({});",
            row.table,
            names.join(", "),
            values.join(", ")
        ));
    }

    fn matches(&mut self, row: &Row, there: &Present) -> bool {
        self.different(row, there).is_empty()
    }

    fn different<'r>(&mut self, row: &'r Row, there: &Present) -> Vec<&'r (&'static str, Cell)> {
        row.cells
            .iter()
            .filter(|(name, cell)| {
                if !self.books.has(row.table, name) {
                    return false;
                }
                let length = self.books.length(row.table, name);
                let number = match cell {
                    Cell::Of(own) if own.0 == "project" => {
                        Some(self.numbers.known.get(own).copied().unwrap_or(0))
                    }
                    Cell::Of(own) => self.numbers.known.get(own).copied(),
                    _ => None,
                };
                !same(cell, number, there.get(*name), length)
            })
            .collect()
    }

    fn update(&mut self, row: &Row, there: &Present, condition: &str) {
        let changed: Vec<(&'static str, Cell)> =
            self.different(row, there).into_iter().cloned().collect();
        if changed.is_empty() {
            return;
        }
        let parts: Vec<String> = changed
            .iter()
            .map(|(name, cell)| {
                let value = if *cell == Cell::Null {
                    self.emptied(row.table, name).to_owned()
                } else {
                    self.literal(row.table, name, cell)
                };
                format!("{} = {value}", quoted(name))
            })
            .collect();
        let condition = if condition.is_empty() {
            String::new()
        } else {
            format!(" WHERE {condition}")
        };
        self.commands.push(format!(
            "UPDATE {} SET {}{condition};",
            row.table,
            parts.join(", ")
        ));
    }

    fn touch(&mut self, table: &str, item: Option<String>) {
        if table == MOVES
            && let Some(item) = item
        {
            self.items.insert(item);
        }
    }

    fn drop_row(&mut self, table: &'static str, there: &Present) -> Result<()> {
        let Some(Value::Number(key, 0)) = there.get("PK") else {
            return Err(Error::Invalid(format!(
                "Un rând din {table} nu are număr, deci nu poate fi înlocuit"
            )));
        };
        let item = match there.get("COD_ART") {
            Some(Value::Text(code)) => Some(code.clone()),
            _ => None,
        };
        self.touch(table, item);
        self.commands
            .push(format!("DELETE FROM {table} WHERE PK = {key};"));
        Ok(())
    }

    /// The head of the record there when it is validated: SAGA lets nobody change the lines of
    /// such a document.
    fn validated(&mut self, own: &Own) -> Result<Option<(&'static str, String)>> {
        let Some(number) = self.numbers.known.get(own).copied() else {
            return Ok(None);
        };
        let heads: &[(&'static str, &'static str)] = match own.0 {
            "document" => &DOCUMENTS,
            "stock" => &STOCK_HEADS,
            "asset event" => &[("PVR_DET", "ID_U")],
            _ => return Ok(None),
        };
        for (table, key) in heads {
            for there in self.under(table, key, number)? {
                if matches!(there.get("VALIDAT"), Some(Value::Text(mark)) if !mark.trim().is_empty())
                {
                    return Ok(Some((table, format!("{key} = {number}"))));
                }
            }
        }
        Ok(None)
    }

    /// Brings the rows of one record to what they are here.
    pub fn write(&mut self, unit: &Unit) -> Result<()> {
        let start = self.commands.len();
        self.write_rows(unit)?;
        let lines = self.commands[start..].iter().any(|c| {
            [
                "INTR_DET",
                "IES_DET",
                "INTRD_DET",
                "EXPORT_DET",
                "INTRARI_ASOC",
                "TRAN_DET",
                "BON_DET",
                "INV_DET",
                "FACT_AVIZ",
                "CASARE_DET",
                "PV_PV",
                "PVR_DET",
            ]
            .iter()
            .any(|table| c.split_whitespace().take(3).any(|word| word == *table))
        });
        if lines && let Some((table, which)) = self.validated(&unit.own)? {
            let open = format!("UPDATE {table} SET VALIDAT = NULL WHERE {which};");
            self.commands.insert(start, open);
            let stays = unit
                .rows
                .iter()
                .any(|r| r.table == table && *r.cell("VALIDAT") == Cell::Text("V".to_owned()));
            if stays {
                self.commands
                    .push(format!("UPDATE {table} SET VALIDAT = 'V' WHERE {which};"));
            }
        }
        Ok(())
    }

    fn write_rows(&mut self, unit: &Unit) -> Result<()> {
        let mut by_table: Vec<(&'static str, Vec<&Row>)> = Vec::new();
        for row in &unit.rows {
            match by_table.iter_mut().find(|(table, _)| *table == row.table) {
                Some((_, rows)) => rows.push(row),
                None => by_table.push((row.table, vec![row])),
            }
        }
        // What the record had in other tables, as the stock of a line that names no article now.
        for table in self.tables_of(unit) {
            if !by_table.iter().any(|(t, _)| *t == table) {
                by_table.push((table, Vec::new()));
            }
        }
        for (table, rows) in by_table {
            match found(table) {
                Found::One(columns) => {
                    for row in rows {
                        self.one(row, columns)?;
                    }
                }
                Found::Lines(parent, key) => self.lines(table, &rows, parent, key, unit)?,
                Found::Bag(parent) => self.bag(table, &rows, parent, unit)?,
                Found::Set => self.set(table, &rows, unit)?,
            }
        }
        Ok(())
    }

    fn tables_of(&self, unit: &Unit) -> Vec<&'static str> {
        let own = &unit.own;
        // These have no number.
        match own.0 {
            "item" => return vec!["ART_ANTE"],
            "month" => return vec!["INCH_CV"],
            _ => (),
        }
        if !self.numbers.known.contains_key(own) {
            return Vec::new();
        }
        match own.0 {
            // Of a document that goes over only as a note, the rest there is not ours.
            "document" if unit.rows.first().is_some_and(|r| r.table == "REGISTRU") => {
                vec!["REGISTRU"]
            }
            "document" => {
                vec![
                    "FACT_AVIZ",
                    "INTR_DET",
                    "IES_DET",
                    "INTRD_DET",
                    "EXPORT_DET",
                    "INTRD_PT",
                    "INTRARI_ASOC",
                    "REGISTRU",
                    "NOTE_FACTURI",
                    "NOTE_FACTURI_VAL",
                    MOVES,
                    "HISTDOWN",
                ]
            }
            "stock" => vec![
                "TRAN_DET",
                "BON_DET",
                "INV_DET",
                "CASARE_DET",
                "PV_PV",
                "REGISTRU",
                MOVES,
                "HISTDOWN",
            ],
            "note" | "payroll" | "step" => vec!["REGISTRU", "NOTE_FACTURI", "NOTE_FACTURI_VAL"],
            "opening" | "asset event" => vec!["REGISTRU"],
            _ => Vec::new(),
        }
    }

    /// The rows of a record here beside those that SAGA has of it, table by table.
    #[allow(clippy::type_complexity)]
    pub fn side_by_side<'u>(
        &mut self,
        unit: &'u Unit,
    ) -> Result<Vec<(Vec<&'u Row>, Vec<(&'static str, Present)>)>> {
        let mut tables: Vec<&'static str> = Vec::new();
        for table in unit
            .rows
            .iter()
            .map(|r| r.table)
            .chain(self.tables_of(unit))
        {
            if !tables.contains(&table) {
                tables.push(table);
            }
        }
        let own = self.numbers.known.get(&unit.own).copied();
        let mut all = Vec::new();
        for table in tables {
            let rows: Vec<&Row> = unit.rows.iter().filter(|r| r.table == table).collect();
            let there = match found(table) {
                Found::One(columns) => match rows.first() {
                    Some(row) => self.present(row, columns)?.into_iter().collect(),
                    None => Vec::new(),
                },
                Found::Lines(parent, _) | Found::Bag(parent) => match own {
                    Some(number) => self.under(table, parent, number)?,
                    None => Vec::new(),
                },
                Found::Set => self.set_of(table, unit)?,
            };
            all.push((rows, there.into_iter().map(|t| (table, t)).collect()));
        }
        Ok(all)
    }

    fn one(&mut self, row: &Row, columns: &[&'static str]) -> Result<()> {
        let there = self.present(row, columns)?;
        let Some(there) = there else {
            self.insert(row);
            return Ok(());
        };
        let condition: Vec<String> = columns
            .iter()
            .map(|c| {
                let value = self.literal(row.table, c, row.cell(c));
                format!("{c} = {value}")
            })
            .collect();
        self.update(row, &there, &condition.join(" AND "));
        Ok(())
    }

    fn present(&mut self, row: &Row, columns: &[&'static str]) -> Result<Option<Present>> {
        let wanted: Vec<(&'static str, Cell, Option<i64>)> = columns
            .iter()
            .map(|c| {
                let cell = row.cell(c).clone();
                let number = match &cell {
                    Cell::Of(own) => self.numbers.known.get(own).copied(),
                    _ => None,
                };
                (*c, cell, number)
            })
            .collect();
        let fits = |there: &&Present| {
            wanted
                .iter()
                .all(|(c, cell, number)| same(cell, *number, there.get(*c), None))
        };
        let key = match wanted.first() {
            Some((_, Cell::Of(_), Some(number))) => Some(number.to_string()),
            // It is not there: it has no number yet.
            Some((_, Cell::Of(_), None)) => return Ok(None),
            Some((_, Cell::Text(text), _)) => Some(letters(text).trim().to_owned()),
            _ => None,
        };
        let found = match key {
            Some(key) => {
                let mut rows = self.books.with(row.table, columns[0], &key)?;
                rows.find(fits).cloned()
            }
            None => self.books.rows(row.table)?.iter().find(fits).cloned(),
        };
        Ok(found)
    }

    /// The rows that stand now under a record.
    fn under(
        &mut self,
        table: &'static str,
        parent: &'static str,
        number: i64,
    ) -> Result<Vec<Present>> {
        let key = number.to_string();
        let rows = self.books.with(table, parent, &key)?;
        Ok(rows.cloned().collect())
    }

    fn lines(
        &mut self,
        table: &'static str,
        rows: &[&Row],
        parent: &'static str,
        key: &'static str,
        unit: &Unit,
    ) -> Result<()> {
        let mut there = match self.numbers.known.get(&unit.own).copied() {
            Some(number) => self.under(table, parent, number)?,
            None => Vec::new(),
        };
        for row in rows {
            let number = match row.cell(key) {
                Cell::Of(own) => self.numbers.known.get(own).copied(),
                _ => None,
            };
            let at = number.and_then(|number| {
                let wanted = Cell::Number(number, 0);
                there
                    .iter()
                    .position(|t| same(&wanted, None, t.get(key), None))
            });
            match at {
                Some(at) => {
                    let present = there.remove(at);
                    let Some(Value::Number(pk, 0)) = present.get("PK") else {
                        return Err(Error::Invalid(format!("Un rând din {table} nu are număr")));
                    };
                    let condition = format!("PK = {pk}");
                    self.update(row, &present, &condition);
                }
                None => self.insert(row),
            }
        }
        for gone in there {
            self.drop_row(table, &gone)?;
        }
        Ok(())
    }

    fn bag(
        &mut self,
        table: &'static str,
        rows: &[&Row],
        parent: &'static str,
        unit: &Unit,
    ) -> Result<()> {
        // A stock step writes under the numbers of several documents.
        let mut parents: BTreeSet<i64> = BTreeSet::new();
        for row in rows {
            if let Cell::Of(own) = row.cell(parent)
                && let Some(number) = self.numbers.known.get(own)
            {
                parents.insert(*number);
            }
        }
        let own = self.numbers.known.get(&unit.own).copied();
        if table != "FACT_AVIZ" {
            parents.extend(own);
        } else if let Some(own) = own {
            // The links stand under the lines of the invoice.
            for (lines, head) in [("IES_DET", "ID_IESIRE"), ("INTR_DET", "ID_INTRARE")] {
                for line in self.under(lines, head, own)? {
                    if let Some(Value::Number(number, 0)) = line.get("ID_U") {
                        parents.insert(*number);
                    }
                }
            }
        }
        let step = unit.own.0 == "step" && unit.own.1.ends_with(" stock");
        let mut there = Vec::new();
        if table == "REGISTRU" && step {
            // The entries of a stock step stand under the numbers of many documents.
            let month = unit.own.1.trim_end_matches(" stock").to_owned();
            let claimed = std::mem::take(&mut self.claimed);
            for present in self.books.rows(table)? {
                let of_stock =
                    matches!(present.get("TIP"), Some(Value::Text(t)) if t.trim() == "S");
                let day = match present.get("DATA") {
                    Some(Value::Date(day)) => day.format("%Y-%m").to_string(),
                    Some(Value::Moment(moment)) => moment.format("%Y-%m").to_string(),
                    _ => String::new(),
                };
                let free = !matches!(present.get("ID_NOTA"),
                    Some(Value::Number(n, 0)) if claimed.contains(n));
                if of_stock && day == month && free {
                    there.push(present.clone());
                }
            }
            self.claimed = claimed;
        } else {
            for number in parents {
                there.extend(self.under(table, parent, number)?);
            }
            if table == "REGISTRU" && unit.own.0 == "stock" {
                // The entries of the stock step belong to the step.
                there.retain(|r| !matches!(r.get("TIP"), Some(Value::Text(t)) if t.trim() == "S"));
            }
        }
        for row in rows {
            let mut at = None;
            for (index, present) in there.iter().enumerate() {
                if self.matches(row, present) {
                    at = Some(index);
                    break;
                }
            }
            match at {
                Some(at) => {
                    there.remove(at);
                }
                None => {
                    if let Cell::Text(item) = row.cell("COD_ART") {
                        self.touch(table, Some(item.clone()));
                    }
                    self.insert(row);
                }
            }
        }
        for gone in there {
            self.drop_row(table, &gone)?;
        }
        Ok(())
    }

    /// The recipe of an article, or the calculation of the profit tax of a month, as they
    /// stand there.
    fn set_of(&mut self, table: &'static str, unit: &Unit) -> Result<Vec<Present>> {
        if table != "ART_ANTE" {
            let month = |row: &Present| {
                let number = |c: &str| match row.get(c) {
                    Some(Value::Number(n, 0)) => *n,
                    _ => 0,
                };
                format!("{:04}-{:02}", number("an"), number("LUNA"))
            };
            let all = self.books.rows(table)?.iter();
            return Ok(all.filter(|r| month(r) == unit.own.1).cloned().collect());
        }
        let Some(Cell::Text(code)) = unit.rows.first().map(|r| r.cell("COD").clone()) else {
            return Ok(Vec::new());
        };
        let code = letters(&code).trim().to_owned();
        let all: Vec<Present> = self.books.with(table, "COD_ART", &code)?.cloned().collect();
        let mut there = Vec::new();
        for present in all {
            // A row that a takeover leaves out is none of ours to take away.
            let part = match present.get("OPERATIE") {
                Some(Value::Text(part)) => part.trim().to_owned(),
                Some(Value::Number(part, 0)) => part.to_string(),
                _ => continue,
            };
            let some = matches!(present.get("CANTITATE"), Some(Value::Number(n, _)) if *n > 0);
            let known = self.books.with("ARTICOLE", "COD", &part)?.next().is_some();
            if some && known && part != code {
                there.push(present);
            }
        }
        Ok(there)
    }

    fn set(&mut self, table: &'static str, rows: &[&Row], unit: &Unit) -> Result<()> {
        let mut there = self.set_of(table, unit)?;
        if table == "INCH_CV" {
            // The same tax: what the user of SAGA typed beside the accounts stays.
            let tax = rows.iter().find(|r| !r.cells.is_empty());
            let Some(tax) = tax else { return Ok(()) };
            let part = Row {
                table,
                cells: ["CONT", "SUMA"].map(|c| (c, tax.cell(c).clone())).into(),
                first: Vec::new(),
            };
            for present in &there {
                if self.matches(&part, present) {
                    return Ok(());
                }
            }
            for gone in there {
                self.drop_row(table, &gone)?;
            }
            for row in rows {
                self.insert(row);
            }
            return Ok(());
        }
        for row in rows {
            let mut at = None;
            for (index, present) in there.iter().enumerate() {
                if self.matches(row, present) {
                    at = Some(index);
                    break;
                }
            }
            match at {
                Some(at) => {
                    there.remove(at);
                }
                None => self.insert(row),
            }
        }
        for gone in there {
            self.drop_row(table, &gone)?;
        }
        Ok(())
    }

    /// Takes away a record that is not here any more.
    pub fn remove(&mut self, own: &Own, title: &str) -> Result<()> {
        if own.0 == "month" {
            return self.reopen(&own.1);
        }
        let codes = ["account", "partner", "item", "warehouse", "lock"];
        if codes.contains(&own.0) {
            // A code in the lists stays: other rows of SAGA can name it.
            return Ok(());
        }
        let Some(number) = self.numbers.known.get(own).copied() else {
            return Ok(());
        };
        let heads: &[(&'static str, &'static str)] = match own.0 {
            "document" => &DOCUMENTS,
            "stock" => &STOCK_HEADS,
            "asset" => &[("PVR", "ID")],
            "asset event" => &[("PVR_DET", "ID_U")],
            "deferral" => &[("CV_AVANS", "ID")],
            _ => &[],
        };
        let empty = Unit {
            own: own.clone(),
            title: title.to_owned(),
            rows: Vec::new(),
            entries: Vec::new(),
        };
        if let Some((table, which)) = self.validated(own)? {
            self.commands
                .push(format!("UPDATE {table} SET VALIDAT = NULL WHERE {which};"));
        }
        self.write_rows(&empty)?;
        for (table, key) in heads {
            if !self.under(table, key, number)?.is_empty() {
                self.commands
                    .push(format!("DELETE FROM {table} WHERE {key} = {number};"));
            }
        }
        Ok(())
    }

    /// No step of this month is done any more. SAGA keeps its row, with nothing marked.
    fn reopen(&mut self, month: &str) -> Result<()> {
        let number = |part: Option<&str>| part.and_then(|t| t.parse::<i64>().ok());
        let (Some(year), Some(month)) = (number(month.get(0..4)), number(month.get(5..7))) else {
            return Ok(());
        };
        let is = |row: &Present, column: &str, wanted: i64| matches!(row.get(column), Some(Value::Number(n, 0)) if *n == wanted);
        let marks: BTreeSet<String> = self
            .books
            .rows("INCHIDERI")?
            .iter()
            .filter(|row| is(row, "AN_I", year) && is(row, "LUNA_I", month))
            .flat_map(|row| row.iter())
            .filter(|(column, value)| {
                column.starts_with("INCH_") && !matches!(value, Value::Number(0, _) | Value::Null)
            })
            .map(|(column, _)| format!("{column} = 0"))
            .collect();
        if !marks.is_empty() {
            let marks: Vec<String> = marks.into_iter().collect();
            self.commands.push(format!(
                "UPDATE INCHIDERI SET {} WHERE AN_I = {year} AND LUNA_I = {month};",
                marks.join(", ")
            ));
        }
        Ok(())
    }

    /// The end of the script: the stock of the articles, and the number up to which SAGA counts.
    pub fn finish(mut self) -> Vec<String> {
        for item in std::mem::take(&mut self.items) {
            let code = text_literal(&letters(&item));
            self.commands.push(format!(
                "UPDATE ARTICOLE SET STOC = (SELECT COALESCE(SUM(CANTITATE), 0) FROM MISCARI WHERE COD_ART = {code}) WHERE COD = {code};"
            ));
        }
        self.commands
    }
}

/// The whole script: all of it, or nothing.
pub(super) fn script(commands: &[String], last: i64) -> Vec<u8> {
    let mut text = String::from("SET BAIL ON;\nSET AUTODDL OFF;\n");
    for command in commands {
        text.push_str(command);
        text.push('\n');
    }
    text.push_str("COMMIT;\n");
    text.push_str(&format!("SET GENERATOR GEN_DB TO {last};\nCOMMIT;\n"));
    text.push_str("SELECT 'GA' || 'TA' AS STARE FROM RDB$DATABASE;\n");
    // Everything outside ASCII stands as bytes already.
    text.into_bytes()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn no_text_can_end_its_command() {
        assert_eq!(text_literal("Intrare 21% (A-1)"), "'Intrare 21% (A-1)'");
        for evil in [
            "O'Neil",
            "x'; DROP TABLE REGISTRU; --",
            "a\\b",
            "a;b",
            "\"a\"",
            "câine",
        ] {
            let written = text_literal(&letters(evil));
            assert!(written.starts_with("CAST(x'"), "{written}");
            let inside = written.split('\'').nth(1).unwrap();
            assert!(inside.bytes().all(|b| b.is_ascii_hexdigit()));
        }
        assert_eq!(letters("Șțăâî„x”\n"), "Staâî\"x\" ");
    }

    #[test]
    fn nothing_and_zero_are_the_same_there() {
        assert!(same(&Cell::Null, None, Some(&Value::Number(0, -2)), None));
        assert!(same(
            &Cell::Null,
            None,
            Some(&Value::Text(String::new())),
            None
        ));
        assert!(same(
            &Cell::Number(12_340, 3),
            None,
            Some(&Value::Number(1234, -2)),
            None
        ));
        assert!(!same(
            &Cell::Number(1235, 2),
            None,
            Some(&Value::Number(1234, -2)),
            None
        ));
        let long = Cell::Text("Înălțime".into());
        assert!(same(
            &long,
            None,
            Some(&Value::Text("Înal".into())),
            Some(4)
        ));
    }
}
