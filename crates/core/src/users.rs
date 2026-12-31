//! Users, their passwords and rights, kept in `utilizatori.db` next to `societati.db`.
//! [`User::check`] is the one place that says whether a user may do something.

use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::guard::Restriction;
use crate::ledger::{Ledger, LogLine};
use crate::{Error, Result};

pub const ADMIN: &str = "ADMIN";
const PASSWORD_LENGTH: std::ops::RangeInclusive<usize> = 8..=200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Read,
    Add,
    Modify,
    Delete,
    Validate,
    Devalidate,
    /// Payments and collections.
    Pay,
    /// Sending e-mail through the server of the company.
    Mail,
    /// Only for a user of type Admin.
    Admin,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rights {
    pub add: bool,
    pub modify: bool,
    pub delete: bool,
    pub validate: bool,
    pub devalidate: bool,
    pub pay: bool,
    pub mail: bool,
}

/// The type of a user who is not an Admin. It sets what the user is kept from by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UserKind {
    #[default]
    #[serde(rename = "standard")]
    Standard,
    #[serde(rename = "operare")]
    Operator,
    #[serde(rename = "vanzare")]
    Sales,
    #[serde(rename = "oaspete")]
    Guest,
    #[serde(rename = "agent")]
    Agent,
}

/// What a user is kept from, besides the rights and the closed screens. Only an Admin works
/// in closed months.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    /// Printing an invoice that is not validated.
    pub no_draft_print: bool,
    /// Seeing the commercial markup.
    pub no_markup: bool,
    /// Changing sale prices.
    pub no_price_change: bool,
    /// Seeing and touching only the partners and documents that the user entered.
    pub own_only: bool,
}

impl UserKind {
    pub const fn code(self) -> &'static str {
        match self {
            UserKind::Standard => "standard",
            UserKind::Operator => "operare",
            UserKind::Sales => "vanzare",
            UserKind::Guest => "oaspete",
            UserKind::Agent => "agent",
        }
    }

    fn from_code(code: &str) -> Self {
        use UserKind::*;
        [Standard, Operator, Sales, Guest, Agent]
            .into_iter()
            .find(|k| k.code() == code)
            .unwrap_or_default()
    }

    pub const fn limits(self) -> Limits {
        let (no_draft_print, no_price_change, own_only) = match self {
            UserKind::Standard | UserKind::Guest => (false, false, false),
            UserKind::Operator => (true, false, false),
            UserKind::Sales => (true, true, false),
            UserKind::Agent => (true, true, true),
        };
        Limits {
            no_draft_print,
            no_markup: no_draft_print,
            no_price_change,
            own_only,
        }
    }
}

/// The screens of an Agent. Everything else is closed to that type.
pub const AGENT_SCREENS: [&str; 4] = ["suppliers", "customers", "purchases", "sales"];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct User {
    pub id: i64,
    /// The name typed at login, kept in capitals.
    pub name: String,
    pub code: String,
    pub last_name: String,
    pub first_name: String,
    /// Identity card series and number.
    pub identity: String,
    /// An Admin has every right and no restriction.
    pub admin: bool,
    pub rights: Rights,
    /// Menu options without access, by screen name.
    pub denied_screens: Vec<String>,
    /// Companies without access, by code.
    pub denied_companies: Vec<String>,
    /// What the list above was when the user was read. A save sends it back, so that a form
    /// opened earlier does not undo what changed since.
    #[serde(default)]
    pub denied_before: Vec<String>,
    pub kind: UserKind,
    /// The limits of the type, unless the Admin changed them.
    pub limits: Option<Limits>,
    /// Cash, bank and settlement accounts without access, as `company:account`.
    pub denied_accounts: Vec<String>,
    /// Warehouses without access, as `company:id`.
    pub denied_warehouses: Vec<String>,
    #[serde(skip_deserializing)]
    pub has_password: bool,
}

impl User {
    /// The limits that hold now. An Admin has none, and an Agent always sees only its own.
    pub fn effective_limits(&self) -> Limits {
        if self.admin {
            return Limits::default();
        }
        let mut limits = self.limits.unwrap_or_else(|| self.kind.limits());
        limits.own_only |= self.kind == UserKind::Agent;
        limits
    }

