//! The rows of the old database, by the names of their columns.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use chrono::NaiveDate;

use super::Rows;
use crate::firebird::{Database, Value};
use crate::money::Money;
use crate::{Error, Result};

/// The decimals of an exchange rate in the new books.
pub(super) const RATE_PLACES: i8 = 6;

/// Tables that hold no data of the company: forms, templates, sums that the reports make
/// again, and the log of changes.
const NOT_DATA: [&str; 19] = [
    "CB_CONF",
    "CONF_CM",
    "CON_G",
    "CON_TEMP",
    "C_SS",
    "D_TG",
    "FFACT",
    "FF2005",
    "HL",
    "MISCARI_T",
    "MMOD",
    "O_G",
    "O_G_DET",
    "O_TVA",
    "REC",
    "SELECTII",
    "SEL_VECHI",
    "SFC_FURSIT",
    "SFC_IN_IE",
];

/// What the tables that stay behind hold, in the words of the screens.
const NAMES: [(&str, &str); 19] = [
    ("ART_MATCH", "corespondențe de articole la import"),
    ("B_CASA", "bonuri din operarea rapidă"),
    ("B_CASA_DET", "linii ale bonurilor din operarea rapidă"),
    ("CD", "date de conectare la servicii"),
    ("CONF_BANCA", "date de conectare la bănci"),
    ("EF_TRACE", "asocieri de articole din e-Factura"),
    ("ET_ANTET", "notificări e-Transport"),
    ("ET_PROD", "bunuri din notificările e-Transport"),
    ("FGO_A_ID", "legături cu FGO"),
    ("FGO_C_ID", "legături cu FGO"),
    ("FGO_F_ID", "legături cu FGO"),
    ("MARJE", "plaje de numere"),
    ("OP", "ordine de plată salvate"),
    ("REVISAL_IST", "istoricul transmiterilor REGES"),
    ("SABLOANE_NC", "șabloane de note contabile"),
    (
        "SABLOANE_NC_DETALII",
        "linii ale șabloanelor de note contabile",
    ),
    ("SAFT_OWNERS", "proprietari de stocuri pentru SAF-T"),
    ("SAFT_STOCK_CHAR", "caracteristici de stoc pentru SAF-T"),
    ("S_IST", "istoricul contractelor de muncă"),
];

pub(super) struct Source {
    db: Database,
    used: RefCell<BTreeSet<String>>,
    #[cfg(test)]
    pub odd: super::odd::Odd,
}

pub(super) struct Record<'a> {
    columns: &'a HashMap<&'a str, usize>,
    values: Vec<Value>,
    #[cfg(test)]
    asked: (&'a super::odd::Asked, usize),
}

impl Source {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Database::open(path).map_err(|error| match &error {
            // Windows: another program keeps the file for itself.
            Error::Io(io) if cfg!(windows) && matches!(io.raw_os_error(), Some(32 | 33)) => {
                Error::Refused("Fișierul este folosit. Închideți programul SAGA C și reluați")
            }
            _ => error,
        })?;
        for table in ["REGISTRU", "CONTURI", "SOCIET"] {
            if db.table(table).is_none() {
                return Err(Error::Refused(
                    "Baza de date nu este a unei societăți din SAGA C 3.0",
                ));
            }
        }
        Ok(Source {
            db,
            used: RefCell::default(),
            #[cfg(test)]
            odd: super::odd::Odd::default(),
        })
    }

    /// The names and fiscal codes in the list of the companies, by their number.
    pub fn list(path: &Path) -> Result<HashMap<String, (String, String)>> {
        let source = Source {
            db: Database::open(path)?,
            used: RefCell::default(),
            #[cfg(test)]
            odd: super::odd::Odd::default(),
        };
        let mut found = HashMap::new();
        source.read("FIRME", |r| {
            let place = match r.text("CALE") {
                path if path.is_empty() => r.text("COD"),
                path => path,
            };
            // The folder of a company can stand elsewhere; its name is the last part.
            let folder = place
                .trim_end_matches(['\\', '/'])
                .rsplit(['\\', '/'])
                .next()
                .unwrap_or_default()
                .to_owned();
            found.insert(folder, (r.text("NUME"), r.text("COD_FISCAL")));
            Ok(())
        })?;
        Ok(found)
    }

    /// Gives each row of a table and says how many there are. A table that this version of the
    /// old program does not have is empty.
    pub fn read(&self, table: &str, mut each: impl FnMut(&Record) -> Result<()>) -> Result<usize> {
        self.used.borrow_mut().insert(table.to_owned());
        let Some(table) = self.db.table(table) else {
            return Ok(0);
        };
        let columns: HashMap<&str, usize> =
            table.columns.iter().map(|c| (c.0.as_str(), c.1)).collect();
        let mut rows = 0;
        self.db.rows(table, &mut |row| {
            rows += 1;
            #[cfg(test)]
            let row = self.odd.changed(&table.name, &columns, rows, row);
            let record = Record {
                columns: &columns,
                values: row.values,
                #[cfg(test)]
                asked: (self.odd.asked(&table.name), rows),
            };
            each(&record).map_err(|error| match error {
                error @ (Error::Io(_) | Error::Rule(_)) => error,
                error => match super::in_words(error) {
                    Error::Rule(text) => Error::Rule(format!("Tabela {}: {text}", table.name)),
                    error => Error::Invalid(format!("Tabela {}: {error}", table.name)),
                },
            })
        })?;
        Ok(rows)
    }

    pub fn has_column(&self, table: &str, column: &str) -> bool {
        self.db
            .table(table)
            .is_some_and(|t| t.columns.iter().any(|c| c.0 == column))
    }

    /// How long each text of a table can be.
    pub fn text_lengths(&self, table: &str) -> Vec<usize> {
        let Some(table) = self.db.table(table) else {
            return Vec::new();
        };
        let lengths = table.columns.iter();
        lengths
            .filter_map(|c| self.db.text_length(table, &c.0))
            .collect()
    }

    pub fn text_length(&self, table: &str, column: &str) -> Option<usize> {
        self.db.text_length(self.db.table(table)?, column)
    }

    /// Every table, for who compares the whole.
    pub fn table_names(&self) -> Vec<String> {
        self.db.tables().map(|t| t.name.clone()).collect()
    }

    /// Whether a table holds only what the program itself makes again.
    pub fn is_data(table: &str) -> bool {
        !NOT_DATA.contains(&table) && !table.starts_with("FB")
    }

    /// The tables with rows that nothing has read.
    pub fn left(&self) -> Result<Vec<Rows>> {
        let mut left = Vec::new();
        for table in self.db.tables() {
            // `FB…` are the forms of the balance sheet, which have their own here.
            if self.used.borrow().contains(&table.name)
                || NOT_DATA.contains(&table.name.as_str())
                || table.name.starts_with("FB")
            {
                continue;
            }
            let mut rows = 0;
            self.db.rows(table, &mut |_| {
                rows += 1;
                Ok(())
            })?;
            if rows > 0 {
                let known = NAMES.iter().find(|(name, _)| *name == table.name);
                left.push(Rows {
                    what: known.map_or("", |(_, what)| *what).to_owned(),
                    table: table.name.clone(),
                    rows,
                });
            }
        }
        Ok(left)
    }
}

