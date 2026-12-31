//! The seven checks of "Verificare date". They report what does not fit and repair nothing:
//! entries against documents, entries against the stock movements that the documents make,
//! the chart of accounts, the assets and the identifiers.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;

use crate::account::Symbol;
use crate::catalog::WarehouseKind;
use crate::closing::Step;
use crate::document::{Direction, Line, line_costs};
use crate::ledger::Ledger;
use crate::money::Money;
use crate::period::Month;
use crate::stock::{Catalog, Source};
use crate::{Error, Result};

/// The longest list that a check gives back.
const MOST: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DataCheck {
    Purchases,
    Sales,
    Entries,
    Chart,
    Assets,
    Stock,
    Identifiers,
}

impl Ledger {
    /// The problems of one check, empty when all is well.
    pub fn data_check(&self, which: DataCheck) -> Result<Vec<String>> {
        let mut found = match which {
            DataCheck::Purchases => self.check_documents(Direction::In)?,
            DataCheck::Sales => self.check_documents(Direction::Out)?,
            DataCheck::Entries => self.check_entries()?,
            DataCheck::Chart => self.check_chart()?,
            DataCheck::Assets => self.check_assets()?,
            DataCheck::Stock => self.check_stock()?,
            DataCheck::Identifiers => self.check_identifiers()?,
        };
        if found.len() > MOST {
            let more = found.len() - MOST;
            found.truncate(MOST);
            found.push(format!("... și încă {more}"));
        }
        Ok(found)
    }

    fn listed(&self, sql: &str, what: &str, found: &mut Vec<String>) -> Result<()> {
        let mut statement = self.conn.prepare(sql)?;
        for row in statement.query_map([], |r| r.get::<_, String>(0))? {
            found.push(format!("{what}: {}", row?));
        }
        Ok(())
    }

    fn start_day(&self) -> Result<NaiveDate> {
        Ok(self.start_month()?.map_or(NaiveDate::MIN, Month::first_day))
    }

