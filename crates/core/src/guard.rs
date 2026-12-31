//! The restrictions of one user on one connection, and who made each record.
//!
//! The restrictions are temporary triggers of the connection, so every write path obeys them,
//! also one that does not know about users. The server sets them for the thread that serves
//! the request, and every company opened on that thread gets them.

use std::cell::RefCell;

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::ledger::Ledger;
use crate::{Error, Result};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Restriction {
    /// The user name, as the operation log keeps it.
    pub user: String,
    /// Cash, bank and settlement accounts that the user may not post on, with their analytics.
    pub accounts: Vec<String>,
    pub warehouses: Vec<i64>,
    /// Only the partners and documents that the user entered may be touched.
    pub own_only: bool,
    /// Sale prices stay as the program proposes them, also the discount of a customer.
    pub no_price_change: bool,
    /// Sales that are not validated are neither printed nor exported.
    pub no_draft_print: bool,
    /// The user may not add suppliers or customers, by any route: also not from the file
    /// of an invoice or of an order.
    pub no_new_suppliers: bool,
    pub no_new_customers: bool,
    /// An assistant works: drafts only, nothing that counts in the books at once, and no new
    /// account, price, rate or term in a record that is there.
    pub drafts_only: bool,
}

impl Restriction {
    pub fn is_empty(&self) -> bool {
        self.accounts.is_empty()
            && self.warehouses.is_empty()
            && !self.own_only
            && !self.no_price_change
            && !self.no_draft_print
            && !self.no_new_suppliers
            && !self.no_new_customers
            && !self.drafts_only
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Restriction>> = const { RefCell::new(None) };
}

/// Runs `work` with the companies it opens restricted.
pub fn restricted<T>(restriction: Option<Restriction>, work: impl FnOnce() -> T) -> T {
    struct Reset(Option<Restriction>);
    impl Drop for Reset {
        fn drop(&mut self) {
            CURRENT.set(self.0.take());
        }
    }
    let _reset = Reset(CURRENT.replace(restriction));
    work()
}

thread_local! {
    static THROUGH: RefCell<Option<String>> = const { RefCell::new(None) };
    static TRIAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `work` for a program that works in the name of a user. The operation log then says
/// which one it was.
pub fn through<T>(program: Option<String>, work: impl FnOnce() -> T) -> T {
    struct Reset(Option<String>);
    impl Drop for Reset {
        fn drop(&mut self) {
            THROUGH.set(self.0.take());
        }
    }
    let _reset = Reset(THROUGH.replace(program));
    work()
}

/// Does a program or an assistant ask, and not a person at the screens?
pub fn by_program() -> bool {
    THROUGH.with_borrow(Option::is_some)
}

/// The detail of an operation, with the program that asked for it.
pub(crate) fn told(detail: &str) -> String {
    THROUGH.with_borrow(|program| match program {
        Some(program) => format!("{detail} [{program}]").trim_start().to_owned(),
        None => detail.to_owned(),
    })
}

/// Runs `work` without keeping anything of it: the books that it opens take no change. What
/// would have been kept ends with [`would_be_kept`].
pub fn tried<T>(trial: bool, work: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            TRIAL.set(self.0);
        }
    }
    let _reset = Reset(TRIAL.replace(trial));
    work()
}

/// Does this error only say that a trial got as far as keeping its changes?
pub fn would_be_kept(error: &Error) -> bool {
    // SQLITE_CONSTRAINT_COMMITHOOK
    matches!(error, Error::Database(rusqlite::Error::SqliteFailure(code, _)) if code.extended_code == 531)
}

/// For books opened from their file. A copy in memory keeps nothing anyway.
pub(crate) fn apply_trial(ledger: &mut Ledger) -> Result<()> {
    if TRIAL.get() {
        // The next user must not get a connection that keeps nothing.
        ledger.conn.mark();
        // The checks, the triggers and the constraints all run; only the last step is refused.
        ledger.conn.commit_hook(Some(|| true))?;
    }
    Ok(())
}

