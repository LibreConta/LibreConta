//! "Modificare coduri": gives a record another code, or moves everything from one record
//! to another and removes the first. The columns that point to a record are read from
//! the database itself, so tables added later are included.

use rusqlite::{OptionalExtension, Transaction, ffi, params};
use serde::Deserialize;

use crate::account::Symbol;
use crate::ledger::{Actor, Ledger, log};
use crate::master::violates;
use crate::partner::PartnerKind;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Recoded {
    Supplier,
    Customer,
    Warehouse,
    Item,
    Activity,
    SupplierGroup,
    CustomerGroup,
    ItemGroup,
    /// Moves the records of one account to another, which must exist.
    Account,
}

fn refused(text: &str) -> Error {
    Error::Invalid(text.to_owned())
}

/// The columns that are foreign keys to a table.
fn pointing_to(tx: &Transaction<'_>, table: &str) -> Result<Vec<(String, String)>> {
    let mut statement = tx.prepare(
        "SELECT m.name, f.\"from\" FROM sqlite_schema m, pragma_foreign_key_list(m.name) f
         WHERE m.type = 'table' AND f.\"table\" = ?1",
    )?;
    let rows = statement.query_map([table], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Both names come from the schema of the program, never from a request.
fn repoint<T: rusqlite::ToSql>(tx: &Transaction<'_>, table: &str, from: T, to: T) -> Result<()> {
    for (child, column) in pointing_to(tx, table)? {
        let sql = format!("UPDATE \"{child}\" SET \"{column}\" = ?2 WHERE \"{column}\" = ?1");
        tx.execute(&sql, params![from, to])?;
    }
    Ok(())
}

/// What keeps one row for each partner, or for each item, and would refuse the repoint of
/// `?1` to `?2`: the row of the kept record stays.
const PARTNER_KEYS: [&str; 5] = [
    "DELETE FROM item_code WHERE partner = ?1 AND item IN
         (SELECT item FROM item_code WHERE partner = ?2)",
    "DELETE FROM item_price WHERE partner = ?1 AND item IN
         (SELECT item FROM item_price WHERE partner = ?2)",
    "DELETE FROM cash_vat_partner WHERE partner = ?1 AND EXISTS
         (SELECT 1 FROM cash_vat_partner WHERE partner = ?2)",
    "DELETE FROM efactura_partner WHERE partner = ?1 AND EXISTS
         (SELECT 1 FROM efactura_partner WHERE partner = ?2)",
    "DELETE FROM partner_check WHERE partner = ?1 AND EXISTS
         (SELECT 1 FROM partner_check WHERE partner = ?2)",
];

const ITEM_KEYS: [&str; 25] = [
    "DELETE FROM recipe_place WHERE item = ?1 AND (EXISTS (SELECT 1 FROM recipe WHERE item = ?2)
         OR component IN (SELECT component FROM recipe_place WHERE item = ?2))",
    "DELETE FROM recipe_place WHERE component = ?1 AND (item IN
         (SELECT item FROM recipe WHERE component = ?2)
         OR item IN (SELECT item FROM recipe_place WHERE component = ?2))",
    "DELETE FROM recipe_alternative WHERE (component = ?1 AND alternative = ?2)
         OR (component = ?2 AND alternative = ?1) OR (item = ?1 AND alternative = ?2)
         OR (item = ?2 AND alternative = ?1)",
    "DELETE FROM recipe_alternative WHERE item = ?1 AND (EXISTS
         (SELECT 1 FROM recipe WHERE item = ?2) OR (component, alternative) IN
         (SELECT component, alternative FROM recipe_alternative WHERE item = ?2))",
    "DELETE FROM recipe_alternative WHERE component = ?1 AND (item IN
         (SELECT item FROM recipe WHERE component = ?2) OR (item, alternative) IN
         (SELECT item, alternative FROM recipe_alternative WHERE component = ?2))",
    "DELETE FROM recipe_alternative WHERE alternative = ?1 AND (item, component) IN
         (SELECT item, component FROM recipe_alternative WHERE alternative = ?2)",
    "DELETE FROM recipe WHERE item = ?1 AND EXISTS (SELECT 1 FROM recipe WHERE item = ?2)",
    "DELETE FROM recipe WHERE component = ?1 AND item IN
         (SELECT item FROM recipe WHERE component = ?2)",
    "DELETE FROM recipe_report WHERE item = ?1 AND EXISTS
         (SELECT 1 FROM recipe_report WHERE item = ?2)",
    "DELETE FROM item_code WHERE item = ?1 AND partner IN
         (SELECT partner FROM item_code WHERE item = ?2)",
    "DELETE FROM item_price WHERE item = ?1 AND EXISTS
         (SELECT 1 FROM item_price WHERE item = ?2)",
    "DELETE FROM item_flag WHERE item = ?1 AND EXISTS
         (SELECT 1 FROM item_flag WHERE item = ?2)",
    "DELETE FROM sgr_link WHERE item = ?1 AND EXISTS
         (SELECT 1 FROM sgr_link WHERE item = ?2)",
    // The packaging that other items link to moves before its row goes.
    "INSERT OR IGNORE INTO sgr_packaging SELECT ?2, volume, material FROM sgr_packaging
         WHERE item = ?1",
    "UPDATE sgr_link SET packaging = ?2 WHERE packaging = ?1",
    "DELETE FROM sgr_packaging WHERE item = ?1 AND item <> ?2",
    // A lot with the same code is one lot: its lines move to that of the kept item.
    "UPDATE line_lot SET lot = (SELECT n.id FROM lot o JOIN lot n ON n.code = o.code
         WHERE o.id = line_lot.lot AND n.item = ?2)
     WHERE lot IN (SELECT o.id FROM lot o JOIN lot n ON n.code = o.code
         WHERE o.item = ?1 AND n.item = ?2)",
    "UPDATE stock_line_lot SET lot = (SELECT n.id FROM lot o JOIN lot n ON n.code = o.code
         WHERE o.id = stock_line_lot.lot AND n.item = ?2)
     WHERE lot IN (SELECT o.id FROM lot o JOIN lot n ON n.code = o.code
         WHERE o.item = ?1 AND n.item = ?2)",
    "UPDATE stock_doc_lot SET lot = (SELECT n.id FROM lot o JOIN lot n ON n.code = o.code
         WHERE o.id = stock_doc_lot.lot AND n.item = ?2)
     WHERE lot IN (SELECT o.id FROM lot o JOIN lot n ON n.code = o.code
         WHERE o.item = ?1 AND n.item = ?2)",
    "UPDATE line_part SET lot = (SELECT n.id FROM lot o JOIN lot n ON n.code = o.code
         WHERE o.id = line_part.lot AND n.item = ?2)
     WHERE lot IN (SELECT o.id FROM lot o JOIN lot n ON n.code = o.code
         WHERE o.item = ?1 AND n.item = ?2)",
    "UPDATE sale_take SET lot = (SELECT n.id FROM lot o JOIN lot n ON n.code = o.code
         WHERE o.id = sale_take.lot AND n.item = ?2)
     WHERE lot IN (SELECT o.id FROM lot o JOIN lot n ON n.code = o.code
         WHERE o.item = ?1 AND n.item = ?2)",
    "UPDATE booked_hold SET lot = (SELECT n.id FROM lot o JOIN lot n ON n.code = o.code
         WHERE o.id = booked_hold.lot AND n.item = ?2)
     WHERE lot IN (SELECT o.id FROM lot o JOIN lot n ON n.code = o.code
         WHERE o.item = ?1 AND n.item = ?2)",
    "UPDATE stock_line_part SET lot = (SELECT n.id FROM lot o JOIN lot n ON n.code = o.code
         WHERE o.id = stock_line_part.lot AND n.item = ?2)
     WHERE lot IN (SELECT o.id FROM lot o JOIN lot n ON n.code = o.code
         WHERE o.item = ?1 AND n.item = ?2)",
    "UPDATE stock_doc_part SET lot = (SELECT n.id FROM lot o JOIN lot n ON n.code = o.code
         WHERE o.id = stock_doc_part.lot AND n.item = ?2)
     WHERE lot IN (SELECT o.id FROM lot o JOIN lot n ON n.code = o.code
         WHERE o.item = ?1 AND n.item = ?2)",
    "DELETE FROM lot WHERE item = ?1 AND code IN (SELECT code FROM lot WHERE item = ?2)",
];

