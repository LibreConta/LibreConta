//! Serial numbers of pieces, on the lines of documents and of stock operations, and the
//! activity of a line.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::{Row, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::document::Direction;
use crate::import_file::{FileData, field_name};
use crate::ledger::{Actor, Ledger, log};
use crate::stock_import::plain;
use crate::{Error, Result};

/// A serial number with the explanation beside it.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Serial {
    pub serial: String,
    #[serde(default)]
    pub explanation: String,
}

impl From<&str> for Serial {
    fn from(serial: &str) -> Self {
        Serial {
            serial: serial.to_owned(),
            explanation: String::new(),
        }
    }
}

pub(crate) fn serial_from_row(row: &Row<'_>) -> rusqlite::Result<Serial> {
    Ok(Serial {
        serial: row.get("serial")?,
        explanation: row.get("explanation")?,
    })
}

/// Where a serial number appears.
#[derive(Debug, Clone, Serialize)]
pub struct SerialUse {
    pub serial: String,
    pub explanation: String,
    pub item: String,
    pub operation: String,
    pub number: String,
    pub date: NaiveDate,
    pub partner: String,
}

/// The serial numbers in order, each once, without the empty ones.
pub(crate) fn cleaned(serials: &[Serial]) -> Result<Vec<Serial>> {
    let mut list: Vec<Serial> = serials
        .iter()
        .map(|s| Serial {
            serial: s.serial.trim().to_owned(),
            explanation: s.explanation.trim().to_owned(),
        })
        .filter(|s| !s.serial.is_empty())
        .collect();
    if list.iter().any(|s| s.explanation.chars().count() > 250) {
        return Err(Error::OutOfRange("Explicație"));
    }
    list.sort();
    // Of a number that stands twice, the one with an explanation stays.
    list.reverse();
    list.dedup_by(|a, b| a.serial == b.serial);
    list.reverse();
    Ok(list)
}

/// The serial numbers of a file, for the table where the user checks them before they are
/// saved. Without a column named `serie` the first two columns count, from the first line on.
pub fn read_serials(data: &FileData) -> Result<Vec<Serial>> {
    let column = |name: &str| data.columns.iter().find(|c| plain(c) == name);
    let mut list = Vec::with_capacity(data.records.len() + 1);
    let mut columns = [column("serie"), column("explicatie")];
    if columns[0].is_none() {
        columns = [data.columns.first(), data.columns.get(1)];
        let [serial, explanation] = columns.map(|c| c.cloned().unwrap_or_default());
        list.push(Serial {
            serial,
            explanation,
        });
    }
    let columns = columns.map(|c| c.map(|c| field_name(c)));
    for record in &data.records {
        let [serial, explanation] = columns.each_ref().map(|column| {
            let value = column.as_ref().and_then(|c| record.fields.get(c));
            value.cloned().unwrap_or_default()
        });
        list.push(Serial {
            serial,
            explanation,
        });
    }
    let list = cleaned(&list)?;
    if list.is_empty() {
        return Err(Error::Refused("Fișierul nu are nicio serie"));
    }
    Ok(list)
}

/// Lines that bring a piece in: purchases, returns of customers and receipts of stock
/// operations.
const RECEIVED: &str = "SELECT s.serial, s.explanation, l.item FROM line_serial s
    JOIN document_line l ON l.id = s.line JOIN document d ON d.id = l.document
    WHERE d.direction = 'in' AND l.quantity > 0 OR d.direction = 'out' AND l.quantity < 0
    UNION ALL SELECT s.serial, s.explanation, l.item FROM stock_serial s
    JOIN stock_line l ON l.id = s.line JOIN stock_doc d ON d.id = l.doc
    WHERE d.kind IN ('opening', 'disassembly') OR d.kind = 'special' AND l.quantity > 0
    UNION ALL SELECT s.serial, s.explanation, d.item FROM stock_doc_serial s
    JOIN stock_doc d ON d.id = s.doc";

/// Lines that take a piece out: sales, returns to suppliers and issues of stock operations.
const ISSUED: &str = "SELECT s.serial, l.item, l.id AS line, 'd' AS source FROM line_serial s
    JOIN document_line l ON l.id = s.line JOIN document d ON d.id = l.document
    WHERE d.direction = 'out' AND l.quantity > 0 OR d.direction = 'in' AND l.quantity < 0
    UNION ALL SELECT s.serial, l.item, l.id, 's' FROM stock_serial s
    JOIN stock_line l ON l.id = s.line JOIN stock_doc d ON d.id = l.doc
    WHERE d.kind IN ('consumption', 'scrap', 'production')
        OR d.kind = 'special' AND l.quantity < 0";