    /// What the books of one company must refuse on their own.
    pub fn restriction(&self, company: &str) -> Option<Restriction> {
        if self.admin {
            return None;
        }
        let of = |list: &[String]| -> Vec<String> {
            list.iter()
                .filter_map(|entry| entry.split_once(':'))
                .filter(|(code, _)| *code == company)
                .map(|(_, what)| what.to_owned())
                .collect()
        };
        let may_add = |screen| self.check(Some(company), &[screen], Operation::Add).is_ok();
        let restriction = Restriction {
            user: self.name.clone(),
            accounts: of(&self.denied_accounts),
            warehouses: of(&self.denied_warehouses)
                .iter()
                .filter_map(|id| id.parse().ok())
                .collect(),
            own_only: self.effective_limits().own_only,
            no_price_change: self.effective_limits().no_price_change,
            no_draft_print: self.effective_limits().no_draft_print,
            no_new_suppliers: !may_add("suppliers"),
            no_new_customers: !may_add("customers"),
            drafts_only: false,
        };
        Some(restriction).filter(|r| !r.is_empty())
    }

    /// `screens` are the menu options that lead to the operation. One of them is enough.
    pub fn check(
        &self,
        company: Option<&str>,
        screens: &[&str],
        operation: Operation,
    ) -> Result<()> {
        if self.admin {
            return Ok(());
        }
        if company.is_some_and(|code| self.denied_companies.iter().any(|c| c == code)) {
            return Err(Error::Forbidden("acces la această societate"));
        }
        if self.kind == UserKind::Guest && operation != Operation::Read {
            return Err(Error::Forbidden(
                "a opera date: utilizatorul este de tip Oaspete",
            ));
        }
        let denied = |screen: &&str| {
            self.denied_screens.iter().any(|d| d == screen)
                || (self.effective_limits().own_only && !AGENT_SCREENS.contains(screen))
        };
        if !screens.is_empty() && screens.iter().all(denied) {
            return Err(Error::Forbidden("acces la această opțiune din meniu"));
        }
        let (allowed, what) = match operation {
            Operation::Read => (true, ""),
            Operation::Add => (self.rights.add, "adăugare"),
            Operation::Modify => (self.rights.modify, "modificare"),
            Operation::Delete => (self.rights.delete, "ștergere"),
            Operation::Validate => (self.rights.validate, "validare"),
            Operation::Devalidate => (self.rights.devalidate, "devalidare"),
            Operation::Pay => (self.rights.pay, "plată / încasare"),
            Operation::Mail => (self.rights.mail, "trimitere e-mail"),
            Operation::Admin => return Err(Error::AdminOnly),
        };
        if allowed {
            Ok(())
        } else {
            Err(Error::Forbidden(what))
        }
    }
}

/// An Argon2id hash with a random salt, in the PHC string format.
pub fn hash_password(password: &str) -> Result<String> {
    if !PASSWORD_LENGTH.contains(&password.chars().count()) {
        return Err(Error::Invalid(format!(
            "Parola trebuie să aibă între {} și {} de caractere",
            PASSWORD_LENGTH.start(),
            PASSWORD_LENGTH.end()
        )));
    }
    if password.chars().all(|c| c.is_ascii_digit()) {
        return Err(Error::Refused(
            "Parola are și litere sau semne, nu numai cifre: una de cifre se ghicește repede",
        ));
    }
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|_| Error::Invalid("Parola nu a putut fi prelucrată".to_owned()))
}

/// Does the full hashing work also when there is nothing to compare with, so an unknown
/// name takes as long as a wrong password.
pub fn password_matches(password: &str, stored: Option<&str>) -> bool {
    static NOBODY: OnceLock<String> = OnceLock::new();
    if password.len() > 4 * PASSWORD_LENGTH.end() {
        return false;
    }
    let dummy = || {
        NOBODY
            .get_or_init(|| hash_password("no such user here").unwrap_or_default())
            .as_str()
    };
    let hash = stored.unwrap_or_else(dummy);
    let matches = Argon2::default()
        .verify_password(password.as_bytes(), hash)
        .is_ok();
    matches && stored.is_some()
}

/// Which lines of a log to show.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct LogFilter {
    pub user: Option<String>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// The word that the operations start with, such as `ștergere`.
    pub kind: Option<String>,
}

