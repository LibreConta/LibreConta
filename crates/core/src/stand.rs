//! How a record stands now, with everything that belongs to it. Who decides about a request that
//! waited needs to know whether the record is still the one that was looked at.

use std::sync::OnceLock;

use rusqlite::types::{Value, ValueRef};
use rusqlite::{ToSql, params_from_iter};

use crate::Result;
use crate::ledger::Ledger;

/// One record by a column of its table, or a whole small table when the column is empty.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Stand {
    pub table: &'static str,
    pub column: &'static str,
    pub key: String,
}

/// Rows of one table that belong to a row of another one: they go away together with it.
struct Part {
    table: String,
    of: String,
    /// The columns of the part, and those of the owner that they hold.
    columns: Vec<(String, String)>,
}

/// The payments of these records do not go away with them by the rules of the tables.
const PAID: [(&str, &str); 2] = [("document", "document"), ("entry", "entry")];
/// Deep enough for every record that there is; a ring of tables must not go on without end.
const DEEP: u32 = 5;

/// The tables are the same in all books that this program has open.
static PARTS: OnceLock<Vec<Part>> = OnceLock::new();

fn numbered(row: usize) -> String {
    format!("?{}", row + 1)
}

impl Ledger {
    fn parts(&self) -> Result<&'static [Part]> {
        if let Some(known) = PARTS.get() {
            return Ok(known);
        }
        let mut read = self.conn.prepare(
            "SELECT m.name, f.id, f.\"table\", f.\"from\", coalesce(f.\"to\", c.name)
             FROM sqlite_schema m JOIN pragma_foreign_key_list(m.name) f
             LEFT JOIN pragma_table_info(f.\"table\") c ON c.pk = f.seq + 1
             WHERE m.type = 'table' AND f.on_delete = 'CASCADE' ORDER BY m.name, f.id, f.seq",
        )?;
        let mut parts: Vec<(i64, Part)> = Vec::new();
        let mut rows = read.query([])?;
        while let Some(row) = rows.next()? {
            let (table, id, of): (String, i64, String) = (row.get(0)?, row.get(1)?, row.get(2)?);
            let column = (row.get(3)?, row.get(4)?);
            match parts.last_mut() {
                Some((last, part)) if *last == id && part.table == table => {
                    part.columns.push(column);
                }
                _ => parts.push((
                    id,
                    Part {
                        table,
                        of,
                        columns: vec![column],
                    },
                )),
            }
        }
        let paid = PAID.map(|(of, column)| Part {
            table: "payment".to_owned(),
            of: of.to_owned(),
            columns: vec![(column.to_owned(), "id".to_owned())],
        });
        let parts = parts.into_iter().map(|(_, part)| part).chain(paid);
        Ok(PARTS.get_or_init(|| parts.collect()))
    }

    /// The texts of one record itself, by their columns.
    pub fn texts_of(&self, stand: &Stand) -> Result<Vec<(String, String)>> {
        let sql = format!(
            "SELECT * FROM \"{}\" WHERE \"{}\" = ?1",
            stand.table, stand.column
        );
        let mut read = self.conn.prepare_cached(&sql)?;
        let columns: Vec<String> = read.column_names().map(str::to_owned).collect();
        let mut rows = read.query([&stand.key])?;
        let mut texts = Vec::new();
        if let Some(row) = rows.next()? {
            for (at, column) in columns.into_iter().enumerate() {
                if let ValueRef::Text(text) = row.get_ref(at)? {
                    texts.push((column, String::from_utf8_lossy(text).into_owned()));
                }
            }
        }
        Ok(texts)
    }

    /// Tells every value of a record and of what belongs to it, always in the same order.
    pub fn tell_stand(&self, stand: &Stand, tell: &mut dyn FnMut(&[u8])) -> Result<()> {
        if stand.column.is_empty() {
            return self.tell_rows(stand.table, "", &[], DEEP, tell);
        }
        let only = format!("WHERE \"{}\" = ?1", stand.column);
        self.tell_rows(stand.table, &only, &[&stand.key], 0, tell)
    }

    fn tell_rows(
        &self,
        table: &str,
        only: &str,
        keys: &[&dyn ToSql],
        depth: u32,
        tell: &mut dyn FnMut(&[u8]),
    ) -> Result<()> {
        tell(table.as_bytes());
        let mut read = self
            .conn
            .prepare_cached(&format!("SELECT * FROM \"{table}\" {only} ORDER BY 1"))?;
        let columns = read.column_count();
        let parts: Vec<&Part> = if depth < DEEP {
            self.parts()?.iter().filter(|p| p.of == table).collect()
        } else {
            Vec::new()
        };
        let mut rows = read.query(params_from_iter(keys))?;
        while let Some(row) = rows.next()? {
            for at in 0..columns {
                let (kind, bytes): (u8, Vec<u8>) = match row.get_ref(at)? {
                    ValueRef::Null => (0, Vec::new()),
                    ValueRef::Integer(i) => (1, i.to_le_bytes().to_vec()),
                    ValueRef::Real(r) => (2, r.to_le_bytes().to_vec()),
                    ValueRef::Text(t) => (3, t.to_vec()),
                    ValueRef::Blob(b) => (4, b.to_vec()),
                };
                // With the length, so that two values never look like two others.
                tell(&[kind]);
                tell(&bytes.len().to_le_bytes());
                tell(&bytes);
            }
            for part in &parts {
                let mut keys: Vec<Value> = Vec::new();
                let mut only = Vec::new();
                for (at, (own, of)) in part.columns.iter().enumerate() {
                    keys.push(row.get(of.as_str())?);
                    only.push(format!("\"{own}\" = {}", numbered(at)));
                }
                let keys: Vec<&dyn ToSql> = keys.iter().map(|k| k as &dyn ToSql).collect();
                let only = format!("WHERE {}", only.join(" AND "));
                self.tell_rows(&part.table, &only, &keys, depth + 1, tell)?;
            }
        }
        Ok(())
    }
}
