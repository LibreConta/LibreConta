//! What changed in the books since a place, in the order in which it happened. The programs
//! outside read it with "changed since", and the messages to them are made from it.

use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Result;
use crate::ledger::Ledger;

/// One change of a record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Changed {
    pub id: i64,
    pub at: String,
    pub user: String,
    /// `document`, `stock`, `entry`, `partner` or `item`.
    pub what: String,
    pub record: i64,
    /// `add`, `modify` or `delete`.
    pub change: String,
    /// `line` when only a line of the record changed.
    pub part: String,
}

/// How far the books were read for the messages: the last number of each list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub history: i64,
    pub payment: i64,
    pub step: i64,
    pub received: i64,
    /// What ANAF had said about each file, as one sum: it has no list of its own.
    pub answers: Vec<(i64, String)>,
}

/// Something that a program outside may want to hear of.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub kind: &'static str,
    pub data: Value,
}

/// The kinds of events, with the words of the page.
pub const EVENTS: [(&str, &str); 7] = [
    ("document.validated", "Factură sau alt document validat"),
    ("document.devalidated", "Document devalidat"),
    ("payment.received", "Încasare de la un client"),
    ("payment.made", "Plată către un furnizor"),
    ("anaf.answer", "Răspuns de la ANAF pentru o factură trimisă"),
    ("invoice.received", "Factură primită prin SPV"),
    ("month.closed", "Lună închisă"),
];

