//! Purchase and sales VAT journals and the amounts of return 300.
//!
//! Return 300 keeps the row numbers that the reference program shows. Since v12 of the file (OPANAF
//! 174/2026) the rates 19%, 9% (other than Legea 141/2025 art. III) and 5% have no rows
//! of their own, so they go to the adjustment rows 16 and 33.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::params;
use serde::Serialize;

use crate::account::Symbol;
use crate::closing::Step;
use crate::decimal::Percent;
use crate::delivery::piece;
use crate::document::{Deductibility, Direction, DocumentFilter, Line, VatGroup, vat_groups};
use crate::ledger::{Ledger, VatMode};
use crate::money::Money;
use crate::period::Month;
use crate::sgr::DEPOSIT_ACCOUNT;
use crate::{Error, Result};

/// The rows of return 300 that can be filled, each with a base cell and a VAT cell.
pub(crate) const RETURN_ROWS: [(&str, bool, bool); 55] = [
    ("1", true, false),
    ("2", true, false),
    ("3", true, false),
    ("3.1", true, false),
    ("4", true, false),
    ("5", true, true),
    ("5.1", true, true),
    ("6", true, true),
    ("7", true, true),
    ("7.1", true, true),
    ("8", true, true),
    ("9", true, true),
    ("10", true, true),
    ("11", true, true),
    ("12", true, true),
    ("12.1", true, true),
    ("12.2", true, true),
    ("13", true, false),
    ("14", true, false),
    ("15", true, false),
    ("16", true, true),
    ("17", true, true),
    ("18", true, true),
    ("19", true, true),
    ("20", true, true),
    ("20.1", true, true),
    ("21", true, true),
    ("22", true, true),
    ("22.1", true, true),
    ("23", true, true),
    ("24", true, true),
    ("25", true, true),
    ("26", true, true),
    ("26.1", true, true),
    ("26.2", true, true),
    ("27", false, true),
    ("28", false, true),
    ("29", true, false),
    ("29.1", true, false),
    ("30", true, true),
    ("31", false, true),
    ("32", false, true),
    ("33", true, true),
    ("34", false, true),
    ("35", false, true),
    ("36", false, true),
    ("37", false, true),
    ("38", false, true),
    ("39", false, true),
    ("40", false, true),
    ("41", false, true),
    ("42", false, true),
    ("43", false, true),
    ("44", false, true),
    ("45", false, true),
];

/// The member states other than Romania. Greece appears as `EL` or `GR`.
pub(crate) const EU: [&str; 28] = [
    "AT", "BE", "BG", "CY", "CZ", "DE", "DK", "EE", "EL", "ES", "FI", "FR", "GR", "HR", "HU", "IE",
    "IT", "LT", "LU", "LV", "MT", "NL", "PL", "PT", "SE", "SI", "SK", "XI",
];

/// Where the partner of a row is and what was traded, as far as the rows need it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Place {
    #[default]
    Home,
    Union,
    Abroad,
}

impl Place {
    pub(crate) fn of(country: &str) -> Self {
        match country {
            "RO" => Place::Home,
            c if EU.contains(&c) => Place::Union,
            _ => Place::Abroad,
        }
    }
}

/// What of an amount paid at one rate belongs to a group. Several groups of one rate, such
/// as the goods and the services of a document abroad, share it in proportion to `by`.
fn paid_share(
    whole: Money,
    groups: &[VatGroup],
    at: usize,
    by: impl Fn(&VatGroup) -> Money,
) -> Result<Money> {
    let own = &groups[at];
    let same = |g: &&VatGroup| (g.rate, g.deductibility) == (own.rate, own.deductibility);
    let sum = |list: &[VatGroup]| list.iter().filter(same).map(|g| by(g).bani()).sum::<i64>();
    let (before, of) = (sum(&groups[..at]), sum(groups));
    if of != 0 {
        piece(whole, before, by(own).bani(), of)
    } else if groups[..at].iter().any(|g| same(&g)) {
        Ok(Money::ZERO)
    } else {
        Ok(whole)
    }
}