pub(crate) fn apply(ledger: &Ledger) -> Result<()> {
    match CURRENT.with_borrow(Clone::clone) {
        Some(restriction) if !restriction.is_empty() => ledger.restrict(&restriction),
        _ => Ok(()),
    }
}

/// The message of a refused trigger, as the error that the user reads.
pub(crate) fn refusal(message: &str) -> Option<Error> {
    Some(Error::Forbidden(match message {
        "GUARD:account" => "a opera pe acest cont de casă sau bancă",
        "GUARD:warehouse" => "a opera pe această gestiune",
        "GUARD:own" => "a lucra cu înregistrările altui utilizator",
        "GUARD:price" => PRICE,
        "GUARD:partner" => "a adăuga parteneri de acest fel",
        "GUARD:draft" => COUNTS,
        _ => return None,
    }))
}

pub(crate) const PRICE: &str = "a modifica prețurile de vânzare";
const COUNTS: &str = "a înregistra în contabilitate fără aprobarea unei persoane";

/// The error of a write that counts in the books at once, for who may only write drafts.
pub fn needs_a_person() -> Error {
    Error::Forbidden(COUNTS)
}

/// What decides on accounts, prices, rates or terms of payment in the records without a draft.
/// The group of a customer picks a price list. A warehouse and a contract wait whole: see
/// `decides` in the list of the operations.
const TERMS: [(&str, &str); 7] = [
    (
        "partner",
        "account iban bank due_days discount balance_limit grp",
    ),
    ("item", "item_type price price_with_vat vat in_currency"),
    (
        "employee",
        "contract main_job daily_hours monthly_hours cas_due salary_kind salary advance hourly
         taxed pensioner no_cam no_health base_is_salary payment_method conditions account_542",
    ),
    ("trade_order", "currency"),
    ("order_line", "item_type rate price"),
    (
        "asset",
        "class date value months method opening opening_months account depreciation_account
         expense_account",
    ),
    (
        "deferral",
        "kind start stop months account counterpart value months_left value_left",
    ),
];

/// What counts in the books without a further step, by its table: always, or when it is or
/// becomes validated. And what decides about money in the records without a draft.
fn draft_triggers() -> String {
    let mut triggers = String::new();
    let mut refuse = |table: &str, event: &str, when: &str| {
        let name = format!("guard_draft_{table}_{}", &event[..6]).to_lowercase();
        triggers.push_str(&format!(
            "CREATE TEMP TRIGGER IF NOT EXISTS {name} BEFORE {event} ON main.{table} {when}
             BEGIN SELECT RAISE(ABORT, 'GUARD:draft'); END;"
        ));
    };
    for table in [
        "entry",
        "opening",
        "opening_fx",
        "opening_currency",
        "payment",
    ] {
        for event in ["INSERT", "UPDATE", "DELETE"] {
            refuse(table, event, "");
        }
    }
    // A validated document has the account that it was booked on.
    refuse("document", "INSERT", "WHEN NEW.account IS NOT NULL");
    refuse(
        "document",
        "UPDATE",
        "WHEN NEW.account IS NOT OLD.account OR NEW.owed IS NOT OLD.owed",
    );
    refuse("document", "DELETE", "WHEN OLD.account IS NOT NULL");
    for table in ["stock_doc", "payroll", "income_payroll", "asset_event"] {
        refuse(table, "INSERT", "WHEN NEW.validated = 1");
        refuse(table, "UPDATE", "WHEN NEW.validated <> OLD.validated");
        refuse(table, "DELETE", "WHEN OLD.validated = 1");
    }
    // These have no draft: the next document, payment, payroll or closing takes what stands
    // here. A new record goes in whole.
    for (table, columns) in TERMS {
        let changed: Vec<String> = columns
            .split_whitespace()
            .map(|c| format!("NEW.{c} IS NOT OLD.{c}"))
            .collect();
        refuse(table, "UPDATE", &format!("WHEN {}", changed.join(" OR ")));
    }
    // The detail of an employee is written whole each time.
    refuse(
        "employee_detail",
        "INSERT",
        "WHEN NEW.iban IS NOT coalesce(
             (SELECT iban FROM employee_detail WHERE employee = NEW.employee), '')",
    );
    refuse(
        "employee_setup",
        "INSERT",
        "WHEN NEW.exemption IS NOT coalesce(
             (SELECT exemption FROM employee_setup WHERE employee = NEW.employee), '')
         OR NEW.full_norm IS NOT coalesce(
             (SELECT full_norm FROM employee_setup WHERE employee = NEW.employee), 0)",
    );
    for event in ["INSERT", "UPDATE", "DELETE"] {
        refuse("item_price", event, "");
    }
    triggers
}

