//! Imobilizări: fixed assets, their operations, the depreciation of each month and the
//! register. The classes come from the catalogue of HG 2139/2004 and the user may change them.

use std::collections::HashSet;

use chrono::{Datelike, NaiveDate};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use rusqlite::{OptionalExtension, Row, Transaction, named_params, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::document::{Direction, line_costs};
use crate::employee::text_enum;
use crate::ledger::{Actor, Ledger, NewEntry, check_day, insert_entry, log};
use crate::master::{delete_record, required, taken};
use crate::money::{MAX_AMOUNT, Money};
use crate::numbering::NumberKind;
use crate::period::Month;
use crate::{Error, Result};

const CLASSES: &str = include_str!("../data/fixed-asset-classes.tsv");
const MAX_MONTHS: u32 = 1_200;
/// The longest `Nr. inv.`, in characters.
pub(crate) const NUMBER_LENGTH: usize = 16;
const VALUE_LIMIT: Money = MAX_AMOUNT;

text_enum!(Method {
    Linear = "linear",
    Accelerated = "accelerated"
});
text_enum!(EventKind {
    Modernization = "modernization",
    Suspension = "suspension",
    Reactivation = "reactivation",
    Scrapping = "scrapping",
    Sale = "sale",
    RevaluationGross = "revaluation_gross",
    RevaluationNet = "revaluation_net"
});

impl EventKind {
    pub fn is_revaluation(self) -> bool {
        matches!(
            self,
            EventKind::RevaluationGross | EventKind::RevaluationNet
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AssetClass {
    pub code: String,
    pub name: String,
    /// The shortest life of the catalogue. Titles of groups have none.
    pub years: Option<u32>,
}

/// What a class fills in on an asset. A class of the user's own, outside the three
/// groups, says nothing about the accounts.
#[derive(Debug, Clone, Serialize)]
pub struct ClassDefaults {
    pub months: u32,
    pub account: Option<Symbol>,
    pub depreciation_account: Option<Symbol>,
    pub expense_account: Symbol,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Asset {
    pub id: i64,
    /// `Nr. inv.`, any text of at most 16 characters that no other asset has. Empty for the
    /// one that the program proposes: the highest number and one.
    pub number: String,
    pub name: String,
    /// The number of the purchase document.
    pub document: String,
    pub warehouse: Option<i64>,
    pub class: String,
    /// Depreciation starts in the next month.
    pub date: Option<NaiveDate>,
    pub value: Money,
    /// The life in months. The shortest one of the class when zero.
    pub months: u32,
    pub method: Method,
    pub account: Option<Symbol>,
    pub depreciation_account: Option<Symbol>,
    pub expense_account: Option<Symbol>,
    /// `Val. rămasă`. Typing it takes over an asset that was depreciated before.
    pub remaining: Option<Money>,
    /// `Durata rămasă`.
    pub remaining_months: Option<u32>,
}

/// An asset with what is computed from its history.
#[derive(Debug, Clone, Serialize)]
pub struct AssetState {
    #[serde(flatten)]
    pub asset: Asset,
    /// `Amort. lunară` of the current month.
    pub monthly: Money,
    /// `Amort. înreg.`
    pub recorded: Money,
    /// `Valoare inventar`: the entry value with the modernizations.
    pub inventory: Money,
    /// The typed remaining value is not the computed one, so it is shown in bold.
    pub hand_edited: bool,
    /// `Necorp.`: an intangible asset.
    pub intangible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetEvent {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub asset: i64,
    pub kind: EventKind,
    pub date: NaiveDate,
    #[serde(default)]
    pub document: String,
    /// What a modernization adds to the value, or the fair value of a revaluation.
    #[serde(default)]
    pub amount: Money,
    /// Months that a modernization adds to the life.
    #[serde(default)]
    pub months: u32,
    #[serde(default)]
    pub note: String,
}

/// A line of a purchase that can become an asset.
#[derive(Debug, Clone, Serialize)]
pub struct AssetSuggestion {
    pub name: String,
    pub document: String,
    pub date: NaiveDate,
    pub value: Money,
    pub account: Symbol,
    pub warehouse: Option<i64>,
    pub intangible: bool,
}

/// A purchase invoice as the modernization list shows it.
#[derive(Debug, Clone, Serialize)]
pub struct PurchaseNumber {
    pub number: String,
    pub date: NaiveDate,
    pub supplier: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanLine {
    pub month: Month,
    pub amount: Money,
    pub remaining: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct RegisterRow {
    pub number: String,
    pub name: String,
    pub class: String,
    pub date: NaiveDate,
    pub account: Symbol,
    pub value: Money,
    pub months: u32,
    pub recorded: Money,
    pub remaining: Money,
    pub intangible: bool,
    /// The months before the value was typed may then be wrong.
    pub hand_edited: bool,
    pub document: String,
    pub warehouse: Option<i64>,
    pub method: Method,
    pub depreciation_account: Option<Symbol>,
    /// The value at which the asset entered, and what the modernizations added to it.
    pub entry: Money,
    pub modernized: Money,
    /// The depreciation of the next month and the months still to go.
    pub monthly: Money,
    pub months_left: u32,
    /// The day of the sale or scrapping.
    pub gone: Option<NaiveDate>,
}

/// What a period did to an asset: the balance at the start, the increases, the decreases and
/// the balance at the end, for the value and for the depreciation.
#[derive(Debug, Clone)]
pub(crate) struct Movement {
    pub id: i64,
    pub number: String,
    pub name: String,
    pub value: [Money; 4],
    pub depreciation: [Money; 4],
}

/// The asset and depreciation accounts of the groups of the catalogue, the longest
/// prefix first.
const GROUP_ACCOUNTS: [(&str, &str, &str); 8] = [
    ("1.", "212", "2812"),
    ("2.1.", "2131", "2813"),
    ("2.2.", "2132", "2813"),
    ("2.3.", "2133", "2813"),
    ("2.4.", "217", "2817"),
    ("2.5.", "213", "2813"),
    ("2.", "213", "2813"),
    ("3.", "214", "2814"),
];

/// The months of depreciation that an asset entered on `date` had before the month `start`.
fn months_before(date: NaiveDate, start: Month) -> u32 {
    let first = Month::of(date).next();
    let months = |m: Month| i64::from(m.year()) * 12 + i64::from(m.first_day().month0());
    u32::try_from(months(start) - months(first)).unwrap_or(0)
}

/// An asset with its operations and the depreciation recorded so far, oldest first.
struct History {
    asset: Asset,
    opening: Money,
    opening_months: u32,
    events: Vec<AssetEvent>,
    booked: Vec<(Month, Money)>,
    revaluations: Vec<Revaluation>,
    intangible: bool,
}

/// What one revaluation changed, from the month after its date.
#[derive(Debug, Clone, Copy)]
struct Revaluation {
    event: i64,
    value: Money,
    depreciation: Money,
    reserve: Money,
    expense: Money,
}

impl History {
    /// An asset with nothing done to it yet.
    fn of(asset: Asset) -> History {
        History {
            asset,
            opening: Money::ZERO,
            opening_months: 0,
            events: Vec::new(),
            booked: Vec::new(),
            revaluations: Vec::new(),
            intangible: false,
        }
    }

    fn started(&self, month: Month) -> bool {
        self.asset.date.is_some_and(|date| month > Month::of(date))
    }

    /// Events take effect in the month after their date.
    fn before(&self, month: Month) -> impl Iterator<Item = &AssetEvent> {
        self.events
            .iter()
            .filter(move |e| Month::of(e.date) < month)
    }

    fn disposed(&self, month: Month) -> bool {
        self.before(month)
            .any(|e| matches!(e.kind, EventKind::Scrapping | EventKind::Sale))
    }

    /// As the reference program, a suspension counts from its own month; a reactivation, like every other
    /// operation, from the next one.
    fn suspended(&self, month: Month) -> bool {
        self.events
            .iter()
            .rfind(|e| match e.kind {
                EventKind::Suspension => Month::of(e.date) <= month,
                EventKind::Reactivation => Month::of(e.date) < month,
                _ => false,
            })
            .is_some_and(|e| e.kind == EventKind::Suspension)
    }

    /// The value and the life in a month, with the modernizations and revaluations
    /// before it.
    fn whole(&self, month: Month) -> (Money, u32) {
        self.before(month)
            .fold((self.asset.value, self.asset.months), |(v, m), e| {
                let change = match e.kind {
                    EventKind::Modernization => e.amount,
                    kind if kind.is_revaluation() => {
                        self.revaluation(e.id).map_or(Money::ZERO, |r| r.value)
                    }
                    _ => return (v, m),
                };
                (v + change, m.saturating_add(e.months))
            })
    }

    fn revaluation(&self, event: i64) -> Option<&Revaluation> {
        self.revaluations.iter().find(|r| r.event == event)
    }

    /// What the revaluations before a month added to the accumulated depreciation.
    fn restated(&self, month: Month) -> Money {
        self.before(month)
            .filter_map(|e| self.revaluation(e.id))
            .map(|r| r.depreciation)
            .sum()
    }

    /// The value and the depreciation after a day, both zero before the asset entered and
    /// after it was sold or scrapped.
    fn standing(&self, date: NaiveDate) -> [Money; 2] {
        let gone = self
            .events
            .iter()
            .any(|e| e.date <= date && matches!(e.kind, EventKind::Scrapping | EventKind::Sale));
        if gone || self.asset.date.is_none_or(|entered| entered > date) {
            return [Money::ZERO; 2];
        }
        self.kept(Month::of(date))
    }

    /// The value and the depreciation after a month, with the events of the month.
    fn kept(&self, month: Month) -> [Money; 2] {
        let booked = self.booked.iter().take_while(|b| b.0 <= month).count();
        let after = month.next();
        [
            self.whole(after).0,
            self.used(booked).0 + self.restated(after),
        ]
    }

    fn movement(&self, from: NaiveDate, to: NaiveDate) -> Option<Movement> {
        let start = self.standing(from.pred_opt()?);
        let end = self.standing(to);
        let within = |date: NaiveDate| from <= date && date <= to;
        // What went out with the asset, and what the revaluations took off.
        let mut down = [Money::ZERO; 2];
        for event in self.events.iter().filter(|e| within(e.date)) {
            if matches!(event.kind, EventKind::Scrapping | EventKind::Sale) {
                let kept = self.kept(Month::of(event.date));
                down = [down[0] + kept[0], down[1] + kept[1]];
            } else if let Some(change) = self.revaluation(event.id) {
                let lost = |change: Money| (-change).max(Money::ZERO);
                down = [
                    down[0] + lost(change.value),
                    down[1] + lost(change.depreciation),
                ];
            }
        }
        let row = |at: usize| {
            let up = end[at] + down[at] - start[at];
            [start[at], up, down[at], end[at]]
        };
        let movement = Movement {
            id: self.asset.id,
            number: self.asset.number.clone(),
            name: self.asset.name.clone(),
            value: row(0),
            depreciation: row(1),
        };
        let empty = movement.value.iter().all(|v| v.is_zero());
        (!empty).then_some(movement)
    }

    /// The value and the number of months used up by the first `count` recorded months.
    fn used(&self, count: usize) -> (Money, u32) {
        let booked: Money = self.booked.iter().take(count).map(|b| b.1).sum();
        let months = u32::try_from(count).unwrap_or(u32::MAX);
        (
            self.opening + booked,
            self.opening_months.saturating_add(months),
        )
    }

    /// What is left, in equal parts over the months that are left, rounded in each month as
    /// The reference program does.
    fn rate(&self, month: Month) -> Result<Money> {
        let (value, months) = self.whole(month);
        let recorded = self.booked.iter().take_while(|b| b.0 < month).count();
        let (_, used_months) = self.used(recorded);
        // Cod fiscal art. 28: accelerated takes at most half of the value in the first year.
        if self.asset.method == Method::Accelerated && months > 12 && used_months < 12 {
            return value.scaled(1, 24);
        }
        let (left, months_left) = self.left(month);
        left.scaled(1, months_left.max(1).into())
    }

    /// The value and the months that are left before a month.
    fn left(&self, month: Month) -> (Money, u32) {
        let (value, months) = self.whole(month);
        let recorded = self.booked.iter().take_while(|b| b.0 < month).count();
        let (used, used_months) = self.used(recorded);
        (
            value - used - self.restated(month),
            months.saturating_sub(used_months),
        )
    }

    /// The depreciation of one month. The last month takes what is left.
    fn due(&self, month: Month) -> Result<Money> {
        if !self.started(month) || self.disposed(month) || self.suspended(month) {
            return Ok(Money::ZERO);
        }
        let (value, months) = self.left(month);
        if value <= Money::ZERO {
            Ok(Money::ZERO)
        } else if months <= 1 {
            Ok(value)
        } else {
            Ok(self.rate(month)?.min(value))
        }
    }

    /// Whether what was typed as depreciated before differs from what the program would
    /// have computed for those months.
    fn hand_edited(&self) -> Result<bool> {
        if self.opening.is_zero() && self.opening_months == 0 {
            return Ok(false);
        }
        let Some(date) = self.asset.date else {
            return Ok(false);
        };
        let computed = self.computed(
            self.asset.clone(),
            date,
            self.opening_months.min(MAX_MONTHS),
        )?;
        Ok(computed != self.opening)
    }

    /// What the program computes as depreciated in the first `months` months of `asset`,
    /// which has the operations of this one.
    fn computed(&self, asset: Asset, date: NaiveDate, months: u32) -> Result<Money> {
        let mut computed = History {
            asset,
            opening: Money::ZERO,
            opening_months: 0,
            events: self.events.clone(),
            booked: Vec::new(),
            revaluations: self.revaluations.clone(),
            intangible: self.intangible,
        };
        let mut month = Month::of(date).next();
        for _ in 0..months {
            let amount = computed.due(month)?;
            computed.booked.push((month, amount));
            month = month.next();
        }
        Ok(computed.used(computed.booked.len()).0)
    }

    /// The months from `from` until the asset is fully depreciated.
    fn plan(mut self, from: Month) -> Result<Vec<PlanLine>> {
        let mut lines = Vec::new();
        let Some(date) = self.asset.date else {
            return Ok(lines);
        };
        // A month that is already recorded is not to come.
        let open = self.booked.last().map_or(from, |b| b.0.next());
        let mut month = from.max(open).max(Month::of(date).next());
        let last_event = self.events.iter().map(|e| Month::of(e.date)).max();
        for _ in 0..2 * MAX_MONTHS {
            let amount = self.due(month)?;
            // Nothing changes any more: it is finished, sold, scrapped or left suspended.
            let settled = last_event.is_none_or(|last| month > last);
            // A suspended month stands in the plan with nothing, as in the reference program.
            let suspended = !settled && self.suspended(month) && !self.disposed(month);
            if !amount.is_zero() || suspended {
                if !amount.is_zero() {
                    self.booked.push((month, amount));
                }
                let (remaining, _) = self.left(month.next());
                lines.push(PlanLine {
                    month,
                    amount,
                    remaining,
                });
            }
            if settled && (amount.is_zero() || self.left(month.next()).0 <= Money::ZERO) {
                break;
            }
            month = month.next();
        }
        Ok(lines)
    }
}

pub(crate) fn insert_asset_classes(tx: &Transaction<'_>) -> Result<()> {
    let mut insert = tx.prepare("INSERT INTO asset_class VALUES (?1, ?2, ?3)")?;
    for line in CLASSES.lines().filter(|l| !l.starts_with('#')) {
        let fields: Vec<&str> = line.split('\t').collect();
        if let [code, name, shortest, _] = fields[..] {
            insert.execute(params![code, name, shortest.parse::<u32>().ok()])?;
        }
    }
    Ok(())
}

impl Ledger {
    /// The classes in the order of the catalogue.
    pub fn asset_classes(&self) -> Result<Vec<AssetClass>> {
        let mut statement = self
            .conn
            .prepare("SELECT code, name, years FROM asset_class ORDER BY rowid")?;
        let rows = statement.query_map([], |r| {
            Ok(AssetClass {
                code: r.get(0)?,
                name: r.get(1)?,
                years: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Adds a class, or else changes the one with the same code.
    pub fn save_asset_class(&mut self, actor: &Actor, class: &AssetClass) -> Result<()> {
        let code = required(&class.code, "Cod")?;
        let name = required(&class.name, "Denumire")?;
        if class.years.is_some_and(|y| y == 0 || y > MAX_MONTHS / 12) {
            return Err(Error::OutOfRange("Durata (ani)"));
        }
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO asset_class VALUES (?1, ?2, ?3)
             ON CONFLICT (code) DO UPDATE SET name = ?2, years = ?3",
            params![code, name, class.years],
        )?;
        log(&tx, actor, "salvare clasă de imobilizări", &code)?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_asset_class(&mut self, actor: &Actor, code: &str) -> Result<()> {
        let tx = self.write()?;
        self.find(
            "SELECT code, name FROM asset_class WHERE code = ?1",
            [code],
            "Clasa",
        )?;
        delete_record(
            &tx,
            actor,
            "DELETE FROM asset_class WHERE code = ?1",
            code,
            "ștergere clasă de imobilizări",
            format!("clasa {code}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The life and the accounts that choosing a class fills in.
    pub fn class_defaults(&self, code: &str) -> Result<ClassDefaults> {
        let years: Option<u32> = self
            .conn
            .query_row(
                "SELECT years FROM asset_class WHERE code = ?1",
                [code],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Clasa"))?;
        let years = years.ok_or(Error::Refused(
            "Codul de clasă este un titlu de grupă. Alegeți o clasă cu durată",
        ))?;
        let group = GROUP_ACCOUNTS.iter().find(|g| code.starts_with(g.0));
        Ok(ClassDefaults {
            months: years * 12,
            account: group.map(|g| g.1.parse()).transpose()?,
            depreciation_account: group.map(|g| g.2.parse()).transpose()?,
            expense_account: "6811".parse()?,
        })
    }

    fn histories(&self) -> Result<Vec<History>> {
        // Whole numbers first, by their value, then the other texts.
        let mut statement = self.conn.prepare(
            "SELECT * FROM asset
             ORDER BY number GLOB '*[^0-9]*', CAST(number AS INTEGER), number",
        )?;
        let assets = statement
            .query_map([], asset_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut booked = self.conn.prepare(
            "SELECT d.month, e.amount FROM asset_depreciation d JOIN entry e ON e.id = d.entry
             WHERE d.asset = ?1 ORDER BY d.month",
        )?;
        let mut histories = Vec::with_capacity(assets.len());
        for (asset, opening_months, opening) in assets {
            let rows = booked.query_map([asset.id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Money>(1)?))
            })?;
            let mut months = Vec::new();
            for row in rows {
                let (month, amount) = row?;
                months.push((month.parse()?, amount));
            }
            let intangible = self
                .conn
                .prepare_cached("SELECT 1 FROM asset_flag WHERE asset = ?1 AND intangible")?
                .exists([asset.id])?;
            histories.push(History {
                intangible,
                revaluations: self.revaluations(asset.id)?,
                events: self.counted_events(asset.id)?,
                asset,
                opening,
                opening_months,
                booked: months,
            });
        }
        Ok(histories)
    }

    fn revaluations(&self, asset: i64) -> Result<Vec<Revaluation>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT r.event, r.value_change, r.depreciation_change, r.reserve_change,
                 r.expense_change
             FROM asset_revaluation r JOIN asset_event e ON e.id = r.event WHERE e.asset = ?1",
        )?;
        let rows = statement.query_map([asset], |r| {
            Ok(Revaluation {
                event: r.get(0)?,
                value: r.get(1)?,
                depreciation: r.get(2)?,
                reserve: r.get(3)?,
                expense: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What the revaluations of an asset left on account 105.
    pub(crate) fn revaluation_reserve(&self, asset: i64) -> Result<Money> {
        Ok(self.revaluations(asset)?.iter().map(|r| r.reserve).sum())
    }

    pub(crate) fn has_revaluation(&self) -> Result<bool> {
        Ok(self
            .conn
            .prepare("SELECT 1 FROM asset_revaluation")?
            .exists([])?)
    }

    fn history(&self, id: i64) -> Result<History> {
        self.histories()?
            .into_iter()
            .find(|h| h.asset.id == id)
            .ok_or(Error::UnknownRecord("Imobilizarea"))
    }

    /// The purchases that a modernization can name, newest first.
    pub fn purchase_numbers(&self) -> Result<Vec<PurchaseNumber>> {
        let mut statement = self.conn.prepare(
            "SELECT d.number, d.date, p.name FROM document d JOIN partner p ON p.id = d.partner
             WHERE d.direction = 'in' ORDER BY d.date DESC, d.id DESC LIMIT 500",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(PurchaseNumber {
                number: r.get(0)?,
                date: r.get(1)?,
                supplier: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The assets with their state after everything that is recorded.
    pub fn assets(&self) -> Result<Vec<AssetState>> {
        let month = self.current_month()?;
        self.histories()?
            .into_iter()
            .map(|h| {
                let all = h.booked.len();
                let after = h.booked.last().map_or(month, |b| b.0.next().max(month));
                let (value, months) = h.whole(after);
                let (used, used_months) = h.used(all);
                let used = used + h.restated(after);
                let remaining = value - used;
                let monthly = if remaining <= Money::ZERO || h.disposed(after) {
                    Money::ZERO
                } else {
                    h.rate(after)?.min(remaining)
                };
                let recorded = used;
                let hand_edited = h.hand_edited()?;
                let intangible = h.intangible;
                let mut asset = h.asset;
                asset.remaining = Some(remaining);
                asset.remaining_months = Some(months.saturating_sub(used_months));
                Ok(AssetState {
                    asset,
                    monthly,
                    recorded,
                    inventory: value,
                    hand_edited,
                    intangible,
                })
            })
            .collect()
    }

    /// Adds an asset when `id` is empty, or else changes that one.
    pub fn save_asset(&mut self, actor: &Actor, id: Option<i64>, asset: &Asset) -> Result<Asset> {
        let tx = self.write()?;
        let saved = self.put_asset(&tx, actor, id, asset)?;
        tx.commit()?;
        Ok(saved)
    }

    /// The question of the form about a remaining value or life typed by hand that is not
    /// the computed one. The asset is tried and not kept. Imports do not ask.
    pub fn confirm_hand_value(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        asset: &Asset,
    ) -> Result<()> {
        if asset.remaining.is_none() && asset.remaining_months.is_none() {
            return Ok(());
        }
        let tx = self.write()?;
        let tried = self.put_asset(&tx, actor, id, asset)?;
        if self.history(tried.id)?.hand_edited()? {
            actor.confirm(
                "Valoarea rămasă sau durata rămasă scrisă de mână nu este cea calculată. După \
                 salvare nu se mai pot introduce modernizări, reevaluări și suspendări. \
                 Continuați?"
                    .to_owned(),
            )?;
        }
        Ok(())
    }

    /// `save_asset` with the `Necorp.` box.
    pub fn save_asset_flagged(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        asset: &Asset,
        intangible: bool,
    ) -> Result<Asset> {
        let tx = self.write()?;
        let saved = self.put_asset(&tx, actor, id, asset)?;
        tx.execute(
            "INSERT OR REPLACE INTO asset_flag VALUES (?1, ?2)",
            params![saved.id, intangible],
        )?;
        tx.commit()?;
        Ok(saved)
    }

    /// The inventory number that a new asset is proposed: the next one of the range, or else
    /// the highest whole number and one.
    pub fn next_asset_number(&self, actor: &Actor, year: Option<i32>) -> Result<String> {
        if let Some(year) = year
            && let Some(number) = self.range_number(actor, NumberKind::Asset, year)?
        {
            return Ok(number);
        }
        let next: i64 = self.conn.query_row(
            "SELECT coalesce(max(CAST(number AS INTEGER)), 0) + 1 FROM asset
             WHERE number NOT GLOB '*[^0-9]*'",
            [],
            |r| r.get(0),
        )?;
        Ok(next.to_string())
    }

    /// `save_asset` inside a transaction of the caller.
    pub(crate) fn put_asset(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        id: Option<i64>,
        asset: &Asset,
    ) -> Result<Asset> {
        let old = id.map(|id| self.history(id)).transpose()?;
        let typed = asset.number.trim();
        let number = match &old {
            _ if !typed.is_empty() => typed.to_owned(),
            Some(old) => old.asset.number.clone(),
            None => {
                let year = asset.date.map(|date| date.year());
                self.next_asset_number(actor, year)?
            }
        };
        if number.chars().count() > NUMBER_LENGTH {
            return Err(Error::OutOfRange("Nr. inv."));
        }
        let class = required(&asset.class, "Cod clasă")?;
        let defaults = self.class_defaults(&class)?;
        let mut saved = Asset {
            number,
            name: required(&asset.name, "Denumire")?,
            class,
            months: if asset.months == 0 {
                defaults.months
            } else {
                asset.months
            },
            account: asset.account.clone().or(defaults.account),
            depreciation_account: asset
                .depreciation_account
                .clone()
                .or(defaults.depreciation_account),
            expense_account: asset
                .expense_account
                .clone()
                .or(Some(defaults.expense_account)),
            ..asset.clone()
        };
        let date = saved.date.ok_or(Error::MissingField("Data intrare"))?;
        check_day(date)?;
        if saved.value <= Money::ZERO || saved.value > VALUE_LIMIT {
            return Err(Error::OutOfRange("Valoare intrare"));
        }
        if !(1..=MAX_MONTHS).contains(&saved.months) {
            return Err(Error::OutOfRange("Durată (luni)"));
        }
        for (account, field) in [
            (&saved.account, "Cont"),
            (&saved.depreciation_account, "Cont amortizare"),
            (&saved.expense_account, "Cont cheltuială"),
        ] {
            self.account(account.as_ref().ok_or(Error::MissingField(field))?)?;
        }

        // A revaluation was computed from the value and depreciation of its day.
        if let Some(old) = &old
            && !old.revaluations.is_empty()
            && (saved.value != old.asset.value
                || saved.remaining.is_some()
                || saved.remaining_months.is_some())
        {
            return Err(Error::Refused(
                "Imobilizarea este reevaluată. Valoarea și valoarea rămasă nu se mai modifică",
            ));
        }

        // The typed remaining value and life give what was depreciated outside the program.
        let booked: Money = old.iter().flat_map(|h| h.booked.iter().map(|b| b.1)).sum();
        let count = old
            .as_ref()
            .map_or(0, |h| u32::try_from(h.booked.len()).unwrap_or(u32::MAX));
        let opening = match saved.remaining {
            Some(remaining) if remaining.is_negative() || remaining > saved.value - booked => {
                return Err(Error::OutOfRange("Val. rămasă"));
            }
            Some(remaining) => saved.value - booked - remaining,
            None => old.as_ref().map_or(Money::ZERO, |h| h.opening),
        };
        let opening_months = match saved.remaining_months {
            Some(left) => saved
                .months
                .checked_sub(count)
                .and_then(|free| free.checked_sub(left))
                .ok_or(Error::OutOfRange("Durată rămasă"))?,
            None => old.as_ref().map_or(0, |h| h.opening_months),
        };
        // An asset that was in use before the books has had the depreciation of those months,
        // as SAGA C counts it for a takeover, unless the figures are typed.
        let typed = saved.remaining.is_some() || saved.remaining_months.is_some();
        let untouched = match &old {
            Some(old) => old.booked.is_empty() && !old.hand_edited()?,
            None => true,
        };
        let (opening, opening_months) = match self.start_month()? {
            Some(start) if !typed && untouched => {
                let tried = old.unwrap_or_else(|| History::of(saved.clone()));
                let months = months_before(date, start).min(saved.months);
                (tried.computed(saved.clone(), date, months)?, months)
            }
            _ => (opening, opening_months),
        };
        if opening + booked > saved.value {
            return Err(Error::OutOfRange("Valoare intrare"));
        }

        tx.execute(
            "INSERT INTO asset VALUES (:id, :number, :name, :document, :warehouse, :class, :date,
                 :value, :months, :method, :opening, :opening_months, :account,
                 :depreciation_account, :expense_account)
             ON CONFLICT (id) DO UPDATE SET (number, name, document, warehouse, class, date, value,
                 months, method, opening, opening_months, account, depreciation_account,
                 expense_account)
             = (:number, :name, :document, :warehouse, :class, :date, :value, :months, :method,
                 :opening, :opening_months, :account, :depreciation_account, :expense_account)",
            named_params! {
                ":id": id,
                ":number": saved.number,
                ":name": saved.name,
                ":document": saved.document,
                ":warehouse": saved.warehouse,
                ":class": saved.class,
                ":date": date,
                ":value": saved.value,
                ":months": saved.months,
                ":method": saved.method,
                ":opening": opening,
                ":opening_months": opening_months,
                ":account": saved.account,
                ":depreciation_account": saved.depreciation_account,
                ":expense_account": saved.expense_account,
            },
        )
        .map_err(taken(&saved.number))?;
        saved.id = id.unwrap_or_else(|| tx.last_insert_rowid());
        let action = if id.is_none() {
            "adăugare imobilizare"
        } else {
            "modificare imobilizare"
        };
        let detail = format!("{} {}", saved.number, saved.name);
        log(tx, actor, action, &detail)?;
        Ok(saved)
    }

    pub fn delete_asset(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let (number, name) = self.asset_name(id)?;
        delete_record(
            &tx,
            actor,
            "DELETE FROM asset WHERE id = ?1",
            id,
            "ștergere imobilizare",
            format!("imobilizarea {number} {name}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    fn asset_name(&self, id: i64) -> Result<(String, String)> {
        let sql = "SELECT number, name FROM asset WHERE id = ?1";
        self.find(sql, [id], "Imobilizarea")
    }

    /// Every operation of an asset, validated or not.
    pub fn asset_events(&self, asset: i64) -> Result<Vec<AssetEvent>> {
        self.events_of(asset, false)
    }

    /// The operations that count: the validated ones.
    fn counted_events(&self, asset: i64) -> Result<Vec<AssetEvent>> {
        self.events_of(asset, true)
    }

    pub fn validated_asset_events(&self, asset: i64) -> Result<HashSet<i64>> {
        Ok(self.counted_events(asset)?.iter().map(|e| e.id).collect())
    }

    fn events_of(&self, asset: i64, counted: bool) -> Result<Vec<AssetEvent>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id, asset, kind, date, document, amount, months, note FROM asset_event
             WHERE asset = ?1 AND validated >= ?2 ORDER BY date, id",
        )?;
        let rows = statement.query_map(params![asset, counted], |r| {
            Ok(AssetEvent {
                id: r.get(0)?,
                asset: r.get(1)?,
                kind: r.get(2)?,
                date: r.get(3)?,
                document: r.get(4)?,
                amount: r.get(5)?,
                months: r.get(6)?,
                note: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What is depreciated with the month of a disposal, the accounts and the value.
    pub(crate) fn asset_position(
        &self,
        id: i64,
        month: Month,
    ) -> Result<(Money, Symbol, Symbol, String, Money)> {
        let h = self.history(id)?;
        let (value, _) = h.whole(month.next());
        let (mut held, _) = h.used(h.booked.iter().take_while(|b| b.0 <= month).count());
        held += h.restated(month.next());
        // The month of the disposal is depreciated at its closing.
        if !h.booked.iter().any(|b| b.0 == month) {
            held += h.due(month)?;
        }
        Ok((
            held,
            h.asset
                .depreciation_account
                .ok_or(Error::MissingField("Cont amortizare"))?,
            h.asset.account.ok_or(Error::MissingField("Cont"))?,
            h.asset.name,
            value,
        ))
    }

    /// What an operation needs, against the operations that count.
    fn check_event(&self, actor: &Actor, history: &History, event: &AssetEvent) -> Result<()> {
        self.check_date(actor, event.date)?;
        if history.asset.date.is_some_and(|date| event.date < date) {
            return Err(Error::Refused(
                "Operația nu poate fi înainte de data intrării",
            ));
        }
        // The month of the event keeps its depreciation, unless a suspension takes it; the
        // later ones must be free.
        let month = Month::of(event.date);
        let taken = event.kind == EventKind::Suspension;
        if history
            .booked
            .iter()
            .any(|b| b.0 > month || (taken && b.0 == month))
        {
            return Err(Error::Refused(
                "Există amortizare înregistrată în lunile pe care le atinge operația. \
                 Devalidați-o mai întâi",
            ));
        }
        // A value typed by hand would be lost: the plan would go back to the computed one.
        if matches!(
            event.kind,
            EventKind::Modernization
                | EventKind::Suspension
                | EventKind::RevaluationGross
                | EventKind::RevaluationNet
        ) && history.hand_edited()?
        {
            return Err(Error::Refused(
                "Valoarea rămasă a imobilizării este modificată manual. Modernizările, \
                 reevaluările și suspendările nu se pot introduce",
            ));
        }
        let suspended = history.suspended(Month::of(event.date).next());
        if history
            .events
            .iter()
            .any(|e| matches!(e.kind, EventKind::Scrapping | EventKind::Sale))
        {
            return Err(Error::Refused("Imobilizarea este deja scoasă din evidență"));
        }
        let in_month = |kind: fn(EventKind) -> bool| {
            history
                .events
                .iter()
                .any(|e| kind(e.kind) && Month::of(e.date) == Month::of(event.date))
        };
        if in_month(EventKind::is_revaluation)
            && (event.kind.is_revaluation()
                || matches!(event.kind, EventKind::Scrapping | EventKind::Sale))
        {
            return Err(Error::Refused(
                "Imobilizarea are deja o reevaluare în această lună",
            ));
        }
        match event.kind {
            EventKind::Modernization if event.amount <= Money::ZERO => {
                return Err(Error::OutOfRange("Valoare"));
            }
            EventKind::Suspension if suspended => {
                return Err(Error::Refused("Imobilizarea este deja suspendată"));
            }
            EventKind::Reactivation if !suspended => {
                return Err(Error::Refused("Imobilizarea nu este suspendată"));
            }
            _ => {}
        }
        let revaluation = event.kind.is_revaluation();
        let modernization = event.kind == EventKind::Modernization;
        if modernization
            && !self
                .conn
                .prepare("SELECT 1 FROM document WHERE direction = 'in' AND number = ?1")?
                .exists([event.document.trim()])?
        {
            return Err(Error::Refused(
                "Nu există o intrare cu acest număr. Alegeți factura de modernizare",
            ));
        }
        if revaluation && event.amount <= Money::ZERO {
            return Err(Error::OutOfRange("Valoare justă"));
        }
        if event.amount.is_negative() || event.amount > VALUE_LIMIT || event.months > MAX_MONTHS {
            return Err(Error::OutOfRange("Valoare"));
        }
        Ok(())
    }

    /// Writes down a modernization, a suspension, a reactivation, a revaluation, a scrapping
    /// or a sale. As the reference program, it counts only once it is validated.
    pub fn add_asset_event(&mut self, actor: &Actor, event: &AssetEvent) -> Result<i64> {
        let tx = self.write()?;
        let history = self.history(event.asset)?;
        self.check_event(actor, &history, event)?;
        let modernization = event.kind == EventKind::Modernization;
        let revaluation = event.kind.is_revaluation();
        let priced = modernization || revaluation || event.kind == EventKind::Sale;
        tx.execute(
            "INSERT INTO asset_event
                 (asset, kind, date, document, amount, months, note, validated)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
            params![
                event.asset,
                event.kind,
                event.date,
                event.document.trim(),
                if priced { event.amount } else { Money::ZERO },
                if modernization || revaluation {
                    event.months
                } else {
                    0
                },
                event.note
            ],
        )?;
        let id = tx.last_insert_rowid();
        let detail = format!("{} {}", history.asset.number, event.date);
        log(&tx, actor, "operație imobilizare", &detail)?;
        tx.commit()?;
        Ok(id)
    }

    /// From now on the operation changes the plan; a revaluation is booked. The note of a
    /// disposal is made with `book_disposal`.
    pub fn validate_asset_event(&mut self, actor: &Actor, asset: i64, id: i64) -> Result<()> {
        let tx = self.write()?;
        let history = self.history(asset)?;
        if history.events.iter().any(|e| e.id == id) {
            return Err(Error::Refused("Operația este deja validată"));
        }
        let event = self.event_of(asset, id)?;
        self.check_event(actor, &history, &event)?;
        tx.execute("UPDATE asset_event SET validated = 1 WHERE id = ?1", [id])?;
        if event.kind.is_revaluation() {
            self.book_revaluation(&tx, &history, id, &event)?;
        }
        log(&tx, actor, "validare operație imobilizare", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// Only the last validated operation of an asset can be taken back; its notes go.
    pub fn devalidate_asset_event(&mut self, actor: &Actor, asset: i64, id: i64) -> Result<()> {
        let tx = self.write()?;
        let history = self.history(asset)?;
        let last = history
            .events
            .last()
            .filter(|e| e.id == id)
            .ok_or(Error::Refused(
                "Se devalidează doar ultima operație validată",
            ))?;
        self.check_date(actor, last.date)?;
        if history.booked.iter().any(|b| b.0 > Month::of(last.date)) {
            return Err(Error::Refused(
                "Există amortizare înregistrată după această dată. Devalidați-o mai întâi",
            ));
        }
        tx.execute(
            "DELETE FROM entry WHERE id IN
                 (SELECT entry FROM asset_event_entry WHERE event = ?1)",
            [id],
        )?;
        tx.execute("DELETE FROM asset_revaluation WHERE event = ?1", [id])?;
        tx.execute("UPDATE asset_event SET validated = 0 WHERE id = ?1", [id])?;
        log(
            &tx,
            actor,
            "devalidare operație imobilizare",
            &id.to_string(),
        )?;
        tx.commit()?;
        Ok(())
    }

    fn event_of(&self, asset: i64, id: i64) -> Result<AssetEvent> {
        self.asset_events(asset)?
            .into_iter()
            .find(|e| e.id == id)
            .ok_or(Error::UnknownRecord("Operația"))
    }

    /// Fixes what a revaluation changes and books it: the surplus on 105, after taking
    /// back an earlier expense on 755, and a loss on the reserve first and then on 655.
    fn book_revaluation(
        &self,
        tx: &Transaction<'_>,
        history: &History,
        id: i64,
        event: &AssetEvent,
    ) -> Result<()> {
        let month = Month::of(event.date);
        // The depreciation of the earlier months is part of the value that is revalued.
        let mut earlier = history
            .asset
            .date
            .ok_or(Error::MissingField("Data intrare"))?
            .checked_add_months(chrono::Months::new(1))
            .map(Month::of)
            .ok_or(Error::InvalidPeriod)?
            .max(self.require_start()?);
        while earlier < month {
            if !history.booked.iter().any(|b| b.0 == earlier) && !history.due(earlier)?.is_zero() {
                return Err(Error::Refused(
                    "Înregistrați mai întâi amortizarea până în luna anterioară reevaluării",
                ));
            }
            earlier = earlier.next();
        }
        let (value, _) = history.whole(month.next());
        let (mut held, _) =
            history.used(history.booked.iter().take_while(|b| b.0 <= month).count());
        held += history.restated(month.next());
        if !history.booked.iter().any(|b| b.0 == month) {
            held += history.due(month)?;
        }
        // The typed value: the new gross value, or else the new net value.
        let fair = event.amount;
        let net = value - held;
        let (new_value, new_held) = if event.kind == EventKind::RevaluationGross {
            if net <= Money::ZERO {
                return Err(Error::Refused(
                    "Imobilizarea este amortizată integral. Folosiți reevaluarea netă",
                ));
            }
            // The depreciation changes in the same proportion as the value.
            (fair, held.scaled(fair.bani(), value.bani())?)
        } else {
            (fair, Money::ZERO)
        };
        let surplus = new_value - new_held - net;
        if surplus.is_zero() {
            return Err(Error::Refused("Reevaluarea nu schimbă valoarea"));
        }
        let reserve: Money = history.revaluations.iter().map(|r| r.reserve).sum();
        let expense: Money = history.revaluations.iter().map(|r| r.expense).sum();
        let (income, loss, from_reserve);
        if surplus > Money::ZERO {
            income = surplus.min(expense.max(Money::ZERO));
            loss = Money::ZERO;
            from_reserve = Money::ZERO;
        } else {
            income = Money::ZERO;
            from_reserve = (-surplus).min(reserve.max(Money::ZERO));
            loss = -surplus - from_reserve;
        }
        let reserve_change = if surplus > Money::ZERO {
            surplus - income
        } else {
            -from_reserve
        };
        tx.execute(
            "INSERT INTO asset_revaluation VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                id,
                new_value - value,
                new_held - held,
                reserve_change,
                loss - income
            ],
        )?;

        let asset = history.asset.account.clone();
        let asset = asset.ok_or(Error::MissingField("Cont"))?;
        let depreciation = history.asset.depreciation_account.clone();
        let depreciation = depreciation.ok_or(Error::MissingField("Cont amortizare"))?;
        let reserves: Symbol = "105".parse()?;
        let name = &history.asset.name;
        let first = format!("Reevaluare imob. {name}");
        let second = format!("Reevaluare amort. imob. {name}");
        let expensed = format!("Nedeductibil reevaluare {name}");
        let mut lines: Vec<(&Symbol, &Symbol, Money, &str)> = Vec::new();
        // A positive change debits the first account and credits the second.
        let mut change = |debit, credit, amount: Money, text| {
            if amount > Money::ZERO {
                lines.push((debit, credit, amount, text));
            } else if amount < Money::ZERO {
                lines.push((credit, debit, -amount, text));
            }
        };
        let income_account: Symbol = "755".parse()?;
        let expense_account: Symbol = "655".parse()?;
        if event.kind == EventKind::RevaluationGross {
            change(&asset, &reserves, new_value - value, &first);
            change(&reserves, &depreciation, new_held - held, &second);
            change(&reserves, &income_account, income, &first);
            change(&expense_account, &reserves, loss, &expensed);
        } else {
            change(&depreciation, &asset, held, &first);
            // A decrease takes the reserve first; the rest is an expense (OMFP 1802/2014).
            change(&asset, &reserves, surplus.max(-from_reserve), &second);
            change(&reserves, &income_account, income, &first);
            change(&expense_account, &asset, loss, &expensed);
        }
        for (debit, credit, amount, text) in lines {
            self.check_pair(debit, credit)?;
            let entry = insert_entry(
                tx,
                &NewEntry {
                    date: event.date,
                    document: event.document.clone(),
                    debit: debit.clone(),
                    credit: credit.clone(),
                    amount,
                    explanation: text.to_owned(),
                    kind: "Diverse".to_owned(),
                },
                None,
            )?;
            tx.execute("INSERT INTO asset_event_entry VALUES (?1, ?2)", [id, entry])?;
        }
        Ok(())
    }

    /// What a revaluation added to the value left of the asset.
    pub(crate) fn revaluation_change(&self, event: i64) -> Result<Money> {
        Ok(self.conn.query_row(
            "SELECT value_change - depreciation_change FROM asset_revaluation WHERE event = ?1",
            [event],
            |r| r.get(0),
        )?)
    }

    /// Deletes an operation that is not validated.
    pub fn delete_asset_event(&mut self, actor: &Actor, asset: i64, id: i64) -> Result<()> {
        let tx = self.write()?;
        if self.validated_asset_events(asset)?.contains(&id) {
            return Err(Error::Refused("Devalidați mai întâi operația"));
        }
        let event = self.event_of(asset, id)?;
        tx.execute("DELETE FROM asset_event WHERE id = ?1", [event.id])?;
        log(&tx, actor, "ștergere operație imobilizare", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// `Plan amortizare` from the current month on.
    pub fn asset_plan(&self, id: i64) -> Result<Vec<PlanLine>> {
        let month = self.current_month()?;
        self.history(id)?.plan(month)
    }

    /// The plan of all assets together (`Societate`).
    pub fn company_plan(&self) -> Result<Vec<PlanLine>> {
        let month = self.current_month()?;
        let mut total: Vec<PlanLine> = Vec::new();
        for history in self.histories()? {
            for line in history.plan(month)? {
                match total.binary_search_by_key(&line.month, |l| l.month) {
                    Ok(at) => {
                        total[at].amount += line.amount;
                        total[at].remaining += line.remaining;
                    }
                    Err(at) => total.insert(at, line),
                }
            }
        }
        Ok(total)
    }

    /// The assets held at a date, with the depreciation recorded until its month.
    pub fn asset_register(&self, date: NaiveDate) -> Result<Vec<RegisterRow>> {
        let mut rows = self.asset_register_all(date)?;
        rows.retain(|r| r.gone.is_none());
        Ok(rows)
    }

    /// The lines of a validated purchase on accounts of fixed assets, as new assets: the reference program
    /// offers them after "Validez". What is already in the list is left out, and so is what is
    /// not depreciated: land, assets in progress, advances, financial assets.
    pub fn asset_suggestions(&self, document: i64) -> Result<Vec<AssetSuggestion>> {
        let source = self.document(document)?;
        if source.header.direction != Direction::In || !source.validated {
            return Ok(Vec::new());
        }
        let known = "SELECT 1 FROM asset WHERE name = ?1 AND document = ?2 AND date = ?3";
        let mut known = self.conn.prepare(known)?;
        let lines = self.lines(document)?;
        let mut found = Vec::new();
        for (line, value) in lines.iter().zip(line_costs(&lines)?) {
            let account = line.account.as_str();
            // Land has no depreciation.
            let tangible = account.starts_with("21") && !account.starts_with("2111");
            let intangible = account.starts_with("20");
            let header = &source.header;
            if !(tangible || intangible)
                || value <= Money::ZERO
                || known.exists(params![line.name, header.number, header.date])?
            {
                continue;
            }
            found.push(AssetSuggestion {
                name: line.name.clone(),
                document: header.number.clone(),
                date: header.date,
                value,
                account: line.account.clone(),
                warehouse: line.warehouse,
                intangible,
            });
        }
        Ok(found)
    }

    /// `Registrul imobilizărilor` at a date, also with what was sold or scrapped by then.
    pub fn asset_register_all(&self, date: NaiveDate) -> Result<Vec<RegisterRow>> {
        let month = Month::of(date);
        let after = month.next();
        let mut rows = Vec::new();
        for h in self.histories()? {
            let (Some(entered), Some(account)) = (h.asset.date, h.asset.account.clone()) else {
                continue;
            };
            if entered > date {
                continue;
            }
            let gone = h.events.iter().find(|e| {
                e.date <= date && matches!(e.kind, EventKind::Scrapping | EventKind::Sale)
            });
            let gone = gone.map(|e| e.date);
            let (value, months) = h.whole(after);
            let (recorded, used_months) =
                h.used(h.booked.iter().take_while(|b| b.0 <= month).count());
            let recorded = recorded + h.restated(after);
            let remaining = value - recorded;
            let monthly = if gone.is_some() || remaining <= Money::ZERO {
                Money::ZERO
            } else {
                h.rate(after)?.min(remaining)
            };
            let modernized = h
                .before(after)
                .filter(|e| e.kind == EventKind::Modernization)
                .map(|e| e.amount)
                .sum();
            let hand_edited = h.hand_edited()?;
            rows.push(RegisterRow {
                intangible: h.intangible,
                hand_edited,
                number: h.asset.number,
                name: h.asset.name,
                class: h.asset.class,
                date: entered,
                account,
                value,
                months,
                recorded,
                remaining,
                document: h.asset.document,
                warehouse: h.asset.warehouse,
                method: h.asset.method,
                depreciation_account: h.asset.depreciation_account,
                entry: h.asset.value,
                modernized,
                monthly,
                months_left: months.saturating_sub(used_months),
                gone,
            });
        }
        Ok(rows)
    }

    /// The assets that the company had at some time in a period, with what moved them.
    pub(crate) fn asset_movements(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<Movement>> {
        let histories = self.histories()?;
        Ok(histories
            .iter()
            .filter_map(|h| h.movement(from, to))
            .collect())
    }

    /// What the closing of a month books for each asset.
    pub(crate) fn depreciation_of(&self, month: Month) -> Result<Vec<(Asset, Money)>> {
        let mut due = Vec::new();
        for history in self.histories()? {
            let amount = history.due(month)?;
            if !amount.is_zero() {
                due.push((history.asset, amount));
            }
        }
        Ok(due)
    }

    /// Whether the depreciation step of a month has something to say: an asset that
    /// entered by then and is not finished.
    pub(crate) fn depreciation_expected(&self, month: Month) -> Result<bool> {
        Ok(self.histories()?.iter().any(|h| {
            h.asset.date.is_some_and(|d| Month::of(d) <= month)
                && !h.disposed(month)
                && h.left(month).0 > Money::ZERO
        }))
    }
}

/// The asset with the months and the value depreciated outside the program.
fn asset_from_row(row: &Row<'_>) -> rusqlite::Result<(Asset, u32, Money)> {
    let asset = Asset {
        id: row.get("id")?,
        number: row.get("number")?,
        name: row.get("name")?,
        document: row.get("document")?,
        warehouse: row.get("warehouse")?,
        class: row.get("class")?,
        date: row.get("date")?,
        value: row.get("value")?,
        months: row.get("months")?,
        method: row.get("method")?,
        account: row.get("account")?,
        depreciation_account: row.get("depreciation_account")?,
        expense_account: row.get("expense_account")?,
        remaining: None,
        remaining_months: None,
    };
    Ok((asset, row.get("opening_months")?, row.get("opening")?))
}