/// Whether the account of a line stands for goods or for services. Empty when the
/// account does not say.
pub(crate) fn goods(account: &Symbol, direction: Direction) -> Option<bool> {
    let account = account.as_str();
    let starts = |prefixes: &[&str]| prefixes.iter().any(|p| account.starts_with(p));
    match direction {
        Direction::In => match () {
            _ if starts(&["20", "4092", "4094", "61", "62", "658"]) => Some(false),
            _ if starts(&["21", "22", "23", "3", "60", "4091", "4093"]) => Some(true),
            _ => None,
        },
        Direction::Out => match () {
            _ if starts(&["701", "702", "703", "707", "7583", "3", "419"]) => Some(true),
            // Sold straight from the account of the asset.
            _ if starts(&["21", "22", "23"]) => Some(true),
            _ if starts(&["20", "704", "705", "706", "708", "7588"]) => Some(false),
            _ => None,
        },
    }
}

/// What the returns take a line with a partner abroad for. As in the reference program, an account that does
/// not say is a service, and `unclear` names it in a note. Empty for damages and penalties,
/// which are outside VAT (Codul fiscal art. 286 (4) b)).
pub(crate) fn nature(account: &Symbol, direction: Direction) -> Option<bool> {
    if direction == Direction::Out && account.belongs_to("7581") {
        return None;
    }
    Some(goods(account, direction).unwrap_or(false))
}