impl Ledger {
    /// The serial numbers of each line of a purchase or sale.
    pub fn serials(&self, document: i64) -> Result<BTreeMap<i64, Vec<Serial>>> {
        self.serials_by_line(
            "SELECT s.* FROM line_serial s JOIN document_line l ON l.id = s.line
             WHERE l.document = ?1 ORDER BY s.line, s.serial",
            document,
        )
    }

    pub fn stock_serials(&self, document: i64) -> Result<BTreeMap<i64, Vec<Serial>>> {
        self.serials_by_line(
            "SELECT s.* FROM stock_serial s JOIN stock_line l ON l.id = s.line
             WHERE l.doc = ?1 ORDER BY s.line, s.serial",
            document,
        )
    }

    fn serials_by_line(&self, sql: &str, document: i64) -> Result<BTreeMap<i64, Vec<Serial>>> {
        let mut statement = self.conn.prepare(sql)?;
        let mut rows = statement.query([document])?;
        let mut serials: BTreeMap<i64, Vec<Serial>> = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let list = serials.entry(row.get("line")?).or_default();
            list.push(serial_from_row(row)?);
        }
        Ok(serials)
    }

    /// The serial numbers of an item that came in more often than they went out, with the
    /// explanation that they came in with.
    pub fn available_serials(&self, item: i64) -> Result<Vec<Serial>> {
        let mut statement = self.conn.prepare(&format!(
            "SELECT serial, max(explanation) AS explanation FROM (
                 SELECT serial, explanation, 1 AS step FROM ({RECEIVED}) WHERE item = ?1
                 UNION ALL SELECT serial, '', -1 FROM ({ISSUED}) WHERE item = ?1)
             GROUP BY serial HAVING sum(step) > 0 ORDER BY serial"
        ))?;
        let rows = statement.query_map([item], serial_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Checks what goes out: not already gone, and received or confirmed by the user. One
    /// without an explanation takes the one that it came in with.
    fn check_issued(
        &self,
        actor: &Actor,
        item: i64,
        line: i64,
        source: &str,
        serials: &mut [Serial],
    ) -> Result<()> {
        let mut gone = self.conn.prepare(&format!(
            "SELECT count(*) FROM ({ISSUED}) WHERE item = ?1 AND serial = ?2
             AND NOT (line = ?3 AND source = ?4)"
        ))?;
        let mut came = self.conn.prepare(&format!(
            "SELECT count(*), coalesce(max(explanation), '') FROM ({RECEIVED})
             WHERE item = ?1 AND serial = ?2"
        ))?;
        for wanted in serials {
            let serial = &wanted.serial;
            let out: i64 = gone.query_row(params![item, serial, line, source], |r| r.get(0))?;
            let (back, known): (i64, String) =
                came.query_row(params![item, serial], |r| Ok((r.get(0)?, r.get(1)?)))?;
            if wanted.explanation.is_empty() {
                wanted.explanation = known;
            }
            if out > 0 && out >= back {
                return Err(Error::Report(vec![format!(
                    "Seria {serial} a fost deja descărcată"
                )]));
            }
            if back == 0 {
                actor.confirm(format!(
                    "Seria {serial} nu apare la nicio intrare a articolului. O salvați?"
                ))?;
            }
        }
        Ok(())
    }

    pub fn save_serials(
        &mut self,
        actor: &Actor,
        document: i64,
        line: i64,
        serials: &[Serial],
    ) -> Result<()> {
        let tx = self.write()?;
        let header = self.document(document)?;
        self.open_document(actor, &header)?;
        let found = self
            .lines(document)?
            .into_iter()
            .find(|l| l.id == line)
            .ok_or(Error::UnknownRecord("Linia"))?;
        let item = found
            .item
            .ok_or(Error::Refused("Seriile țin de liniile cu articol"))?;
        let mut list = cleaned(serials)?;
        if list.len() as i64 * 1_000 > found.quantity.units().abs() {
            return Err(Error::Refused("Sunt mai multe serii decât bucăți pe linie"));
        }
        // A sale takes pieces out, and so does a return to the supplier.
        let sale = header.header.direction == Direction::Out;
        if sale != found.quantity.is_negative() {
            self.check_issued(actor, item, line, "d", &mut list)?;
        }
        tx.execute("DELETE FROM line_serial WHERE line = ?1", [line])?;
        for serial in &list {
            tx.execute(
                "INSERT INTO line_serial VALUES (?1, ?2, ?3)",
                params![line, serial.serial, serial.explanation],
            )?;
        }
        log(&tx, actor, "serii", &header.header.number)?;
        tx.commit()?;
        Ok(())
    }

    pub fn save_stock_serials(
        &mut self,
        actor: &Actor,
        document: i64,
        line: i64,
        serials: &[Serial],
    ) -> Result<()> {
        let tx = self.write()?;
        let (header, lines) = self.stock_document(document)?;
        if header.validated {
            return Err(Error::Validated(header.header.number));
        }
        self.check_date(actor, header.header.date)?;
        let found = lines
            .into_iter()
            .find(|l| l.id == line)
            .ok_or(Error::UnknownRecord("Linia"))?;
        let mut list = cleaned(serials)?;
        if list.len() as i64 * 1_000 > found.quantity.units().abs() {
            return Err(Error::Refused("Sunt mai multe serii decât bucăți pe linie"));
        }
        use crate::stock::StockKind;
        let takes = match header.header.kind {
            StockKind::Consumption | StockKind::Scrap | StockKind::Production => true,
            StockKind::Special => found.quantity.is_negative(),
            _ => false,
        };
        if takes {
            self.check_issued(actor, found.item, line, "s", &mut list)?;
        }
        tx.execute("DELETE FROM stock_serial WHERE line = ?1", [line])?;
        for serial in &list {
            tx.execute(
                "INSERT INTO stock_serial VALUES (?1, ?2, ?3)",
                params![line, serial.serial, serial.explanation],
            )?;
        }
        log(&tx, actor, "serii", &header.header.number)?;
        tx.commit()?;
        Ok(())
    }

    /// Every operation of a serial number that is typed exactly.
    pub fn find_serial(&self, serial: &str) -> Result<Vec<SerialUse>> {
        let mut statement = self.conn.prepare(
            "SELECT s.serial, s.explanation, l.name,
                 CASE d.direction WHEN 'in' THEN 'Intrare' ELSE 'Ieșire' END,
                 d.number, d.date, p.name
             FROM line_serial s JOIN document_line l ON l.id = s.line
             JOIN document d ON d.id = l.document JOIN partner p ON p.id = d.partner
             WHERE s.serial = ?1
             UNION ALL SELECT s.serial, s.explanation, i.name, d.kind, d.number, d.date, ''
             FROM stock_serial s JOIN stock_line l ON l.id = s.line
             JOIN stock_doc d ON d.id = l.doc JOIN item i ON i.id = l.item
             WHERE s.serial = ?1
             UNION ALL SELECT s.serial, s.explanation, i.name, d.kind, d.number, d.date, ''
             FROM stock_doc_serial s JOIN stock_doc d ON d.id = s.doc
             JOIN item i ON i.id = d.item
             WHERE s.serial = ?1 ORDER BY 6",
        )?;
        let rows = statement.query_map([serial.trim()], |r| {
            Ok(SerialUse {
                serial: r.get(0)?,
                explanation: r.get(1)?,
                item: r.get(2)?,
                operation: r.get(3)?,
                number: r.get(4)?,
                date: r.get(5)?,
                partner: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The activity of each line of a purchase or sale that has one.
    pub fn line_activities(&self, document: i64) -> Result<BTreeMap<i64, i64>> {
        let mut statement = self.conn.prepare(
            "SELECT a.line, a.activity FROM line_activity a
             JOIN document_line l ON l.id = a.line WHERE l.document = ?1",
        )?;
        let rows = statement.query_map([document], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn stock_line_activities(&self, document: i64) -> Result<BTreeMap<i64, i64>> {
        let mut statement = self.conn.prepare(
            "SELECT a.line, a.activity FROM stock_line_activity a
             JOIN stock_line l ON l.id = a.line WHERE l.doc = ?1",
        )?;
        let rows = statement.query_map([document], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The project of each line of a purchase or sale, or of a stock document, that has
    /// one.
    pub fn line_projects(&self, document: i64, stock: bool) -> Result<BTreeMap<i64, i64>> {
        let sql = if stock {
            "SELECT p.line, p.project FROM stock_line_project p
             JOIN stock_line l ON l.id = p.line WHERE l.doc = ?1"
        } else {
            "SELECT p.line, p.project FROM line_project p
             JOIN document_line l ON l.id = p.line WHERE l.document = ?1"
        };
        let mut statement = self.conn.prepare(sql)?;
        let rows = statement.query_map([document], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The project only feeds reports, so it can change on a validated document too.
    pub fn set_line_project(
        &mut self,
        actor: &Actor,
        document: i64,
        stock: bool,
        line: i64,
        project: Option<i64>,
    ) -> Result<()> {
        let tx = self.write()?;
        let (date, number, found) = if stock {
            let (header, lines) = self.stock_document(document)?;
            let found = lines.iter().any(|l| l.id == line);
            (header.header.date, header.header.number, found)
        } else {
            let header = self.document(document)?;
            let found = self.lines(document)?.iter().any(|l| l.id == line);
            (header.header.date, header.header.number, found)
        };
        self.check_date(actor, date)?;
        if !found {
            return Err(Error::UnknownRecord("Linia"));
        }
        let table = if stock {
            "stock_line_project"
        } else {
            "line_project"
        };
        tx.execute(&format!("DELETE FROM {table} WHERE line = ?1"), [line])?;
        if let Some(project) = project {
            let sql = "SELECT 1 FROM grp WHERE id = ?1 AND category = 'projects'";
            if !tx.prepare(sql)?.exists([project])? {
                return Err(Error::UnknownRecord("Proiectul"));
            }
            tx.execute(
                &format!("INSERT INTO {table} VALUES (?1, ?2)"),
                [line, project],
            )?;
        }
        log(&tx, actor, "proiect", &number)?;
        tx.commit()?;
        Ok(())
    }

    /// Gives a new line the activity of its item, or else that of its warehouse. It is
    /// kept with the line, so a later change of either leaves it.
    pub(crate) fn follow_activity(
        &self,
        tx: &Transaction<'_>,
        stock: bool,
        line: i64,
        item: impl Into<Option<i64>>,
        warehouse: Option<i64>,
        document: i64,
    ) -> Result<()> {
        let (table, header) = if stock {
            (
                "stock_line_activity",
                "(SELECT warehouse FROM stock_doc WHERE id = ?4)",
            )
        } else {
            ("line_activity", "nullif(?4, ?4)")
        };
        let item: Option<i64> = item.into();
        tx.execute(
            &format!(
                "INSERT OR IGNORE INTO {table}
                 SELECT ?1, activity FROM (
                     SELECT coalesce((SELECT activity FROM item WHERE id = ?2),
                         (SELECT activity FROM warehouse
                          WHERE id = coalesce(?3, {header}))) AS activity)
                 WHERE activity IS NOT NULL"
            ),
            params![line, item, warehouse, document],
        )?;
        Ok(())
    }

    fn require_activity(&self, activity: i64) -> Result<()> {
        let sql = "SELECT 1 FROM grp WHERE id = ?1 AND category = 'activities'";
        if self.conn.prepare(sql)?.exists([activity])? {
            Ok(())
        } else {
            Err(Error::UnknownRecord("Activitatea"))
        }
    }

    /// The activity only feeds reports, so it can change on a validated document too.
    pub fn set_line_activity(
        &mut self,
        actor: &Actor,
        document: i64,
        line: i64,
        activity: Option<i64>,
    ) -> Result<()> {
        let tx = self.write()?;
        let header = self.document(document)?;
        self.check_date(actor, header.header.date)?;
        if !self.lines(document)?.iter().any(|l| l.id == line) {
            return Err(Error::UnknownRecord("Linia"));
        }
        self.put_line_activity(&tx, line, activity)?;
        log(&tx, actor, "activitate", &header.header.number)?;
        tx.commit()?;
        Ok(())
    }

    /// The write of `set_line_activity`, for a caller that knows the line.
    pub(crate) fn put_line_activity(
        &self,
        tx: &Transaction<'_>,
        line: i64,
        activity: Option<i64>,
    ) -> Result<()> {
        tx.execute("DELETE FROM line_activity WHERE line = ?1", [line])?;
        if let Some(activity) = activity {
            self.require_activity(activity)?;
            tx.execute(
                "INSERT INTO line_activity VALUES (?1, ?2)",
                [line, activity],
            )?;
        }
        Ok(())
    }

    pub fn set_stock_line_activity(
        &mut self,
        actor: &Actor,
        document: i64,
        line: i64,
        activity: Option<i64>,
    ) -> Result<()> {
        let tx = self.write()?;
        let (header, lines) = self.stock_document(document)?;
        self.check_date(actor, header.header.date)?;
        if !lines.iter().any(|l| l.id == line) {
            return Err(Error::UnknownRecord("Linia"));
        }
        tx.execute("DELETE FROM stock_line_activity WHERE line = ?1", [line])?;
        if let Some(activity) = activity {
            self.require_activity(activity)?;
            tx.execute(
                "INSERT INTO stock_line_activity VALUES (?1, ?2)",
                [line, activity],
            )?;
        }
        log(&tx, actor, "activitate", &header.header.number)?;
        tx.commit()?;
        Ok(())
    }
}
