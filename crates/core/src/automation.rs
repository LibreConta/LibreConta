//! What programs outside use: their keys, the answers already given to them, the messages that
//! go out to them, and what waits for a person. It is kept in `automatizari.db`, next to
//! `utilizatori.db`, and never holds a key itself, only its hash.

use std::path::Path;
use std::time::Duration;

use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::users::Rights;
use crate::{Error, Result};

/// Repeats of a request are recognised for this long.
const REMEMBERED: &str = "-7 days";
/// So many of the last ones of a key are remembered whatever the clock says.
const KEPT_ANYWAY: u32 = 1000;
/// The messages that ended are kept for this long, for who looks what happened.
const DELIVERED: &str = "-30 days";
/// What stands beside a request whose key is over.
const KEY_ENDED: &str = "Cheia asistentului a expirat";
/// The pauses between the attempts of a message, in minutes. After the last one it has failed.
pub const PAUSES: [i64; 8] = [1, 5, 30, 120, 300, 600, 840, 1440];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyKind {
    #[default]
    Program,
    /// What it writes stays unvalidated, and what cannot be taken back waits for a person.
    Assistant,
}

impl KeyKind {
    fn code(self) -> &'static str {
        match self {
            KeyKind::Program => "program",
            KeyKind::Assistant => "assistant",
        }
    }
}

/// A key as the Admin sees it. The key itself is shown once, when it is made.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ApiKey {
    #[serde(skip_deserializing)]
    pub id: i64,
    pub name: String,
    pub kind: KeyKind,
    /// The user in whose name it works. It can never do more than that user.
    pub user: i64,
    /// The codes of the companies. None: every company of the user, also those made later.
    pub companies: Vec<String>,
    pub rights: Rights,
    /// Salaries, personal codes and bank accounts of people.
    pub personal: bool,
    pub per_minute: u32,
    pub until: Option<NaiveDate>,
    #[serde(skip_deserializing)]
    pub stopped: bool,
    /// The first letters, by which a person knows which one it is.
    #[serde(skip_deserializing)]
    pub hint: String,
    #[serde(skip_deserializing)]
    pub made: String,
    #[serde(skip_deserializing)]
    pub last_used: Option<String>,
}

/// Where messages go when something happens in the books.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Webhook {
    #[serde(skip_deserializing)]
    pub id: i64,
    pub name: String,
    pub url: String,
    pub company: String,
    pub events: Vec<String>,
    #[serde(skip_deserializing)]
    pub stopped: bool,
}

/// One message on its way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Delivery {
    pub id: i64,
    pub webhook: i64,
    pub event: String,
    pub body: String,
    pub made: String,
    /// `waiting`, `delivered` or `failed`.
    pub state: String,
    pub attempts: i64,
    pub next: Option<String>,
    pub answer: String,
}

/// What an assistant asked for and a person decides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Approval {
    pub id: i64,
    pub key: i64,
    pub key_name: String,
    pub company: String,
    pub method: String,
    pub path: String,
    pub body: Value,
    /// In words, for the person.
    pub summary: String,
    pub why: String,
    pub made: String,
    /// `waiting`, `approved`, `refused` or `failed`.
    pub state: String,
    pub by: String,
    pub decided: Option<String>,
    pub answer: Value,
}

/// What is known about a request that carries a repeat key.
#[derive(Debug, PartialEq, Eq)]
pub enum Repeat {
    /// It is the first one, and it is noted now.
    New,
    /// The answer of the first one.
    Done { status: u16, body: String },
    /// The first one still works, or the program ended in the middle of it.
    Unknown,
    /// The same key came with something else.
    Other,
}

pub struct Automation {
    conn: Connection,
}

fn key_of(r: &Row<'_>) -> rusqlite::Result<ApiKey> {
    let list = |text: String| text.split_whitespace().map(str::to_owned).collect();
    let rights: String = r.get("rights")?;
    let kind: String = r.get("kind")?;
    Ok(ApiKey {
        id: r.get("id")?,
        name: r.get("name")?,
        kind: if kind == "assistant" {
            KeyKind::Assistant
        } else {
            KeyKind::Program
        },
        user: r.get("user")?,
        companies: list(r.get("companies")?),
        rights: serde_json::from_str(&rights).unwrap_or_default(),
        personal: r.get("personal")?,
        per_minute: r.get("per_minute")?,
        until: r.get("until")?,
        stopped: r.get("stopped")?,
        hint: r.get("hint")?,
        made: r.get("made")?,
        last_used: r.get("last_used")?,
    })
}

fn webhook_of(r: &Row<'_>) -> rusqlite::Result<Webhook> {
    let events: String = r.get("events")?;
    Ok(Webhook {
        id: r.get("id")?,
        name: r.get("name")?,
        url: r.get("url")?,
        company: r.get("company")?,
        events: events.split_whitespace().map(str::to_owned).collect(),
        stopped: r.get("stopped")?,
    })
}

