//! Purchase and sales documents: header, lines, validation, devalidation and reversal.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{Datelike, NaiveDate};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{OptionalExtension, Row, Transaction, named_params, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::catalog::{WarehouseKind, check_sale_price, check_vat};
use crate::closing::Step;
use crate::decimal::{Percent, Price, Quantity};
use crate::guard::PRICE;
use crate::ledger::{Actor, Entry, Header, Ledger, NewEntry, Side, VatMode, insert_entry, log};
use crate::lots::Lines;
use crate::money::{MAX_AMOUNT, Money};
use crate::numbering::NumberKind;
use crate::options::{CompanyOptions, VatAccounts, gross_total};
use crate::partner::PartnerKind;
use crate::period::Month;
use crate::stock::{Book, IN_USE, Source, unit_price};
use crate::{Error, Result};

/// Larger amounts are typing mistakes, and sums of many lines must stay inside 64 bits.
const LIMIT: Money = MAX_AMOUNT;
/// A thousand million pieces, in thousandths.
const QUANTITY_LIMIT: u64 = 1_000_000_000_000;

/// A unit of measure to choose from, with its name when it is one of the list.
#[derive(Debug, Clone, Serialize)]
pub struct Unit {
    pub unit: String,
    pub name: &'static str,
}

const DOCUMENTS: &str = "SELECT d.*, p.code AS partner_code, p.name AS partner_name,
    (SELECT coalesce(sum(value), 0) FROM document_line WHERE document = d.id) AS value,
    (SELECT coalesce(sum(vat), 0) FROM document_line WHERE document = d.id) AS vat,
    (SELECT coalesce(sum(total), 0) FROM document_line WHERE document = d.id) AS total,
    (SELECT coalesce(sum(amount), 0) FROM payment WHERE document = d.id) AS paid
    FROM document d JOIN partner p ON p.id = d.partner";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    /// Purchases.
    In,
    /// Sales.
    Out,
}

impl Direction {
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Direction::In => "in",
            Direction::Out => "out",
        }
    }

    /// The document types. The empty one is an invoice.
    pub const fn types(self) -> &'static [&'static str] {
        match self {
            Direction::In => &[
                "", "B", "A", "C", "T", "e", "U", "H", "n", "O", "Z", "R", "M", "L", "P", "I",
            ],
            Direction::Out => &[
                "", "B", "A", "C", "f", "T", "e", "S", "D", "d", "U", "H", "n", "M", "L",
            ],
        }
    }

    /// The types that only documents in foreign currency have.
    pub const fn currency_types(self) -> &'static [&'static str] {
        match self {
            Direction::In => &["N", "E"],
            Direction::Out => &["N", "E", "D", "W", "X", "Y", "s"],
        }
    }

    pub const fn partner_kind(self) -> PartnerKind {
        match self {
            Direction::In => PartnerKind::Supplier,
            Direction::Out => PartnerKind::Customer,
        }
    }
}

impl FromSql for Direction {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "in" => Ok(Direction::In),
            "out" => Ok(Direction::Out),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}

/// The variants are in the order of the entries and of the journal rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub enum Deductibility {
    #[serde(rename = "I")]
    NonDeductible,
    #[serde(rename = "N50")]
    Half,
    #[default]
    #[serde(rename = "")]
    Full,
}

impl Deductibility {
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Deductibility::NonDeductible => "I",
            Deductibility::Half => "N50",
            Deductibility::Full => "",
        }
    }

    /// The part of the VAT that cannot be deducted.
    pub(crate) fn kept_out(self, vat: Money) -> Result<Money> {
        match self {
            Deductibility::NonDeductible => Ok(vat),
            Deductibility::Half => vat.scaled(1, 2),
            Deductibility::Full => Ok(Money::ZERO),
        }
    }
}

impl FromSql for Deductibility {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "I" => Ok(Deductibility::NonDeductible),
            "N50" => Ok(Deductibility::Half),
            "" => Ok(Deductibility::Full),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentHeader {
    pub direction: Direction,
    #[serde(rename = "type", default)]
    pub kind: String,
    /// The supplier's number, required. A sale takes the next number when empty.
    #[serde(default)]
    pub number: String,
    pub partner: i64,
    #[serde(default)]
    pub cash_vat: bool,
    pub date: NaiveDate,
    /// The date plus the partner's days when empty.
    #[serde(default)]
    pub due: Option<NaiveDate>,
    #[serde(default)]
    pub spv_id: String,
    #[serde(default)]
    pub document_date: Option<NaiveDate>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub agent: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Document {
    pub id: i64,
    #[serde(flatten)]
    pub header: DocumentHeader,
    /// The number of the receiving note, only for purchases.
    pub internal: Option<i64>,
    pub partner_code: String,
    pub partner_name: String,
    pub validated: bool,
    /// The partner account of the entries, set by validation.
    pub account: Option<Symbol>,
    pub value: Money,
    pub vat: Money,
    pub total: Money,
    pub unpaid: Money,
    #[serde(skip)]
    pub(crate) owed: Money,
}

impl Document {
    /// The VAT becomes due when the money moves. Money on a class 5 account moved already.
    pub(crate) fn cash_vat(&self) -> bool {
        self.header.cash_vat
            && self.header.kind != "A"
            && self
                .account
                .as_ref()
                .is_some_and(|a| !a.as_str().starts_with('5'))
    }
}

#[derive(Debug, Clone, Default)]
pub struct DocumentFilter {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub partner: Option<i64>,
    pub validated: Option<bool>,
}

/// A line as typed. The empty fields are filled by the program.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NewLine {
    /// Empty for `Nedefinit`, which has a free name and account and no item.
    pub item_type: Option<String>,
    pub warehouse: Option<i64>,
    pub item: Option<i64>,
    pub name: String,
    pub unit: String,
    pub rate: Option<Percent>,
    pub quantity: Quantity,
    pub price: Price,
    pub value: Option<Money>,
    pub vat: Option<Money>,
    pub total: Option<Money>,
    pub deductibility: Deductibility,
    pub account: Option<Symbol>,
    pub notes: String,
    /// Sale price of one piece with VAT, for a warehouse kept at sale price. The price
    /// of the item when empty.
    pub sale_price: Option<Price>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    pub id: i64,
    pub item_type: Option<String>,
    pub warehouse: Option<i64>,
    pub item: Option<i64>,
    pub code: String,
    pub name: String,
    pub unit: String,
    pub rate: Percent,
    pub quantity: Quantity,
    pub price: Price,
    pub value: Money,
    pub vat: Money,
    pub total: Money,
    pub deductibility: Deductibility,
    pub account: Symbol,
    pub notes: String,
    pub sale_price: Option<Price>,
    /// Set by validation in a warehouse kept at sale price: the sale value with VAT.
    pub retail: Option<Money>,
    pub retail_vat: Option<Money>,
    /// The delivery note line that an invoice line was taken from.
    pub note_line: Option<i64>,
}

/// What a validation says without being stopped by it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ValidationReport {
    pub warnings: Vec<String>,
}

/// Value, VAT and total of a line. A typed total gives value and VAT backwards, and a
/// typed VAT changes the total. A sale under reverse charge has no VAT.
pub fn line_amounts(
    quantity: Quantity,
    price: Price,
    rate: Percent,
    typed: [Option<Money>; 3],
    taxed: bool,
) -> Result<(Money, Money, Money)> {
    check_vat(rate)?;
    if typed.iter().flatten().any(|amount| amount.abs() > LIMIT) {
        return Err(Error::TooLarge);
    }
    let [value, vat, total] = typed;
    let computed = |value: Option<Money>| value.map_or_else(|| quantity.times(price), Ok);
    let (value, vat) = match total {
        _ if !taxed => (computed(total.or(value))?, Money::ZERO),
        Some(total) => {
            let vat = match (value, vat) {
                (_, Some(vat)) => vat,
                (Some(value), None) => total - value,
                (None, None) => total - total.scaled(10_000, 10_000 + rate.units())?,
            };
            if value.is_some_and(|value| value + vat != total) {
                return Err(Error::LineAmounts);
            }
            (total - vat, vat)
        }
        None => {
            let value = computed(value)?;
            let vat = vat.map_or_else(|| value.scaled(rate.units(), 10_000), Ok)?;
            (value, vat)
        }
    };
    if value.abs() > LIMIT || vat.abs() > LIMIT {
        return Err(Error::TooLarge);
    }
    Ok((value, vat, value + vat))
}

/// Limits what one line can add to a stock or to a sum.
pub(crate) fn check_size(quantity: Quantity, value: Money) -> Result<()> {
    if quantity.units().unsigned_abs() > QUANTITY_LIMIT || value.abs() > LIMIT {
        return Err(Error::TooLarge);
    }
    Ok(())
}

const INVOICES: i64 = 0;
const NOTES: i64 = 1;
const RECEIPTS: i64 = 2;

/// Invoices, delivery notes and receipts are numbered apart.
fn number_series(kind: &str) -> i64 {
    match kind {
        "A" => NOTES,
        "B" | "C" => RECEIPTS,
        _ => INVOICES,
    }
}

/// The types of sales without VAT start at 0%, whatever the article has.
fn zero_rated(direction: Direction, kind: &str) -> bool {
    direction == Direction::Out && matches!(kind, "T" | "S" | "D" | "d" | "n")
}

/// A sale under reverse charge, and anything outside the scope of VAT, which no journal and
/// no return shows.
fn without_vat(direction: Direction, kind: &str) -> bool {
    kind == "n" || direction == Direction::Out && kind == "T"
}

/// The lines of one VAT rate and deductibility.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VatGroup {
    pub deductibility: Deductibility,
    pub rate: Percent,
    pub value: Money,
    pub vat: Money,
    pub total: Money,
    pub nondeductible: Money,
}