    /// Validated invoices: entries, movements, and the value that the entries put into each
    /// stock account against the value of the movements.
    fn check_documents(&self, direction: Direction) -> Result<Vec<String>> {
        let mut found = Vec::new();
        let start = self.start_day()?;
        let ids: Vec<i64> = {
            let mut statement = self.conn.prepare(
                "SELECT id FROM document WHERE account IS NOT NULL AND direction = ?1
                     AND date >= ?2 ORDER BY date, id",
            )?;
            let rows = statement.query_map(params![direction.code(), start], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let catalog = self.catalog()?;
        let mut seen = BTreeSet::new();
        for id in ids {
            let document = self.document(id)?;
            let lines = self.lines(id)?;
            let name = format!(
                "{} din {} ({})",
                document.header.number,
                document.header.date.format("%d.%m.%Y"),
                document.partner_name
            );
            let entries = self.document_entries(id)?;
            // A self-invoice with no VAT books nothing.
            let books = lines.iter().any(|l| !l.total.is_zero()) && !self.is_self_invoice(id)?;
            if books && entries.is_empty() {
                found.push(format!("Document validat fără articole contabile: {name}"));
                continue;
            }
            // As in the reference program: what a purchase puts on a stock account without pieces for it.
            // A warehouse by value holds no pieces, and a note has moved its own.
            let mut pieceless: BTreeMap<&Symbol, Money> = BTreeMap::new();
            for line in &lines {
                let stocked = line.item.is_some_and(|item| catalog.stocked(item))
                    || line.item_type.as_deref().is_some_and(|kind| {
                        self.item_types()
                            .is_ok_and(|t| t.iter().any(|t| t.code == kind && !t.unstocked))
                    });
                let unplaced = stocked && (line.warehouse.is_none() || line.item.is_none());
                if unplaced {
                    found.push(format!(
                        "Linie fără mișcare de stoc (lipsește gestiunea sau articolul): {name}, {}",
                        line.name
                    ));
                }
                let by_value = line.warehouse.is_some_and(|id| {
                    let kind = catalog.warehouses.get(&id).map(|w| w.kind);
                    kind == Some(WarehouseKind::GlobalValue)
                });
                let moves = line
                    .warehouse
                    .zip(line.item)
                    .is_some_and(|(warehouse, item)| catalog.tracks(warehouse, item));
                if direction == Direction::In
                    && line.account.as_str().starts_with('3')
                    && !(unplaced || moves || by_value || line.note_line.is_some())
                {
                    *pieceless.entry(&line.account).or_default() += line.value;
                }
            }
            for (account, value) in pieceless.into_iter().filter(|(_, v)| !v.is_zero()) {
                found.push(format!(
                    "Fără stoc: {name}, contul {account}: {value} lei în contabilitate"
                ));
            }
            if direction == Direction::In && !self.is_self_invoice(id)? {
                self.compare_purchase(
                    &catalog, id, &name, &lines, &entries, &mut seen, &mut found,
                )?;
            }
        }
        if direction == Direction::Out {
            // The cost of what sales took, in the months whose stock step is booked.
            found.extend(self.compare_stock_step(Some(Source::Sale))?);
        }
        Ok(found)
    }

    /// The debit that the entries of a purchase put on the stock accounts of its lines,
    /// without the markup and VAT of a sale price, against what the stock receives.
    #[allow(clippy::too_many_arguments)]
    fn compare_purchase(
        &self,
        catalog: &Catalog,
        id: i64,
        name: &str,
        lines: &[Line],
        entries: &[crate::ledger::Entry],
        seen: &mut BTreeSet<i64>,
        found: &mut Vec<String>,
    ) -> Result<()> {
        // Lines that came from a delivery note moved their pieces with the note.
        if lines.iter().any(|l| l.note_line.is_some()) || !seen.insert(id) {
            return Ok(());
        }
        let costs = line_costs(lines)?;
        let extras = self.landed_extras(id, lines)?;
        let mut moved: BTreeMap<Symbol, Money> = BTreeMap::new();
        let mut retail: BTreeSet<Symbol> = BTreeSet::new();
        for ((line, cost), extra) in lines.iter().zip(costs).zip(extras) {
            let (Some(warehouse), Some(item)) = (line.warehouse, line.item) else {
                continue;
            };
            if !catalog.tracks(warehouse, item) {
                continue;
            }
            let accounts = catalog.accounts(warehouse, item)?;
            *moved.entry(accounts.stock).or_default() += cost + extra;
            retail.insert(accounts.markup);
            retail.insert(accounts.vat);
        }
        for (account, value) in moved {
            let booked: Money = entries
                .iter()
                .map(|e| {
                    if e.debit == account && !retail.contains(&e.credit) {
                        e.amount
                    } else if e.credit == account && !retail.contains(&e.debit) {
                        -e.amount
                    } else {
                        Money::ZERO
                    }
                })
                .sum();
            if booked != value {
                found.push(format!(
                    "Contabilitatea nu corespunde stocului: {name}, contul {account}: {booked} \
                     lei în articole, {value} lei în mișcările de stoc"
                ));
            }
        }
        Ok(())
    }

    /// The entries of the booked stock steps against what the stock computes today, date by
    /// date, document by document and pair of accounts.
    fn compare_stock_step(&self, only: Option<Source>) -> Result<Vec<String>> {
        let months: Vec<Month> = {
            let mut statement = self
                .conn
                .prepare("SELECT month FROM closing_step WHERE step = ?1 ORDER BY month")?;
            let rows = statement.query_map([Step::Stock.code()], |r| r.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
                .iter()
                .map(|m| m.parse())
                .collect::<Result<_>>()?
        };
        if months.is_empty() {
            return Ok(Vec::new());
        }
        let options = self.options()?;
        let book = match self.stock_book(None) {
            Ok(book) => book,
            Err(error @ (Error::Database(_) | Error::Io(_))) => return Err(error),
            Err(error) => return Ok(vec![format!("Mișcări de stoc: {error}")]),
        };
        type Key = (NaiveDate, String, String, String);
        let mut computed: BTreeMap<Key, Money> = BTreeMap::new();
        let mut sales: BTreeSet<(NaiveDate, String)> = BTreeSet::new();
        for posting in &book.postings {
            if !months.contains(&Month::of(posting.date))
                || posting.optional && !options.transfer_entries
            {
                continue;
            }
            if only == Some(posting.from.0) {
                sales.insert((posting.date, posting.document.clone()));
            }
            let key = (
                posting.date,
                posting.document.clone(),
                posting.debit.to_string(),
                posting.credit.to_string(),
            );
            *computed.entry(key).or_default() += posting.amount;
        }
        let mut booked: BTreeMap<Key, Money> = BTreeMap::new();
        {
            let mut statement = self.conn.prepare(
                "SELECT e.date, e.document, e.debit, e.credit, e.amount FROM closing_entry c
                 JOIN closing_step s ON s.id = c.step JOIN entry e ON e.id = c.entry
                 WHERE s.step = ?1",
            )?;
            let mut rows = statement.query([Step::Stock.code()])?;
            while let Some(row) = rows.next()? {
                let key: Key = (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
                *booked.entry(key).or_default() += row.get::<_, Money>(4)?;
            }
        }
        let mut found = Vec::new();
        let keys: BTreeSet<&Key> = computed.keys().chain(booked.keys()).collect();
        for key in keys {
            let (date, document, debit, credit) = key;
            if only.is_some() && !sales.contains(&(*date, document.clone())) {
                continue;
            }
            let have = booked.get(key).copied().unwrap_or_default();
            let want = computed.get(key).copied().unwrap_or_default();
            if have != want {
                found.push(format!(
                    "Descărcarea din stoc diferă: document {document} din {}, {debit}={credit}: \
                     {have} lei în contabilitate, {want} lei în stoc",
                    date.format("%d.%m.%Y")
                ));
            }
        }
        Ok(found)
    }

    /// The balance of each stock account against the value of the stock in it, at the end of
    /// the last month whose stock step is booked.
    fn compare_stock_balances(&self) -> Result<Vec<String>> {
        let last: Option<String> = self
            .conn
            .query_row(
                "SELECT max(month) FROM closing_step WHERE step = ?1",
                [Step::Stock.code()],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let Some(last) = last else {
            return Ok(Vec::new());
        };
        let end = last.parse::<Month>()?.last_day();
        let catalog = self.catalog()?;
        let book = match self.stock_book_until(None, Some(end)) {
            Ok(book) => book,
            Err(error @ (Error::Database(_) | Error::Io(_))) => return Err(error),
            Err(error) => return Ok(vec![format!("Mișcări de stoc: {error}")]),
        };
        let mut stock: BTreeMap<Symbol, Money> = BTreeMap::new();
        for (&(warehouse, item), pile) in &book.piles {
            if !catalog.tracks(warehouse, item) || warehouse == crate::stock::IN_USE {
                continue;
            }
            let account = catalog.accounts(warehouse, item)?.stock;
            *stock.entry(account).or_default() += pile.value().total();
        }
        let sums = self.sums(Month::of(end).first_day(), end)?;
        let mut found = Vec::new();
        for (account, value) in stock {
            let balance = sums
                .get(&account)
                .map_or(Money::ZERO, |s| (s.prior + s.current).net());
            if balance != value {
                found.push(format!(
                    "Contul {account} la {}: sold contabil {balance} lei, valoarea stocului \
                     {value} lei",
                    end.format("%d.%m.%Y")
                ));
            }
        }
        Ok(found)
    }

    fn check_stock(&self) -> Result<Vec<String>> {
        let mut found = Vec::new();
        self.listed(
            "SELECT kind || ' ' || number || ' din ' || date FROM stock_doc d
             WHERE validated = 1 AND kind <> 'price' AND NOT EXISTS
                 (SELECT 1 FROM stock_line WHERE doc = d.id)
                 AND NOT (kind IN ('production', 'disassembly') AND item IS NOT NULL)",
            "Document de stoc validat fără linii",
            &mut found,
        )?;
        self.listed(
            "SELECT i.code || ' ' || i.name FROM item i WHERE NOT EXISTS
                 (SELECT 1 FROM item_type t WHERE t.code = i.item_type)",
            "Articol cu tip inexistent",
            &mut found,
        )?;
        match self.current_stock() {
            Ok(levels) => {
                for level in levels.iter().filter(|l| l.quantity.is_negative()).take(100) {
                    let (item, warehouse): (String, String) = self.conn.query_row(
                        "SELECT i.code || ' ' || i.name, w.name FROM item i, warehouse w
                         WHERE i.id = ?1 AND w.id = ?2",
                        [level.item, level.warehouse],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )?;
                    found.push(format!(
                        "Stoc negativ: {item} în {warehouse}: {}",
                        level.quantity
                    ));
                }
            }
            Err(error @ (Error::Database(_) | Error::Io(_))) => return Err(error),
            Err(error) => found.push(format!("Mișcări de stoc: {error}")),
        }
        found.extend(self.compare_stock_step(None)?);
        found.extend(self.compare_stock_balances()?);
        Ok(found)
    }

    fn check_entries(&self) -> Result<Vec<String>> {
        let mut found = Vec::new();
        let start = self
            .start_month()?
            .map_or_else(String::new, |m| format!("{m}-01"));
        let mut statement = self.conn.prepare(
            "SELECT '#' || id || ' din ' || date FROM entry
             WHERE debit = credit OR date < ?1 ORDER BY date, id",
        )?;
        for row in statement.query_map([&start], |r| r.get::<_, String>(0))? {
            found.push(format!(
                "Articol cu același cont sau dinaintea lunii de începere: {}",
                row?
            ));
        }
        self.listed(
            "SELECT 'articolul compus ' || compound FROM entry WHERE compound IS NOT NULL
             GROUP BY compound HAVING count(DISTINCT date) > 1 OR count(DISTINCT header_side) > 1
                 OR count(DISTINCT CASE header_side WHEN 'D' THEN debit ELSE credit END) > 1",
            "Articol compus cu date sau cont diferit",
            &mut found,
        )?;
        // The program's own analytics (4428.TI, 461.SGR) have letters: the synthetic account
        // is still posted on beside them.
        self.listed(
            "SELECT '#' || e.id || ' din ' || e.date || ' pe ' || a.symbol FROM entry e
             JOIN account a ON a.symbol IN (e.debit, e.credit)
             WHERE EXISTS (SELECT 1 FROM account b WHERE b.symbol GLOB a.symbol || '.[0-9]*')
             ORDER BY e.date, e.id",
            "Sumă pe un cont sintetic care are analitice",
            &mut found,
        )?;
        self.listed(
            "SELECT s.month || ' ' || s.step FROM closing_step s
             WHERE EXISTS (SELECT 1 FROM closing_entry c LEFT JOIN entry e ON e.id = c.entry
                 WHERE c.step = s.id AND e.id IS NULL)",
            "Închidere cu articole lipsă",
            &mut found,
        )?;
        Ok(found)
    }

    fn check_chart(&self) -> Result<Vec<String>> {
        let mut found = Vec::new();
        self.listed(
            "SELECT a.symbol FROM account a WHERE instr(a.symbol, '.') > 0 AND NOT EXISTS (
                 SELECT 1 FROM account p WHERE a.symbol GLOB p.symbol || '.*')",
            "Analitic fără cont sintetic",
            &mut found,
        )?;
        self.listed(
            "SELECT a.symbol FROM account a WHERE length(a.symbol) = 4 AND instr(a.symbol, '.') = 0
                 AND NOT EXISTS (SELECT 1 FROM account p WHERE p.symbol = substr(a.symbol, 1, 3))",
            "Cont de gradul II fără contul de gradul I",
            &mut found,
        )?;
        self.listed(
            "SELECT a.symbol || ' (' || a.function || '), sinteticul ' || p.symbol || ' ('
                 || p.function || ')' FROM account a JOIN account p
             ON p.symbol = substr(a.symbol, 1, instr(a.symbol, '.') - 1)
             WHERE instr(a.symbol, '.') > 0 AND a.function <> p.function AND p.function <> 'B'",
            "Analitic cu altă funcțiune decât sinteticul",
            &mut found,
        )?;
        self.listed(
            "SELECT symbol || ' închide pe ' || closing_account FROM account
             WHERE closing_account IS NOT NULL AND closing_account NOT LIKE '121%'",
            "Cont de închidere care nu este al lui 121",
            &mut found,
        )?;
        Ok(found)
    }

    fn check_assets(&self) -> Result<Vec<String>> {
        let mut found = self.asset_balance_faults()?;
        self.listed(
            "SELECT number || ' ' || name FROM asset a WHERE NOT EXISTS
                 (SELECT 1 FROM asset_class c WHERE c.code = a.class)",
            "Imobilizare cu clasă inexistentă",
            &mut found,
        )?;
        self.listed(
            "SELECT a.number || ' ' || a.name || ', luna ' || d.month FROM asset_depreciation d
             JOIN asset a ON a.id = d.asset LEFT JOIN entry e ON e.id = d.entry
             WHERE e.id IS NULL OR substr(e.date, 1, 7) <> d.month",
            "Amortizare fără articol în luna ei",
            &mut found,
        )?;
        Ok(found)
    }

    fn check_identifiers(&self) -> Result<Vec<String>> {
        let mut found = Vec::new();
        for table in self.counters_behind()? {
            found.push(format!(
                "Numărătoarea identificatorilor din {table} a rămas în urmă"
            ));
        }
        for (fault, _) in self.identifier_faults()? {
            found.push(fault);
        }
        self.listed(
            "SELECT \"table\" || ', rândul ' || coalesce(rowid, '?') FROM pragma_foreign_key_check",
            "Legătură spre o înregistrare care lipsește",
            &mut found,
        )?;
        Ok(found)
    }
}