/// What one user did in one day, for the report of activity.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ActivityDay {
    pub date: String,
    /// The times of the first and of the last operation.
    pub first: String,
    pub last: String,
    pub added: u32,
    pub modified: u32,
    pub deleted: u32,
    pub validated: u32,
    pub devalidated: u32,
    /// Seconds from the first operation to the last, and in pauses of over ten minutes.
    pub span: i64,
    pub breaks: i64,
}

const LOG_QUERY: &str = "SELECT at, user, action, detail FROM {table}
    WHERE (?1 IS NULL OR user = ?1) AND (?2 IS NULL OR date(at, 'localtime') >= ?2)
        AND (?3 IS NULL OR date(at, 'localtime') <= ?3)
        AND (?5 IS NULL OR action LIKE ?5 || '%' OR (?5 = 'modificare' AND action LIKE 'salvare%'))
    ORDER BY id DESC LIMIT ?4";

fn log_lines(
    conn: &Connection,
    table: &str,
    filter: &LogFilter,
    limit: u32,
) -> Result<Vec<LogLine>> {
    let mut statement = conn.prepare(&LOG_QUERY.replace("{table}", table))?;
    let user = filter.user.as_deref().filter(|u| !u.is_empty());
    let kind = filter.kind.as_deref().filter(|k| !k.is_empty());
    let rows = statement.query_map(params![user, filter.from, filter.to, limit, kind], |r| {
        Ok(LogLine {
            at: r.get(0)?,
            user: r.get(1)?,
            action: r.get(2)?,
            detail: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

impl Ledger {
    /// The operations of a company, by user and period.
    pub fn operations(&self, filter: &LogFilter, limit: u32) -> Result<Vec<LogLine>> {
        log_lines(&self.conn, "operation_log", filter, limit)
    }

    /// The days on which one user worked in a company, with what was done.
    pub fn activity_days(&self, filter: &LogFilter) -> Result<Vec<ActivityDay>> {
        let user = filter.user.as_deref().filter(|u| !u.is_empty());
        let user = user.ok_or(Error::MissingField("Utilizator"))?;
        let mut statement = self.conn.prepare(
            "SELECT date(at, 'localtime'), time(at, 'localtime'), unixepoch(at), action
             FROM operation_log
             WHERE user = ?1 AND (?2 IS NULL OR date(at, 'localtime') >= ?2)
                 AND (?3 IS NULL OR date(at, 'localtime') <= ?3)
             ORDER BY at, id",
        )?;
        let mut rows = statement.query(params![user, filter.from, filter.to])?;
        let mut days: Vec<ActivityDay> = Vec::new();
        let (mut began, mut before) = (0, 0);
        while let Some(row) = rows.next()? {
            let date: String = row.get(0)?;
            let time: String = row.get(1)?;
            let at: i64 = row.get(2)?;
            let action: String = row.get(3)?;
            if days.last().is_none_or(|d| d.date != date) {
                (began, before) = (at, at);
                days.push(ActivityDay {
                    date,
                    first: time.clone(),
                    ..ActivityDay::default()
                });
            }
            let Some(day) = days.last_mut() else { continue };
            if at - before > 600 {
                day.breaks += at - before;
            }
            before = at;
            day.span = at - began;
            day.last = time;
            let count = match action.split_whitespace().next() {
                Some("adăugare") => &mut day.added,
                Some("modificare" | "salvare") => &mut day.modified,
                Some("ștergere") => &mut day.deleted,
                Some("validare") => &mut day.validated,
                Some("devalidare") => &mut day.devalidated,
                _ => continue,
            };
            *count += 1;
        }
        Ok(days)
    }
}

/// Codes of the phone that are used so many half minutes ahead of now, 10 minutes, tell that
/// the clock of the computer was wrong.
const WRONG_CLOCK: i64 = 20;

pub struct Users {
    conn: Connection,
}

impl Users {
    pub fn open(folder: &Path) -> Result<Self> {
        std::fs::create_dir_all(folder)?;
        let file = folder.join("utilizatori.db");
        // Password hashes: only the account that runs the program may read the file.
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
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS user (
                id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE,
                code TEXT NOT NULL, last_name TEXT NOT NULL, first_name TEXT NOT NULL,
                identity TEXT NOT NULL, admin INTEGER NOT NULL, can_add INTEGER NOT NULL,
                can_modify INTEGER NOT NULL, can_delete INTEGER NOT NULL,
                can_validate INTEGER NOT NULL, can_devalidate INTEGER NOT NULL,
                can_pay INTEGER NOT NULL, denied_screens TEXT NOT NULL,
                denied_companies TEXT NOT NULL, password TEXT
            ) STRICT;
            CREATE TABLE IF NOT EXISTS device (
                hash BLOB NOT NULL,
                user INTEGER NOT NULL REFERENCES user (id) ON DELETE CASCADE,
                since TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
                PRIMARY KEY (hash, user)
            ) STRICT, WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS second_step (
                user INTEGER PRIMARY KEY REFERENCES user (id) ON DELETE CASCADE,
                secret BLOB NOT NULL,
                last_step INTEGER NOT NULL DEFAULT 0,
                since TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
            ) STRICT;
            CREATE TABLE IF NOT EXISTS spare_code (
                user INTEGER NOT NULL REFERENCES second_step (user) ON DELETE CASCADE,
                hash BLOB NOT NULL, PRIMARY KEY (user, hash)
            ) STRICT, WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS access_log (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
                user TEXT NOT NULL, action TEXT NOT NULL, detail TEXT NOT NULL
            ) STRICT;",
        )?;
        // Columns added later. Their defaults keep the rights of the users as they were.
        for (column, kind) in [
            ("kind", "TEXT NOT NULL DEFAULT 'standard'"),
            ("limits", "TEXT NOT NULL DEFAULT ''"),
            ("denied_accounts", "TEXT NOT NULL DEFAULT ''"),
            ("denied_warehouses", "TEXT NOT NULL DEFAULT ''"),
            // Nobody but an Admin sends e-mail until an Admin says so.
            ("can_mail", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            let there = conn
                .prepare("SELECT 1 FROM pragma_table_info('user') WHERE name = ?1")?
                .exists([column])?;
            if !there {
                conn.execute_batch(&format!("ALTER TABLE user ADD COLUMN {column} {kind}"))?;
            }
        }
        Ok(Users { conn })
    }

    /// A new company starts closed for the users that companies are closed to: for those
    /// that `original` is closed to when it is a copy, and else for all of them.
    pub fn close_new_company(&mut self, original: Option<&str>, code: &str) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let users: Vec<(i64, String)> = tx
            .prepare("SELECT id, denied_companies FROM user WHERE NOT admin")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (id, denied) in users {
            let mut codes: Vec<&str> = denied.split_whitespace().collect();
            let closed = original.map_or(!codes.is_empty(), |o| codes.contains(&o));
            if closed && !codes.contains(&code) {
                codes.push(code);
                tx.execute(
                    "UPDATE user SET denied_companies = ?2 WHERE id = ?1",
                    params![id, codes.join(" ")],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn is_empty(&self) -> Result<bool> {
        Ok(!self.conn.prepare("SELECT 1 FROM user")?.exists([])?)
    }

    /// The first start: the user ADMIN with the chosen password. Refused once users exist.
    pub fn create_admin(&mut self, hash: &str) -> Result<User> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.prepare("SELECT 1 FROM user")?.exists([])? {
            return Err(Error::Refused(
                "Parola utilizatorului ADMIN este deja setată",
            ));
        }
        tx.execute(
            "INSERT INTO user (name, code, last_name, first_name, identity, admin, can_add,
                 can_modify, can_delete, can_validate, can_devalidate, can_pay, denied_screens,
                 denied_companies, password)
             VALUES (?1, '1', '', '', '', 1, 1, 1, 1, 1, 1, 1, '', '', ?2)",
            [ADMIN, hash],
        )?;
        let id = tx.last_insert_rowid();
        record(&tx, ADMIN, "creare utilizator", ADMIN)?;
        tx.commit()?;
        self.get(id)?.ok_or(Error::UnknownRecord("Utilizatorul"))
    }

    /// The user and the password hash, for the login.
    pub fn credentials(&self, name: &str) -> Result<Option<(User, Option<String>)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT * FROM user WHERE name = ?1",
                [name.trim().to_uppercase()],
                |r| Ok((from_row(r)?, r.get("password")?)),
            )
            .optional()?)
    }

    pub fn get(&self, id: i64) -> Result<Option<User>> {
        Ok(self
            .conn
            .query_row("SELECT * FROM user WHERE id = ?1", [id], from_row)
            .optional()?)
    }

    pub fn password_hash(&self, id: i64) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT password FROM user WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()?
            .flatten())
    }

    pub fn list(&self) -> Result<Vec<User>> {
        let mut statement = self.conn.prepare("SELECT * FROM user ORDER BY name")?;
        let rows = statement.query_map([], from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Adds a user when `id` is empty, or else changes that one. The password stays.
    pub fn save(&mut self, by: &str, id: Option<i64>, user: &User) -> Result<User> {
        self.save_whole(by, id, user, None)
    }

    /// Saves a user together with a new password, when there is one: both or nothing.
    pub fn save_whole(
        &mut self,
        by: &str,
        id: Option<i64>,
        user: &User,
        hash: Option<&str>,
    ) -> Result<User> {
        let name = user.name.trim().to_uppercase();
        let allowed = |c: char| c.is_alphanumeric() || " ._-".contains(c);
        if name.is_empty() {
            return Err(Error::MissingField("Utilizator"));
        }
        if name.chars().count() > 32 || !name.chars().all(allowed) {
            return Err(Error::InvalidCode(name));
        }
        let lengths = [
            &user.code,
            &user.last_name,
            &user.first_name,
            &user.identity,
        ];
        if lengths.iter().any(|text| text.chars().count() > 64) {
            return Err(Error::OutOfRange("Utilizator"));
        }
        let scoped = user.denied_accounts.iter().chain(&user.denied_warehouses);
        let badly_scoped = |entry: &String| {
            entry.split_once(':').is_none_or(|(company, what)| {
                company.len() != 4
                    || !company.bytes().all(|b| b.is_ascii_digit())
                    || what.is_empty()
                    || !what
                        .bytes()
                        .all(|b| b.is_ascii_digit() || b == b'.' || b.is_ascii_alphabetic())
            })
        };
        if user.denied_accounts.len() + user.denied_warehouses.len() > 1000
            || scoped.clone().any(|s| s.len() > 40 || badly_scoped(s))
        {
            return Err(Error::OutOfRange("Fără acces"));
        }
        let listed = user.denied_screens.iter().chain(&user.denied_companies);
        if user.denied_screens.len() + user.denied_companies.len() > 1000
            || listed
                .into_iter()
                .any(|s| s.is_empty() || s.len() > 32 || s.contains(char::is_whitespace))
        {
            return Err(Error::OutOfRange("Fără acces"));
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(id) = id {
            let old = tx
                .query_row("SELECT * FROM user WHERE id = ?1", [id], from_row)
                .optional()?
                .ok_or(Error::UnknownRecord("Utilizatorul"))?;
            if old.denied_companies != user.denied_before {
                return Err(Error::Refused(
                    "Accesul la societăți s-a schimbat între timp. Deschideți din nou utilizatorul",
                ));
            }
            if old.admin && !user.admin && !another_admin(&tx, id)? {
                return Err(Error::Refused(
                    "Trebuie să rămână un utilizator de tip Admin",
                ));
            }
        }
        let taken = tx
            .prepare("SELECT 1 FROM user WHERE name = ?1 AND id IS NOT ?2")?
            .exists(params![name, id])?;
        if taken {
            return Err(Error::DuplicateCode(name));
        }
        let rights = user.rights;
        let limits = match &user.limits {
            Some(limits) => serde_json::to_string(limits)
                .map_err(|_| Error::Refused("Restricțiile nu pot fi salvate"))?,
            None => String::new(),
        };
        tx.execute(
            "INSERT INTO user (id, name, code, last_name, first_name, identity, admin, can_add,
                 can_modify, can_delete, can_validate, can_devalidate, can_pay, denied_screens,
                 denied_companies, kind, limits, denied_accounts, denied_warehouses, can_mail)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                 ?17, ?18, ?19, ?20)
             ON CONFLICT (id) DO UPDATE SET (name, code, last_name, first_name, identity, admin,
                 can_add, can_modify, can_delete, can_validate, can_devalidate, can_pay,
                 denied_screens, denied_companies, kind, limits, denied_accounts,
                 denied_warehouses, can_mail)
             = (?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18,
                 ?19, ?20)",
            params![
                id,
                name,
                user.code.trim(),
                user.last_name.trim(),
                user.first_name.trim(),
                user.identity.trim(),
                user.admin,
                rights.add,
                rights.modify,
                rights.delete,
                rights.validate,
                rights.devalidate,
                rights.pay,
                user.denied_screens.join(" "),
                user.denied_companies.join(" "),
                user.kind.code(),
                limits,
                user.denied_accounts.join(" "),
                user.denied_warehouses.join(" "),
                rights.mail,
            ],
        )?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        let kind = if user.admin { "Admin" } else { "obișnuit" };
        record(&tx, by, "salvare utilizator", &format!("{name} ({kind})"))?;
        if let Some(hash) = hash {
            put_password(&tx, by, id, &name, hash)?;
        }
        tx.commit()?;
        self.get(id)?.ok_or(Error::UnknownRecord("Utilizatorul"))
    }

    pub fn delete(&mut self, by: &str, id: i64) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let user = tx
            .query_row("SELECT * FROM user WHERE id = ?1", [id], from_row)
            .optional()?
            .ok_or(Error::UnknownRecord("Utilizatorul"))?;
        if user.admin && !another_admin(&tx, id)? {
            return Err(Error::Refused(
                "Trebuie să rămână un utilizator de tip Admin",
            ));
        }
        tx.execute("DELETE FROM user WHERE id = ?1", [id])?;
        record(&tx, by, "ștergere utilizator", &user.name)?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_password(&self, by: &str, id: i64, hash: &str) -> Result<()> {
        let user = self.get(id)?.ok_or(Error::UnknownRecord("Utilizatorul"))?;
        let tx = self.conn.unchecked_transaction()?;
        put_password(&tx, by, id, &user.name, hash)?;
        tx.commit()?;
        Ok(())
    }

    /// A new password for the first Admin, given by who can work with the files themselves.
    pub fn reset_admin(&self, hash: &str) -> Result<String> {
        let admin = self
            .list()?
            .into_iter()
            .filter(|u| u.admin)
            .min_by_key(|u| u.id)
            .ok_or(Error::Refused(
                "Programul nu are încă utilizatori: alegeți parola la prima pornire",
            ))?;
        self.set_password("linia de comandă", admin.id, hash)?;
        // Who lost the phone too gets in with the new password alone.
        self.drop_second_step("linia de comandă", admin.id)?;
        Ok(admin.name)
    }

    /// The secret of the second step at sign-in, for a user who turned it on.
    pub fn second_step(&self, user: i64) -> Result<Option<Vec<u8>>> {
        let sql = "SELECT secret FROM second_step WHERE user = ?1";
        Ok(self.conn.query_row(sql, [user], |r| r.get(0)).optional()?)
    }

    /// The users with a second step at sign-in.
    pub fn with_second_step(&self) -> Result<Vec<i64>> {
        let mut read = self.conn.prepare("SELECT user FROM second_step")?;
        let found = read.query_map([], |r| r.get(0))?;
        Ok(found.collect::<rusqlite::Result<_>>()?)
    }

    pub fn spare_codes(&self, user: i64) -> Result<u32> {
        let sql = "SELECT count(*) FROM spare_code WHERE user = ?1";
        Ok(self.conn.query_row(sql, [user], |r| r.get(0))?)
    }

    /// Turns the second step on. `step` is the moment of the code that proved the phone.
    pub fn set_second_step(
        &mut self,
        user: &User,
        secret: &[u8],
        step: i64,
        spare: &[[u8; 32]],
    ) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM spare_code WHERE user = ?1", [user.id])?;
        tx.execute(
            "INSERT INTO second_step (user, secret, last_step) VALUES (?1, ?2, ?3)
             ON CONFLICT (user) DO UPDATE SET secret = excluded.secret, last_step = excluded.last_step",
            params![user.id, secret, step],
        )?;
        for hash in spare {
            tx.execute(
                "INSERT INTO spare_code (user, hash) VALUES (?1, ?2)",
                params![user.id, hash],
            )?;
        }
        record(&tx, &user.name, "pasul al doilea pornit", "")?;
        tx.commit()?;
        Ok(())
    }

    /// A code of the phone counts once: false when this one, or a later one, was used already.
    /// One that was used far ahead of now came while the clock was wrong. It must not stand in
    /// the way of every code until that day.
    pub fn use_step(&self, user: i64, step: i64) -> Result<bool> {
        let sql = "UPDATE second_step SET last_step = ?2
                   WHERE user = ?1 AND (last_step < ?2 OR last_step > ?2 + ?3)";
        Ok(self.conn.execute(sql, [user, step, WRONG_CLOCK])? == 1)
    }

    /// A spare code counts once too.
    pub fn use_spare_code(&self, user: i64, hash: &[u8]) -> Result<bool> {
        let sql = "DELETE FROM spare_code WHERE user = ?1 AND hash = ?2";
        Ok(self.conn.execute(sql, params![user, hash])? == 1)
    }

    /// Turns the second step off. False when it was not on.
    pub fn drop_second_step(&self, by: &str, user: i64) -> Result<bool> {
        let name = self
            .get(user)?
            .ok_or(Error::UnknownRecord("Utilizatorul"))?
            .name;
        let sql = "DELETE FROM second_step WHERE user = ?1";
        let was = self.conn.execute(sql, [user])? == 1;
        if was {
            self.record(by, "pasul al doilea oprit", &name)?;
        }
        Ok(was)
    }

    /// Whether this user has logged in from the browser with this secret before.
    pub fn knows_device(&self, name: &str, hash: &[u8]) -> Result<bool> {
        let sql = "SELECT 1 FROM device JOIN user ON user.id = device.user
                   WHERE device.hash = ?1 AND user.name = ?2";
        Ok(self.conn.prepare(sql)?.exists(params![hash, name])?)
    }

    /// Whether anybody has logged in from this browser before.
    pub fn device_exists(&self, hash: &[u8]) -> Result<bool> {
        let sql = "SELECT 1 FROM device WHERE hash = ?1";
        Ok(self.conn.prepare(sql)?.exists([hash])?)
    }

    /// Remembers a browser, which several users can share. Each user keeps the last ones.
    pub fn add_device(&self, user: i64, hash: &[u8]) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO device (hash, user) VALUES (?1, ?2)",
            params![hash, user],
        )?;
        self.conn.execute(
            "DELETE FROM device WHERE user = ?1 AND hash NOT IN
                 (SELECT hash FROM device WHERE user = ?1 ORDER BY since DESC LIMIT 20)",
            [user],
        )?;
        Ok(())
    }

    /// Logins, user changes and maintenance, which belong to no single company.
    pub fn record(&self, user: &str, action: &str, detail: &str) -> Result<()> {
        record(&self.conn, user, action, detail)
    }

    pub fn access_log(&self, filter: &LogFilter, limit: u32) -> Result<Vec<LogLine>> {
        log_lines(&self.conn, "access_log", filter, limit)
    }
}