/// The note on a line that the returns take or leave without the account saying why.
pub(crate) fn unclear(number: &str, account: &Symbol, direction: Direction) -> Option<String> {
    if goods(account, direction).is_some() {
        return None;
    }
    Some(match nature(account, direction) {
        Some(_) => format!(
            "{number}: contul {account} nu spune dacă sunt bunuri sau servicii. Este trecut la \
             servicii, verificați"
        ),
        None => format!(
            "{number}: contul {account} (despăgubiri, penalități) nu intră în sfera TVA și nu se \
             declară"
        ),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Amounts {
    pub total: Money,
    pub base: Money,
    pub vat: Money,
}

impl std::ops::AddAssign for Amounts {
    fn add_assign(&mut self, other: Amounts) {
        self.total += other.total;
        self.base += other.base;
        self.vat += other.vat;
    }
}

/// One document, VAT rate and deductibility.
#[derive(Debug, Clone, Serialize)]
pub struct JournalRow {
    /// Empty for an entry made by hand on a VAT account.
    pub document: Option<i64>,
    /// The invoice is of an earlier period and was recorded late (`Data document`).
    pub late: bool,
    pub reference: &'static str,
    pub date: NaiveDate,
    pub number: String,
    pub partner: String,
    pub tax_code: String,
    pub rate: Percent,
    pub deductibility: Deductibility,
    #[serde(flatten)]
    pub amounts: Amounts,
    /// Only for cash VAT: what was paid or collected in the period.
    pub paid: Option<Amounts>,
    /// Only for cash VAT: what is still not paid or collected at the end of the period.
    pub unpaid: Option<Amounts>,
    /// The type of the document.
    pub kind: String,
    pub document_date: Option<NaiveDate>,
    /// The VAT that cannot be deducted out of the amounts that count.
    pub nondeductible: Money,
    /// The entry made by hand on a VAT account, for rows without a document.
    pub entry: Option<i64>,
    /// A purchase under reverse charge, listed in the sales journal too.
    #[serde(skip)]
    mirrored: bool,
    #[serde(skip)]
    pub(crate) place: Place,
    /// Empty when the accounts of the lines do not say. Only looked at abroad.
    #[serde(skip)]
    pub(crate) goods: Option<bool>,
    /// The partner has a tax code, so rows 5.1 and 20.1 take the amounts.
    #[serde(skip)]
    registered: bool,
    /// The VAT was paid at customs, so the partner abroad has no reverse charge.
    #[serde(skip)]
    import: bool,
    /// SGR deposits: outside VAT, so a sale of them is not in the return.
    #[serde(skip)]
    pub(crate) deposit: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReferenceTotal {
    pub reference: &'static str,
    #[serde(flatten)]
    pub amounts: Amounts,
    pub paid: Amounts,
}

#[derive(Debug, Clone, Serialize)]
pub struct Journal {
    pub rows: Vec<JournalRow>,
    pub totals: Vec<ReferenceTotal>,
    /// The lines of partners abroad whose account does not say what was traded.
    #[serde(skip)]
    pub(crate) notes: Vec<String>,
}

/// Whole lei. A missing cell is empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReturnRow {
    pub row: &'static str,
    pub base: Option<i64>,
    pub vat: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct VatReturn {
    /// Only the rows with an amount.
    pub rows: Vec<ReturnRow>,
    /// Shown with the result, which is computed all the same.
    pub notice: Option<&'static str>,
}

impl JournalRow {
    /// A purchase under reverse charge, listed with the sales.
    pub(crate) fn mirrored(&self) -> bool {
        self.mirrored
    }
}

/// The journal columns that take a document. The pairs follow the rates 21, 11, 9 and 5.
fn reference(direction: Direction, kind: &str, cash: bool, rate: Percent) -> &'static str {
    // As the reference program, also services of art. 278 (4) and (7), and margin schemes without VAT.
    let exempt = matches!(kind, "T" | "S" | "D" | "d" | "E")
        || matches!(kind, "U" | "H") && rate == Percent::ZERO;
    if direction == Direction::Out && exempt {
        return "16";
    }
    if rate == Percent::ZERO {
        return match (direction, kind) {
            (Direction::In, _) => "10",
            // Services of art. 278 (1) have a line of their own.
            (Direction::Out, "Y") => "12-Y",
            (Direction::Out, _) => "12",
        };
    }
    let columns = match () {
        _ if kind == "T" => ["37-38", "39-40", "45-46", "47-48"],
        _ if cash => ["33-34", "35-36", "41-42", "43-44"],
        _ => ["2-3", "4-5", "6-7", "8-9"],
    };
    [2_100, 1_100, 900, 500]
        .iter()
        .position(|units| *units == rate.units())
        .map_or("altele", |at| columns[at])
}

/// Whether the journals take a purchase as one with the VAT owed by the buyer, as
/// `Ledger::reverse_charged` decides for its document.
fn self_assessed(kind: &str, place: Place) -> bool {
    matches!(kind, "T" | "E") || kind == "L" && place == Place::Union
}

/// The standard rate: 21% from August 2025 (Legea 141/2025), 19% before.
pub(crate) fn standard_rate(date: NaiveDate) -> Percent {
    let raised = NaiveDate::from_ymd_opt(2025, 8, 1).is_some_and(|d| date >= d);
    Percent::from_units(if raised { 2_100 } else { 1_900 })
}

/// Whole lei, half away from zero.
pub(crate) fn lei(amount: Money) -> Result<i64> {
    Ok(amount.scaled(1, 100)?.bani())
}

impl Ledger {
    pub fn vat_journal(
        &self,
        direction: Direction,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Journal> {
        if to < from {
            return Err(Error::InvalidPeriod);
        }
        let mut settled = self.conn.prepare(
            "SELECT v.rate, v.deductibility, sum(v.total), sum(v.vat), sum(v.nondeductible)
             FROM payment_vat v JOIN payment p ON p.id = v.payment
             WHERE p.document = ?1 AND p.date BETWEEN ?2 AND ?3
             GROUP BY v.rate, v.deductibility",
        )?;
        let mut before = self.conn.prepare(
            // What waits for the bank to pay a note is not paid for the VAT.
            "SELECT coalesce(sum(amount), 0) FROM payment WHERE document = ?1 AND date < ?2
                 AND id NOT IN (SELECT payment FROM payment_deferred)",
        )?;
        let mut notes: Vec<String> = Vec::new();
        let mut rows = Vec::new();
        for document in self.documents_with_vat(direction, from, to)? {
            let kind = document.header.kind.clone();
            // Sales of the One Stop Shop are in its own return.
            if kind == "A" || kind == "n" || kind == "X" && direction == Direction::Out {
                continue;
            }
            let inside = document.header.date >= from;
            let cash = document.cash_vat();
            if !inside && !cash {
                continue;
            }
            type Settled = (Percent, Deductibility, Money, Money, Money);
            let parts: Vec<Settled> = settled
                .query_map(params![document.id, from, to], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            let ever: Vec<Settled> = settled
                .query_map(params![document.id, NaiveDate::default(), to], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            // A cash-VAT document comes back in later months while a part is unpaid.
            let paid_before: Money = before.query_row(params![document.id, from], |r| r.get(0))?;
            if !inside && parts.is_empty() && paid_before == document.owed {
                continue;
            }
            let (country, tax_code): (String, String) = self.conn.query_row(
                "SELECT country, tax_code FROM partner WHERE id = ?1",
                [document.header.partner],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let place = Place::of(&country);
            // Abroad, goods and services go to different rows, so they are summed apart.
            let mut kinds: BTreeMap<(bool, Option<bool>), Vec<Line>> = BTreeMap::new();
            let import = self.is_import(&document)?;
            for mut line in self.lines(document.id)? {
                // A purchase in currency has its own VAT base: the customs one of an import,
                // and else the value at the rate of the invoice.
                if direction == Direction::In
                    && let Some(fx) = self.line_fx(line.id)?
                {
                    line.value = fx.vat_base;
                    line.total = fx.vat_base + line.vat;
                }
                let deposit = line.account.belongs_to(DEPOSIT_ACCOUNT);
                let nature = nature(&line.account, direction).filter(|_| place != Place::Home);
                if place != Place::Home
                    && !deposit
                    && (direction == Direction::Out || kind == "T")
                    && let Some(note) = unclear(&document.header.number, &line.account, direction)
                    && !notes.contains(&note)
                {
                    notes.push(note);
                }
                kinds.entry((deposit, nature)).or_default().push(line);
            }
            let (mut keys, mut groups) = (Vec::new(), Vec::new());
            for (key, lines) in &kinds {
                for group in vat_groups(lines)? {
                    keys.push(*key);
                    groups.push(group);
                }
            }
            for (at, (&(deposit, nature), group)) in keys.iter().zip(&groups).enumerate() {
                let part = |list: &[Settled]| -> Result<(Money, Money, Money)> {
                    let same = |p: &&Settled| (p.0, p.1) == (group.rate, group.deductibility);
                    let Some(p) = list.iter().find(same) else {
                        return Ok(Default::default());
                    };
                    Ok((
                        paid_share(p.2, &groups, at, |g| g.total)?,
                        paid_share(p.3, &groups, at, |g| g.vat)?,
                        paid_share(p.4, &groups, at, |g| g.vat)?,
                    ))
                };
                let (now, done) = (part(&parts)?, part(&ever)?);
                let paid = cash.then(|| Amounts {
                    total: now.0,
                    base: now.0 - now.1,
                    vat: now.1,
                });
                // What all the payments up to the end of the period leave.
                let unpaid = cash.then(|| Amounts {
                    total: group.total - done.0,
                    base: group.value - (done.0 - done.1),
                    vat: group.vat - done.1,
                });
                let abroad = direction == Direction::In
                    && self_assessed(&kind, place)
                    && place != Place::Home;
                rows.push(JournalRow {
                    // With cash VAT the tax is due when the money moves, so it is never
                    // late.
                    late: !cash && document.header.document_date.is_some_and(|d| d < from),
                    document: Some(document.id),
                    reference: match (abroad, place, nature) {
                        // Exempt goods to another member state have a reference of their own.
                        (false, Place::Union, Some(true))
                            if direction == Direction::Out
                                && kind.is_empty()
                                && group.rate == Percent::ZERO =>
                        {
                            "14"
                        }
                        (false, ..) => reference(direction, &kind, cash, group.rate),
                        (_, Place::Union, _) if kind == "E" => "11-12",
                        (_, Place::Union, Some(true)) => "11-12",
                        (_, Place::Union, Some(false)) => "AIC servicii",
                        (_, Place::Union, None) => "AIC neclasificat",
                        _ => "externe",
                    },
                    date: document.header.date,
                    number: document.header.number.clone(),
                    partner: document.partner_name.clone(),
                    tax_code: tax_code.clone(),
                    rate: group.rate,
                    deductibility: group.deductibility,
                    amounts: Amounts {
                        total: group.total,
                        base: group.value,
                        vat: group.vat,
                    },
                    paid,
                    unpaid,
                    kind: kind.clone(),
                    document_date: document.header.document_date,
                    entry: None,
                    nondeductible: if cash { now.2 } else { group.nondeductible },
                    mirrored: false,
                    place,
                    goods: nature,
                    registered: !tax_code.trim().is_empty(),
                    import,
                    deposit,
                });
            }
        }
        rows.extend(self.direct_vat_entries(direction, from, to)?);
        if direction == Direction::Out {
            rows.extend(self.reverse_charge_purchases(from, to)?);
        }
        rows.sort_by_key(|r| (r.date, r.document));

        let mut totals: BTreeMap<(u32, &str), (Amounts, Amounts)> = BTreeMap::new();
        for row in &rows {
            let first = row.reference.split('-').next().unwrap_or_default();
            let order = first.parse().unwrap_or(u32::MAX);
            let total = totals.entry((order, row.reference)).or_default();
            total.0 += row.amounts;
            total.1 += row.paid.unwrap_or_default();
        }
        let totals = totals
            .into_iter()
            .map(|((_, reference), (amounts, paid))| ReferenceTotal {
                reference,
                amounts,
                paid,
            })
            .collect();
        Ok(Journal {
            rows,
            totals,
            notes,
        })
    }

    /// Entries made by hand that debit or credit 4426 or 4427, other than those that only
    /// settle one VAT account with another. The base follows from the standard rate of the
    /// day.
    fn direct_vat_entries(
        &self,
        direction: Direction,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<JournalRow>> {
        // Closing the VAT by hand is not a sale and not a purchase.
        let sql = "SELECT id, date, document, debit, credit, amount, explanation FROM entry e
             WHERE date BETWEEN ?1 AND ?2
               AND NOT EXISTS (SELECT 1 FROM document_entry d WHERE d.entry = e.id)
               AND NOT EXISTS (SELECT 1 FROM closing_entry c WHERE c.entry = e.id)
               AND NOT EXISTS (SELECT 1 FROM payment p WHERE p.entry = e.id OR p.vat_entry = e.id)
             ORDER BY date, id";
        let mut statement = self.conn.prepare(sql)?;
        let mut found = statement.query(params![from, to])?;
        let mut rows = Vec::new();
        while let Some(row) = found.next()? {
            let debit: Symbol = row.get("debit")?;
            let credit: Symbol = row.get("credit")?;
            let among = |other: &Symbol, set: &[&str]| set.iter().any(|a| other.belongs_to(a));
            let amount: Money = row.get("amount")?;
            // `4426=4427` is a reverse charge by hand: it counts on both sides.
            let vat = match direction {
                Direction::In
                    if debit.belongs_to("4426") && !among(&credit, &["4423", "4424", "4426"]) =>
                {
                    amount
                }
                Direction::In
                    if credit.belongs_to("4426")
                        && !among(&debit, &["4423", "4424", "4426", "4427"]) =>
                {
                    -amount
                }
                Direction::Out
                    if credit.belongs_to("4427") && !among(&debit, &["4423", "4424"]) =>
                {
                    amount
                }
                Direction::Out
                    if debit.belongs_to("4427") && !among(&credit, &["4423", "4424", "4426"]) =>
                {
                    -amount
                }
                _ => continue,
            };
            let date: NaiveDate = row.get("date")?;
            let rate = standard_rate(date);
            let base = vat.scaled(10_000, rate.units())?;
            rows.push(JournalRow {
                late: false,
                document: None,
                reference: reference(direction, "", false, rate),
                date,
                number: row.get("document")?,
                partner: row.get("explanation")?,
                tax_code: String::new(),
                rate,
                deductibility: Deductibility::Full,
                amounts: Amounts {
                    total: base + vat,
                    base,
                    vat,
                },
                paid: None,
                unpaid: None,
                kind: String::new(),
                document_date: None,
                nondeductible: Money::ZERO,
                entry: Some(row.get("id")?),
                mirrored: false,
                place: Place::Home,
                goods: None,
                registered: false,
                import: false,
                deposit: false,
            });
        }
        Ok(rows)
    }

    /// Purchases under reverse charge show in the sales journal with their net value.
    fn reverse_charge_purchases(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<JournalRow>> {
        let filter = DocumentFilter {
            from: Some(from),
            to: Some(to),
            validated: Some(true),
            ..DocumentFilter::default()
        };
        let mut rows = Vec::new();
        for document in self.documents(Direction::In, &filter)? {
            if !self.reverse_charged(&document.header)? {
                continue;
            }
            let tax_code: String = self.conn.query_row(
                "SELECT tax_code FROM partner WHERE id = ?1",
                [document.header.partner],
                |r| r.get(0),
            )?;
            let mut rates: BTreeMap<Percent, Money> = BTreeMap::new();
            for line in self.lines(document.id)? {
                *rates.entry(line.rate).or_default() += line.value;
            }
            for (rate, value) in rates.into_iter().rev() {
                rows.push(JournalRow {
                    late: false,
                    document: Some(document.id),
                    reference: "10",
                    date: document.header.date,
                    number: document.header.number.clone(),
                    partner: document.partner_name.clone(),
                    tax_code: tax_code.clone(),
                    rate,
                    deductibility: Deductibility::Full,
                    amounts: Amounts {
                        total: value,
                        base: value,
                        vat: Money::ZERO,
                    },
                    paid: None,
                    unpaid: None,
                    kind: document.header.kind.clone(),
                    document_date: document.header.document_date,
                    nondeductible: Money::ZERO,
                    entry: None,
                    mirrored: true,
                    place: Place::Home,
                    goods: None,
                    registered: false,
                    import: false,
                    deposit: false,
                });
            }
        }
        Ok(rows)
    }

    /// Return 300 from the journals. Each row is rounded on its own from exact amounts, and
    /// the totals add the rounded rows, because the tax office checks them in whole lei.
    pub fn vat_return(&self, from: NaiveDate, to: NaiveDate) -> Result<VatReturn> {
        let mut computed = self.return_cells(from, to)?;
        add_totals(&mut computed.cells, computed.not_deducted, None);
        let vat_open = self.settings()?.vat != VatMode::None
            && self.step_id(Month::of(to), Step::Vat)?.is_none();
        let notice = vat_open.then_some(
            "TVA-ul lunii nu este închis. Sumele din deconturile precedente nu se pot prelua.",
        );
        Ok(VatReturn {
            rows: return_rows(&computed.cells),
            notice,
        })
    }

    /// The rows that the documents fill, without the totals.
    pub(crate) fn return_cells(&self, from: NaiveDate, to: NaiveDate) -> Result<ReturnCells> {
        let mut sums: BTreeMap<&str, (Money, Money)> = BTreeMap::new();
        let mut add = |row: &'static str, base: Money, vat: Money| {
            let sum = sums.entry(row).or_default();
            sum.0 += base;
            sum.1 += vat;
        };
        let mut not_deducted = Money::ZERO;
        let mut notices = Vec::new();
        let bought = self.vat_journal(Direction::In, from, to)?;
        notices.extend(bought.notes);
        for row in bought.rows {
            let counted = row.paid.unwrap_or(row.amounts);
            let reverse = self_assessed(&row.kind, row.place);
            let targets: &[&str] = match (reverse, row.place, row.rate.units()) {
                // Type E is not an intra-Community service: rows 7 and 22 without their
                // "of which" rows.
                (_, Place::Union, rate) if row.kind == "E" && rate != 0 => &["7", "22"],
                (true, Place::Union, 0) if row.goods == Some(false) => &["29", "29.1"],
                (_, _, 0) => &["29"],
                // Rows 6 and 8 take the intra-community acquisitions of an earlier period.
                (true, Place::Union, _) if row.late => match row.goods {
                    Some(true) => &["6", "21"],
                    Some(false) => &["8", "23"],
                    None => continue,
                },
                (true, Place::Union, _) => match (row.goods, row.registered) {
                    (Some(true), true) => &["5", "5.1", "20", "20.1"],
                    (Some(true), false) => &["5", "20"],
                    (Some(false), _) => &["7", "7.1", "22", "22.1"],
                    (None, _) => continue,
                },
                (true, Place::Abroad, _) => &["7", "22"],
                (true, Place::Home, _) if row.late => &["16", "33"],
                (true, Place::Home, 2_100) => &["12.1", "26.1"],
                (true, Place::Home, 1_100) => &["12.2", "26.2"],
                (true, Place::Home, _) => &["16", "33"],
                // A late invoice adjusts the deducted VAT of its own period.
                (false, _, _) if row.late => &["33"],
                (false, _, 2_100) => &["24"],
                (false, _, 1_100) => &["25"],
                (false, _, _) => &["33"],
            };
            if !reverse && !row.import && row.place != Place::Home && row.rate != Percent::ZERO {
                notices.push(format!(
                    "{}: furnizor din străinătate cu TVA fără taxare inversă. Verificați.",
                    row.number
                ));
            }
            // Old rates go to the adjustment rows. Row 33 is already net of what is kept.
            for &target in targets {
                let kept = if target == "33" {
                    row.nondeductible
                } else {
                    Money::ZERO
                };
                add(target, counted.base, counted.vat - kept);
            }
            if !targets.contains(&"33") {
                not_deducted += row.nondeductible;
            }
        }
        let sold = self.vat_journal(Direction::Out, from, to)?;
        notices.extend(sold.notes);
        for row in sold.rows {
            if row.mirrored || row.deposit {
                continue;
            }
            let counted = row.paid.unwrap_or(row.amounts);
            // The 9% of Legea 141/2025 art. III has its own row while it applies.
            let reduced = row.date >= day(2025, 8, 1) && row.date <= day(2026, 7, 31);
            // A type that the user chose decides; the place decides only for a plain invoice.
            let targets: &[&str] = match (row.kind.as_str(), row.place, row.rate.units()) {
                // The one-stop shop has a return of its own.
                ("X", ..) => &[],
                // A non-transfer of services stands where the reference program puts it; of goods, nowhere.
                ("N", Place::Union, 0) if row.goods != Some(true) => &["3", "3.1"],
                ("N", ..) => &[],
                ("S" | "D" | "d" | "U" | "H", _, 0) => &["14"],
                // Reverse charge of services to the Union: the reference program's row.
                ("T", Place::Union, 0) if row.goods != Some(true) => &["14"],
                ("e" | "s", _, 0) => &["15"],
                ("E", _, 0) => &["3"],
                ("W", _, 0) => &["1"],
                ("Y", _, 0) => &["3", "3.1"],
                // Rows 2 and 4 take what rows 1 and 3.1 of an earlier period missed.
                (_, Place::Union, 0) if row.late && row.goods.is_some() => match row.goods {
                    Some(true) => &["2"],
                    _ => &["4"],
                },
                (_, Place::Union, 0) => match row.goods {
                    Some(true) => &["1"],
                    Some(false) => &["3", "3.1"],
                    None => continue,
                },
                (_, Place::Abroad, 0) => match row.goods {
                    Some(true) => &["14"],
                    Some(false) => &["3"],
                    None => continue,
                },
                ("T", _, _) => &["13"],
                (_, _, 0) => &["15"],
                // The adjustments of collected VAT of earlier periods.
                _ if row.late => &["16"],
                (_, _, 2_100) => &["9"],
                (_, _, 1_100) => &["10"],
                (_, _, 900) if reduced => &["11"],
                _ => &["16"],
            };
            for &target in targets {
                add(target, counted.base, counted.vat);
            }
        }
        let mut cells = BTreeMap::new();
        for (row, (base, vat)) in sums {
            cells.insert(row, (lei(base)?, lei(vat)?));
        }
        Ok(ReturnCells {
            cells,
            not_deducted: lei(not_deducted)?,
            notices,
        })
    }
}

/// Whole lei of each row, and the VAT that may not be deducted.
pub(crate) struct ReturnCells {
    pub cells: BTreeMap<&'static str, (i64, i64)>,
    pub not_deducted: i64,
    pub notices: Vec<String>,
}

fn day(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap_or_default()
}

/// The totals of the form, from the rows below them. `subtotal` replaces the computed
/// VAT of row 31 when the accountant typed one.
pub(crate) fn add_totals(
    cells: &mut BTreeMap<&'static str, (i64, i64)>,
    not_deducted: i64,
    subtotal: Option<i64>,
) {
    let mut total = |row: &'static str, parts: &[&str]| {
        let sum = parts
            .iter()
            .filter_map(|part| cells.get(part))
            .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        cells.insert(row, sum);
        sum
    };
    total("12", &["12.1", "12.2"]);
    total("26", &["26.1", "26.2"]);
    let collected = total(
        "19",
        &[
            "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16",
            "17", "18",
        ],
    )
    .1;
    let deductible = total(
        "30",
        &["20", "21", "22", "23", "24", "25", "26", "27", "28"],
    )
    .1;
    let adjusted = total("32", &["32"]).1 + total("33", &["33"]).1 + total("34", &["34"]).1;
    let read = |cells: &BTreeMap<&str, (i64, i64)>, row| cells.get(row).map_or(0, |c| c.1);
    let subtotal = subtotal.unwrap_or(deductible - not_deducted);
    let deducted = subtotal + adjusted;
    let negative = (deducted - collected).max(0);
    let payable = (collected - deducted).max(0);
    // Rows 38, 39, 41 and 42 carry amounts from saved returns and from the tax office.
    let due = payable + read(cells, "38") + read(cells, "39");
    let refundable = negative + read(cells, "41") + read(cells, "42");
    for (row, vat) in [
        ("31", subtotal),
        ("35", deducted),
        ("36", negative),
        ("37", payable),
        ("40", due),
        ("43", refundable),
        ("44", (due - refundable).max(0)),
        ("45", (refundable - due).max(0)),
    ] {
        cells.insert(row, (0, vat));
    }
}

/// Only the rows with an amount, in the order of the form.
pub(crate) fn return_rows(cells: &BTreeMap<&'static str, (i64, i64)>) -> Vec<ReturnRow> {
    let mut rows = Vec::new();
    for (row, has_base, has_vat) in RETURN_ROWS {
        let (base, vat) = cells.get(row).copied().unwrap_or_default();
        if has_base && base != 0 || has_vat && vat != 0 {
            rows.push(ReturnRow {
                row,
                base: has_base.then_some(base),
                vat: has_vat.then_some(vat),
            });
        }
    }
    rows
}
