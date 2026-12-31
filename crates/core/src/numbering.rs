//! Number ranges per document type, year and user. Where a range exists, a new document
//! without a number takes the next one from it.

use std::collections::HashSet;

use chrono::{Datelike, NaiveDate};
use rusqlite::{Row, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::ledger::{Actor, Ledger, log};
use crate::master::delete_record;
use crate::{Error, Result};

const DIGITS: usize = 18;

/// The two ways of "Mod numerotare". A range without one goes after the highest number.
pub const HIGHEST: &str = "Cel mai mare număr + 1";
pub const LAST_ENTERED: &str = "Ultimul număr introdus + 1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NumberKind {
    Purchase,
    PurchaseCurrency,
    Asset,
    Transfer,
    Consumption,
    Production,
    Sale,
    Delivery,
    SaleCurrency,
    Receipt,
    PaymentOrder,
    CollectionOrder,
    Special,
    Count,
    Use,
    Scrap,
    Price,
    Payroll,
}

impl NumberKind {
    pub const ALL: [NumberKind; 18] = [
        NumberKind::Purchase,
        NumberKind::PurchaseCurrency,
        NumberKind::Asset,
        NumberKind::Transfer,
        NumberKind::Consumption,
        NumberKind::Production,
        NumberKind::Sale,
        NumberKind::Delivery,
        NumberKind::SaleCurrency,
        NumberKind::Receipt,
        NumberKind::PaymentOrder,
        NumberKind::CollectionOrder,
        NumberKind::Special,
        NumberKind::Count,
        NumberKind::Use,
        NumberKind::Scrap,
        NumberKind::Price,
        NumberKind::Payroll,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            NumberKind::Purchase => "purchase",
            NumberKind::PurchaseCurrency => "purchase_currency",
            NumberKind::Asset => "asset",
            NumberKind::Transfer => "transfer",
            NumberKind::Consumption => "consumption",
            NumberKind::Production => "production",
            NumberKind::Sale => "sale",
            NumberKind::Delivery => "delivery",
            NumberKind::SaleCurrency => "sale_currency",
            NumberKind::Receipt => "receipt",
            NumberKind::PaymentOrder => "payment_order",
            NumberKind::CollectionOrder => "collection_order",
            NumberKind::Special => "special",
            NumberKind::Count => "count",
            NumberKind::Use => "use",
            NumberKind::Scrap => "scrap",
            NumberKind::Price => "price",
            NumberKind::Payroll => "payroll",
        }
    }

    /// Numbers that the books keep as integers cannot have a series.
    const fn numeric(self) -> bool {
        matches!(self, NumberKind::Purchase | NumberKind::Payroll)
    }

    /// The numbers already used in a year, in the order of entry. A sales invoice shares
    /// its series with one in currency, and the internal numbers of purchases do not.
    const fn used(self) -> Option<&'static str> {
        macro_rules! stock {
            ($kinds:literal) => {
                Some(concat!(
                    "SELECT number FROM stock_doc WHERE substr(date, 1, 4) = ?1 AND kind IN (",
                    $kinds,
                    ") ORDER BY id"
                ))
            };
        }
        match self {
            NumberKind::Purchase => Some(
                "SELECT CAST(internal AS TEXT) FROM document
                 WHERE direction = 'in' AND substr(date, 1, 4) = ?1
                     AND id NOT IN (SELECT document FROM document_fx) ORDER BY id",
            ),
            NumberKind::PurchaseCurrency => Some(
                "SELECT CAST(internal AS TEXT) FROM document
                 WHERE direction = 'in' AND substr(date, 1, 4) = ?1
                     AND id IN (SELECT document FROM document_fx) ORDER BY id",
            ),
            NumberKind::Sale | NumberKind::SaleCurrency => Some(
                "SELECT number FROM document
                 WHERE direction = 'out' AND type NOT IN ('A', 'B', 'C')
                     AND substr(date, 1, 4) = ?1 ORDER BY id",
            ),
            NumberKind::Delivery => Some(
                "SELECT number FROM document
                 WHERE direction = 'out' AND type = 'A' AND substr(date, 1, 4) = ?1 ORDER BY id",
            ),
            NumberKind::Asset => {
                Some("SELECT number FROM asset WHERE substr(date, 1, 4) = ?1 ORDER BY id")
            }
            NumberKind::Payroll => Some(
                "SELECT CAST(number AS TEXT) FROM payroll
                 WHERE substr(month, 1, 4) = ?1 ORDER BY id",
            ),
            // The three cash documents are told apart by their series.
            NumberKind::Receipt | NumberKind::PaymentOrder | NumberKind::CollectionOrder => Some(
                "SELECT document FROM entry
                 WHERE kind = 'Casa' AND substr(date, 1, 4) = ?1 ORDER BY id",
            ),
            NumberKind::Transfer => stock!("'transfer'"),
            NumberKind::Consumption => stock!("'consumption'"),
            NumberKind::Production => stock!("'production', 'disassembly'"),
            NumberKind::Special => stock!("'special'"),
            NumberKind::Count => stock!("'count'"),
            NumberKind::Use => stock!("'use'"),
            NumberKind::Scrap => stock!("'scrap'"),
            NumberKind::Price => stock!("'price'"),
        }
    }

    /// The numbers of documents of this very kind, from which a range can be made. Of the
    /// cash documents only the receipts of customers are told apart without a series.
    const fn made(self) -> Option<&'static str> {
        match self {
            NumberKind::SaleCurrency => Some(
                "SELECT number FROM document
                 WHERE direction = 'out' AND type NOT IN ('A', 'B', 'C')
                     AND substr(date, 1, 4) = ?1
                     AND id IN (SELECT document FROM document_fx)",
            ),
            NumberKind::Receipt => Some(
                "SELECT document FROM entry
                 WHERE kind = 'Casa' AND substr(date, 1, 4) = ?1
                     AND debit LIKE '531%' AND credit LIKE '411%'",
            ),
            NumberKind::PaymentOrder | NumberKind::CollectionOrder => None,
            _ => self.used(),
        }
    }

    /// The way in which the reference program numbers documents of this kind.
    const fn usual_mode(self) -> &'static str {
        match self {
            NumberKind::Sale
            | NumberKind::SaleCurrency
            | NumberKind::Delivery
            | NumberKind::Receipt => LAST_ENTERED,
            _ => HIGHEST,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NumberRange {
    #[serde(default)]
    pub id: i64,
    pub kind: NumberKind,
    pub year: i32,
    /// The letters at the start are the series: `AA00001` is series `AA`, number 1.
    pub first: String,
    pub last: String,
    /// Empty: every user. A user's own range wins.
    #[serde(default)]
    pub user: String,
    /// "Mod numerotare": `LAST_ENTERED` goes on from the document entered last, anything
    /// else from the highest number.
    #[serde(default)]
    pub mode: String,
    /// The "Ok" of the kind of document; `mark_number_kind` sets it.
    #[serde(default)]
    pub marked: bool,
}

/// The series, the number and the count of its digits.
pub(crate) fn split(text: &str) -> Option<(&str, u64, usize)> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let (series, digits) = text.split_at(start);
    if digits.len() > DIGITS || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((series, digits.parse().ok()?, digits.len()))
}