/// The files and the codes of other programs of a merged record go to the kept one. It
/// runs before the record is removed, because the removal deletes the files.
fn hand_over_files(
    tx: &Transaction<'_>,
    what: &str,
    codes: &str,
    old: i64,
    new: i64,
) -> Result<()> {
    tx.execute(
        "UPDATE attachment SET record = ?3 WHERE what = ?1 AND record = ?2",
        params![what, old, new],
    )?;
    // `codes` is a fixed list of the program.
    let sql = format!("UPDATE external_code SET record = ?2 WHERE record = ?1 AND {codes}");
    tx.execute(&sql, [old, new])?;
    Ok(())
}

/// The history, with the removal itself. The moved rows carry the old code, so they do
/// not count as an addition of the kept record.
fn hand_over_history(
    tx: &Transaction<'_>,
    what: &str,
    old: i64,
    new: i64,
    code: &str,
) -> Result<()> {
    tx.execute(
        "UPDATE record_history SET record = ?3, part = 'cod ' || ?4
         WHERE what = ?1 AND record = ?2",
        params![what, old, new, code],
    )?;
    Ok(())
}

fn move_account(tx: &Transaction<'_>, from: &str, to: &str) -> Result<()> {
    let both = "SELECT 1 FROM entry WHERE (debit = ?1 AND credit = ?2)
                    OR (debit = ?2 AND credit = ?1)";
    if tx.prepare(both)?.exists([from, to])? {
        return Err(refused(
            "Există articole între cele două conturi. Ele nu pot ajunge pe un singur cont",
        ));
    }
    // One line per account: the sums are added.
    tx.execute(
        "INSERT INTO opening SELECT ?2, debit_initial, credit_initial, debit_prior, credit_prior
             FROM opening WHERE account = ?1
         ON CONFLICT (account) DO UPDATE SET
             debit_initial = debit_initial + excluded.debit_initial,
             credit_initial = credit_initial + excluded.credit_initial,
             debit_prior = debit_prior + excluded.debit_prior,
             credit_prior = credit_prior + excluded.credit_prior",
        [from, to],
    )?;
    tx.execute("DELETE FROM opening WHERE account = ?1", [from])?;
    tx.execute(
        "INSERT INTO opening_currency
             SELECT ?2, currency, debit_initial, credit_initial, debit_prior, credit_prior
             FROM opening_currency WHERE account = ?1
         ON CONFLICT (account, currency) DO UPDATE SET
             debit_initial = debit_initial + excluded.debit_initial,
             credit_initial = credit_initial + excluded.credit_initial,
             debit_prior = debit_prior + excluded.debit_prior,
             credit_prior = credit_prior + excluded.credit_prior",
        [from, to],
    )?;
    tx.execute("DELETE FROM opening_currency WHERE account = ?1", [from])?;
    tx.execute(
        "INSERT INTO inventory_count SELECT year, ?2, counted, reason FROM inventory_count
             WHERE account = ?1
         ON CONFLICT (year, account) DO UPDATE SET counted = counted + excluded.counted",
        [from, to],
    )?;
    tx.execute("DELETE FROM inventory_count WHERE account = ?1", [from])?;
    repoint(tx, "account", from, to)
}