impl Ledger {
    /// The changes after a number, at most `most` of them.
    pub fn changes(&self, after: i64, most: u32) -> Result<Vec<Changed>> {
        let mut read = self.conn.prepare_cached(
            "SELECT h.id, coalesce(l.at, ''), coalesce(l.user, ''), h.what, h.record, h.change, h.part
             FROM record_history h LEFT JOIN operation_log l ON l.id = h.log
             WHERE h.id > ?1 ORDER BY h.id LIMIT ?2",
        )?;
        let rows = read.query_map(params![after, most], |r| {
            Ok(Changed {
                id: r.get(0)?,
                at: r.get(1)?,
                user: r.get(2)?,
                what: r.get(3)?,
                record: r.get(4)?,
                change: r.get(5)?,
                part: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The records of one kind that changed at or after a moment (UTC, as the log writes it).
    pub fn changed_since(&self, what: &str, moment: &str) -> Result<Vec<i64>> {
        let mut read = self.conn.prepare_cached(
            "SELECT DISTINCT h.record FROM record_history h JOIN operation_log l ON l.id = h.log
             WHERE h.what = ?1 AND l.at >= ?2",
        )?;
        let rows = read.query_map([what, moment], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Where the books stand now.
    pub fn place(&self) -> Result<Place> {
        let last = |sql: &str| -> Result<i64> { Ok(self.conn.query_row(sql, [], |r| r.get(0))?) };
        Ok(Place {
            history: last("SELECT coalesce(max(id), 0) FROM record_history")?,
            payment: last("SELECT coalesce(max(id), 0) FROM payment")?,
            step: last("SELECT coalesce(max(id), 0) FROM closing_step")?,
            received: last("SELECT coalesce(max(id), 0) FROM efactura_received")?,
            answers: self.answers()?,
        })
    }

    /// The files that wait for ANAF or were answered, with their state.
    fn answers(&self) -> Result<Vec<(i64, String)>> {
        let mut read = self.conn.prepare_cached(
            "SELECT document, state FROM efactura_file WHERE state <> 'generated' ORDER BY id DESC LIMIT 2000",
        )?;
        let rows = read.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn document_data(&self, id: i64) -> Result<Value> {
        let found = self.conn.query_row(
            "SELECT d.direction, d.type, d.number, d.date, d.due, d.owed, p.id, p.code, p.name, p.tax_code
             FROM document d JOIN partner p ON p.id = d.partner WHERE d.id = ?1",
            [id],
            |r| {
                let owed: Option<crate::money::Money> = r.get(5)?;
                Ok(json!({
                    "id": id, "direction": r.get::<_, String>(0)?, "type": r.get::<_, String>(1)?,
                    "number": r.get::<_, String>(2)?, "date": r.get::<_, String>(3)?,
                    "due": r.get::<_, String>(4)?, "total": owed,
                    "partner": { "id": r.get::<_, i64>(6)?, "code": r.get::<_, String>(7)?,
                        "name": r.get::<_, String>(8)?, "tax_code": r.get::<_, String>(9)? },
                }))
            },
        );
        match found {
            Ok(found) => Ok(found),
            // It was deleted since.
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(json!({ "id": id })),
            Err(error) => Err(error.into()),
        }
    }

    /// One document in the words of a person.
    pub fn document_line(&self, id: i64) -> Result<String> {
        let document = self.document(id)?;
        let head = &document.header;
        let what = match head.direction {
            crate::document::Direction::In => "Intrare",
            crate::document::Direction::Out => "Ieșire",
        };
        Ok(format!(
            "{what} {} din {}, {}, total {}",
            head.number,
            head.date.format("%d.%m.%Y"),
            document.partner_name,
            document.total
        ))
    }

    /// What happened after `place`, and the new place.
    pub fn events(&self, place: &Place) -> Result<(Vec<Event>, Place)> {
        let now = self.place()?;
        let mut events = Vec::new();
        let mut read = self.conn.prepare_cached(
            "SELECT record, old ->> 'account', new ->> 'account' FROM record_history
             WHERE id > ?1 AND id <= ?2 AND what = 'document' AND change = 'modify' AND part = ''
             ORDER BY id",
        )?;
        let changed = read.query_map([place.history, now.history], |r| {
            Ok((
                r.get(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })?;
        for row in changed {
            let (id, before, after): (i64, _, _) = row?;
            let kind = match (before, after) {
                (None, Some(_)) => "document.validated",
                (Some(_), None) => "document.devalidated",
                _ => continue,
            };
            events.push(Event {
                kind,
                data: json!({ "document": self.document_data(id)? }),
            });
        }
        let mut read = self.conn.prepare_cached(
            "SELECT id, document, date, amount, account FROM payment
             WHERE id > ?1 AND id <= ?2 AND entry IS NOT NULL ORDER BY id",
        )?;
        let paid = read.query_map([place.payment, now.payment], |r| {
            let amount: crate::money::Money = r.get(3)?;
            Ok((
                r.get::<_, i64>(1)?,
                json!({ "id": r.get::<_, i64>(0)?, "date": r.get::<_, String>(2)?, "amount": amount,
                    "account": r.get::<_, Option<String>>(4)? }),
            ))
        })?;
        for row in paid {
            let (document, payment) = row?;
            let document = self.document_data(document)?;
            let kind = if document["direction"] == "out" {
                "payment.received"
            } else {
                "payment.made"
            };
            events.push(Event {
                kind,
                data: json!({ "payment": payment, "document": document }),
            });
        }
        for (document, state) in &now.answers {
            let before = place.answers.iter().find(|(id, _)| id == document);
            if matches!(state.as_str(), "accepted" | "rejected")
                && before.is_none_or(|(_, was)| was != state)
            {
                let message: String = self.conn.query_row(
                    "SELECT message FROM efactura_file WHERE document = ?1",
                    [document],
                    |r| r.get(0),
                )?;
                events.push(Event {
                    kind: "anaf.answer",
                    data: json!({ "state": state, "message": message, "document": self.document_data(*document)? }),
                });
            }
        }
        let mut read = self.conn.prepare_cached(
            "SELECT id, supplier, tax_code, number, date, total, currency FROM efactura_received
             WHERE id > ?1 AND id <= ?2 AND direction = 'in' ORDER BY id",
        )?;
        let came = read.query_map([place.received, now.received], |r| {
            let total: crate::money::Money = r.get(5)?;
            Ok(json!({ "invoice": {
                "id": r.get::<_, i64>(0)?, "supplier": r.get::<_, String>(1)?, "tax_code": r.get::<_, String>(2)?,
                "number": r.get::<_, String>(3)?, "date": r.get::<_, String>(4)?, "total": total, "currency": r.get::<_, String>(6)?,
            } }))
        })?;
        for data in came {
            events.push(Event {
                kind: "invoice.received",
                data: data?,
            });
        }
        let mut read = self.conn.prepare_cached(
            "SELECT month FROM closing_step WHERE id > ?1 AND id <= ?2 AND step = 'month' ORDER BY id",
        )?;
        for month in read.query_map([place.step, now.step], |r| r.get::<_, String>(0))? {
            events.push(Event {
                kind: "month.closed",
                data: json!({ "month": month? }),
            });
        }
        Ok((events, now))
    }
}