fn record(conn: &Connection, user: &str, action: &str, detail: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO access_log (user, action, detail) VALUES (?1, ?2, ?3)",
        [user, action, detail],
    )?;
    Ok(())
}

fn put_password(conn: &Connection, by: &str, id: i64, name: &str, hash: &str) -> Result<()> {
    conn.execute(
        "UPDATE user SET password = ?2 WHERE id = ?1",
        params![id, hash],
    )?;
    conn.execute("DELETE FROM device WHERE user = ?1", [id])?;
    record(conn, by, "schimbare parolă", name)
}

/// Some Admin other than this one can still log in.
fn another_admin(conn: &Connection, id: i64) -> Result<bool> {
    Ok(conn
        .prepare("SELECT 1 FROM user WHERE admin AND password IS NOT NULL AND id <> ?1")?
        .exists([id])?)
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<User> {
    let words = |text: String| text.split_whitespace().map(str::to_owned).collect();
    Ok(User {
        id: row.get("id")?,
        name: row.get("name")?,
        code: row.get("code")?,
        last_name: row.get("last_name")?,
        first_name: row.get("first_name")?,
        identity: row.get("identity")?,
        admin: row.get("admin")?,
        rights: Rights {
            add: row.get("can_add")?,
            modify: row.get("can_modify")?,
            delete: row.get("can_delete")?,
            validate: row.get("can_validate")?,
            devalidate: row.get("can_devalidate")?,
            pay: row.get("can_pay")?,
            mail: row.get("can_mail")?,
        },
        denied_screens: words(row.get("denied_screens")?),
        denied_companies: words(row.get("denied_companies")?),
        denied_before: words(row.get("denied_companies")?),
        kind: UserKind::from_code(&row.get::<_, String>("kind")?),
        limits: serde_json::from_str(&row.get::<_, String>("limits")?).ok(),
        denied_accounts: words(row.get("denied_accounts")?),
        denied_warehouses: words(row.get("denied_warehouses")?),
        has_password: row.get::<_, Option<String>>("password")?.is_some(),
    })
}