/// The ranges with the "Ok" of their kind.
const RANGES: &str = "SELECT r.*, coalesce(k.marked, 1) AS marked
    FROM number_range r LEFT JOIN number_kind k ON k.kind = r.kind";

fn from_row(row: &Row<'_>) -> rusqlite::Result<NumberRange> {
    let code: String = row.get("kind")?;
    let kind = NumberKind::ALL
        .into_iter()
        .find(|k| k.code() == code)
        .ok_or(rusqlite::Error::InvalidQuery)?;
    Ok(NumberRange {
        id: row.get("id")?,
        kind,
        year: row.get("year")?,
        first: row.get("first")?,
        last: row.get("last")?,
        user: row.get("user")?,
        mode: row.get("mode")?,
        marked: row.get("marked")?,
    })
}

impl Ledger {
    pub fn number_ranges(&self) -> Result<Vec<NumberRange>> {
        let mut statement = self.conn.prepare(&format!(
            "{RANGES} ORDER BY r.year DESC, r.kind, r.user, r.first"
        ))?;
        let rows = statement.query_map([], from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_number_range(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        range: &NumberRange,
    ) -> Result<NumberRange> {
        let mut saved = NumberRange {
            first: range.first.trim().to_uppercase(),
            last: range.last.trim().to_uppercase(),
            user: range.user.trim().to_uppercase(),
            ..range.clone()
        };
        if !(1900..=9999).contains(&saved.year) {
            return Err(Error::OutOfRange("An"));
        }
        // The reference program writes "Toti" for a range of every user.
        if matches!(saved.user.as_str(), "TOTI" | "TOȚI") {
            saved.user.clear();
        }
        saved.mode = saved.mode.trim().to_owned();
        if saved.mode.chars().count() > 40 {
            return Err(Error::OutOfRange("Mod numerotare"));
        }
        if saved.user.chars().count() > 32 {
            return Err(Error::OutOfRange("Utilizator"));
        }
        let first = split(&saved.first).filter(|f| f.0.len() <= 10);
        let first = first.ok_or_else(|| Error::InvalidNumber(saved.first.clone()))?;
        let last = split(&saved.last).ok_or_else(|| Error::InvalidNumber(saved.last.clone()))?;
        if first.0 != last.0 || first.1 > last.1 {
            return Err(Error::Invalid(
                "Ultimul număr are aceeași serie și nu este mai mic decât primul".to_owned(),
            ));
        }
        if saved.kind.numeric() && (!first.0.is_empty() || last.1 > u64::from(u32::MAX)) {
            return Err(Error::Invalid(
                "Acest document are numai numere, fără serie".to_owned(),
            ));
        }
        let tx = self.write()?;
        let twin = tx
            .prepare(
                "SELECT 1 FROM number_range
                 WHERE kind = ?1 AND year = ?2 AND user = ?3 AND id IS NOT ?4",
            )?
            .exists(params![saved.kind.code(), saved.year, saved.user, id])?;
        if twin {
            return Err(Error::Refused(
                "Există deja o plajă pentru acest document, an și utilizator",
            ));
        }
        tx.execute(
            "INSERT INTO number_range (id, kind, year, first, last, user, mode)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (id) DO UPDATE SET (kind, year, first, last, user, mode)
             = (?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id,
                saved.kind.code(),
                saved.year,
                saved.first,
                saved.last,
                saved.user,
                saved.mode
            ],
        )?;
        saved.id = id.unwrap_or_else(|| tx.last_insert_rowid());
        // A first range ticks its document; the user can take the tick away.
        tx.execute(
            "INSERT OR IGNORE INTO number_kind VALUES (?1, 1)",
            [saved.kind.code()],
        )?;
        let detail = format!(
            "{} {} {}-{} {}",
            saved.kind.code(),
            saved.year,
            saved.first,
            saved.last,
            saved.user
        );
        log(&tx, actor, "plajă de numere", &detail)?;
        tx.commit()?;
        Ok(saved)
    }

    /// The kinds of documents that are ticked "Ok": all of them until one is unticked.
    pub fn marked_number_kinds(&self) -> Result<Vec<NumberKind>> {
        let mut statement = self
            .conn
            .prepare("SELECT kind FROM number_kind WHERE NOT marked")?;
        let unticked: Vec<String> = statement
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(NumberKind::ALL
            .into_iter()
            .filter(|k| unticked.iter().all(|c| c != k.code()))
            .collect())
    }

    pub fn mark_number_kinds(
        &mut self,
        actor: &Actor,
        kinds: &[NumberKind],
        marked: bool,
    ) -> Result<()> {
        let tx = self.write()?;
        for kind in kinds.iter().take(NumberKind::ALL.len()) {
            tx.execute(
                "INSERT INTO number_kind VALUES (?1, ?2)
                 ON CONFLICT (kind) DO UPDATE SET marked = ?2",
                params![kind.code(), marked],
            )?;
        }
        log(&tx, actor, "numere și serii", "decizie")?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_number_range(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        delete_record(
            &tx,
            actor,
            "DELETE FROM number_range WHERE id = ?1",
            id,
            "ștergere plajă de numere",
            id.to_string(),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The next free number of the user's range, or of the common one. `None` without a
    /// range, so that the document is numbered as usual.
    pub(crate) fn range_number(
        &self,
        actor: &Actor,
        kind: NumberKind,
        year: i32,
    ) -> Result<Option<String>> {
        let mut statement = self.conn.prepare_cached(&format!(
            "{RANGES} WHERE r.kind = ?1 AND r.year = ?2 AND r.user IN (?3, '')
             ORDER BY r.user = '' LIMIT 1"
        ))?;
        let mut rows = statement.query_map(
            params![kind.code(), year, actor.name.to_uppercase()],
            from_row,
        )?;
        let Some(range) = rows.next().transpose()? else {
            return Ok(None);
        };
        let damaged = || Error::InvalidNumber(range.first.clone());
        let (series, first, width) = split(&range.first).ok_or_else(damaged)?;
        let (_, last, _) = split(&range.last).ok_or_else(damaged)?;
        // The numbers of the range already used, in the order of entry.
        let mut inside = Vec::new();
        if let Some(sql) = kind.used() {
            let mut used = self.conn.prepare(sql)?;
            for number in used.query_map([format!("{year:04}")], |r| r.get::<_, String>(0))? {
                let number = number?;
                let found =
                    split(&number).filter(|(s, n, _)| *s == series && (first..=last).contains(n));
                inside.extend(found.map(|(_, number, _)| number));
            }
        }
        let after = if range.mode == LAST_ENTERED {
            inside.last()
        } else {
            inside.iter().max()
        };
        let mut next = after.map_or(first, |number| number + 1);
        // A number is never given twice.
        let taken: HashSet<u64> = inside.iter().copied().collect();
        while taken.contains(&next) {
            next += 1;
        }
        if next > last {
            return Err(Error::Invalid(format!(
                "Plaja de numere {} - {} este epuizată. Completați Numere și serii",
                range.first, range.last
            )));
        }
        Ok(Some(format!("{series}{next:0width$}")))
    }

    /// The number of a cash document that has none, from the range of its sort.
    pub(crate) fn cash_number(
        &self,
        actor: &Actor,
        account: &Symbol,
        date: NaiveDate,
        money_in: bool,
        customer: bool,
        typed: &str,
    ) -> Result<String> {
        let typed = typed.trim();
        if !typed.is_empty() || self.auto_accounts()?.register_of(account) != "cash" {
            return Ok(typed.to_owned());
        }
        let kind = match (money_in, customer) {
            (false, _) => NumberKind::PaymentOrder,
            (true, true) => NumberKind::Receipt,
            (true, false) => NumberKind::CollectionOrder,
        };
        if let Some(number) = self.range_number(actor, kind, date.year())? {
            return Ok(number);
        }
        // Without a range a receipt still has a number, as in the reference program: the one after the highest
        // of the cash collected in the year.
        if kind != NumberKind::Receipt {
            return Ok(String::new());
        }
        let highest: i64 = self.conn.query_row(
            "SELECT coalesce(max(CAST(document AS INTEGER)), 0) FROM entry
             WHERE kind IN ('Casa', 'Casa - valută') AND debit = ?1 AND substr(date, 1, 4) = ?2
                 AND document <> '' AND document NOT GLOB '*[^0-9]*'",
            params![account, format!("{:04}", date.year())],
            |r| r.get(0),
        )?;
        Ok(highest.saturating_add(1).to_string())
    }

    /// Makes a range for each document type that has numbered documents in the year and no
    /// common range. It starts at the lowest number used and leaves room after it.
    pub fn generate_number_ranges(&mut self, actor: &Actor, year: i32) -> Result<usize> {
        let existing = self.number_ranges()?;
        let mut made = 0;
        for kind in NumberKind::ALL {
            let listed = existing
                .iter()
                .any(|r| r.kind == kind && r.year == year && r.user.is_empty());
            let Some(sql) = kind.made().filter(|_| !listed) else {
                continue;
            };
            let numbers: Vec<String> = {
                let mut statement = self.conn.prepare(sql)?;
                let rows = statement.query_map([format!("{year:04}")], |r| r.get(0))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            let lowest = numbers
                .iter()
                .filter_map(|n| split(n))
                .min_by_key(|(series, number, _)| (series.to_string(), *number));
            let Some((series, number, width)) = lowest else {
                continue;
            };
            let width = width.max(if series.is_empty() { 1 } else { 5 });
            let top = 10_u64.pow(u32::try_from(width.clamp(6, 9)).unwrap_or(6)) - 1;
            let range = NumberRange {
                id: 0,
                kind,
                year,
                first: format!("{series}{number:0width$}"),
                last: format!("{series}{top}"),
                user: String::new(),
                mode: kind.usual_mode().to_owned(),
                marked: true,
            };
            self.save_number_range(actor, None, &range)?;
            self.mark_number_kinds(actor, &[kind], true)?;
            made += 1;
        }
        Ok(made)
    }
}

#[cfg(test)]
mod tests {
    use super::split;

    #[test]
    fn series_and_number() {
        assert_eq!(split("AA00001"), Some(("AA", 1, 5)));
        assert_eq!(split("12"), Some(("", 12, 2)));
        for text in ["", "AA", "1A", "A-1-", "1234567890123456789"] {
            assert_eq!(split(text), None, "{text}");
        }
    }
}