fn delivery_of(r: &Row<'_>) -> rusqlite::Result<Delivery> {
    Ok(Delivery {
        id: r.get("id")?,
        webhook: r.get("webhook")?,
        event: r.get("event")?,
        body: r.get("body")?,
        made: r.get("made")?,
        state: r.get("state")?,
        attempts: r.get("attempts")?,
        next: r.get("next")?,
        answer: r.get("answer")?,
    })
}

fn approval_of(r: &Row<'_>) -> rusqlite::Result<Approval> {
    let json = |text: String| serde_json::from_str(&text).unwrap_or(Value::Null);
    let over: String = r.get("over")?;
    let over = match over.as_str() {
        "late" => Some("Cererea a expirat: nu a hotărât nimeni în 7 zile"),
        "key" => Some(KEY_ENDED),
        _ => None,
    };
    Ok(Approval {
        id: r.get("id")?,
        key: r.get("key")?,
        key_name: r.get("key_name")?,
        company: r.get("company")?,
        method: r.get("method")?,
        path: r.get("path")?,
        body: json(r.get("body")?),
        summary: r.get("summary")?,
        why: r.get("why")?,
        made: r.get("made")?,
        state: match over {
            Some(_) => "failed".to_owned(),
            None => r.get("state")?,
        },
        by: r.get("by_user")?,
        decided: match over {
            Some(KEY_ENDED) => r
                .get::<_, String>("until")
                .map(|day| Some(day + "T23:59:59Z"))?,
            Some(_) => r.get("last")?,
            None => r.get("decided")?,
        },
        answer: match over {
            Some(said) => serde_json::json!({ "error": said }),
            None => json(r.get("answer")?),
        },
    })
}

/// The requests as they stand by the clock of now. What is too old, or was asked by a key that
/// has ended, shows as ended and is written nowhere: a clock that is ahead for a moment ends
/// nothing, and who decides is measured again.
const APPROVALS: &str = "SELECT * FROM (
    SELECT a.*, coalesce(k.name, '') AS key_name, k.until,
        strftime('%Y-%m-%dT%H:%M:%SZ', a.made, '+7 days') AS last, CASE
        WHEN a.state <> 'waiting' THEN ''
        WHEN a.made < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-7 days') THEN 'late'
        WHEN k.until < date('now', 'localtime') THEN 'key'
        ELSE '' END AS over
    FROM approval a LEFT JOIN api_key k ON k.id = a.key) a";

