//! Files attached to a record. They are kept in the books, so a backup holds them, and they
//! are only ever given back as downloads.

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::ledger::{Actor, Ledger, log};
use crate::{Error, Result};

pub const ATTACHMENT_LIMIT: usize = 10 * 1024 * 1024;
const PER_RECORD: i64 = 30;
/// Of one company, so that one user cannot fill the disk.
const TOTAL: i64 = 500 * 1024 * 1024;
const NAME: usize = 150;

/// The kinds of records that take attachments, with their tables.
pub const ATTACHED: [(&str, &str); 11] = [
    ("partner", "partner"),
    ("item", "item"),
    ("document", "document"),
    ("stock", "stock_doc"),
    ("entry", "entry"),
    ("employee", "employee"),
    ("asset", "asset"),
    ("contract", "contract"),
    ("order", "trade_order"),
    ("sick", "sick_leave"),
    ("leave", "leave"),
];

#[derive(Debug, Clone, Serialize)]
pub struct Attachment {
    pub id: i64,
    pub name: String,
    pub size: i64,
    pub at: String,
    pub user: String,
}

/// The last part of a name, without what a path or a header could read.
fn clean_name(name: &str) -> Result<String> {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '"' | ':' | '*' | '?' | '<' | '>' | '|'))
        .collect();
    let clean = clean.trim().trim_start_matches('.').to_owned();
    if clean.is_empty() {
        return Err(Error::MissingField("Numele fișierului"));
    }
    if clean.chars().count() > NAME {
        return Err(Error::OutOfRange("Numele fișierului"));
    }
    Ok(clean)
}

impl Ledger {
    fn attached_to(&self, what: &str, record: i64) -> Result<()> {
        let table = ATTACHED
            .iter()
            .find(|(own, _)| *own == what)
            .map(|(_, table)| table)
            .ok_or(Error::UnknownRecord("Înregistrarea"))?;
        // The table name comes from the fixed list above.
        let sql = format!("SELECT 1 FROM {table} WHERE id = ?1");
        if self.conn.prepare(&sql)?.exists([record])? {
            Ok(())
        } else {
            Err(Error::UnknownRecord("Înregistrarea"))
        }
    }

    /// The list that a partner is in, for the rights of its files.
    pub fn partner_screen(&self, id: i64) -> Result<Option<&'static str>> {
        let kind: Option<String> = self
            .conn
            .query_row("SELECT kind FROM partner WHERE id = ?1", [id], |r| r.get(0))
            .optional()?;
        Ok(kind.map(|k| if k == "S" { "suppliers" } else { "customers" }))
    }

    pub fn attachments(&self, what: &str, record: i64) -> Result<Vec<Attachment>> {
        let mut statement = self.conn.prepare(
            "SELECT id, name, size, at, user FROM attachment
             WHERE what = ?1 AND record = ?2 ORDER BY id",
        )?;
        let rows = statement.query_map(params![what, record], |r| {
            Ok(Attachment {
                id: r.get(0)?,
                name: r.get(1)?,
                size: r.get(2)?,
                at: r.get(3)?,
                user: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn attach(
        &mut self,
        actor: &Actor,
        what: &str,
        record: i64,
        name: &str,
        content: &[u8],
    ) -> Result<i64> {
        let name = clean_name(name)?;
        if content.is_empty() || content.len() > ATTACHMENT_LIMIT {
            return Err(Error::Invalid(
                "Un fișier atașat are cel mult 10 MB și nu este gol".to_owned(),
            ));
        }
        let tx = self.write()?;
        self.attached_to(what, record)?;
        let (count, total): (i64, i64) = tx.query_row(
            "SELECT count(*) FILTER (WHERE what = ?1 AND record = ?2), coalesce(sum(size), 0)
             FROM attachment",
            params![what, record],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let size = i64::try_from(content.len()).map_err(|_| Error::TooLarge)?;
        if count >= PER_RECORD || total + size > TOTAL {
            return Err(Error::Refused(
                "S-a atins numărul sau mărimea maximă a fișierelor atașate",
            ));
        }
        tx.execute(
            "INSERT INTO attachment (what, record, name, size, user, content)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![what, record, name, size, actor.name, content],
        )?;
        let id = tx.last_insert_rowid();
        log(
            &tx,
            actor,
            "atașare fișier",
            &format!("{what} {record} {name}"),
        )?;
        tx.commit()?;
        Ok(id)
    }

    /// The name and bytes of one attachment of one record.
    pub fn attachment(&self, what: &str, record: i64, id: i64) -> Result<(String, Vec<u8>)> {
        self.conn
            .query_row(
                "SELECT name, content FROM attachment WHERE id = ?1 AND what = ?2 AND record = ?3",
                params![id, what, record],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Fișierul"))
    }

    pub fn delete_attachment(
        &mut self,
        actor: &Actor,
        what: &str,
        record: i64,
        id: i64,
    ) -> Result<()> {
        let tx = self.write()?;
        let (name, _) = self.attachment(what, record, id)?;
        actor.confirm(format!("Ștergeți fișierul atașat „{name}”?"))?;
        tx.execute("DELETE FROM attachment WHERE id = ?1", [id])?;
        log(
            &tx,
            actor,
            "ștergere fișier atașat",
            &format!("{what} {record} {name}"),
        )?;
        tx.commit()?;
        Ok(())
    }
}