impl Record<'_> {
    pub fn value(&self, column: &str) -> &Value {
        let value = self
            .columns
            .get(column)
            .and_then(|at| self.values.get(*at))
            .unwrap_or(&Value::Null);
        #[cfg(test)]
        self.asked.0.note(column, self.asked.1, value);
        value
    }

    /// Every column that is not empty, by its name.
    pub fn all(&self) -> Vec<(String, Value)> {
        let mut all: Vec<(String, Value)> = self
            .columns
            .iter()
            .filter_map(|(name, at)| Some(((*name).to_owned(), self.values.get(*at)?.clone())))
            .filter(|(_, value)| *value != Value::Null)
            .collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    }

    pub fn text(&self, column: &str) -> String {
        match self.value(column) {
            Value::Text(text) => text.trim().to_owned(),
            // A number that nobody filled in is zero there.
            Value::Number(n, 0) if *n != 0 => n.to_string(),
            _ => String::new(),
        }
    }

    /// A number in units of ten to the power of minus `places`, rounded half away from zero.
    pub fn scaled(&self, column: &str, places: i8) -> Result<i64> {
        match self.value(column) {
            Value::Number(number, scale) => {
                let shift = i32::from(*scale) + i32::from(places);
                let factor = 10_i128
                    .checked_pow(shift.unsigned_abs())
                    .ok_or(Error::TooLarge)?;
                let number = i128::from(*number);
                let scaled = if shift >= 0 {
                    number * factor
                } else {
                    let half = factor / 2 * number.signum();
                    (number + half) / factor
                };
                i64::try_from(scaled).map_err(|_| Error::TooLarge)
            }
            Value::Real(real) => {
                let scaled = (real * 10_f64.powi(places.into())).round();
                // Exact in a double up to here.
                if scaled.abs() > 9e15 {
                    return Err(Error::TooLarge);
                }
                #[allow(clippy::cast_possible_truncation)]
                Ok(scaled as i64)
            }
            _ => Ok(0),
        }
    }

    pub fn money(&self, column: &str) -> Result<Money> {
        Ok(Money::from_bani(self.scaled(column, 2)?))
    }

    pub fn int(&self, column: &str) -> i64 {
        self.scaled(column, 0).unwrap_or(0)
    }

    pub fn flag(&self, column: &str) -> bool {
        match self.value(column) {
            Value::Bool(on) => *on,
            Value::Text(text) => !text.trim().is_empty(),
            _ => self.int(column) != 0,
        }
    }

    pub fn date(&self, column: &str) -> Option<NaiveDate> {
        match self.value(column) {
            Value::Date(date) => Some(*date),
            Value::Moment(moment) => Some(moment.date()),
            _ => None,
        }
        // The old program writes an empty date as one of 1899.
        .filter(|d| *d > NaiveDate::from_ymd_opt(1900, 1, 1).unwrap_or_default())
    }
}