impl Ledger {
    /// "Curățare" of the reference program: the records of one kind that nothing refers to go, all at once,
    /// and the count of them comes back. Of the accounts only analytics go, so that the chart
    /// of the law stays. A product keeps its place while it has a recipe.
    pub fn delete_unused(&mut self, actor: &Actor, what: Recoded) -> Result<usize> {
        let (listed, delete, noun) = match what {
            Recoded::Supplier => (
                "SELECT id FROM partner WHERE kind = ?1",
                "DELETE FROM partner WHERE id = ?1",
                "furnizori",
            ),
            Recoded::Customer => (
                "SELECT id FROM partner WHERE kind = ?1",
                "DELETE FROM partner WHERE id = ?1",
                "clienți",
            ),
            Recoded::Item => (
                "SELECT id FROM item WHERE id NOT IN (SELECT item FROM recipe)",
                "DELETE FROM item WHERE id = ?1",
                "articole",
            ),
            Recoded::Account => {
                let gone = self.delete_unused_accounts(actor)?;
                return Ok(gone);
            }
            _ => {
                return Err(refused(
                    "Se pot curăța furnizorii, clienții, conturile și articolele",
                ));
            }
        };
        let kind = match what {
            Recoded::Supplier => Some(PartnerKind::Supplier.code()),
            Recoded::Customer => Some(PartnerKind::Customer.code()),
            _ => None,
        };
        let tx = self.write()?;
        let ids: Vec<i64> = tx
            .prepare(listed)?
            .query_map(rusqlite::params_from_iter(kind), |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut gone = 0;
        for id in ids {
            // What something refers to stays: the database refuses it.
            match tx.execute(delete, [id]) {
                Ok(count) => gone += count,
                Err(error) if violates(&error, ffi::SQLITE_CONSTRAINT_FOREIGNKEY) => {}
                Err(error) => return Err(error.into()),
            }
        }
        log(&tx, actor, "curățare", &format!("{gone} {noun}"))?;
        tx.commit()?;
        Ok(gone)
    }

    fn delete_unused_accounts(&mut self, actor: &Actor) -> Result<usize> {
        let tx = self.write()?;
        // The longest first, so that an analytic goes before the one it stands under. An
        // account that a setting names is in use, also before anything is booked on it.
        let symbols: Vec<Symbol> = tx
            .prepare(
                "SELECT symbol FROM account WHERE instr(symbol, '.') > 0
                     AND NOT EXISTS (SELECT 1 FROM setting WHERE instr(value, symbol) > 0)
                 ORDER BY length(symbol) DESC, symbol",
            )?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut gone = 0;
        for symbol in symbols {
            match self.drop_unused_account(&tx, &symbol) {
                Ok(()) => gone += 1,
                Err(Error::AccountInUse(_) | Error::HasAnalytics(_) | Error::InUse(_)) => {}
                Err(Error::Database(error))
                    if violates(&error, ffi::SQLITE_CONSTRAINT_FOREIGNKEY) => {}
                Err(error) => return Err(error),
            }
        }
        log(&tx, actor, "curățare", &format!("{gone} conturi"))?;
        tx.commit()?;
        Ok(gone)
    }

    /// The first of two partners of one list with the same tax code: the one to replace
    /// and the one to keep.
    pub fn duplicate_partners(&self, kind: PartnerKind) -> Result<Option<(String, String)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT b.code, a.code FROM partner a JOIN partner b
                     ON a.kind = b.kind AND a.id < b.id
                     AND replace(a.tax_code, 'RO', '') = replace(b.tax_code, 'RO', '')
                 WHERE a.kind = ?1 AND a.tax_code <> '' ORDER BY a.code, b.code LIMIT 1",
                [kind.code()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn recode(&mut self, actor: &Actor, what: Recoded, from: &str, to: &str) -> Result<()> {
        let (from, to) = (from.trim(), to.trim());
        if from == to {
            return Err(refused("Codul actual și cel nou sunt identice"));
        }
        let valid = |code: &str| {
            !code.is_empty()
                && code.len() <= 18
                && code
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))
        };
        if !valid(to) && what != Recoded::Account {
            return Err(Error::InvalidCode(to.to_owned()));
        }
        let synthetic = match what {
            Recoded::Supplier => Some(self.partner_synthetic(PartnerKind::Supplier)?),
            Recoded::Customer => Some(self.partner_synthetic(PartnerKind::Customer)?),
            _ => None,
        };
        let tx = self.write()?;
        let question = |exists: bool, noun: &str| {
            actor.confirm(if exists {
                format!(
                    "Toate înregistrările de pe {noun} {from} trec pe {to}, iar {from} se șterge. \
                     Operația nu se poate anula. Continuați?"
                )
            } else {
                format!("Codul {from} devine {to}. Continuați?")
            })
        };
        let find = |sql: &str, code: &str| -> Result<Option<i64>> {
            Ok(tx.query_row(sql, [code], |r| r.get(0)).optional()?)
        };
        match what {
            Recoded::Account => {
                for symbol in [from, to] {
                    self.account(&symbol.parse()?)?;
                }
                actor.confirm(format!(
                    "Toate înregistrările contului {from} trec pe contul {to}, și în lunile \
                     închise. Continuați?"
                ))?;
                move_account(&tx, from, to)?;
            }
            Recoded::Supplier | Recoded::Customer => {
                let sql = if what == Recoded::Supplier {
                    "SELECT id FROM partner WHERE kind = 'S' AND code = ?1"
                } else {
                    "SELECT id FROM partner WHERE kind = 'C' AND code = ?1"
                };
                let old = find(sql, from)?.ok_or(Error::UnknownRecord("Terțul"))?;
                let new = find(sql, to)?;
                question(new.is_some(), "terțul")?;
                let account = |id: i64| -> Result<String> {
                    Ok(
                        tx.query_row("SELECT account FROM partner WHERE id = ?1", [id], |r| {
                            r.get(0)
                        })?,
                    )
                };
                let own = account(old)?;
                if let Some(new) = new {
                    let target = account(new)?;
                    for sql in PARTNER_KEYS {
                        tx.execute(sql, [old, new])?;
                    }
                    repoint(&tx, "partner", old, new)?;
                    hand_over_files(&tx, "partner", "what IN ('S', 'C')", old, new)?;
                    tx.execute("DELETE FROM partner WHERE id = ?1", [old])?;
                    hand_over_history(&tx, "partner", old, new, from)?;
                    if own != target {
                        move_account(&tx, &own, &target)?;
                        // The analytic of the removed partner holds nothing now.
                        tx.execute(
                            "DELETE FROM account WHERE symbol = ?1 AND instr(symbol, '.') > 0
                                 AND NOT EXISTS (SELECT 1 FROM account
                                     WHERE symbol GLOB ?1 || '.*')",
                            [&own],
                        )?;
                    }
                } else {
                    tx.execute(
                        "UPDATE partner SET code = ?2 WHERE id = ?1",
                        params![old, to],
                    )?;
                    // An analytic named after the code follows it.
                    let synthetic = synthetic.as_ref().map(Symbol::as_str).unwrap_or_default();
                    let renamed = format!("{synthetic}.{to}");
                    let free = !tx
                        .prepare("SELECT 1 FROM account WHERE symbol = ?1")?
                        .exists([&renamed])?;
                    if own == format!("{synthetic}.{from}")
                        && free
                        && renamed.parse::<Symbol>().is_ok()
                    {
                        tx.execute(
                            "INSERT INTO account SELECT ?2, name, function, blocked,
                                 closing_account FROM account WHERE symbol = ?1",
                            [&own, &renamed],
                        )?;
                        move_account(&tx, &own, &renamed)?;
                        tx.execute("DELETE FROM account WHERE symbol = ?1", [&own])?;
                    }
                }
            }
            Recoded::Warehouse => {
                let sql = "SELECT id FROM warehouse WHERE code = ?1";
                let old = find(sql, from)?.ok_or(Error::UnknownRecord("Gestiunea"))?;
                let new = find(sql, to)?;
                question(new.is_some(), "gestiunea")?;
                if let Some(new) = new {
                    let same = "SELECT 1 FROM warehouse a JOIN warehouse b
                        ON a.kind = b.kind AND a.at_sale_price = b.at_sale_price
                        WHERE a.id = ?1 AND b.id = ?2";
                    if !tx.prepare(same)?.exists([old, new])? {
                        return Err(refused("Gestiunile au tipuri diferite și nu pot fi unite"));
                    }
                    repoint(&tx, "warehouse", old, new)?;
                    tx.execute("DELETE FROM warehouse WHERE id = ?1", [old])?;
                } else {
                    tx.execute(
                        "UPDATE warehouse SET code = ?2 WHERE id = ?1",
                        params![old, to],
                    )?;
                }
            }
            Recoded::Item => {
                let sql = "SELECT id FROM item WHERE code = ?1";
                let old = find(sql, from)?.ok_or(Error::UnknownRecord("Articolul"))?;
                let new = find(sql, to)?;
                question(new.is_some(), "articolul")?;
                if let Some(new) = new {
                    let same = "SELECT 1 FROM item a JOIN item b ON a.item_type = b.item_type
                        WHERE a.id = ?1 AND b.id = ?2";
                    if !tx.prepare(same)?.exists([old, new])? {
                        return Err(refused("Articolele au tipuri diferite și nu pot fi unite"));
                    }
                    let mixed = "SELECT 1 FROM recipe
                        WHERE (item = ?1 AND component = ?2) OR (item = ?2 AND component = ?1)";
                    if tx.prepare(mixed)?.exists([old, new])? {
                        return Err(refused("Un articol este în rețeta celuilalt"));
                    }
                    let packed = "SELECT 1 FROM sgr_link WHERE (item = ?1 AND packaging = ?2)
                        OR (item = ?2 AND packaging = ?1)";
                    if tx.prepare(packed)?.exists([old, new])? {
                        return Err(refused("Un articol este ambalajul celuilalt"));
                    }
                    for sql in ITEM_KEYS {
                        tx.execute(sql, [old, new])?;
                    }
                    repoint(&tx, "item", old, new)?;
                    hand_over_files(&tx, "item", "what = 'item'", old, new)?;
                    tx.execute("DELETE FROM item WHERE id = ?1", [old])?;
                    hand_over_history(&tx, "item", old, new, from)?;
                } else {
                    tx.execute("UPDATE item SET code = ?2 WHERE id = ?1", params![old, to])?;
                }
            }
            Recoded::Activity
            | Recoded::SupplierGroup
            | Recoded::CustomerGroup
            | Recoded::ItemGroup => {
                let sql = match what {
                    Recoded::Activity => {
                        "SELECT id FROM grp WHERE category = 'activities' AND code = ?1"
                    }
                    Recoded::SupplierGroup => {
                        "SELECT id FROM grp WHERE category = 'suppliers' AND code = ?1"
                    }
                    Recoded::CustomerGroup => {
                        "SELECT id FROM grp WHERE category = 'customers' AND code = ?1"
                    }
                    _ => "SELECT id FROM grp WHERE category = 'items' AND code = ?1",
                };
                let old = find(sql, from)?.ok_or(Error::UnknownRecord("Grupa"))?;
                let new = find(sql, to)?;
                question(new.is_some(), "grupa")?;
                let children = "SELECT 1 FROM grp g JOIN grp c ON c.category = g.category
                    AND c.code GLOB g.code || '.*' WHERE g.id = ?1";
                if tx.prepare(children)?.exists([old])? {
                    return Err(Error::HasSubgroups(from.to_owned()));
                }
                if let Some(new) = new {
                    tx.execute(
                        "DELETE FROM item_price WHERE grp = ?1 AND item IN
                             (SELECT item FROM item_price WHERE grp = ?2)",
                        [old, new],
                    )?;
                    repoint(&tx, "grp", old, new)?;
                    tx.execute("DELETE FROM grp WHERE id = ?1", [old])?;
                } else {
                    tx.execute("UPDATE grp SET code = ?2 WHERE id = ?1", params![old, to])?;
                }
            }
        }
        log(
            &tx,
            actor,
            "modificare cod",
            &format!("{what:?} {from} în {to}"),
        )?;
        tx.commit()?;
        Ok(())
    }
}