/// The accounts of discount lines: `767` and `609` on purchases, `667` and `709` on sales.
pub(crate) fn is_discount(direction: Direction, account: &Symbol) -> bool {
    let accounts = match direction {
        Direction::In => ["767", "609"],
        Direction::Out => ["667", "709"],
    };
    accounts.iter().any(|a| account.belongs_to(a))
}

/// Sums by key, in the order in which the keys first appear.
fn grouped<K: PartialEq>(pairs: impl IntoIterator<Item = (K, Money)>) -> Vec<(K, Money)> {
    let mut groups: Vec<(K, Money)> = Vec::new();
    for (key, amount) in pairs {
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, sum)) => *sum += amount,
            None => groups.push((key, amount)),
        }
    }
    groups
}

fn by_deductibility(lines: &[Line]) -> Vec<&Line> {
    let mut sorted: Vec<&Line> = lines.iter().collect();
    sorted.sort_by_key(|l| l.deductibility);
    sorted
}

/// The VAT that becomes an expense, rounded once for each account and rate.
fn expense_vat(lines: &[Line]) -> Result<Vec<(Deductibility, Percent, &Symbol, Money)>> {
    let kept = by_deductibility(lines)
        .into_iter()
        .filter(|l| l.deductibility != Deductibility::Full);
    grouped(kept.map(|l| ((l.deductibility, l.rate, &l.account), l.vat)))
        .into_iter()
        .map(|((d, rate, account), vat)| Ok((d, rate, account, d.kept_out(vat)?)))
        .collect()
}

/// What each line adds to its account: the value and its share of the VAT that cannot be
/// deducted. The last line of a group takes what rounding leaves.
pub(crate) fn line_costs(lines: &[Line]) -> Result<Vec<Money>> {
    let mut costs: Vec<Money> = lines.iter().map(|l| l.value).collect();
    for (deductibility, rate, account, mut left) in expense_vat(lines)? {
        let mut members: Vec<usize> = (0..lines.len())
            .filter(|&i| {
                let l = &lines[i];
                (l.deductibility, l.rate, &l.account) == (deductibility, rate, account)
            })
            .collect();
        let last = members.pop();
        for at in members {
            let share = deductibility.kept_out(lines[at].vat)?;
            costs[at] += share;
            left -= share;
        }
        if let Some(at) = last {
            costs[at] += left;
        }
    }
    Ok(costs)
}

pub(crate) fn vat_groups(lines: &[Line]) -> Result<Vec<VatGroup>> {
    let expense = expense_vat(lines)?;
    let mut groups: Vec<VatGroup> = Vec::new();
    for line in by_deductibility(lines) {
        let key = (line.deductibility, line.rate);
        match groups.iter_mut().find(|g| (g.deductibility, g.rate) == key) {
            Some(group) => {
                group.value += line.value;
                group.vat += line.vat;
                group.total += line.total;
            }
            None => groups.push(VatGroup {
                deductibility: line.deductibility,
                rate: line.rate,
                value: line.value,
                vat: line.vat,
                total: line.total,
                nondeductible: expense
                    .iter()
                    .filter(|(d, rate, _, _)| (*d, *rate) == key)
                    .map(|(_, _, _, vat)| *vat)
                    .sum(),
            }),
        }
    }
    Ok(groups)
}