impl Automation {
    pub fn open(folder: &Path) -> Result<Self> {
        std::fs::create_dir_all(folder)?;
        let file = folder.join("automatizari.db");
        // Hashes of keys and what was answered: only the account of the program may read them.
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .mode(0o600)
                .open(&file)?;
        }
        let conn = Connection::open(file)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS api_key (
                id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE,
                kind TEXT NOT NULL CHECK (kind IN ('program', 'assistant')),
                user INTEGER NOT NULL, hash BLOB NOT NULL UNIQUE, hint TEXT NOT NULL,
                companies TEXT NOT NULL, rights TEXT NOT NULL,
                personal INTEGER NOT NULL CHECK (personal IN (0, 1)),
                per_minute INTEGER NOT NULL CHECK (per_minute BETWEEN 1 AND 100000),
                until TEXT, stopped INTEGER NOT NULL DEFAULT 0 CHECK (stopped IN (0, 1)),
                made TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
                last_used TEXT
            ) STRICT;
            CREATE TABLE IF NOT EXISTS repeat (
                key INTEGER NOT NULL REFERENCES api_key (id) ON DELETE CASCADE,
                name TEXT NOT NULL, request BLOB NOT NULL, status INTEGER, body TEXT,
                at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
                PRIMARY KEY (key, name)
            ) STRICT, WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS repeat_at ON repeat (key, at);
            CREATE TABLE IF NOT EXISTS webhook (
                id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, url TEXT NOT NULL,
                company TEXT NOT NULL, events TEXT NOT NULL, secret BLOB NOT NULL,
                stopped INTEGER NOT NULL DEFAULT 0 CHECK (stopped IN (0, 1))
            ) STRICT;
            -- How far the books of a company were read for the messages.
            CREATE TABLE IF NOT EXISTS reading (
                company TEXT PRIMARY KEY, place TEXT NOT NULL
            ) STRICT, WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS delivery (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                webhook INTEGER NOT NULL REFERENCES webhook (id) ON DELETE CASCADE,
                event TEXT NOT NULL, body TEXT NOT NULL,
                made TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
                state TEXT NOT NULL DEFAULT 'waiting'
                    CHECK (state IN ('waiting', 'delivered', 'failed')),
                attempts INTEGER NOT NULL DEFAULT 0, next TEXT, answer TEXT NOT NULL DEFAULT ''
            ) STRICT;
            CREATE INDEX IF NOT EXISTS delivery_waiting ON delivery (next) WHERE state = 'waiting';
            CREATE TABLE IF NOT EXISTS approval (
                id INTEGER PRIMARY KEY AUTOINCREMENT, key INTEGER NOT NULL,
                company TEXT NOT NULL, method TEXT NOT NULL, path TEXT NOT NULL,
                body TEXT NOT NULL, summary TEXT NOT NULL, why TEXT NOT NULL,
                made TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
                state TEXT NOT NULL DEFAULT 'waiting'
                    CHECK (state IN ('waiting', 'working', 'approved', 'refused', 'failed')),
                by_user TEXT NOT NULL DEFAULT '', decided TEXT, answer TEXT NOT NULL DEFAULT 'null'
            ) STRICT;",
        )?;
        // The program ended while one was being done: nobody knows how it ended.
        conn.execute(
            "UPDATE approval SET state = 'failed', answer = ?1 WHERE state = 'working'",
            [serde_json::json!({ "error": "Programul s-a oprit în timpul operației. Verificați dacă s-a făcut" }).to_string()],
        )?;
        Ok(Automation { conn })
    }

    pub fn keys(&self) -> Result<Vec<ApiKey>> {
        let mut read = self.conn.prepare("SELECT * FROM api_key ORDER BY id")?;
        let rows = read.query_map([], key_of)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn key(&self, id: i64) -> Result<ApiKey> {
        self.conn
            .query_row("SELECT * FROM api_key WHERE id = ?1", [id], key_of)
            .optional()?
            .ok_or(Error::UnknownRecord("Cheia"))
    }

    fn checked(&self, id: Option<i64>, key: &ApiKey) -> Result<(String, String)> {
        let name = key.name.trim();
        if name.is_empty() || name.chars().count() > 60 {
            return Err(Error::Refused(
                "Dați cheii un nume scurt, de exemplu numele programului care o folosește",
            ));
        }
        let taken = self
            .conn
            .prepare("SELECT 1 FROM api_key WHERE name = ?1 AND id <> ?2")?
            .exists(params![name, id.unwrap_or(0)])?;
        if taken {
            return Err(Error::Invalid(format!("Există deja o cheie „{name}”")));
        }
        if !(1..=100_000).contains(&key.per_minute) {
            return Err(Error::OutOfRange("Cereri pe minut"));
        }
        let rights = serde_json::to_string(&key.rights)
            .map_err(|_| Error::Refused("Drepturile cheii nu pot fi salvate"))?;
        Ok((name.to_owned(), rights))
    }

    /// Keeps a new key by the hash of its text.
    pub fn add_key(&self, key: &ApiKey, hash: &[u8], hint: &str) -> Result<ApiKey> {
        let (name, rights) = self.checked(None, key)?;
        self.conn.execute(
            "INSERT INTO api_key (name, kind, user, hash, hint, companies, rights, personal, per_minute, until)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![name, key.kind.code(), key.user, hash, hint, key.companies.join(" "), rights, key.personal, key.per_minute, key.until],
        )?;
        self.key(self.conn.last_insert_rowid())
    }

    /// Changes what a key may do. Its kind and its user stay: another one is another key.
    pub fn change_key(&self, id: i64, key: &ApiKey) -> Result<ApiKey> {
        let (name, rights) = self.checked(Some(id), key)?;
        // One that has ended and gets a new last day does not bring its old requests back.
        self.end_requests(
            "id = ?2 AND until < date('now', 'localtime')",
            id,
            KEY_ENDED,
        )?;
        let changed = self.conn.execute(
            "UPDATE api_key SET name = ?2, companies = ?3, rights = ?4, personal = ?5,
                 per_minute = ?6, until = ?7 WHERE id = ?1",
            params![
                id,
                name,
                key.companies.join(" "),
                rights,
                key.personal,
                key.per_minute,
                key.until
            ],
        )?;
        if changed == 0 {
            return Err(Error::UnknownRecord("Cheia"));
        }
        self.key(id)
    }

    /// Stops a key or lets it work again. What it asked of a person ends when it is stopped.
    pub fn stop_key(&self, id: i64, stopped: bool) -> Result<ApiKey> {
        self.conn.execute(
            "UPDATE api_key SET stopped = ?2 WHERE id = ?1",
            params![id, stopped],
        )?;
        self.end_requests(
            "id = ?2 AND stopped",
            id,
            "Cheia asistentului a fost oprită",
        )?;
        self.key(id)
    }

    /// Removes a key for good. What waits for approval from it is refused.
    pub fn drop_key(&mut self, id: i64) -> Result<ApiKey> {
        let key = self.key(id)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE approval SET state = 'refused', decided = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE key = ?1 AND state = 'waiting'",
            [id],
        )?;
        tx.execute("DELETE FROM api_key WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(key)
    }

    /// The key with this hash, and the note that it was used today.
    pub fn use_key(&self, hash: &[u8]) -> Result<Option<ApiKey>> {
        let key = self
            .conn
            .query_row("SELECT * FROM api_key WHERE hash = ?1", [hash], key_of)
            .optional()?;
        if let Some(key) = &key {
            // Once a minute is enough for the eyes of a person.
            self.conn.execute(
                "UPDATE api_key SET last_used = strftime('%Y-%m-%dT%H:%M:00Z', 'now')
                 WHERE id = ?1 AND last_used IS NOT strftime('%Y-%m-%dT%H:%M:00Z', 'now')",
                [key.id],
            )?;
        }
        Ok(key)
    }

    /// Notes a request before it is done, so that a second one is never done again.
    pub fn begin(&self, key: i64, name: &str, request: &[u8]) -> Result<Repeat> {
        // By the clock alone, one that is ahead for a moment would forget all of them.
        self.conn.execute(
            "DELETE FROM repeat WHERE key = ?1
                 AND at < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?2)
                 AND at < (SELECT at FROM repeat WHERE key = ?1
                           ORDER BY at DESC LIMIT 1 OFFSET ?3)",
            params![key, REMEMBERED, KEPT_ANYWAY - 1],
        )?;
        let new = self.conn.execute(
            "INSERT OR IGNORE INTO repeat (key, name, request) VALUES (?1, ?2, ?3)",
            params![key, name, request],
        )?;
        if new == 1 {
            return Ok(Repeat::New);
        }
        let (kept, status, body): (Vec<u8>, Option<u16>, Option<String>) = self.conn.query_row(
            "SELECT request, status, body FROM repeat WHERE key = ?1 AND name = ?2",
            params![key, name],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        Ok(match (status, body) {
            _ if kept != request => Repeat::Other,
            (Some(status), Some(body)) => Repeat::Done { status, body },
            _ => Repeat::Unknown,
        })
    }

    /// Keeps the answer of a request. One that changed nothing may be asked again.
    pub fn end(&self, key: i64, name: &str, answer: Option<(u16, &str)>) -> Result<()> {
        match answer {
            Some((status, body)) => self.conn.execute(
                "UPDATE repeat SET status = ?3, body = ?4 WHERE key = ?1 AND name = ?2",
                params![key, name, status, body],
            )?,
            None => self.conn.execute(
                "DELETE FROM repeat WHERE key = ?1 AND name = ?2",
                params![key, name],
            )?,
        };
        Ok(())
    }

    pub fn webhooks(&self) -> Result<Vec<Webhook>> {
        let mut read = self.conn.prepare("SELECT * FROM webhook ORDER BY id")?;
        let rows = read.query_map([], webhook_of)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn webhook(&self, id: i64) -> Result<Webhook> {
        self.conn
            .query_row("SELECT * FROM webhook WHERE id = ?1", [id], webhook_of)
            .optional()?
            .ok_or(Error::UnknownRecord("Adresa pentru mesaje"))
    }

    pub fn save_webhook(&self, id: Option<i64>, hook: &Webhook, secret: &[u8]) -> Result<Webhook> {
        if hook.events.is_empty() {
            return Err(Error::Refused("Alegeți cel puțin un eveniment"));
        }
        let events = hook.events.join(" ");
        let (name, url) = (hook.name.trim(), hook.url.trim());
        let id = if let Some(id) = id {
            self.webhook(id)?;
            self.conn.execute(
                "UPDATE webhook SET name = ?2, url = ?3, company = ?4, events = ?5 WHERE id = ?1",
                params![id, name, url, hook.company, events],
            )?;
            id
        } else {
            self.conn.execute(
                "INSERT INTO webhook (name, url, company, events, secret) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![name, url, hook.company, events, secret],
            )?;
            self.conn.last_insert_rowid()
        };
        self.webhook(id)
    }

    pub fn stop_webhook(&self, id: i64, stopped: bool) -> Result<Webhook> {
        self.conn.execute(
            "UPDATE webhook SET stopped = ?2 WHERE id = ?1",
            params![id, stopped],
        )?;
        self.webhook(id)
    }

    pub fn drop_webhook(&self, id: i64) -> Result<()> {
        self.webhook(id)?;
        self.conn
            .execute("DELETE FROM webhook WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn webhook_secret(&self, id: i64) -> Result<Vec<u8>> {
        let sql = "SELECT secret FROM webhook WHERE id = ?1";
        Ok(self.conn.query_row(sql, [id], |r| r.get(0))?)
    }

    /// How far the books of a company were read. Nothing: never, so only what comes next counts.
    pub fn place(&self, company: &str) -> Result<Option<String>> {
        let sql = "SELECT place FROM reading WHERE company = ?1";
        Ok(self
            .conn
            .query_row(sql, [company], |r| r.get(0))
            .optional()?)
    }

    /// Keeps the new messages together with how far the books were read, so that none is made
    /// twice and none is lost.
    pub fn queue(
        &mut self,
        company: &str,
        place: &str,
        messages: &[(i64, String, String)],
    ) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (webhook, event, body) in messages {
            tx.execute(
                "INSERT INTO delivery (webhook, event, body, next)
                 VALUES (?1, ?2, ?3, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))",
                params![webhook, event, body],
            )?;
        }
        tx.execute(
            "INSERT INTO reading (company, place) VALUES (?1, ?2)
             ON CONFLICT (company) DO UPDATE SET place = excluded.place",
            [company, place],
        )?;
        tx.execute(
            "DELETE FROM delivery WHERE state <> 'waiting'
                 AND made < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?1)",
            [DELIVERED],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The messages whose time has come. A time further away than the longest pause was written
    /// while the clock was wrong.
    pub fn due(&self, most: u32) -> Result<Vec<(Delivery, Webhook)>> {
        let mut read = self.conn.prepare(
            "SELECT d.* FROM delivery d JOIN webhook w ON w.id = d.webhook
             WHERE d.state = 'waiting' AND NOT w.stopped
                 AND (d.next <= strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
                     OR d.next > strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?2))
             ORDER BY d.id LIMIT ?1",
        )?;
        let longest = format!("+{} minutes", PAUSES[PAUSES.len() - 1]);
        let rows: Vec<Delivery> = read
            .query_map(params![most, longest], delivery_of)?
            .collect::<rusqlite::Result<_>>()?;
        rows.into_iter()
            .map(|d| Ok((d.clone(), self.webhook(d.webhook)?)))
            .collect()
    }

    /// What the other side answered. A refusal waits for the next attempt, up to the last one.
    pub fn answered(&self, id: i64, good: bool, answer: &str) -> Result<()> {
        let attempts: i64 =
            self.conn
                .query_row("SELECT attempts FROM delivery WHERE id = ?1", [id], |r| {
                    r.get(0)
                })?;
        let pause = usize::try_from(attempts).ok().and_then(|at| PAUSES.get(at));
        let state = match (good, pause) {
            (true, _) => "delivered",
            (false, Some(_)) => "waiting",
            (false, None) => "failed",
        };
        let next = pause.filter(|_| !good).map(|p| format!("+{p} minutes"));
        self.conn.execute(
            "UPDATE delivery SET state = ?2, attempts = attempts + 1, answer = ?3,
                 next = CASE WHEN ?4 IS NULL THEN NULL ELSE strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?4) END
             WHERE id = ?1",
            params![id, state, answer, next],
        )?;
        Ok(())
    }

    /// Sends one again now, also after its last attempt.
    pub fn again(&self, id: i64) -> Result<()> {
        let changed = self.conn.execute(
            "UPDATE delivery SET state = 'waiting', attempts = 0,
                 next = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE id = ?1",
            [id],
        )?;
        if changed == 0 {
            return Err(Error::UnknownRecord("Mesajul"));
        }
        Ok(())
    }

    pub fn deliveries(&self, webhook: i64) -> Result<Vec<Delivery>> {
        let mut read = self
            .conn
            .prepare("SELECT * FROM delivery WHERE webhook = ?1 ORDER BY id DESC LIMIT 200")?;
        let rows = read.query_map([webhook], delivery_of)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Ends for good what a key asked for, when it is such a key: nobody answers for it any more.
    fn end_requests(&self, which: &str, key: i64, said: &str) -> Result<()> {
        self.conn.execute(
            &format!(
                "UPDATE approval SET state = 'failed', answer = ?1,
                     decided = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
                 WHERE state = 'waiting' AND key IN (SELECT id FROM api_key WHERE {which})"
            ),
            params![serde_json::json!({ "error": said }).to_string(), key],
        )?;
        Ok(())
    }

    /// Puts what an assistant asked for in the list of a person.
    pub fn ask_person(
        &self,
        key: &ApiKey,
        company: &str,
        (method, path): (&str, &str),
        body: &Value,
        (summary, why): (&str, &str),
    ) -> Result<Approval> {
        let waiting: i64 = self.conn.query_row(
            &format!("SELECT count(*) FROM ({APPROVALS}) WHERE key = ?1 AND state = 'waiting' AND over = ''"),
            [key.id],
            |r| r.get(0),
        )?;
        if waiting >= 500 {
            return Err(Error::Refused(
                "Sunt deja 500 de cereri care așteaptă aprobarea. Întâi trebuie rezolvate acelea",
            ));
        }
        self.conn.execute(
            "INSERT INTO approval (key, company, method, path, body, summary, why)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                key.id,
                company,
                method,
                path,
                body.to_string(),
                summary,
                why
            ],
        )?;
        self.approval(self.conn.last_insert_rowid())
    }

    pub fn approval(&self, id: i64) -> Result<Approval> {
        self.conn
            .query_row(&format!("{APPROVALS} WHERE a.id = ?1"), [id], approval_of)
            .optional()?
            .ok_or(Error::UnknownRecord("Cererea"))
    }

    /// Those that wait, the oldest first, or the last ones that were decided.
    pub fn approvals(&self, waiting: bool) -> Result<Vec<Approval>> {
        let which = if waiting {
            "WHERE a.state IN ('waiting', 'working') AND a.over = '' ORDER BY a.id"
        } else {
            "WHERE a.state NOT IN ('waiting', 'working') OR a.over <> ''
             ORDER BY coalesce(a.decided, a.made) DESC, a.id DESC LIMIT 200"
        };
        let mut read = self.conn.prepare(&format!("{APPROVALS} {which}"))?;
        let rows = read.query_map([], approval_of)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// One person takes it: false when somebody else has decided already, or its time is over.
    pub fn take(&self, id: i64, by: &str) -> Result<bool> {
        let sql = format!(
            "UPDATE approval SET state = 'working', by_user = ?2,
                 decided = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE id = ?1 AND state = 'waiting'
                 AND id IN (SELECT id FROM ({APPROVALS}) WHERE over = '')"
        );
        Ok(self.conn.execute(&sql, params![id, by])? == 1)
    }

    /// How it ended. `None` puts it back in the list, for a question that was not answered.
    pub fn decided(&self, id: i64, state: Option<(&str, &Value)>) -> Result<()> {
        match state {
            Some((state, answer)) => self.conn.execute(
                "UPDATE approval SET state = ?2, answer = ?3 WHERE id = ?1",
                params![id, state, answer.to_string()],
            )?,
            None => self.conn.execute(
                "UPDATE approval SET state = 'waiting', by_user = '', decided = NULL WHERE id = ?1",
                [id],
            )?,
        };
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn opened() -> (tempfile::TempDir, Automation) {
        let folder = tempfile::tempdir().unwrap();
        let store = Automation::open(folder.path()).unwrap();
        (folder, store)
    }

    fn named(name: &str) -> ApiKey {
        ApiKey {
            name: name.to_owned(),
            user: 1,
            per_minute: 60,
            ..ApiKey::default()
        }
    }

    #[test]
    fn a_repeated_request_is_done_once_also_when_the_program_ends_in_the_middle() {
        let (folder, store) = opened();
        let key = store.add_key(&named("magazin"), b"h1", "lc_ab").unwrap().id;
        assert_eq!(store.begin(key, "r1", b"x").unwrap(), Repeat::New);
        assert_eq!(store.begin(key, "r1", b"x").unwrap(), Repeat::Unknown);
        drop(store);
        let store = Automation::open(folder.path()).unwrap();
        assert_eq!(
            store.begin(key, "r1", b"x").unwrap(),
            Repeat::Unknown,
            "nobody knows whether it was done, so it is not done again"
        );
        store.end(key, "r1", Some((200, "{}"))).unwrap();
        let done = Repeat::Done {
            status: 200,
            body: "{}".to_owned(),
        };
        assert_eq!(store.begin(key, "r1", b"x").unwrap(), done);
        assert_eq!(store.begin(key, "r1", b"altceva").unwrap(), Repeat::Other);
        // One that was refused changed nothing, so it may come again.
        assert_eq!(store.begin(key, "r2", b"x").unwrap(), Repeat::New);
        store.end(key, "r2", None).unwrap();
        assert_eq!(store.begin(key, "r2", b"y").unwrap(), Repeat::New);
        let other = store.add_key(&named("alt"), b"h2", "lc_cd").unwrap().id;
        assert_eq!(store.begin(other, "r1", b"x").unwrap(), Repeat::New);
    }

    /// The notes are forgotten by their age, and the age is only as good as the clock: one that
    /// was ahead for a moment must not make the program do a request twice.
    #[test]
    fn a_clock_that_was_ahead_forgets_no_request() {
        let (_folder, store) = opened();
        let key = store.add_key(&named("magazin"), b"h1", "lc_ab").unwrap().id;
        let aged = |days: i64| {
            let sql = "UPDATE repeat SET at = strftime('%Y-%m-%dT%H:%M:%SZ', at, ?1)";
            store.conn.execute(sql, [format!("-{days} days")]).unwrap()
        };
        for name in ["r1", "r2"] {
            store.begin(key, name, b"x").unwrap();
            store.end(key, name, Some((200, "{}"))).unwrap();
        }
        aged(400);
        assert_eq!(store.begin(key, "r3", b"x").unwrap(), Repeat::New);
        let again = store.begin(key, "r1", b"x").unwrap();
        assert!(matches!(again, Repeat::Done { .. }), "{again:?}");

        // What is old and has many after it goes, so that the file does not grow for ever.
        for n in 0..KEPT_ANYWAY {
            store.begin(key, &format!("n{n}"), b"x").unwrap();
        }
        assert_eq!(store.begin(key, "r1", b"x").unwrap(), Repeat::New);
    }

    #[test]
    fn a_message_is_tried_a_few_times_and_then_marked_as_failed() {
        let (_folder, mut store) = opened();
        let hook = Webhook {
            url: "https://magazin.example/x".to_owned(),
            company: "0001".to_owned(),
            events: vec!["month.closed".to_owned()],
            ..Webhook::default()
        };
        let id = store.save_webhook(None, &hook, b"secret").unwrap().id;
        let message = (id, "month.closed".to_owned(), "{}".to_owned());
        store.queue("0001", "7", &[message]).unwrap();
        assert_eq!(store.place("0001").unwrap().unwrap(), "7");
        let one = store.due(10).unwrap()[0].0.id;
        for attempt in 0..=PAUSES.len() {
            assert_eq!(
                store.deliveries(id).unwrap()[0].state,
                "waiting",
                "{attempt}"
            );
            store.answered(one, false, "500").unwrap();
            assert!(store.due(10).unwrap().is_empty(), "it waits for its time");
        }
        assert_eq!(store.deliveries(id).unwrap()[0].state, "failed");
        store.again(one).unwrap();
        assert_eq!(store.due(10).unwrap().len(), 1);
        store.stop_webhook(id, true).unwrap();
        assert!(store.due(10).unwrap().is_empty());
        store.stop_webhook(id, false).unwrap();
        store.answered(one, true, "200").unwrap();
        assert_eq!(store.deliveries(id).unwrap()[0].state, "delivered");
    }

    #[test]
    fn a_message_ends_whatever_the_clock_does() {
        let (_folder, mut store) = opened();
        let hook = Webhook {
            url: "https://magazin.example/x".to_owned(),
            company: "0001".to_owned(),
            events: vec!["month.closed".to_owned()],
            ..Webhook::default()
        };
        let id = store.save_webhook(None, &hook, b"secret").unwrap().id;
        let message = (id, "month.closed".to_owned(), "{}".to_owned());
        store.queue("0001", "7", &[message]).unwrap();
        // The time of the next attempt was written while the clock was years ahead; it is right
        // again now. Or it is only late, as after a night without the program.
        for attempt in 0..=PAUSES.len() {
            assert_eq!(
                store.deliveries(id).unwrap()[0].state,
                "waiting",
                "{attempt}"
            );
            let next = ["2099-01-01", "2001-01-01"][attempt % 2];
            store
                .conn
                .execute("UPDATE delivery SET next = ?1 || 'T00:00:00Z'", [next])
                .unwrap();
            let due = store.due(10).unwrap();
            assert_eq!(due.len(), 1, "attempt {attempt} is set for {next}");
            store.answered(due[0].0.id, false, "500").unwrap();
            assert!(store.due(10).unwrap().is_empty(), "it waits for its time");
        }
        assert_eq!(store.deliveries(id).unwrap()[0].state, "failed");
    }

    #[test]
    fn a_request_for_a_person_is_decided_by_one_of_them() {
        let (folder, mut store) = opened();
        let key = store.add_key(&named("claude"), b"h", "lc_").unwrap();
        let ask = |store: &Automation| {
            store
                .ask_person(
                    &key,
                    "0001",
                    ("POST", "/documents/validation"),
                    &serde_json::json!({ "ids": [1] }),
                    ("Validează o factură", ""),
                )
                .unwrap()
        };
        let one = ask(&store);
        assert!(one.key_name == "claude" && one.state == "waiting");
        assert!(store.take(one.id, "ANA").unwrap());
        assert!(!store.take(one.id, "ION").unwrap());
        store.decided(one.id, None).unwrap();
        assert_eq!(store.approvals(true).unwrap().len(), 1);
        assert!(store.take(one.id, "ANA").unwrap());
        drop(store);
        store = Automation::open(folder.path()).unwrap();
        assert_eq!(store.approval(one.id).unwrap().state, "failed");
        // A key that is stopped takes its requests along, and they do not come back with it.
        let two = ask(&store);
        store.stop_key(key.id, true).unwrap();
        store.stop_key(key.id, false).unwrap();
        assert!(store.approvals(true).unwrap().is_empty());
        assert!(!store.take(two.id, "ANA").unwrap());
        ask(&store);
        store.drop_key(key.id).unwrap();
        assert!(store.approvals(true).unwrap().is_empty());
    }

    #[test]
    fn a_request_that_nobody_decided_ends_after_its_time() {
        let (_folder, store) = opened();
        let key = store.add_key(&named("claude"), b"h", "lc_").unwrap();
        let ask = || {
            let what = ("DELETE", "/documents/1");
            store
                .ask_person(&key, "0001", what, &Value::Null, ("Șterge", ""))
                .unwrap()
                .id
        };
        let (old, new) = (ask(), ask());
        let aged = |id: i64, days: i64| {
            store
                .conn
                .execute(
                    "UPDATE approval SET made = strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?2) WHERE id = ?1",
                    params![id, format!("-{days} days")],
                )
                .unwrap()
        };
        aged(old, 8);
        aged(new, 6);
        assert!(!store.take(old, "ANA").unwrap(), "it has ended");
        assert!(store.take(new, "ANA").unwrap());
        let ended = store.approval(old).unwrap();
        assert_eq!(ended.state, "failed");
        assert!(ended.answer["error"].as_str().unwrap().contains("expirat"));
        aged(ask(), 8);
        let waiting: Vec<i64> = store
            .approvals(true)
            .unwrap()
            .iter()
            .map(|a| a.id)
            .collect();
        assert_eq!(waiting, [new], "the list does not show it either");
    }

    /// Such a clock is right again a moment later, and a person has decided nothing.
    #[test]
    fn a_clock_that_was_ahead_ends_no_request_of_an_assistant() {
        let (_folder, store) = opened();
        let until = |day: &str| ApiKey {
            until: day.parse().ok(),
            ..named("claude")
        };
        let key = store.add_key(&until("2099-01-01"), b"h", "lc_").unwrap();
        let other = store.add_key(&named("alt"), b"i", "lc_").unwrap();
        let what = ("DELETE", "/documents/1");
        let ask = |key| store.ask_person(key, "0001", what, &Value::Null, ("Șterge", ""));
        let one = ask(&key).unwrap().id;
        // Seen from a clock that is a year ahead, the request is a year old and the key has ended.
        let moved = |days: &str, last: &str| {
            let sql =
                "UPDATE approval SET made = strftime('%Y-%m-%dT%H:%M:%SZ', made, ?2) WHERE id = ?1";
            store.conn.execute(sql, params![one, days]).unwrap();
            let sql = "UPDATE api_key SET until = ?2 WHERE id = ?1";
            store.conn.execute(sql, params![key.id, last]).unwrap();
        };
        for (days, back, last) in [
            ("-400 days", "+400 days", "2099-01-01"),
            ("-0 days", "+0 days", "2020-01-01"),
        ] {
            moved(days, last);
            assert!(store.approvals(true).unwrap().is_empty());
            assert_eq!(store.approval(one).unwrap().state, "failed");
            assert!(!store.take(one, "ANA").unwrap(), "by that clock it is late");
            let two = ask(&other).unwrap().id;
            assert!(store.take(two, "ANA").unwrap());
            store.decided(two, Some(("refused", &Value::Null))).unwrap();
            store.change_key(other.id, &named("alt")).unwrap();
            store.stop_key(other.id, false).unwrap();
            moved(back, "2099-01-01");
            let waiting = store.approvals(true).unwrap();
            assert_eq!(waiting.len(), 1, "{days} {last}");
            assert_eq!((waiting[0].id, waiting[0].state.as_str()), (one, "waiting"));
        }
        assert!(store.take(one, "ANA").unwrap());
        assert_eq!(store.approval(one).unwrap().state, "working");
    }

    #[test]
    fn names_are_unique_and_a_key_is_found_by_its_hash_only() {
        let (_folder, store) = opened();
        let made = store.add_key(&named(" magazin "), b"hash", "lc_").unwrap();
        assert_eq!(made.name, "magazin");
        let twice = store.add_key(&named("magazin"), b"alt", "lc_").unwrap_err();
        assert!(twice.to_string().contains("Există deja"));
        assert!(store.add_key(&named(""), b"x", "").is_err());
        assert!(store.use_key(b"magazin").unwrap().is_none());
        assert_eq!(store.use_key(b"hash").unwrap().unwrap().id, made.id);
        assert!(store.key(made.id).unwrap().last_used.is_some());
        assert!(store.stop_key(made.id, true).unwrap().stopped);
    }
}