/// The price lists, and what picks one for a customer: the discount and a priced group.
/// An upsert of an unchanged record passes, so the insert is compared with the stored row.
const PRICES: &str = "
CREATE TEMP TRIGGER IF NOT EXISTS guard_price_item_add BEFORE INSERT ON main.item
    WHEN NEW.price <> coalesce((SELECT price FROM item WHERE id = NEW.id), 0)
        OR NEW.price_with_vat <> coalesce((SELECT price_with_vat FROM item WHERE id = NEW.id), 0)
    BEGIN SELECT RAISE(ABORT, 'GUARD:price'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_price_item_change BEFORE UPDATE ON main.item
    WHEN NEW.price <> OLD.price OR NEW.price_with_vat <> OLD.price_with_vat
    BEGIN SELECT RAISE(ABORT, 'GUARD:price'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_price_list_add BEFORE INSERT ON main.item_price
    BEGIN SELECT RAISE(ABORT, 'GUARD:price'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_price_list_change BEFORE UPDATE OF price ON main.item_price
    BEGIN SELECT RAISE(ABORT, 'GUARD:price'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_price_customer_add BEFORE INSERT ON main.partner
    WHEN NEW.kind = 'C' AND (
        NEW.discount <> coalesce((SELECT discount FROM partner WHERE id = NEW.id), 0)
        OR NEW.grp IS NOT (SELECT grp FROM partner WHERE id = NEW.id) AND EXISTS (
            SELECT 1 FROM item_price
            WHERE grp = NEW.grp OR grp = (SELECT grp FROM partner WHERE id = NEW.id)))
    BEGIN SELECT RAISE(ABORT, 'GUARD:price'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_price_customer_change BEFORE UPDATE ON main.partner
    WHEN NEW.kind = 'C' AND (NEW.discount <> OLD.discount OR NEW.grp IS NOT OLD.grp AND EXISTS (
        SELECT 1 FROM item_price WHERE grp = NEW.grp OR grp = OLD.grp))
    BEGIN SELECT RAISE(ABORT, 'GUARD:price'); END;
";

const ACCOUNTS: &str = "
CREATE TEMP TABLE IF NOT EXISTS denied_account (symbol TEXT PRIMARY KEY);
";

/// Refuses `event` on `table` when one of the accounts that `of` reads is closed. An account
/// is closed with its analytics.
fn account_trigger(event: &str, table: &str, of: &[&str]) -> String {
    let closed: Vec<String> = of
        .iter()
        .map(|a| format!("{a} = d.symbol OR {a} GLOB d.symbol || '.*'"))
        .collect();
    let name = format!("guard_{table}_{event}_{}", of.len()).to_lowercase();
    let name = name.replace(' ', "_");
    format!(
        "CREATE TEMP TRIGGER IF NOT EXISTS {name} BEFORE {event} ON main.{table} WHEN EXISTS (
            SELECT 1 FROM denied_account d LEFT JOIN entry e ON e.id = {id}
            WHERE {closed})
        BEGIN SELECT RAISE(ABORT, 'GUARD:account'); END;",
        id = if table == "entry_fx" || table == "payment" {
            if event == "DELETE" {
                "OLD.entry"
            } else {
                "NEW.entry"
            }
        } else {
            "NULL"
        },
        closed = closed.join(" OR ")
    )
}

/// Every table that holds money of an account, with the accounts that each event touches.
fn account_triggers() -> String {
    let mut triggers = String::new();
    let mut add = |event, table, of: &[&str]| {
        triggers.push_str(&account_trigger(event, table, of));
    };
    add("INSERT", "entry", &["NEW.debit", "NEW.credit"]);
    add(
        "UPDATE",
        "entry",
        &["NEW.debit", "NEW.credit", "OLD.debit", "OLD.credit"],
    );
    add("DELETE", "entry", &["OLD.debit", "OLD.credit"]);
    for table in [
        "opening",
        "opening_fx",
        "opening_currency",
        "inventory_count",
    ] {
        add("INSERT", table, &["NEW.account"]);
        add("UPDATE", table, &["NEW.account", "OLD.account"]);
        add("DELETE", table, &["OLD.account"]);
    }
    add(
        "INSERT",
        "entry_fx",
        &["NEW.account", "e.debit", "e.credit"],
    );
    add(
        "UPDATE",
        "entry_fx",
        &["NEW.account", "OLD.account", "e.debit", "e.credit"],
    );
    add("DELETE", "entry_fx", &["e.debit", "e.credit"]);
    add("INSERT", "payment", &["e.debit", "e.credit"]);
    add("DELETE", "payment", &["e.debit", "e.credit"]);
    triggers
}

const WAREHOUSES: &str = "
CREATE TEMP TABLE IF NOT EXISTS denied_warehouse (id INTEGER PRIMARY KEY);
CREATE TEMP TRIGGER IF NOT EXISTS guard_line_add BEFORE INSERT ON main.document_line
    WHEN NEW.warehouse IN (SELECT id FROM denied_warehouse)
    BEGIN SELECT RAISE(ABORT, 'GUARD:warehouse'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_line_change BEFORE UPDATE ON main.document_line
    WHEN OLD.warehouse IN (SELECT id FROM denied_warehouse)
        OR NEW.warehouse IN (SELECT id FROM denied_warehouse)
    BEGIN SELECT RAISE(ABORT, 'GUARD:warehouse'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_line_drop BEFORE DELETE ON main.document_line
    WHEN OLD.warehouse IN (SELECT id FROM denied_warehouse)
    BEGIN SELECT RAISE(ABORT, 'GUARD:warehouse'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_document_change BEFORE UPDATE ON main.document
    WHEN EXISTS (SELECT 1 FROM document_line WHERE document = OLD.id
        AND warehouse IN (SELECT id FROM denied_warehouse))
    BEGIN SELECT RAISE(ABORT, 'GUARD:warehouse'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_document_drop BEFORE DELETE ON main.document
    WHEN EXISTS (SELECT 1 FROM document_line WHERE document = OLD.id
        AND warehouse IN (SELECT id FROM denied_warehouse))
    BEGIN SELECT RAISE(ABORT, 'GUARD:warehouse'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_stock_add BEFORE INSERT ON main.stock_doc
    WHEN NEW.warehouse IN (SELECT id FROM denied_warehouse)
        OR NEW.target IN (SELECT id FROM denied_warehouse)
    BEGIN SELECT RAISE(ABORT, 'GUARD:warehouse'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_stock_change BEFORE UPDATE ON main.stock_doc
    WHEN OLD.warehouse IN (SELECT id FROM denied_warehouse)
        OR OLD.target IN (SELECT id FROM denied_warehouse)
        OR NEW.warehouse IN (SELECT id FROM denied_warehouse)
        OR NEW.target IN (SELECT id FROM denied_warehouse)
        OR EXISTS (SELECT 1 FROM stock_line WHERE doc = OLD.id
            AND warehouse IN (SELECT id FROM denied_warehouse))
    BEGIN SELECT RAISE(ABORT, 'GUARD:warehouse'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_stock_drop BEFORE DELETE ON main.stock_doc
    WHEN OLD.warehouse IN (SELECT id FROM denied_warehouse)
        OR OLD.target IN (SELECT id FROM denied_warehouse)
        OR EXISTS (SELECT 1 FROM stock_line WHERE doc = OLD.id
            AND warehouse IN (SELECT id FROM denied_warehouse))
    BEGIN SELECT RAISE(ABORT, 'GUARD:warehouse'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_stock_line_add BEFORE INSERT ON main.stock_line
    WHEN NEW.warehouse IN (SELECT id FROM denied_warehouse) OR EXISTS (SELECT 1 FROM stock_doc
        WHERE id = NEW.doc AND (warehouse IN (SELECT id FROM denied_warehouse)
            OR target IN (SELECT id FROM denied_warehouse)))
    BEGIN SELECT RAISE(ABORT, 'GUARD:warehouse'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_stock_line_change BEFORE UPDATE ON main.stock_line
    WHEN OLD.warehouse IN (SELECT id FROM denied_warehouse)
        OR NEW.warehouse IN (SELECT id FROM denied_warehouse) OR EXISTS (SELECT 1 FROM stock_doc
        WHERE id = NEW.doc AND (warehouse IN (SELECT id FROM denied_warehouse)
            OR target IN (SELECT id FROM denied_warehouse)))
    BEGIN SELECT RAISE(ABORT, 'GUARD:warehouse'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_stock_line_drop BEFORE DELETE ON main.stock_line
    WHEN OLD.warehouse IN (SELECT id FROM denied_warehouse) OR EXISTS (SELECT 1 FROM stock_doc
        WHERE id = OLD.doc AND (warehouse IN (SELECT id FROM denied_warehouse)
            OR target IN (SELECT id FROM denied_warehouse)))
    BEGIN SELECT RAISE(ABORT, 'GUARD:warehouse'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_pos_add BEFORE INSERT ON main.pos_receipt
    WHEN NEW.warehouse IN (SELECT id FROM denied_warehouse)
    BEGIN SELECT RAISE(ABORT, 'GUARD:warehouse'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_pos_change BEFORE UPDATE ON main.pos_receipt
    WHEN OLD.warehouse IN (SELECT id FROM denied_warehouse)
        OR NEW.warehouse IN (SELECT id FROM denied_warehouse)
    BEGIN SELECT RAISE(ABORT, 'GUARD:warehouse'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_pos_drop BEFORE DELETE ON main.pos_receipt
    WHEN OLD.warehouse IN (SELECT id FROM denied_warehouse)
    BEGIN SELECT RAISE(ABORT, 'GUARD:warehouse'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_warehouse_change BEFORE UPDATE ON main.warehouse
    WHEN OLD.id IN (SELECT id FROM denied_warehouse)
    BEGIN SELECT RAISE(ABORT, 'GUARD:warehouse'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_warehouse_drop BEFORE DELETE ON main.warehouse
    WHEN OLD.id IN (SELECT id FROM denied_warehouse)
    BEGIN SELECT RAISE(ABORT, 'GUARD:warehouse'); END;
";

/// The records that the user added: those with a logged addition under the name, and those
/// of the running operation, which is logged at its end.
const OWN: &str = "
CREATE TEMP TABLE IF NOT EXISTS me (name TEXT PRIMARY KEY);
CREATE TEMP VIEW IF NOT EXISTS own_record AS
    SELECT h.what, h.record FROM record_history h LEFT JOIN operation_log l ON l.id = h.log
    WHERE h.change = 'add' AND h.part = '' AND (h.log IS NULL OR l.user IN (SELECT name FROM me));
CREATE TEMP TRIGGER IF NOT EXISTS guard_own_partner_change BEFORE UPDATE ON main.partner
    WHEN OLD.id NOT IN (SELECT record FROM own_record WHERE what = 'partner')
    BEGIN SELECT RAISE(ABORT, 'GUARD:own'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_own_partner_drop BEFORE DELETE ON main.partner
    WHEN OLD.id NOT IN (SELECT record FROM own_record WHERE what = 'partner')
    BEGIN SELECT RAISE(ABORT, 'GUARD:own'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_own_document_add BEFORE INSERT ON main.document
    WHEN NEW.partner NOT IN (SELECT record FROM own_record WHERE what = 'partner')
    BEGIN SELECT RAISE(ABORT, 'GUARD:own'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_own_document_change BEFORE UPDATE ON main.document
    WHEN OLD.id NOT IN (SELECT record FROM own_record WHERE what = 'document')
        OR NEW.partner NOT IN (SELECT record FROM own_record WHERE what = 'partner')
    BEGIN SELECT RAISE(ABORT, 'GUARD:own'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_own_document_drop BEFORE DELETE ON main.document
    WHEN OLD.id NOT IN (SELECT record FROM own_record WHERE what = 'document')
    BEGIN SELECT RAISE(ABORT, 'GUARD:own'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_own_line_add BEFORE INSERT ON main.document_line
    WHEN NEW.document NOT IN (SELECT record FROM own_record WHERE what = 'document')
    BEGIN SELECT RAISE(ABORT, 'GUARD:own'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_own_line_change BEFORE UPDATE ON main.document_line
    WHEN OLD.document NOT IN (SELECT record FROM own_record WHERE what = 'document')
    BEGIN SELECT RAISE(ABORT, 'GUARD:own'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_own_line_drop BEFORE DELETE ON main.document_line
    WHEN OLD.document NOT IN (SELECT record FROM own_record WHERE what = 'document')
    BEGIN SELECT RAISE(ABORT, 'GUARD:own'); END;
CREATE TEMP TRIGGER IF NOT EXISTS guard_own_payment BEFORE INSERT ON main.payment
    WHEN NEW.document NOT IN (SELECT record FROM own_record WHERE what = 'document')
    BEGIN SELECT RAISE(ABORT, 'GUARD:own'); END;
";

/// One change of a record, for the history that an Admin reads.
#[derive(Debug, Clone, Serialize)]
pub struct Change {
    pub at: String,
    pub user: String,
    /// The operation of the program that made the change.
    pub action: String,
    /// `add`, `modify` or `delete`.
    pub change: String,
    /// Empty for the record itself, `line` for one of its lines.
    pub part: String,
    pub old: Option<serde_json::Value>,
    pub new: Option<serde_json::Value>,
}

/// The kinds of records that keep a history.
pub const HISTORY_KINDS: [&str; 5] = ["document", "stock", "entry", "partner", "item"];

impl Ledger {
    pub fn restrict(&self, restriction: &Restriction) -> Result<()> {
        self.conn.mark();
        self.restriction.replace(restriction.clone());
        if !restriction.accounts.is_empty() {
            self.conn.execute_batch(ACCOUNTS)?;
            for symbol in &restriction.accounts {
                self.conn
                    .execute("INSERT OR IGNORE INTO denied_account VALUES (?1)", [symbol])?;
            }
            self.conn.execute_batch(&account_triggers())?;
        }
        if !restriction.warehouses.is_empty() {
            self.conn.execute_batch(WAREHOUSES)?;
            for id in &restriction.warehouses {
                self.conn
                    .execute("INSERT OR IGNORE INTO denied_warehouse VALUES (?1)", [id])?;
            }
        }
        for (closed, kind) in [
            (restriction.no_new_suppliers, "S"),
            (restriction.no_new_customers, "C"),
        ] {
            if closed {
                self.conn.execute_batch(&format!(
                    "CREATE TEMP TRIGGER IF NOT EXISTS guard_new_partner_{kind}
                     BEFORE INSERT ON main.partner WHEN NEW.kind = '{kind}'
                         AND NOT EXISTS (SELECT 1 FROM partner WHERE id = NEW.id)
                     BEGIN SELECT RAISE(ABORT, 'GUARD:partner'); END;"
                ))?;
            }
        }
        if restriction.drafts_only {
            self.conn.execute_batch(&draft_triggers())?;
        }
        // The sale lines are checked in the code, which knows the prices of the offer.
        if restriction.no_price_change {
            self.conn.execute_batch(PRICES)?;
        }
        if restriction.own_only {
            self.conn.execute_batch(OWN)?;
            self.conn.execute(
                "INSERT OR IGNORE INTO me VALUES (?1)",
                [restriction.user.as_str()],
            )?;
        }
        Ok(())
    }

    /// Whether the user of this connection may see the stock of a warehouse. The writes are
    /// refused by the triggers; the lists and reports leave the closed ones out.
    pub fn sees_warehouse(&self, id: i64) -> bool {
        !self.restriction.borrow().warehouses.contains(&id)
    }

    /// The warehouses that a stock document and its lines name.
    pub fn stock_document_warehouses(&self, id: i64) -> Result<Vec<i64>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT warehouse FROM stock_doc WHERE id = ?1 AND warehouse IS NOT NULL
             UNION SELECT target FROM stock_doc WHERE id = ?1 AND target IS NOT NULL
             UNION SELECT warehouse FROM stock_line WHERE doc = ?1 AND warehouse IS NOT NULL",
        )?;
        let rows = statement.query_map([id], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The partners or documents that a user added.
    pub fn records_of(&self, what: &str, user: &str) -> Result<Vec<i64>> {
        let mut statement = self.conn.prepare(
            "SELECT h.record FROM record_history h JOIN operation_log l ON l.id = h.log
             WHERE h.what = ?1 AND h.change = 'add' AND h.part = '' AND l.user = ?2",
        )?;
        let rows = statement.query_map([what, user], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn added_by(&self, what: &str, record: i64, user: &str) -> Result<bool> {
        Ok(self
            .conn
            .prepare(
                "SELECT 1 FROM record_history h JOIN operation_log l ON l.id = h.log
                 WHERE h.what = ?1 AND h.record = ?2 AND h.change = 'add' AND h.part = ''
                     AND l.user = ?3",
            )?
            .exists(params![what, record, user])?)
    }

    /// The number of the last record of a table, for who asks how such a record is treated.
    pub fn last_record(&self, table: &str) -> Result<Option<i64>> {
        let sql = format!("SELECT max(id) FROM \"{table}\"");
        Ok(self.conn.query_row(&sql, [], |r| r.get(0))?)
    }

    /// Everything that happened to one record, the newest first.
    pub fn record_history(&self, what: &str, record: i64) -> Result<Vec<Change>> {
        if !HISTORY_KINDS.contains(&what) {
            return Err(Error::UnknownRecord("Istoricul"));
        }
        let mut statement = self.conn.prepare(
            "SELECT coalesce(l.at, ''), coalesce(l.user, ''), coalesce(l.action, ''), h.change,
                 h.part, h.old, h.new
             FROM record_history h
             LEFT JOIN operation_log l
                 ON l.id = coalesce(h.log, (SELECT max(id) FROM operation_log))
             WHERE h.what = ?1 AND h.record = ?2 ORDER BY h.id DESC LIMIT 1000",
        )?;
        let json = |text: Option<String>| text.and_then(|t| serde_json::from_str(&t).ok());
        let rows = statement.query_map(params![what, record], |r| {
            Ok(Change {
                at: r.get(0)?,
                user: r.get(1)?,
                action: r.get(2)?,
                change: r.get(3)?,
                part: r.get(4)?,
                old: json(r.get(5)?),
                new: json(r.get(6)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The agent record whose identity card has this series and number.
    pub fn agent_by_identity(&self, identity: &str) -> Result<Option<i64>> {
        let plain = |text: &str| {
            text.chars()
                .filter(char::is_ascii_alphanumeric)
                .map(|c| c.to_ascii_uppercase())
                .collect::<String>()
        };
        let wanted = plain(identity);
        if wanted.is_empty() {
            return Ok(None);
        }
        let mut statement = self
            .conn
            .prepare("SELECT id, id_series || id_number FROM agent ORDER BY id")?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (id, own) = row?;
            if plain(&own) == wanted {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    /// The partner of a document, for the rights of a user who sees only own records.
    pub fn document_partner(&self, document: i64) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT partner FROM document WHERE id = ?1",
                [document],
                |r| r.get(0),
            )
            .optional()?)
    }
}