fn rate_text(rate: Percent) -> String {
    let text = rate.to_string();
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The entries of a validated document against the partner account.
pub(crate) fn entries(
    document: &Document,
    account: &Symbol,
    lines: &[Line],
    options: &CompanyOptions,
    vat: &VatAccounts,
    // The buyer owes the VAT, see `Ledger::reverse_charged`.
    reverse: bool,
) -> Result<Vec<NewEntry>> {
    let header = &document.header;
    let name = &document.partner_name;
    let purchase = header.direction == Direction::In;
    let cash = header.cash_vat && !account.as_str().starts_with('5');
    let vat_account: Symbol = match (header.kind.as_str(), purchase) {
        ("A", _) => "4428".parse()?,
        // The VAT of the One Stop Shop is owed by its own return, not by return 300.
        ("X", false) => "446.X".parse()?,
        (_, true) if cash => vat.deferred_paid.clone(),
        (_, false) if cash => vat.deferred_collected.clone(),
        (_, true) => vat.deductible.clone(),
        (_, false) => vat.collected.clone(),
    };
    let collected = &vat.collected;

    let mut entries = Vec::new();
    let mut add = |debit: &Symbol, credit: &Symbol, amount: Money, explanation: String| {
        if !amount.is_zero() {
            entries.push(NewEntry {
                date: header.date,
                document: header.number.clone(),
                debit: debit.clone(),
                credit: credit.clone(),
                amount,
                explanation,
                kind: if purchase { "Intrări" } else { "Ieșiri" }.to_owned(),
            });
        }
    };
    let what = if purchase { "Intrare" } else { "Ieșire" };
    let (with_partner, with_items) = if purchase {
        (options.partner_in_explanation, options.item_in_explanation)
    } else {
        (
            options.partner_in_explanation_out,
            options.item_in_explanation_out,
        )
    };
    let named = |text: String| {
        if with_partner {
            format!("{text} {name}")
        } else {
            text
        }
    };
    let sorted = by_deductibility(lines);
    // A negative discount line is booked with swapped sides and a positive amount, and its
    // VAT stays on its own row.
    let discount = |l: &Line| l.value.is_negative() && is_discount(header.direction, &l.account);
    let bases = grouped(
        sorted
            .iter()
            .map(|l| ((l.deductibility, &l.account, discount(l)), l.value)),
    );
    for ((deductibility, own, swapped), amount) in bases {
        let mut explanation = named(if swapped { "Discount" } else { what }.to_owned());
        if with_items {
            let items: Vec<&str> = sorted
                .iter()
                .filter(|l| {
                    (l.deductibility, &l.account, discount(l)) == (deductibility, own, swapped)
                })
                .map(|l| l.name.as_str())
                .collect();
            explanation = format!("{explanation}: {}", items.join(", "));
        }
        let amount = if swapped { -amount } else { amount };
        if purchase != swapped {
            add(own, account, amount, explanation);
        } else {
            add(account, own, amount, explanation);
        }
    }
    let vats = grouped(
        sorted
            .iter()
            .map(|l| ((l.deductibility, l.rate, discount(l)), l.vat)),
    );
    for ((_, rate, _), amount) in vats {
        let explanation = named(format!("TVA {}", rate_text(rate)));
        match purchase {
            true if reverse => add(&vat_account, collected, amount, explanation),
            true => add(&vat_account, account, amount, explanation),
            false => add(account, &vat_account, amount, explanation),
        }
    }
    for (deductibility, _, own, amount) in expense_vat(lines)? {
        let half = if deductibility == Deductibility::Half {
            " 50%"
        } else {
            ""
        };
        let explanation = named(format!("TVA nedeductibil{half}"));
        add(own, &vat_account, amount, explanation);
    }
    Ok(entries)
}

pub(crate) struct Party {
    pub code: String,
    pub name: String,
    pub account: Symbol,
    pub due_days: u32,
}

impl Ledger {
    pub fn documents(
        &self,
        direction: Direction,
        filter: &DocumentFilter,
    ) -> Result<Vec<Document>> {
        let mut statement = self.conn.prepare(&format!(
            "{DOCUMENTS} WHERE d.direction = ?1 AND (?2 IS NULL OR d.date >= ?2)
                 AND (?3 IS NULL OR d.date <= ?3) AND (?4 IS NULL OR d.partner = ?4)
                 AND (?5 IS NULL OR (d.account IS NOT NULL) = ?5)
             ORDER BY d.date, d.id"
        ))?;
        let rows = statement.query_map(
            params![
                direction.code(),
                filter.from,
                filter.to,
                filter.partner,
                filter.validated
            ],
            document_from_row,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The validated documents of a period, and the earlier ones whose VAT waits for the money.
    pub(crate) fn documents_with_vat(
        &self,
        direction: Direction,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<Document>> {
        let mut statement = self.conn.prepare(&format!(
            "{DOCUMENTS} WHERE d.direction = ?1 AND d.account IS NOT NULL AND d.date <= ?3
                 AND (d.date >= ?2 OR d.cash_vat <> 0)
             ORDER BY d.date, d.id"
        ))?;
        let rows = statement.query_map(params![direction.code(), from, to], document_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn document(&self, id: i64) -> Result<Document> {
        self.conn
            .query_row(
                &format!("{DOCUMENTS} WHERE d.id = ?1"),
                [id],
                document_from_row,
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Documentul"))
    }

    pub fn lines(&self, document: i64) -> Result<Vec<Line>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT l.*, coalesce(i.code, '') AS code, n.note_line FROM document_line l
             LEFT JOIN item i ON i.id = l.item LEFT JOIN note_link n ON n.line = l.id
             WHERE l.document = ?1 ORDER BY l.id",
        )?;
        let rows = statement.query_map([document], line_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The lines of all validated documents that name a warehouse, read at once.
    pub(crate) fn lines_of_goods(&self) -> Result<HashMap<i64, Vec<Line>>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT l.*, coalesce(i.code, '') AS code, n.note_line FROM document_line l
             JOIN document d ON d.id = l.document
             LEFT JOIN item i ON i.id = l.item LEFT JOIN note_link n ON n.line = l.id
             WHERE d.account IS NOT NULL AND EXISTS (
                 SELECT 1 FROM document_line w WHERE w.document = d.id AND w.warehouse IS NOT NULL)
             ORDER BY l.id",
        )?;
        let mut found: HashMap<i64, Vec<Line>> = HashMap::new();
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            found
                .entry(row.get("document")?)
                .or_default()
                .push(line_from_row(row)?);
        }
        Ok(found)
    }

    /// A line without an article that carries the name of one with stock moves no stock and
    /// books no cost. Asked about when a user validates, not in imports.
    pub fn confirm_free_lines(&self, actor: &Actor, ids: &[i64]) -> Result<()> {
        let stocked: HashSet<String> = self
            .item_types()?
            .into_iter()
            .filter(|t| {
                !t.unstocked
                    && t.account
                        .as_ref()
                        .is_some_and(|a| a.as_str().starts_with('3'))
            })
            .map(|t| t.code)
            .collect();
        let names: HashSet<String> = self
            .items()?
            .into_iter()
            .filter(|i| !i.blocked && stocked.contains(&i.item_type))
            .map(|i| i.name.trim().to_lowercase())
            .collect();
        for &id in ids {
            let free: Vec<String> = self
                .lines(id)?
                .into_iter()
                .filter(|l| l.item.is_none() && names.contains(&l.name.trim().to_lowercase()))
                .map(|l| format!("„{}”", l.name))
                .collect();
            if free.is_empty() {
                continue;
            }
            let number = self.document(id)?.header.number;
            actor.confirm(format!(
                "{number}: {} are numele unui articol cu stoc, dar linia este scrisă liber. Stocul \
                 nu se mișcă și costul nu se înregistrează. Validați așa?",
                free.join(", ")
            ))?;
        }
        Ok(())
    }

    /// Adds a header when `id` is empty, or else changes that one.
    pub fn save_document(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        header: &DocumentHeader,
    ) -> Result<Document> {
        let tx = self.write()?;
        if let Some(id) = id {
            self.require_lei(id)?;
        }
        let id = self.put_document(&tx, actor, id, header, false)?;
        tx.commit()?;
        self.document(id)
    }

    /// A purchase whose VAT the buyer owes: the types T and E, and an invoice that the buyer
    /// issued in the name of a supplier from another Member State (Fiscal Code art. 308).
    pub(crate) fn reverse_charged(&self, header: &DocumentHeader) -> Result<bool> {
        Ok(header.direction == Direction::In
            && match header.kind.as_str() {
                "T" | "E" => true,
                "L" => self.zone_of_partner(header.partner)? == crate::fx::Zone::Eu,
                _ => false,
            })
    }

    pub(crate) fn put_document(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        id: Option<i64>,
        header: &DocumentHeader,
        in_currency: bool,
    ) -> Result<i64> {
        let direction = header.direction;
        if !direction.types().contains(&header.kind.as_str())
            && !(in_currency && direction.currency_types().contains(&header.kind.as_str()))
        {
            return Err(Error::OutOfRange("Tip"));
        }
        if header.cash_vat && (header.kind == "T" || self.reverse_charged(header)?) {
            return Err(Error::Refused(
                "TVA la încasare nu se aplică la taxarea inversă",
            ));
        }
        let old = id.map(|id| self.document(id)).transpose()?;
        if let Some(old) = &old {
            if old.header.direction != direction {
                return Err(Error::UnknownRecord("Documentul"));
            }
            if old.validated && direction == Direction::Out {
                return self.change_due(tx, actor, old, header);
            }
            self.open_document(actor, old)?;
            self.require_same_at_anaf(old.id, &old.header, header)?;
            self.check_note_header(old, header.partner, &header.kind)?;
            if old.header.partner != header.partner && self.has_payments(old.id)? {
                return Err(Error::HasPayments(old.header.number.clone()));
            }
            if old.header.partner != header.partner && direction == Direction::Out {
                // A deposit has the price of the program for every customer.
                let lines = self.lines_without_deposits(old.id)?;
                let priced = lines.iter().map(|l| (l.item, l.price));
                self.require_prices_of(header.partner, header.date, priced)?;
            }
        }
        self.check_document_date(actor, direction, header.date)?;
        let party = self.party(direction, header.partner)?;
        if old
            .as_ref()
            .is_none_or(|o| o.header.partner != header.partner)
        {
            self.usable_partner(Some(actor), header.partner)?;
        }
        if let Some(agent) = header.agent {
            let sql = "SELECT code, name FROM agent WHERE id = ?1";
            self.find(sql, [agent], "Agentul")?;
        }

        // A due date that stayed while the partner changed is computed again, because the term
        // is the partner's. The due date of a sale stays when only its date changes.
        let stale = |due: NaiveDate| {
            old.as_ref().is_some_and(|o| {
                (direction == Direction::In && o.header.date != header.date
                    || o.header.partner != header.partner)
                    && o.header.due == Some(due)
            })
        };
        let due = match header.due.filter(|due| !stale(*due)) {
            Some(due) => due,
            // As the reference program, a purchase recorded late is due from the date of its document.
            None => {
                let since = header.document_date.filter(|_| direction == Direction::In);
                self.due_date(since.unwrap_or(header.date), party.due_days)?
            }
        };
        let mut number = header.number.trim().to_owned();
        if number.is_empty() {
            number = match (&old, direction) {
                (None, Direction::Out) => {
                    let proposed =
                        self.sale_number(actor, &header.kind, header.date, in_currency)?;
                    if proposed.is_empty() {
                        return Err(Error::MissingField("Nr. doc."));
                    }
                    proposed
                }
                _ => return Err(Error::MissingField("Nr. doc.")),
            };
        }
        if direction == Direction::Out && old.as_ref().is_none_or(|o| o.header.number != number) {
            // The receipts of one Z report share its number, one for each way of paying.
            let other_payer = header.kind == "B";
            let twin: Option<NaiveDate> = tx
                .query_row(
                    "SELECT date FROM document WHERE direction = 'out' AND number = ?1
                     AND id IS NOT ?2
                     AND CASE type WHEN 'A' THEN 1 WHEN 'B' THEN 2 WHEN 'C' THEN 2 ELSE 0 END = ?3
                     AND NOT (?4 AND type = 'B' AND partner <> ?5)
                     ORDER BY date DESC LIMIT 1",
                    params![
                        number,
                        id,
                        number_series(&header.kind),
                        other_payer,
                        header.partner
                    ],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(date) = twin {
                actor.confirm(format!(
                    "Numărul {number} este folosit de o ieșire din {}. Salvați datele?",
                    date.format("%d.%m.%Y")
                ))?;
            }
        }
        let same = |o: &Document| {
            (&o.header.number, o.header.partner, o.header.date)
                == (&number, header.partner, header.date)
        };
        if direction == Direction::In && !old.as_ref().is_some_and(same) {
            let twin = tx
                .prepare(
                    "SELECT 1 FROM document WHERE direction = 'in' AND number = ?1
                     AND partner = ?2 AND date = ?3 AND id IS NOT ?4",
                )?
                .exists(params![number, header.partner, header.date, id])?;
            if twin {
                actor.confirm(format!(
                    "Există o intrare cu același număr la data {}. Continuăm?",
                    header.date.format("%d.%m.%Y")
                ))?;
            }
        }
        let internal: Option<i64> = match (&old, direction) {
            (Some(old), _) => old.internal,
            (None, Direction::In) => Some(
                match self.range_number(
                    actor,
                    if in_currency {
                        NumberKind::PurchaseCurrency
                    } else {
                        NumberKind::Purchase
                    },
                    header.date.year(),
                )? {
                    Some(number) => number.parse().map_err(|_| Error::InvalidNumber(number))?,
                    // Purchases in currency have their own run of receiving notes.
                    None => tx.query_row(
                        "SELECT coalesce(max(internal), 0) + 1 FROM document
                         WHERE (id IN (SELECT document FROM document_fx)) = ?1",
                        [in_currency],
                        |r| r.get(0),
                    )?,
                },
            ),
            (None, Direction::Out) => None,
        };
        tx.execute(
            "INSERT INTO document (id, direction, type, internal, number, partner, cash_vat,
                 date, due, spv_id, document_date, notes, agent)
             VALUES (:id, :direction, :type, :internal, :number, :partner, :cash_vat,
                 :date, :due, :spv_id, :document_date, :notes, :agent)
             ON CONFLICT (id) DO UPDATE SET (type, number, partner, cash_vat, date, due, spv_id,
                 document_date, notes, agent)
             = (:type, :number, :partner, :cash_vat, :date, :due, :spv_id,
                 :document_date, :notes, :agent)",
            named_params! {
                ":id": id,
                ":direction": direction.code(),
                ":type": header.kind,
                ":internal": internal,
                ":number": number,
                ":partner": header.partner,
                ":cash_vat": header.cash_vat,
                ":date": header.date,
                ":due": due,
                ":spv_id": header.spv_id.trim(),
                ":document_date": header.document_date,
                ":notes": header.notes,
                ":agent": header.agent,
            },
        )?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        let untaxed = |kind: &str| without_vat(direction, kind);
        if old.is_some_and(|o| untaxed(&o.header.kind) != untaxed(&header.kind)) {
            for line in self.lines(id)? {
                let typed = [Some(line.value), None, None];
                let taxed = !untaxed(&header.kind);
                let (_, vat, total) =
                    line_amounts(line.quantity, line.price, line.rate, typed, taxed)?;
                tx.execute(
                    "UPDATE document_line SET vat = ?2, total = ?3 WHERE id = ?1",
                    params![line.id, vat, total],
                )?;
            }
        }
        let action = if internal.is_some() {
            "salvare intrare"
        } else {
            "salvare ieșire"
        };
        log(tx, actor, action, &format!("{number} {}", party.name))?;
        Ok(id)
    }

    /// The due date is all that can change on a validated sale.
    fn change_due(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        old: &Document,
        header: &DocumentHeader,
    ) -> Result<i64> {
        let same = DocumentHeader {
            due: header.due,
            ..old.header.clone()
        };
        let number = &old.header.number;
        let Some(due) = header.due.filter(|_| *header == same) else {
            return Err(Error::Validated(number.clone()));
        };
        self.check_document_date(actor, old.header.direction, old.header.date)?;
        tx.execute(
            "UPDATE document SET due = ?2 WHERE id = ?1",
            params![old.id, due],
        )?;
        log(tx, actor, "modificare scadență", &format!("{number} {due}"))?;
        Ok(old.id)
    }

    pub fn delete_document(&mut self, actor: &Actor, id: i64) -> Result<()> {
        self.confirm_index_lost(actor, id)?;
        self.drop_document(actor, id)
    }

    /// The deletion for an import that is taken back: its file still has the index of SPV.
    pub(crate) fn drop_document(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let document = self.document(id)?;
        self.open_document(actor, &document)?;
        if self.has_payments(id)? {
            return Err(Error::HasPayments(document.header.number));
        }
        self.require_cost_unlinked(id)?;
        self.require_not_at_anaf(actor, id, &document.header.number)?;
        self.delete_all_associated(&tx, actor, id)?;
        // The orders that this invoice closed are open again.
        let closed_by = "SELECT o.trade_order FROM order_link k
             JOIN order_line o ON o.id = k.order_line
             JOIN document_line l ON l.id = k.line WHERE l.document = ?1";
        for (table, column) in [("trade_order", "id"), ("order_line", "trade_order")] {
            tx.execute(
                &format!(
                    "UPDATE {table} SET closed = NULL
                     WHERE closed = ?2 AND {column} IN ({closed_by})"
                ),
                params![id, document.header.date],
            )?;
        }
        tx.execute("DELETE FROM document WHERE id = ?1", [id])?;
        let detail = format!("{} {}", document.header.number, document.partner_name);
        log(&tx, actor, "ștergere document", &detail)?;
        tx.commit()?;
        Ok(())
    }

    /// What the reference program asks about a sale line: income of a global-value warehouse at another
    /// rate than the warehouse sells at.
    pub fn confirm_line(&self, actor: &Actor, document: i64, new: &NewLine) -> Result<()> {
        let (Some(account), Some(rate)) = (&new.account, new.rate) else {
            return Ok(());
        };
        if self.document(document)?.header.direction != Direction::Out {
            return Ok(());
        }
        let other = self.warehouses()?.into_iter().find(|w| {
            w.kind == WarehouseKind::GlobalValue
                && w.analytic_707.as_ref() == Some(account)
                && w.vat.is_some_and(|vat| vat != rate)
        });
        match other.and_then(|w| w.vat.map(|vat| (w.name, vat))) {
            Some((name, vat)) => actor.confirm(format!(
                "Cota TVA diferă de cea a gestiunii {name}: {rate}% în loc de {vat}%. Continuați?"
            )),
            None => Ok(()),
        }
    }

    /// Adds a line when `id` is empty, or else changes that one.
    pub fn save_line(
        &mut self,
        actor: &Actor,
        document: i64,
        id: Option<i64>,
        new: &NewLine,
    ) -> Result<Line> {
        let tx = self.write()?;
        let line = self.put_document_line(&tx, actor, document, id, new)?;
        self.follow_packaging(&tx, actor, document, &line)?;
        tx.commit()?;
        Ok(line)
    }

    /// `save_line` inside a transaction of the caller, without the packaging line.
    pub(crate) fn put_document_line(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        document: i64,
        id: Option<i64>,
        new: &NewLine,
    ) -> Result<Line> {
        self.put_priced_line(tx, actor, document, id, new, Some(new))
    }

    /// `put_document_line` for a line whose price the program sets itself, with no `typed`.
    pub(crate) fn put_priced_line(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        document: i64,
        id: Option<i64>,
        new: &NewLine,
        typed: Option<&NewLine>,
    ) -> Result<Line> {
        let header = self.document(document)?;
        self.open_document(actor, &header)?;
        self.require_lei(document)?;
        if let Some(id) = id {
            self.require_line(document, id)?;
        }
        self.append_line(tx, actor, &header, id, new, typed)
    }

    /// The same for a caller that writes many lines and has checked the document once: the
    /// header of a document is costly to read when it has thousands of lines.
    pub(crate) fn append_line(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        header: &Document,
        id: Option<i64>,
        new: &NewLine,
        typed: Option<&NewLine>,
    ) -> Result<Line> {
        let document = header.id;
        let line = self.complete_line(header, new)?;
        if self.taken_over(header.header.date)? && line.account.as_str().starts_with('8') {
            return Err(Error::Refused(
                "O factură preluată în sold nu poate folosi un cont din clasa 8",
            ));
        }
        if let Some(id) = id {
            self.check_taken(id, &line)?;
            let same =
                "SELECT 1 FROM document_line WHERE id = ?1 AND item IS ?2 AND warehouse IS ?3";
            if !tx
                .prepare_cached(same)?
                .exists(params![id, line.item, line.warehouse])?
            {
                self.drop_choice(tx, Lines::Trade, id)?;
            }
        }
        let id = self.insert_line(tx, document, id, &line, typed)?;
        let detail = format!("{} {} {}", header.header.number, line.name, line.total);
        log(tx, actor, "salvare linie", &detail)?;
        Ok(Line { id, ..line })
    }

    /// Writes a completed line over `id`, or as a new one. `typed` is what a user or a file
    /// gave; it is empty for a line copied from a record that was checked when it was saved:
    /// an order, a contract, a receipt of the till.
    pub(crate) fn insert_line(
        &self,
        tx: &Transaction<'_>,
        document: i64,
        id: Option<i64>,
        line: &Line,
        typed: Option<&NewLine>,
    ) -> Result<i64> {
        if let Some(typed) = typed {
            self.require_kept_prices(document, id, typed, line)?;
        }
        tx.execute(
            "INSERT INTO document_line (id, document, item_type, warehouse, item, name, unit,
                 rate, quantity, price, value, vat, total, deductibility, account, notes,
                 sale_price)
             VALUES (:id, :document, :item_type, :warehouse, :item, :name, :unit,
                 :rate, :quantity, :price, :value, :vat, :total, :deductibility, :account, :notes,
                 :sale_price)
             ON CONFLICT (id) DO UPDATE SET (item_type, warehouse, item, name, unit, rate,
                 quantity, price, value, vat, total, deductibility, account, notes, sale_price)
             = (:item_type, :warehouse, :item, :name, :unit, :rate,
                 :quantity, :price, :value, :vat, :total, :deductibility, :account, :notes,
                 :sale_price)",
            named_params! {
                ":id": id,
                ":document": document,
                ":item_type": line.item_type,
                ":warehouse": line.warehouse,
                ":item": line.item,
                ":name": line.name,
                ":unit": line.unit,
                ":rate": line.rate,
                ":quantity": line.quantity,
                ":price": line.price,
                ":value": line.value,
                ":vat": line.vat,
                ":total": line.total,
                ":deductibility": line.deductibility.code(),
                ":account": line.account,
                ":notes": line.notes,
                ":sale_price": line.sale_price,
            },
        )?;
        let written = id.unwrap_or_else(|| tx.last_insert_rowid());
        if id.is_none() {
            self.follow_activity(tx, false, written, line.item, line.warehouse, document)?;
        }
        Ok(written)
    }

    /// What a user who may not change sale prices can write on a sale: an article at a
    /// proposed price, or at the price that this line already has for this article, and a
    /// free line that takes nothing off the invoice.
    fn require_kept_prices(
        &self,
        document: i64,
        id: Option<i64>,
        typed: &NewLine,
        line: &Line,
    ) -> Result<()> {
        if !self.restriction.borrow().no_price_change {
            return Ok(());
        }
        let header = self.document(document)?.header;
        if header.direction != Direction::Out {
            return Ok(());
        }
        let old = match id {
            Some(id) => self.lines(document)?.into_iter().find(|l| l.id == id),
            None => None,
        };
        let Some(item) = line.item else {
            let old = old.filter(|o| o.item.is_none());
            let takes =
                |new: Money, old: Option<Money>| new < old.unwrap_or_default().min(Money::ZERO);
            return if takes(line.value, old.as_ref().map(|o| o.value))
                || takes(line.vat, old.as_ref().map(|o| o.vat))
                || takes(line.total, old.as_ref().map(|o| o.total))
            {
                Err(Error::Forbidden(PRICE))
            } else {
                Ok(())
            };
        };
        if typed.value.is_some() || typed.vat.is_some() || typed.total.is_some() {
            return Err(Error::Forbidden(PRICE));
        }
        // A lower VAT rate takes as much off what the customer pays as a lower price.
        let proposed = match self.item(item)?.vat {
            _ if zero_rated(header.direction, &header.kind) => Percent::ZERO,
            Some(rate) => rate,
            None => self.default_vat()?,
        };
        let had = old.as_ref().filter(|o| o.item == Some(item));
        if line.rate != proposed && had.is_none_or(|o| o.rate != line.rate) {
            return Err(Error::Forbidden(PRICE));
        }
        let quantity = line.quantity.units();
        let kept = old.is_some_and(|o| {
            (o.item, o.price) == (Some(item), typed.price)
                && o.quantity.units().signum() == quantity.signum()
                && (quantity > 0 || quantity >= o.quantity.units())
        });
        if kept {
            return Ok(());
        }
        // Goods that come back go into a warehouse; without one a minus is a discount.
        if quantity < 0 && line.warehouse.is_none() {
            return Err(Error::Forbidden(PRICE));
        }
        self.require_proposed_price(item, header.partner, typed.price, header.date)
    }

    pub fn delete_line(&mut self, actor: &Actor, document: i64, id: i64) -> Result<()> {
        let tx = self.write()?;
        let header = self.document(document)?;
        self.open_document(actor, &header)?;
        self.require_line(document, id)?;
        self.drop_packaging(&tx, id)?;
        tx.execute("DELETE FROM document_line WHERE id = ?1", [id])?;
        self.spread_tariffs(&tx, document)?;
        log(&tx, actor, "ștergere linie", &header.header.number)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn require_line(&self, document: i64, id: i64) -> Result<()> {
        let sql = "SELECT 1 FROM document_line WHERE id = ?1 AND document = ?2";
        if self.conn.prepare(sql)?.exists([id, document])? {
            Ok(())
        } else {
            Err(Error::UnknownRecord("Linia"))
        }
    }

    pub(crate) fn complete_line(&self, document: &Document, new: &NewLine) -> Result<Line> {
        let direction = document.header.direction;
        if new.quantity == Quantity::ZERO {
            return Err(Error::ZeroQuantity);
        }
        if direction == Direction::Out && new.deductibility != Deductibility::Full {
            return Err(Error::OutOfRange("Nedeductibil"));
        }
        let item_type = new.item_type.clone().filter(|t| !t.is_empty());
        let (mut code, mut name, mut unit) = (String::new(), new.name.clone(), new.unit.clone());
        let proposed = zero_rated(direction, &document.header.kind).then_some(Percent::ZERO);
        let (mut rate, mut account) = (new.rate.or(proposed), new.account.clone());
        let (mut item, mut warehouse) = (None, None);
        let warehouses = self.warehouses()?;
        let found = new
            .warehouse
            .and_then(|id| warehouses.iter().find(|w| w.id == id));
        if new.sale_price.is_some_and(Price::is_negative) {
            return Err(Error::OutOfRange("Preț vânzare"));
        }
        if let Some(price) = new.sale_price {
            check_sale_price(price)?;
        }
        if let Some(wanted) = &item_type {
            let id = new.item.ok_or(Error::MissingField("Articol"))?;
            self.usable_item(id)?;
            let article = self.item(id)?;
            let kind = self
                .item_types()?
                .into_iter()
                .find(|t| t.code == *wanted)
                .ok_or(Error::UnknownRecord("Tipul de articol"))?;
            let allowed = match direction {
                Direction::In => kind.purchasable,
                Direction::Out => kind.sellable,
            };
            if !allowed || article.item_type != kind.code {
                return Err(Error::Refused(
                    "Articolul nu este de un tip permis în acest document",
                ));
            }
            (code, name, item) = (article.code, article.name, Some(id));
            if unit.trim().is_empty() {
                unit = article.unit;
            }
            rate = rate.or(article.vat);
            // A deposit bears no VAT, whatever the article or the line says.
            if kind.code == crate::sgr::PACKAGING_TYPE {
                rate = Some(Percent::ZERO);
            }
            // Under the intermittent inventory a purchase goes to expense at once.
            let expensed = direction == Direction::In
                && !kind.unstocked
                && kind.expense_account.is_some()
                && self.intermittent_on(document.header.date)?;
            if expensed && account == kind.account {
                account = None;
            }
            let usual = match direction {
                Direction::In if expensed => kind.expense_account,
                Direction::In => kind.account,
                Direction::Out => kind.income_account,
            };
            account = account.or_else(|| usual.clone());
            if new.warehouse.is_some() {
                let found = found.ok_or(Error::UnknownRecord("Gestiunea"))?;
                warehouse = Some(found.id);
                // The warehouse keeps its own analytic of the usual account.
                if account == usual {
                    account = account.map(|a| found.analytic(&a));
                }
            }
        } else if let Some(found) = found.filter(|w| w.kind == WarehouseKind::GlobalValue) {
            warehouse = Some(found.id);
            let synthetic = match direction {
                Direction::In => "371",
                Direction::Out => "707",
            };
            let usual: Symbol = synthetic.parse()?;
            account = match account {
                Some(account) if account != usual => Some(account),
                _ => Some(found.analytic(&usual)),
            };
        }
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err(Error::MissingField("Denumire articol/serviciu"));
        }
        let account = account.ok_or(Error::MissingField("Cont"))?;
        self.account(&account)?;
        let rate = rate.map_or_else(|| self.default_vat(), Ok)?;
        let taxed = !without_vat(direction, &document.header.kind);
        let mut typed = [new.value, new.vat, new.total];
        if taxed
            && direction == Direction::Out
            && typed == [None; 3]
            && self.options()?.prices_from_gross
        {
            typed[2] = Some(gross_total(new.quantity, new.price, rate)?);
        }
        let (value, vat, total) = line_amounts(new.quantity, new.price, rate, typed, taxed)?;
        check_size(new.quantity, value)?;
        // A typed value or total gives the unit price back.
        let typed_backwards = new.value.is_some() || new.total.is_some();
        let price = if typed_backwards && value != new.quantity.times(new.price)? {
            unit_price(value, new.quantity)
        } else {
            new.price
        };
        Ok(Line {
            id: 0,
            item_type,
            warehouse,
            item,
            code,
            name,
            unit: unit.trim().to_uppercase(),
            rate,
            quantity: new.quantity,
            price,
            value,
            vat,
            total,
            deductibility: new.deductibility,
            account,
            notes: new.notes.clone(),
            sale_price: new.sale_price,
            retail: None,
            retail_vat: None,
            note_line: None,
        })
    }

    /// Sets the sale value of the lines bought into warehouses kept at sale price, and
    /// gives the entries of their markup and VAT.
    fn book_retail(
        &self,
        tx: &Transaction<'_>,
        document: &Document,
        lines: &[Line],
        warnings: &mut Vec<String>,
    ) -> Result<Vec<NewEntry>> {
        let placed = lines.iter().any(|l| l.warehouse.is_some());
        if document.header.direction != Direction::In || !placed {
            return Ok(Vec::new());
        }
        let catalog = self.catalog()?;
        let number = &document.header.number;
        let mut pairs: Vec<((Symbol, Symbol, &str), Money)> = Vec::new();
        let reversed = self.reversed(document.id)?;
        let extras = self.landed_extras(document.id, lines)?;
        for ((line, cost), extra) in lines.iter().zip(line_costs(lines)?).zip(extras) {
            let cost = cost + extra;
            let Some(warehouse) = line.warehouse else {
                continue;
            };
            // Goods booked to expense, as under the intermittent inventory, have nothing on
            // top of their cost.
            if !catalog.at_sale_price(warehouse) || line.account.as_str().starts_with('6') {
                continue;
            }
            // The note set the sale value. A price difference only moves the markup.
            if line.note_line.is_some() {
                let shop = catalog.warehouse(warehouse)?;
                let (value, vat) = reversed.get(&line.id).copied().unwrap_or_default();
                let difference = cost - value - line.deductibility.kept_out(vat)?;
                let markup = shop.analytic(&"378".parse()?);
                pairs.push(((line.account.clone(), markup, "Adaos"), -difference));
                continue;
            }
            let shop = catalog.warehouse(warehouse)?;
            let article = line.item.map(|id| catalog.item(id)).transpose()?;
            let price = line.sale_price.filter(|p| *p != Price::ZERO).or(article
                .and_then(|a| a.price_with_vat)
                .filter(|p| *p != Price::ZERO));
            let Some(price) = price else {
                if shop.kind == WarehouseKind::GlobalValue {
                    warnings.push(format!(
                        "{number}: {}: fără preț de vânzare, adaosul nu se înregistrează",
                        line.name
                    ));
                    continue;
                }
                return Err(Error::Report(vec![format!(
                    "{}: completați prețul de vânzare",
                    line.name
                )]));
            };
            let rate = shop
                .vat
                .or(article.and_then(|a| a.vat))
                .unwrap_or(line.rate);
            let retail = line.quantity.times(price)?;
            let vat = retail.scaled(rate.units(), 10_000 + rate.units())?;
            tx.execute(
                "UPDATE document_line SET retail = ?2, retail_vat = ?3 WHERE id = ?1",
                params![line.id, retail, vat],
            )?;
            let markup = shop.analytic(&"378".parse()?);
            let deferred = shop.analytic(&"4428".parse()?);
            pairs.push(((line.account.clone(), deferred, "TVA neex."), vat));
            pairs.push(((line.account.clone(), markup, "Adaos"), retail - vat - cost));
        }
        Ok(grouped(pairs)
            .into_iter()
            .filter(|(_, amount)| !amount.is_zero())
            .map(|((debit, credit, what), amount)| NewEntry {
                date: document.header.date,
                document: number.clone(),
                debit,
                credit,
                amount,
                explanation: format!("{what} {}", document.partner_name),
                kind: "Intrări".to_owned(),
            })
            .collect())
    }

    /// Whether the document moves the stock of a quantity-value warehouse.
    pub(crate) fn moves_stock(&self, document: i64) -> Result<bool> {
        // A sale invoiced from delivery notes moved nothing: the notes did.
        let sql = "SELECT 1 FROM document_line l JOIN warehouse w ON w.id = l.warehouse
                   JOIN document d ON d.id = l.document
                   WHERE l.document = ?1 AND w.kind = 'quantity'
                       AND NOT (d.direction = 'out' AND l.id IN (SELECT line FROM note_link))";
        Ok(self.conn.prepare(sql)?.exists([document])?)
    }

    /// Refuses to change a document whose goods already have their cost in the books.
    fn require_unbooked_costs(&self, id: i64, date: NaiveDate) -> Result<()> {
        if self.taken_over(date)? {
            return Ok(());
        }
        if self.moves_stock(id)? {
            self.require_unbooked_stock(date)?;
        }
        let by_value = "SELECT 1 FROM document_line l JOIN warehouse w ON w.id = l.warehouse
                        WHERE l.document = ?1 AND w.kind = 'value'";
        // The coefficient of a discharge comes from everything booked until its month.
        let discharged = "SELECT 1 FROM closing_step WHERE step = ?1 AND month >= ?2";
        let month = Month::of(date).to_string();
        if self.conn.prepare(by_value)?.exists([id])?
            && self
                .conn
                .prepare(discharged)?
                .exists([Step::Discharge.code(), month.as_str()])?
        {
            return Err(Error::UndoFirst(Step::Discharge.label()));
        }
        Ok(())
    }

    /// The preset units and every unit already used.
    pub fn units(&self) -> Result<Vec<Unit>> {
        let mut statement = self
            .conn
            .prepare("SELECT upper(unit) FROM item UNION SELECT upper(unit) FROM document_line")?;
        let mut units: Vec<String> = statement
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let known = crate::efactura::units().filter(|(_, _, name)| !name.is_empty());
        let names: BTreeMap<&str, &str> = known.map(|(unit, _, name)| (unit, name)).collect();
        units.extend(names.keys().map(|&unit| unit.to_owned()));
        units.retain(|u| !u.is_empty());
        units.sort();
        units.dedup();
        let named = |unit: String| Unit {
            name: names.get(unit.as_str()).copied().unwrap_or_default(),
            unit,
        };
        Ok(units.into_iter().map(named).collect())
    }

    /// Makes the entries, locks the documents and sets what is unpaid. All or none: a
    /// refusal lists everything that stops any of them.
    pub fn validate_documents(&mut self, actor: &Actor, ids: &[i64]) -> Result<ValidationReport> {
        let tx = self.write()?;
        let report = self.validate_within(&tx, actor, ids)?;
        tx.commit()?;
        Ok(report)
    }

    /// `validate_documents` inside a transaction of the caller.
    pub(crate) fn validate_within(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        ids: &[i64],
    ) -> Result<ValidationReport> {
        let mut refusals = Vec::new();
        let mut warnings = Vec::new();
        let outside_vat = self.settings()?.vat == VatMode::None;
        for &id in ids {
            self.require_not_associated(id)?;
            let document = self.document(id)?;
            let number = document.header.number;
            if outside_vat && !document.vat.is_zero() {
                warnings.push(format!(
                    "{number}: societatea nu este plătitoare de TVA, dar documentul are TVA {}",
                    document.vat
                ));
            }
            match self.validate_document(tx, actor, id, &mut warnings) {
                Ok(()) => {}
                Err(error @ (Error::Database(_) | Error::Io(_) | Error::Confirm(_))) => {
                    return Err(error);
                }
                Err(Error::Report(lines)) => {
                    refusals.extend(lines.iter().map(|line| format!("{number}: {line}")));
                }
                Err(error) => refusals.push(format!("{number}: {error}")),
            }
        }
        if !refusals.is_empty() {
            return Err(Error::Report(refusals));
        }
        let mut moving = false;
        let mut produced = Vec::new();
        for &id in ids {
            moving |= self.moves_stock(id)?;
            produced.extend(self.sale_productions(id)?);
            self.warn_balance_limit(id, &mut warnings)?;
        }
        if moving || !produced.is_empty() {
            let book = self.stock_book(None)?;
            let own = |source, document| match source {
                Source::Sale | Source::Purchase => ids.contains(&document),
                Source::Stock(_) => produced.contains(&document),
            };
            self.require_choices(&book, own)?;
            let short = self.shortage_warnings(&book, own)?;
            if !short.is_empty() && self.options()?.forbid_negative_stock {
                if !self.covered_later(&book, own) {
                    return Err(Error::Report(short));
                }
                // The goods are there, but came in after the date of the document.
                actor.confirm(
                    "Se descarcă o intrare cu dată mai târzie decât documentul. Continuați?"
                        .to_owned(),
                )?;
            } else {
                warnings.extend(short);
            }
            warnings.extend(self.minimum_stock_warnings(&book, ids)?);
            self.keep_takes(tx, &book, ids)?;
        }
        Ok(ValidationReport { warnings })
    }

    pub(crate) fn validate_document(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        id: i64,
        warnings: &mut Vec<String>,
    ) -> Result<()> {
        let document = self.document(id)?;
        let header = &document.header;
        self.open_document(actor, &document)?;
        // An invoice of before the program only records what is unpaid.
        let taken_over = self.taken_over(header.date)?;
        self.require_unbooked_costs(id, header.date)?;
        let lines = self.lines(id)?;
        if lines.is_empty() {
            warnings.push(format!("{}: documentul nu are nicio linie", header.number));
        }
        if header.direction == Direction::In && !taken_over {
            self.take_sale_prices(tx, &header.number, &lines, warnings)?;
        }
        // Services and other unstocked types need no warehouse.
        let stocked: Vec<String> = self
            .item_types()?
            .into_iter()
            .filter(|t| !t.unstocked)
            .map(|t| t.code)
            .collect();
        let without_warehouse: Vec<String> = lines
            .iter()
            .filter(|l| l.warehouse.is_none())
            .filter(|l| l.item_type.as_ref().is_some_and(|t| stocked.contains(t)))
            .map(|l| format!("{}: alegeți gestiunea", l.name))
            .collect();
        if !taken_over && !without_warehouse.is_empty() {
            return Err(Error::Report(without_warehouse));
        }
        self.usable_partner(None, header.partner)?;
        let party = self.party(header.direction, header.partner)?;
        let account = if header.kind == "A" {
            let synthetic = match header.direction {
                Direction::In => "408",
                Direction::Out => "418",
            };
            let symbol: Symbol = format!("{synthetic}.{}", party.code).parse()?;
            self.ensure_account(tx, actor, &symbol, &party.name)?;
            symbol
        } else {
            party.account
        };
        let fx = self.document_fx(id)?;
        let reverse_charge = self.reverse_charged(header)?;
        let import = match &fx {
            Some(_) => self.is_import(&document)?,
            None => false,
        };
        // A sale to ourselves is not owed by anybody.
        let own = !taken_over && self.is_self_sale(&document)?;
        let mut owed = if header.kind == "A" || account.as_str().starts_with('5') || own {
            Money::ZERO
        } else if reverse_charge || import {
            document.value
        } else {
            document.total
        };
        let mut retail = Vec::new();
        let made = if taken_over {
            actor.confirm(format!(
                "{}: documentul este dinaintea lunii de începere. Nu se fac articole contabile și \
                 mișcări de stoc; sumele sunt în soldurile preluate. Continuați?",
                header.number
            ))?;
            Vec::new()
        } else {
            let options = self.options()?;
            if header.direction == Direction::Out && header.kind == "X" {
                self.ensure_account(tx, actor, &"446.X".parse()?, "TVA One Stop Shop")?;
            }
            self.check_cost_links(&document)?;
            let mut made = self.note_reversals(tx, &document, &lines)?;
            made.extend(match &fx {
                _ if own => self.self_invoice_entries(&document, &lines)?,
                Some(fx) => self.fx_entries(&document, &account, &lines, fx, import)?,
                None => entries(
                    &document,
                    &account,
                    &lines,
                    &options,
                    &self.vat_accounts()?,
                    reverse_charge,
                )?,
            });
            if own {
                tx.execute("INSERT INTO self_invoice VALUES (?1)", [id])?;
                warnings.push(format!(
                    "{}: este o autofactură. Se înregistrează numai TVA, {}=4427; nu are sumă de încasat",
                    header.number,
                    self.auto_accounts()?.taxes
                ));
            }
            retail = self.book_retail(tx, &document, &lines, warnings)?;
            made.extend(self.landed_reclass(&document, &lines)?);
            made.extend(self.excise_entry(&document)?);
            if header.direction == Direction::In && !owed.is_zero() {
                let (entries, less) =
                    self.withhold(tx, actor, &document, &account, fx.is_some(), warnings)?;
                made.extend(entries);
                owed -= less;
            }
            made
        };
        if !taken_over {
            self.require_storno_link(&document, &account)?;
        }
        let book = |entry: &NewEntry, header: Option<Header<'_>>| -> Result<i64> {
            self.check_pair(&entry.debit, &entry.credit)?;
            let entry = insert_entry(tx, entry, header)?;
            tx.execute("INSERT INTO document_entry VALUES (?1, ?2)", [id, entry])?;
            Ok(entry)
        };
        for entry in &made {
            book(entry, None)?;
        }
        // Markup and VAT not yet due of one stock account make one compound entry.
        let explanation = format!("Adaos+TVA neex. {}", document.partner_name);
        while let Some(first) = retail.first() {
            let account = first.debit.clone();
            let (group, rest): (Vec<_>, Vec<_>) =
                retail.into_iter().partition(|e| e.debit == account);
            retail = rest;
            let mut compound = None;
            for entry in &group {
                let header = (group.len() > 1).then_some(Header {
                    compound,
                    side: Side::Debit,
                    explanation: &explanation,
                });
                let made = book(entry, header)?;
                compound.get_or_insert(made);
            }
        }
        tx.execute(
            "UPDATE document SET account = ?2, owed = ?3 WHERE id = ?1",
            params![id, account, owed],
        )?;
        if fx.is_some() {
            self.book_document_fx(tx, &document, &account)?;
        }
        self.restore_payments(tx, actor, id)?;
        self.settle_links(tx, actor, id)?;
        if !taken_over {
            self.make_sale_productions(tx, actor, &document, &lines)?;
        }
        // The transport invoices typed inside a purchase are booked with it.
        if header.direction == Direction::In {
            self.validate_associated(tx, actor, &document, warnings)?;
        }
        let detail = format!("{} {}", header.number, document.partner_name);
        log(tx, actor, "validare document", &detail)
    }

    /// A sale price typed on a purchase line, as the reference program treats it. In a warehouse at cost the
    /// article takes it, and the program says so. A warehouse at sale price values its stock
    /// at the price of the article, which only a price change may move: another price is
    /// refused.
    fn take_sale_prices(
        &self,
        tx: &Transaction<'_>,
        number: &str,
        lines: &[Line],
        warnings: &mut Vec<String>,
    ) -> Result<()> {
        let typed = |l: &&Line| l.sale_price.is_some_and(|p| p != Price::ZERO);
        if !lines.iter().any(|l| typed(&l)) {
            return Ok(());
        }
        let catalog = self.catalog()?;
        for line in lines.iter().filter(typed) {
            let (Some(own), Some(item), Some(warehouse)) =
                (line.sale_price, line.item, line.warehouse)
            else {
                continue;
            };
            let listed = self.item(item)?.price_with_vat.unwrap_or_default();
            if own == listed {
                continue;
            }
            if !catalog.at_sale_price(warehouse) {
                self.set_sale_price(tx, item, own)?;
                warnings.push(format!(
                    "{number}: {}: prețul de vânzare din lista de articole a fost înlocuit, \
                     {listed} cu {own}",
                    line.name
                ));
            } else if listed != Price::ZERO {
                return Err(Error::Rule(format!(
                    "{}: prețul de vânzare {own} diferă de cel din Articole, {listed}. Gestiunea \
                     este la preț de vânzare: prețul se schimbă numai din „Schimbare preț de \
                     vânzare”",
                    line.name
                )));
            }
        }
        Ok(())
    }

    /// Deletes the entries. Recorded payments are a question, and they stay linked unless
    /// `delete_payments` is set.
    pub fn devalidate_document(
        &mut self,
        actor: &Actor,
        id: i64,
        delete_payments: bool,
    ) -> Result<()> {
        let tx = self.write()?;
        self.confirm_kept_by_anaf(actor, &[id])?;
        self.devalidate_one(&tx, actor, id, delete_payments)?;
        tx.commit()?;
        Ok(())
    }

    /// Devalidates every validated document of the list, or none of them.
    pub fn devalidate_documents(
        &mut self,
        actor: &Actor,
        ids: &[i64],
        delete_payments: bool,
    ) -> Result<()> {
        let tx = self.write()?;
        self.confirm_kept_by_anaf(actor, ids)?;
        // Invoices go before the delivery notes that they took lines from.
        let mut documents = ids
            .iter()
            .map(|&id| self.document(id))
            .collect::<Result<Vec<_>>>()?;
        documents.sort_by_key(|d| d.header.kind == "A");
        for document in documents.iter().filter(|d| d.validated) {
            self.devalidate_one(&tx, actor, document.id, delete_payments)?;
        }
        tx.commit()?;
        Ok(())
    }

    fn devalidate_one(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        id: i64,
        delete_payments: bool,
    ) -> Result<()> {
        let document = self.document(id)?;
        let number = &document.header.number;
        if !document.validated {
            return Err(Error::NotValidated(number.clone()));
        }
        self.check_document_date(actor, document.header.direction, document.header.date)?;
        self.require_unbooked_costs(id, document.header.date)?;
        self.require_note_unused(&document)?;
        self.require_not_revalued(id)?;
        self.require_cost_free(id)?;
        self.require_goods_open(id)?;
        self.confirm_edits_lost(
            actor,
            "SELECT entry FROM document_entry WHERE document = ?1",
            id,
            number,
        )?;
        let payments = self.payments(id)?;
        if !payments.is_empty() {
            let in_currency: HashMap<i64, String> = tx
                .prepare(
                    "SELECT p.id, f.amount, d.currency FROM payment p
                     JOIN payment_fx f ON f.payment = p.id
                     JOIN document_fx d ON d.document = p.document WHERE p.document = ?1",
                )?
                .query_map([id], |r| {
                    let (amount, currency): (Money, String) = (r.get(1)?, r.get(2)?);
                    Ok((r.get(0)?, format!("{amount} {currency}")))
                })?
                .collect::<rusqlite::Result<_>>()?;
            let list: Vec<String> = payments
                .iter()
                .map(|p| p.describe(in_currency.get(&p.id).map(String::as_str)))
                .collect();
            actor.confirm(format!(
                "Documentul {number} are plăți sau încasări:\n{}\nContinuați devalidarea?",
                list.join("\n")
            ))?;
        }
        for payment in &payments {
            // A settlement by a storno has no cash entry that could stay behind.
            if delete_payments || payment.other.is_some() {
                self.remove_payment(tx, actor, payment.id)?;
            } else {
                self.drop_payment_vat(tx, actor, payment.id)?;
            }
        }
        tx.execute("DELETE FROM self_invoice WHERE document = ?1", [id])?;
        tx.execute("DELETE FROM withheld_tax WHERE document = ?1", [id])?;
        self.remove_purchase_vouchers(tx, id)?;
        self.remove_sale_productions(tx, id)?;
        tx.execute(
            "DELETE FROM entry WHERE id IN (SELECT entry FROM document_entry WHERE document = ?1)",
            [id],
        )?;
        tx.execute(
            "UPDATE document SET account = NULL, owed = NULL WHERE id = ?1",
            [id],
        )?;
        tx.execute(
            "UPDATE document_line SET retail = NULL, retail_vat = NULL WHERE document = ?1",
            [id],
        )?;
        self.forget_takes(tx, id)?;
        tx.execute(
            "UPDATE note_link SET value = NULL, vat = NULL
             WHERE line IN (SELECT id FROM document_line WHERE document = ?1)",
            [id],
        )?;
        tx.execute(
            "UPDATE document_fx SET owed = NULL WHERE document = ?1",
            [id],
        )?;
        // The invoices typed inside it go back with it.
        for associated in self.validated_associated(id)? {
            self.devalidate_one(tx, actor, associated, false)?;
        }
        let detail = format!("{number} {}", document.partner_name);
        log(tx, actor, "devalidare document", &detail)
    }

    /// The journal note of a validated document.
    pub fn document_entries(&self, id: i64) -> Result<Vec<Entry>> {
        let mut statement = self.conn.prepare(
            "SELECT e.* FROM entry e JOIN document_entry d ON d.entry = e.id
             WHERE d.document = ?1 ORDER BY e.id",
        )?;
        let rows = statement.query_map([id], Entry::from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// An unvalidated copy with negative quantities, dated today.
    pub fn storno_document(
        &mut self,
        actor: &Actor,
        id: i64,
        today: NaiveDate,
    ) -> Result<Document> {
        let tx = self.write()?;
        let old = self.document(id)?;
        if !old.validated {
            return Err(Error::NotValidated(old.header.number));
        }
        // As the reference program: a storno is due at once; that of a purchase is `<number>S`, under the
        // same receiving number.
        let in_currency = self.currency_of(id)?.is_some();
        let header = DocumentHeader {
            number: match old.header.direction {
                Direction::In => format!("{}S", old.header.number),
                Direction::Out => self.copy_number(actor, &old.header.kind, today, in_currency)?,
            },
            date: today,
            due: Some(today),
            spv_id: String::new(),
            document_date: None,
            ..old.header
        };
        let new = self.put_document(&tx, actor, None, &header, in_currency)?;
        tx.execute(
            "UPDATE document SET internal = (SELECT internal FROM document WHERE id = ?1)
             WHERE id = ?2 AND direction = 'in'",
            [id, new],
        )?;
        tx.execute(
            "INSERT INTO document_line (document, item_type, warehouse, item, name, unit, rate,
                 quantity, price, value, vat, total, deductibility, account, notes, sale_price)
             SELECT ?2, item_type, warehouse, item, name, unit, rate, -quantity, price, -value,
                 -vat, -total, deductibility, account, notes, sale_price
             FROM document_line WHERE document = ?1 ORDER BY id",
            [id, new],
        )?;
        self.copy_document_fx(&tx, id, new, -1)?;
        self.copy_extras(&tx, id, new)?;
        self.copy_lots(&tx, id, new)?;
        tx.execute("INSERT INTO storno_link VALUES (?1, ?2, 0)", [new, id])?;
        tx.commit()?;
        self.document(new)
    }

    /// Refuses to change the entries that a document, a payment or a payroll made.
    pub(crate) fn require_free_entry(&self, id: i64) -> Result<()> {
        let number: Option<String> = self
            .conn
            .query_row(
                "SELECT number FROM document WHERE id IN (
                     SELECT document FROM document_entry WHERE entry = ?1
                     UNION ALL SELECT document FROM payment WHERE ?1 IN (entry, vat_entry)
                 ) LIMIT 1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(number) = number {
            return Err(Error::DocumentEntry(number));
        }
        let step: Option<String> = self
            .conn
            .query_row(
                "SELECT s.step FROM closing_step s JOIN closing_entry c ON c.step = s.id
                 JOIN entry e ON e.id = c.entry
                 WHERE e.id = ?1 OR e.compound = (SELECT compound FROM entry WHERE id = ?1)
                 LIMIT 1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(step) = step.and_then(|code| Step::from_code(&code)) {
            return Err(Error::ClosingEntry(step.label()));
        }
        if self.is_instrument_entry(id)? {
            return Err(Error::Refused(
                "Înregistrarea aparține unui cec sau bilet la ordin",
            ));
        }
        let taxed = "SELECT 1 FROM instrument_vat WHERE settlement = ?1";
        if self.conn.prepare(taxed)?.exists([id])? {
            return Err(Error::Refused(
                "Decontarea a făcut exigibil TVA la încasare. Ștergeți linia din jurnalul de bancă",
            ));
        }
        let owned = [
            ("asset_event_entry", "o operație cu imobilizări"),
            ("dividend_entry", "o repartizare de dividende"),
            ("income_entry", "un borderou de venituri"),
        ];
        for (table, owner) in owned {
            let sql = format!("SELECT 1 FROM {table} WHERE entry = ?1");
            if self.conn.prepare(&sql)?.exists([id])? {
                return Err(Error::Invalid(format!(
                    "Articolul contabil aparține de {owner}. Modificați operația"
                )));
            }
        }
        let own_step = "SELECT 1 FROM trade_step_entry WHERE entry = ?1";
        if self.conn.prepare(own_step)?.exists([id])? {
            return Err(Error::Refused(
                "Înregistrarea este generată de o operație de închidere. Devalidați operația",
            ));
        }
        self.require_no_payroll(id)
    }

    pub(crate) fn party(&self, direction: Direction, id: i64) -> Result<Party> {
        let what = match direction {
            Direction::In => "Furnizorul",
            Direction::Out => "Clientul",
        };
        self.conn
            .query_row(
                "SELECT code, name, account, due_days FROM partner WHERE id = ?1 AND kind = ?2",
                params![id, direction.partner_kind().code()],
                |r| {
                    Ok(Party {
                        code: r.get(0)?,
                        name: r.get(1)?,
                        account: r.get(2)?,
                        due_days: r.get(3)?,
                    })
                },
            )
            .optional()?
            .ok_or(Error::UnknownRecord(what))
    }

    /// An unvalidated document whose month is open.
    pub(crate) fn open_document(&self, actor: &Actor, document: &Document) -> Result<()> {
        if document.validated {
            return Err(Error::Validated(document.header.number.clone()));
        }
        self.check_document_date(actor, document.header.direction, document.header.date)
    }

    pub(crate) fn has_payments(&self, document: i64) -> Result<bool> {
        let sql = "SELECT 1 FROM payment WHERE ?1 IN (document, other)";
        Ok(self.conn.prepare(sql)?.exists([document])?)
    }

    /// Refuses, as "Validez" of the reference program does, sales that would put a customer over the limit of
    /// its balance. Imports and takeovers are only warned: their sales exist already.
    pub fn require_within_balance_limits(&self, ids: &[i64]) -> Result<()> {
        let mut added: BTreeMap<i64, (String, Money)> = BTreeMap::new();
        for &id in ids {
            let document = self.document(id)?;
            let header = &document.header;
            if header.direction == Direction::Out && header.kind != "A" && !document.validated {
                let sum = added.entry(header.partner).or_default();
                sum.0 = document.partner_name;
                sum.1 += document.total;
            }
        }
        let mut refusals = Vec::new();
        for (partner, (name, new)) in added {
            let limit: Money = self.conn.query_row(
                "SELECT balance_limit FROM partner WHERE id = ?1",
                [partner],
                |r| r.get(0),
            )?;
            // A sale that lowers the balance is never stopped.
            if limit.is_zero() || new <= Money::ZERO {
                continue;
            }
            let owed: Money = self
                .open_documents(Direction::Out, partner)?
                .iter()
                .map(|d| d.unpaid)
                .sum();
            let after = owed + new;
            if after > limit {
                refusals.push(format!(
                    "S-a depășit limita de sold {limit} a clientului {name}: soldul ar fi \
                     {owed} + {new} = {after}. Validarea nu s-a făcut."
                ));
            }
        }
        if refusals.is_empty() {
            Ok(())
        } else {
            Err(Error::Report(refusals))
        }
    }

    /// A customer over the limit of its balance is named, after the sale is counted.
    fn warn_balance_limit(&self, id: i64, warnings: &mut Vec<String>) -> Result<()> {
        let document = self.document(id)?;
        if document.header.direction != Direction::Out {
            return Ok(());
        }
        let partner = document.header.partner;
        let limit: Money = self.conn.query_row(
            "SELECT balance_limit FROM partner WHERE id = ?1",
            [partner],
            |r| r.get(0),
        )?;
        if limit.is_zero() {
            return Ok(());
        }
        let owed: Money = self
            .open_documents(Direction::Out, partner)?
            .iter()
            .map(|d| d.unpaid)
            .sum();
        if owed > limit {
            let warning = format!(
                "{}: soldul clientului {} este {owed} și depășește limita de {limit}",
                document.header.number, document.partner_name
            );
            if !warnings.contains(&warning) {
                warnings.push(warning);
            }
        }
        Ok(())
    }

    /// The items of these documents that are now at or under their minimum stock.
    fn minimum_stock_warnings(&self, book: &Book, ids: &[i64]) -> Result<Vec<String>> {
        let mut items: Vec<i64> = Vec::new();
        for &id in ids {
            if self.document(id)?.header.direction == Direction::Out {
                items.extend(self.lines(id)?.iter().filter_map(|l| l.item));
            }
        }
        items.sort_unstable();
        items.dedup();
        let mut warnings = Vec::new();
        for article in self.items()? {
            if article.min_stock == Quantity::ZERO || !items.contains(&article.id) {
                continue;
            }
            let held: i64 = book
                .movements
                .iter()
                .filter(|m| m.item == article.id && m.warehouse != IN_USE)
                .map(|m| m.quantity.units())
                .sum();
            if held <= article.min_stock.units() {
                warnings.push(format!(
                    "{}: stocul este {}, la sau sub stocul minim {}",
                    article.name,
                    Quantity::from_units(held),
                    article.min_stock
                ));
            }
        }
        Ok(warnings)
    }

    /// The number that a new sale of a type would get. Receipts (B, C) are numbered apart
    /// from the invoices, and take nothing from their range. Empty for a delivery note
    /// without a range of its own: the program proposes none.
    pub fn proposed_sale_number(
        &self,
        actor: &Actor,
        kind: &str,
        date: NaiveDate,
    ) -> Result<String> {
        self.sale_number(actor, kind, date, false)
    }

    /// An invoice in currency takes its number from its own range, when it has one.
    fn sale_number(
        &self,
        actor: &Actor,
        kind: &str,
        date: NaiveDate,
        in_currency: bool,
    ) -> Result<String> {
        let ranges: &[NumberKind] = match number_series(kind) {
            NOTES => &[NumberKind::Delivery],
            INVOICES if in_currency => &[NumberKind::SaleCurrency, NumberKind::Sale],
            INVOICES => &[NumberKind::Sale],
            _ => &[],
        };
        for &range in ranges {
            if let Some(number) = self.range_number(actor, range, date.year())? {
                return Ok(number);
            }
        }
        match number_series(kind) {
            NOTES => Ok(String::new()),
            series => self.next_in_series(series),
        }
    }

    /// The last document of a series gives the form of the number. What stands before its
    /// last digits is kept, and the highest number with that start goes up by one. A number
    /// without digits at its end gets 1 after it.
    fn next_in_series(&self, series: i64) -> Result<String> {
        let mut statement = self.conn.prepare_cached(
            "SELECT number FROM document WHERE direction = 'out'
                 AND CASE type WHEN 'A' THEN 1 WHEN 'B' THEN 2 WHEN 'C' THEN 2 ELSE 0 END = ?1
             ORDER BY id DESC",
        )?;
        let mut numbers = statement.query_map([series], |r| r.get::<_, String>(0))?;
        let Some(last) = numbers.next().transpose()? else {
            return Ok("1".to_owned());
        };
        let start = last.trim_end_matches(|c: char| c.is_ascii_digit());
        let width = last.len() - start.len();
        let numbered = |number: &str| -> Option<u64> {
            let digits = number.strip_prefix(start)?;
            let all = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
            (all && digits.len() <= 18)
                .then(|| digits.parse().ok())
                .flatten()
        };
        let mut highest = numbered(&last).unwrap_or(0);
        for number in numbers {
            highest = highest.max(numbered(&number?).unwrap_or(0));
        }
        Ok(format!("{start}{:0width$}", highest + 1))
    }

    /// The number of a storno or of a copy of a sale. A delivery note gets one too.
    pub(crate) fn copy_number(
        &self,
        actor: &Actor,
        kind: &str,
        date: NaiveDate,
        in_currency: bool,
    ) -> Result<String> {
        match self.sale_number(actor, kind, date, in_currency)? {
            number if number.is_empty() => self.next_in_series(NOTES),
            number => Ok(number),
        }
    }
}

fn document_from_row(row: &Row<'_>) -> rusqlite::Result<Document> {
    let owed: Option<Money> = row.get("owed")?;
    let paid: Money = row.get("paid")?;
    Ok(Document {
        id: row.get("id")?,
        header: DocumentHeader {
            direction: row.get("direction")?,
            kind: row.get("type")?,
            number: row.get("number")?,
            partner: row.get("partner")?,
            cash_vat: row.get("cash_vat")?,
            date: row.get("date")?,
            due: row.get("due")?,
            spv_id: row.get("spv_id")?,
            document_date: row.get("document_date")?,
            notes: row.get("notes")?,
            agent: row.get("agent")?,
        },
        internal: row.get("internal")?,
        partner_code: row.get("partner_code")?,
        partner_name: row.get("partner_name")?,
        validated: owed.is_some(),
        account: row.get("account")?,
        value: row.get("value")?,
        vat: row.get("vat")?,
        total: row.get("total")?,
        unpaid: owed.map_or(Money::ZERO, |owed| owed - paid),
        owed: owed.unwrap_or_default(),
    })
}

fn line_from_row(row: &Row<'_>) -> rusqlite::Result<Line> {
    Ok(Line {
        id: row.get("id")?,
        item_type: row.get("item_type")?,
        warehouse: row.get("warehouse")?,
        item: row.get("item")?,
        code: row.get("code")?,
        name: row.get("name")?,
        unit: row.get("unit")?,
        rate: row.get("rate")?,
        quantity: row.get("quantity")?,
        price: row.get("price")?,
        value: row.get("value")?,
        vat: row.get("vat")?,
        total: row.get("total")?,
        deductibility: row.get("deductibility")?,
        account: row.get("account")?,
        notes: row.get("notes")?,
        sale_price: row.get("sale_price")?,
        retail: row.get("retail")?,
        retail_vat: row.get("retail_vat")?,
        note_line: row.get("note_line")?,
    })
}
