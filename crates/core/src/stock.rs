//! The stock of quantity-value warehouses. Nothing is kept: lots, costs and the entries of
//! the month closing are computed from the validated documents, so a late document changes
//! the costs of the ones after it.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};

use chrono::NaiveDate;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::catalog::{Item, ItemType, Warehouse, WarehouseKind};
use crate::closing::Step;
use crate::decimal::{Percent, Price, Quantity, divide};
use crate::document::{Direction, line_costs};
use crate::ledger::{Ledger, StockMethod};
use crate::lots::Lines;
use crate::money::Money;
use crate::period::Month;
use crate::sale_take::{Booked, KeptSale};
use crate::stock_rules::CountType;
use crate::{Error, Result};

/// The place of the inventory objects given in use.
pub(crate) const IN_USE: i64 = 0;

/// The stock operations other than purchases and sales.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StockKind {
    Opening,
    Transfer,
    Consumption,
    Production,
    Count,
    Use,
    Scrap,
    Disassembly,
    Special,
    Adjustment,
    Price,
}

impl StockKind {
    pub(crate) const fn code(self) -> &'static str {
        match self {
            StockKind::Opening => "opening",
            StockKind::Transfer => "transfer",
            StockKind::Consumption => "consumption",
            StockKind::Production => "production",
            StockKind::Count => "count",
            StockKind::Use => "use",
            StockKind::Scrap => "scrap",
            StockKind::Disassembly => "disassembly",
            StockKind::Special => "special",
            StockKind::Adjustment => "adjustment",
            StockKind::Price => "price",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            StockKind::Opening => "Stoc inițial",
            StockKind::Transfer => "Transfer",
            StockKind::Consumption => "Bon de consum",
            StockKind::Production => "Producție",
            StockKind::Count => "Inventariere",
            StockKind::Use => "Dare în folosință",
            StockKind::Scrap => "Casare",
            StockKind::Disassembly => "Dezmembrare",
            StockKind::Special => "Operație specială",
            StockKind::Adjustment => "Reglare descărcare",
            StockKind::Price => "Schimbare preț",
        }
    }
}

impl FromSql for StockKind {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        use StockKind::*;
        let code = value.as_str()?;
        [
            Opening,
            Transfer,
            Consumption,
            Production,
            Count,
            Use,
            Scrap,
            Disassembly,
            Special,
            Adjustment,
            Price,
        ]
        .into_iter()
        .find(|kind| kind.code() == code)
        .ok_or(FromSqlError::InvalidType)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    Purchase,
    Sale,
    Stock(StockKind),
}

impl Source {
    pub const fn label(self) -> &'static str {
        match self {
            Source::Purchase => "Intrare",
            Source::Sale => "Ieșire",
            Source::Stock(kind) => kind.label(),
        }
    }
}

/// The value of some pieces: their cost and, at sale price, the markup and VAT on top.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Value {
    pub cost: Money,
    pub markup: Money,
    pub vat: Money,
}

impl Value {
    pub(crate) fn cost(cost: Money) -> Self {
        Value {
            cost,
            ..Value::default()
        }
    }

    /// The markup is what the sale value holds above the cost and the VAT.
    pub(crate) fn split(cost: Money, retail: Option<(Money, Money)>) -> Self {
        retail.map_or_else(
            || Value::cost(cost),
            |(retail, vat)| Value {
                cost,
                markup: retail - vat - cost,
                vat,
            },
        )
    }

    pub fn total(self) -> Money {
        self.cost + self.markup + self.vat
    }

    /// The share of `part` pieces out of `of`. All of them take all of the value.
    fn portion(self, part: i64, of: i64) -> Result<Self> {
        if part == of {
            return Ok(self);
        }
        Ok(Value {
            cost: self.cost.scaled(part, of)?,
            markup: self.markup.scaled(part, of)?,
            vat: self.vat.scaled(part, of)?,
        })
    }
}

impl Add for Value {
    type Output = Value;
    fn add(self, other: Value) -> Value {
        Value {
            cost: self.cost + other.cost,
            markup: self.markup + other.markup,
            vat: self.vat + other.vat,
        }
    }
}

impl Neg for Value {
    type Output = Value;
    fn neg(self) -> Value {
        Value {
            cost: -self.cost,
            markup: -self.markup,
            vat: -self.vat,
        }
    }
}

impl Sub for Value {
    type Output = Value;
    fn sub(self, other: Value) -> Value {
        self + -other
    }
}

impl AddAssign for Value {
    fn add_assign(&mut self, other: Value) {
        *self = *self + other;
    }
}

impl SubAssign for Value {
    fn sub_assign(&mut self, other: Value) {
        *self = *self - other;
    }
}

/// The line that brought pieces in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    /// A line of a purchase or sale.
    Trade(i64),
    /// A line of a stock document.
    Stock(i64),
    /// The product of a production.
    Product(i64),
    /// Not a receipt: a pick of the pieces whose receipts were mixed by an average cost.
    Mixed,
    /// Not a receipt: a pick of the pieces that have no lot, of an item followed by lot.
    Loose,
}

impl Origin {
    fn of(source: Source, document: i64, line: i64) -> Self {
        match source {
            Source::Purchase | Source::Sale => Origin::Trade(line),
            Source::Stock(_) if line == 0 => Origin::Product(document),
            Source::Stock(_) => Origin::Stock(line),
        }
    }

    pub(crate) fn key(self) -> String {
        match self {
            Origin::Trade(id) => format!("t{id}"),
            Origin::Stock(id) => format!("s{id}"),
            Origin::Product(id) => format!("p{id}"),
            Origin::Mixed => "m0".to_owned(),
            Origin::Loose => "l0".to_owned(),
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        let (kind, id) = text.split_at_checked(1)?;
        let id = id.parse().ok()?;
        match kind {
            "t" => Some(Origin::Trade(id)),
            "s" => Some(Origin::Stock(id)),
            "p" => Some(Origin::Product(id)),
            "m" => Some(Origin::Mixed),
            "l" => Some(Origin::Loose),
            _ => None,
        }
    }
}

/// What tells the pieces of a lot from all the others in the same place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct LotKey {
    pub receipt: Option<Origin>,
    /// The line that brought them to this place: pieces of one receipt can come by several
    /// transfers. Empty once the average cost mixed the receipts.
    pub arrival: Option<Origin>,
    pub lot: Option<i64>,
}

/// Pieces that came in together. Quantities are in thousandths.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lot {
    pub date: NaiveDate,
    pub quantity: i64,
    pub value: Value,
    /// Empty once the average cost mixed the receipts.
    pub origin: Option<Origin>,
    /// The line that brought them to this place. Empty like `origin`.
    pub arrival: Option<Origin>,
    /// The lot that the user named, for an item followed by lot.
    pub tag: Option<i64>,
}

impl Lot {
    fn key(&self) -> LotKey {
        LotKey {
            receipt: self.origin,
            arrival: self.arrival,
            lot: self.tag,
        }
    }
}

/// Pieces that an issue took, and where they came from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Taken {
    pub origin: Option<Origin>,
    pub arrival: Option<Origin>,
    pub tag: Option<i64>,
    pub quantity: Quantity,
    pub value: Value,
}

/// What the user picked for a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Pick {
    pub lot: Option<i64>,
    pub receipt: Option<Origin>,
}

impl Pick {
    fn allows(self, lot: &Lot) -> bool {
        self.lot.is_none_or(|tag| lot.tag == Some(tag))
            && match self.receipt {
                None => true,
                Some(Origin::Mixed) => lot.origin.is_none(),
                Some(Origin::Loose) => lot.tag.is_none(),
                receipt => lot.origin == receipt,
            }
    }
}

/// The pieces of a line that go with one pick, when the line has more than one.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Share {
    pub pick: Pick,
    pub quantity: i64,
}

/// What a movement did to one lot or receipt, both without a sign.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Part {
    pub lot: Option<i64>,
    /// The receipt that all these pieces came with.
    pub origin: Option<Origin>,
    pub quantity: i64,
    pub value: Value,
}

/// What a movement says besides quantity and value.
#[derive(Debug, Clone, Default)]
struct Trace {
    lot: Option<i64>,
    /// One for each pick of the line, and one for what none of them covers.
    parts: Vec<Part>,
    /// The quantities of the picks do not make the quantity of the line.
    uneven: bool,
    /// Some pieces were taken without any pick.
    unnamed: bool,
    from: Vec<Taken>,
    /// The receipt that the movement made.
    receipt: Option<Origin>,
    /// There was more than one receipt to take from and none was picked.
    unchosen: bool,
    /// The picked lot or receipt did not have all the pieces.
    missing: bool,
    /// The pieces of the lot that a count line was compared with.
    compared: Option<i64>,
    /// The pieces are those of the validation of a sale.
    kept: bool,
}

/// The stock of one item in one warehouse.
#[derive(Debug, Default)]
pub(crate) struct Pile {
    pub lots: VecDeque<Lot>,
    /// Pieces taken beyond the stock, and the value they were given.
    missing: i64,
    owed: Value,
    /// Value that no lot holds, left by negative stock, returns and adjustments.
    rest: Value,
    received: Option<(Value, i64)>,
    issued: Option<(Value, i64)>,
    /// Pieces that validated sales further on took: no issue before them takes these.
    held_back: BTreeMap<LotKey, i64>,
}

impl Pile {
    pub fn quantity(&self) -> i64 {
        self.lots.iter().map(|l| l.quantity).sum::<i64>() - self.missing
    }

    pub fn value(&self) -> Value {
        let lots = self
            .lots
            .iter()
            .fold(Value::default(), |sum, l| sum + l.value);
        lots - self.owed + self.rest
    }

    fn held(&self, pick: Pick) -> i64 {
        self.lots
            .iter()
            .enumerate()
            .filter(|(_, l)| pick.allows(l))
            .map(|(at, _)| self.free(at))
            .sum()
    }

    /// The pieces of a lot that no later sale holds.
    fn free(&self, at: usize) -> i64 {
        let Some(lot) = self.lots.get(at) else {
            return 0;
        };
        let held = self.held_back.get(&lot.key()).copied().unwrap_or(0);
        (lot.quantity - held).max(0)
    }

    /// The pieces of one lot that are in stock.
    fn tagged(&self, tag: i64) -> i64 {
        self.lots
            .iter()
            .filter(|l| l.tag == Some(tag))
            .map(|l| l.quantity)
            .sum()
    }

    fn receive(&mut self, method: StockMethod, new: Lot) -> Result<()> {
        let (mut quantity, mut value) = (new.quantity, new.value);
        if quantity > 0 {
            self.received = Some((value, quantity));
        }
        // Pieces already taken are covered first.
        if self.missing > 0 {
            let covered = quantity.min(self.missing);
            let owed = self.owed.portion(covered, self.missing)?;
            let part = value.portion(covered, quantity)?;
            self.missing -= covered;
            self.owed -= owed;
            self.rest += part - owed;
            quantity -= covered;
            value -= part;
        }
        if quantity == 0 {
            self.rest += value;
            return Ok(());
        }
        let average = method == StockMethod::Average;
        let same = |l: &&mut Lot| {
            if average {
                l.tag == new.tag
            } else {
                l.key() == new.key()
            }
        };
        match self.lots.iter_mut().find(same) {
            Some(lot) => {
                lot.quantity += quantity;
                lot.value += value;
                if average {
                    (lot.origin, lot.arrival) = (None, None);
                }
            }
            None => self.lots.push_back(Lot {
                quantity,
                value,
                ..new
            }),
        }
        Ok(())
    }

    /// Takes pieces out. The missing ones cost the last received price.
    fn issue(
        &mut self,
        method: StockMethod,
        quantity: i64,
        fallback: Option<(Value, i64)>,
        pick: Pick,
        from: &mut Vec<Taken>,
    ) -> Result<Value> {
        let mut taken = Value::default();
        let mut wanted = quantity;
        while wanted > 0 {
            let mut allowed = self
                .lots
                .iter()
                .enumerate()
                .filter(|(at, l)| pick.allows(l) && self.free(*at) > 0)
                .map(|(at, _)| at);
            let at = if method == StockMethod::Lifo {
                allowed.next_back()
            } else {
                allowed.next()
            };
            let Some(at) = at else { break };
            let free = self.free(at);
            let Some(lot) = self.lots.get_mut(at) else {
                break;
            };
            let part = wanted.min(free);
            let value = lot.value.portion(part, lot.quantity)?;
            lot.quantity -= part;
            lot.value -= value;
            taken += value;
            wanted -= part;
            from.push(Taken {
                origin: lot.origin,
                arrival: lot.arrival,
                tag: lot.tag,
                quantity: Quantity::from_units(part),
                value,
            });
            if lot.quantity == 0 {
                self.lots.remove(at);
            }
        }
        if wanted > 0 {
            let price = match self.received.or(fallback) {
                Some((value, of)) => value.portion(wanted, of)?,
                None => Value::default(),
            };
            self.missing += wanted;
            self.owed += price;
            taken += price;
        }
        // No pieces left means no value left.
        if self.lots.is_empty() && self.missing == 0 {
            taken += self.rest;
            self.rest = Value::default();
        }
        self.issued = Some((taken, quantity));
        Ok(taken)
    }

    /// Takes for a validated sale what it took before. The pieces come from their receipts, at
    /// the value these have now. Where the average had mixed the receipts, or one is gone, they
    /// keep the value of that day, and the difference stays with the stock that is left.
    /// The value without pieces that the sale took with the last ones stays its own too.
    fn issue_kept(
        &mut self,
        method: StockMethod,
        quantity: i64,
        fallback: Option<(Value, i64)>,
        kept: &KeptSale,
        from: &mut Vec<Taken>,
    ) -> Result<Value> {
        for keep in &kept.parts {
            if let Some(held) = self.held_back.get_mut(&keep.key) {
                *held -= keep.quantity;
            }
        }
        let mut taken = Value::default();
        let mut wanted = quantity;
        // Some pieces are charged otherwise than what they are worth now.
        let mut apart = false;
        let mut gone = (0, Value::default());
        for keep in &kept.parts {
            let want = wanted.min(keep.quantity);
            if want <= 0 {
                continue;
            }
            let LotKey { receipt, lot, .. } = keep.key;
            let find = |same: &dyn Fn(&Lot) -> bool| self.lots.iter().position(same);
            // Of the same receipt also where another transfer brought the pieces.
            let at = find(&|l| l.key() == keep.key)
                .or_else(|| find(&|l| l.tag == lot && l.origin.is_some() && l.origin == receipt))
                .or_else(|| find(&|l| l.tag == lot && l.arrival.is_none()));
            let got = at.map_or(0, |at| want.min(self.free(at)));
            if got > 0
                && let Some(at) = at
                && let Some(lot) = self.lots.get_mut(at)
            {
                let worth = lot.value.portion(got, lot.quantity)?;
                let charged = if lot.origin.is_some() {
                    worth
                } else {
                    keep.value.portion(got, keep.quantity)?
                };
                lot.quantity -= got;
                lot.value -= worth;
                self.rest += worth - charged;
                apart |= worth != charged;
                taken += charged;
                from.push(Taken {
                    origin: lot.origin,
                    arrival: lot.arrival,
                    tag: lot.tag,
                    quantity: Quantity::from_units(got),
                    value: charged,
                });
                if lot.quantity == 0 {
                    self.lots.remove(at);
                }
            }
            // What its own receipt no longer has comes from other receipts, below.
            if got < want {
                gone.0 += want - got;
                gone.1 += keep.value.portion(want - got, keep.quantity)?;
            }
            wanted -= want;
        }
        if gone.0 > 0 {
            let before = from.len();
            let own = self.issue(method, gone.0, fallback, Pick::default(), from)?;
            self.rest += own - gone.1;
            apart = true;
            taken += gone.1;
            let mut left = (gone.0, gone.1);
            for one in from.iter_mut().skip(before) {
                let units = one.quantity.units();
                one.value = left.1.portion(units, left.0)?;
                left = (left.0 - units, left.1 - one.value);
            }
        }
        // What the sale did not have then is taken by the method.
        if wanted > 0 {
            taken += self.issue(method, wanted, fallback, Pick::default(), from)?;
        }
        taken += kept.leftover;
        self.rest -= kept.leftover;
        if !apart && self.lots.is_empty() && self.missing == 0 {
            taken += self.rest;
            self.rest = Value::default();
        }
        self.issued = Some((taken, quantity));
        Ok(taken)
    }

    /// The value of pieces at the price of the last issue, or else of the last receipt.
    fn unit(&self, quantity: i64, fallback: Option<(Value, i64)>) -> Result<Value> {
        match self.issued.or(self.received).or(fallback) {
            Some((value, of)) if of != 0 => value.portion(quantity, of),
            _ => Ok(Value::default()),
        }
    }

    /// Drops what the books held, or what they held of one lot, before a count replaces it.
    fn forget(&mut self, tag: Option<i64>) {
        self.lots.retain(|l| tag.is_some() && l.tag != tag);
        self.missing = 0;
        self.owed = Value::default();
        self.rest = Value::default();
    }

    /// The cost of the pieces of one lot that are in stock.
    fn tagged_cost(&self, tag: i64) -> Money {
        self.lots
            .iter()
            .filter(|l| l.tag == Some(tag))
            .map(|l| l.value.cost)
            .sum()
    }

    /// Spreads a change of value over the lots, or over those of one tag, or keeps it when
    /// no lot is left.
    fn revalue(&mut self, mut left: Value, only: Option<i64>) -> Result<()> {
        let wanted = |l: &Lot| only.is_none() || l.tag == only;
        let mut pieces: i64 = self
            .lots
            .iter()
            .filter(|l| wanted(l))
            .map(|l| l.quantity)
            .sum();
        for lot in self.lots.iter_mut().filter(|l| wanted(l)) {
            let share = left.portion(lot.quantity, pieces)?;
            lot.value += share;
            left -= share;
            pieces -= lot.quantity;
        }
        self.rest += left;
        Ok(())
    }

    /// Spreads the change of the sale value over the lots.
    fn reprice(&mut self, retail: Money, rate: Percent) -> Result<()> {
        let old = self.value();
        let vat = retail.scaled(rate.units(), 10_000 + rate.units())?;
        let mut left = Value {
            cost: Money::ZERO,
            markup: retail - vat - old.cost - old.markup,
            vat: vat - old.vat,
        };
        let mut pieces: i64 = self.lots.iter().map(|l| l.quantity).sum();
        for lot in &mut self.lots {
            let share = left.portion(lot.quantity, pieces)?;
            lot.value += share;
            left -= share;
            pieces -= lot.quantity;
        }
        Ok(())
    }
}

/// What one line did to the stock of one item in one warehouse.
#[derive(Debug, Clone)]
pub struct Movement {
    pub date: NaiveDate,
    pub source: Source,
    /// The id of the purchase or sale, or of the stock document.
    pub document: i64,
    pub line: i64,
    pub number: String,
    pub partner: String,
    pub warehouse: i64,
    pub item: i64,
    /// The change of the quantity and of the value.
    pub quantity: Quantity,
    pub value: Value,
    /// The quantity before the line.
    pub before: Quantity,
    /// The book quantity that the line shows: for a counted lot, the pieces of that lot.
    pub compared: Quantity,
    /// The value without VAT of a sale line.
    pub sale: Money,
    pub(crate) lot: Option<i64>,
    pub(crate) from: Vec<Taken>,
    pub(crate) receipt: Option<Origin>,
    /// Of an issue at average cost: the average that the pieces had.
    pub(crate) average: Option<Price>,
    /// What it did to each lot or receipt, when the line names more than one.
    pub(crate) parts: Vec<Part>,
    pub(crate) uneven: bool,
    pub(crate) unnamed: bool,
    pub(crate) unchosen: bool,
    pub(crate) missing: bool,
}

impl Movement {
    /// Whether some of the pieces that came in are of no named lot.
    pub(crate) fn without_lot(&self) -> bool {
        if self.parts.is_empty() {
            self.lot.is_none()
        } else {
            self.parts.iter().any(|p| p.lot.is_none())
        }
    }

    /// The pieces that the movement brought to a lot, or to one receipt of it.
    pub(crate) fn brought(&self, pick: Pick) -> i64 {
        let any = matches!(pick.receipt, None | Some(Origin::Loose));
        let same = |lot, origin| pick.lot == lot && (any || pick.receipt == origin);
        let units = self.quantity.units().max(0);
        if units == 0 || self.parts.is_empty() {
            return if same(self.lot, self.receipt) {
                units
            } else {
                0
            };
        }
        let own = self.parts.iter().filter(|p| same(p.lot, p.origin));
        own.map(|p| p.quantity).sum()
    }

    /// The movement once for each lot that it touched, for the reports that name the lot.
    pub(crate) fn by_lot(&self) -> Result<Vec<Movement>> {
        let mut sums: Vec<(Option<i64>, i64, Value)> = Vec::new();
        for part in &self.parts {
            match sums.iter_mut().find(|s| s.0 == part.lot) {
                Some(sum) => {
                    sum.1 += part.quantity;
                    sum.2 += part.value;
                }
                None => sums.push((part.lot, part.quantity, part.value)),
            }
        }
        // Without a pick the pieces can still have come from lots, as for a stocktaking.
        if self.parts.is_empty() && self.lot.is_none() && self.from.iter().any(|t| t.tag.is_some())
        {
            for taken in &self.from {
                match sums.iter_mut().find(|s| s.0 == taken.tag) {
                    Some(sum) => {
                        sum.1 += taken.quantity.units();
                        sum.2 += taken.value;
                    }
                    None => sums.push((taken.tag, taken.quantity.units(), taken.value)),
                }
            }
            let beyond = self.quantity.units().abs() - sums.iter().map(|s| s.1).sum::<i64>();
            if beyond > 0 {
                sums.push((None, beyond, Value::default()));
            }
        }
        if sums.len() < 2 {
            let lot = sums.first().map_or(self.lot, |s| s.0);
            return Ok(vec![Movement {
                lot,
                ..self.clone()
            }]);
        }
        let out = self.quantity.units() < 0;
        let sign = |value: Value| if out { -value } else { value };
        let known = sums.iter().fold(Value::default(), |sum, s| sum + s.2);
        let exact = sign(known) == self.value;
        let mut left = (self.quantity.units().abs(), self.value, self.sale);
        let mut split = Vec::with_capacity(sums.len());
        for (lot, quantity, value) in sums {
            let value = if exact {
                sign(value)
            } else {
                left.1.portion(quantity, left.0)?
            };
            let sale = left.2.scaled(quantity, left.0)?;
            left = (left.0 - quantity, left.1 - value, left.2 - sale);
            split.push(Movement {
                lot,
                quantity: Quantity::from_units(if out { -quantity } else { quantity }),
                value,
                sale,
                from: self.from.iter().filter(|t| t.tag == lot).copied().collect(),
                parts: Vec::new(),
                ..self.clone()
            });
        }
        Ok(split)
    }

    /// How many pieces the line took beyond the stock.
    pub(crate) fn shortage(&self) -> i64 {
        let after = self.before.units() + self.quantity.units();
        (-after).clamp(0, (-self.quantity.units()).max(0))
    }
}

/// An entry that the stock step of the month closing books.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Posting {
    #[serde(skip)]
    pub(crate) from: (Source, i64),
    /// A transfer between equal stock accounts, booked only when the company wants it.
    #[serde(skip)]
    pub(crate) optional: bool,
    pub date: NaiveDate,
    pub document: String,
    pub debit: Symbol,
    pub credit: Symbol,
    pub amount: Money,
    pub explanation: String,
}

#[derive(Debug, Clone)]
pub(crate) enum Action {
    /// A receipt that its document books.
    Receive(Value),
    /// A receipt at a cost, booked against the expense account or the given one.
    Load(Money, Option<SaleTerms>),
    Issue,
    /// Takes out all the pieces, when the stock moves to the intermittent inventory.
    Empty,
    /// A change of VAT payer: all the pieces go out and come back at another cost.
    Rebase {
        numerator: i64,
        denominator: i64,
        terms: Option<SaleTerms>,
    },
    /// Pieces that a customer gives back.
    Refund,
    /// Pieces that go back to a supplier at their own value.
    Return(Value),
    Move {
        to: (i64, i64),
        retail: Option<(Money, Money)>,
        /// What the pieces are worth after they arrive, when the transfer says so.
        revalued: Option<Money>,
    },
    Adjust(Money),
    /// A later change of what the pieces cost, which its document books.
    Revalue(Value),
    Reprice(Price, Option<Percent>),
    Count {
        /// For the pieces found over the books.
        price: Price,
        terms: Option<SaleTerms>,
        /// The price at which all the counted pieces are carried from now on.
        carried: Option<Price>,
        /// The sale price counted, in a warehouse kept at sale price.
        sale: Option<SaleTerms>,
    },
}

/// The sale price with VAT and its rate. A validated document keeps those of its day.
pub(crate) type SaleTerms = (Price, Percent);

#[derive(Debug, Clone)]
pub(crate) struct Stroke {
    pub line: i64,
    pub warehouse: i64,
    pub item: i64,
    pub quantity: i64,
    pub account: Option<Symbol>,
    pub sale: Money,
    pub action: Action,
    pub pick: Pick,
    /// Set when the line names more than one lot or receipt; `pick` is empty then.
    pub shares: Vec<Share>,
}

/// The order of the operations of one day.
mod rank {
    pub const OPENING: u8 = 0;
    pub const RECEIPT: u8 = 1;
    pub const PRICE: u8 = 2;
    /// Transfers, production and the like, which take and give stock.
    pub const INTERNAL: u8 = 3;
    pub const ISSUE: u8 = 4;
    pub const ADJUSTMENT: u8 = 5;
    pub const COUNT: u8 = 6;
}

#[derive(Debug)]
struct Operation {
    date: NaiveDate,
    rank: u8,
    source: Source,
    document: i64,
    number: String,
    partner: String,
    /// The explanation of a stock document.
    notes: String,
    /// What a production makes.
    product: Option<i64>,
    strokes: Vec<Stroke>,
}

pub(crate) struct Accounts {
    pub stock: Symbol,
    pub expense: Symbol,
    pub markup: Symbol,
    pub vat: Symbol,
}

/// The items, their types and the warehouses, read once.
pub(crate) struct Catalog {
    pub items: HashMap<i64, Item>,
    types: HashMap<String, ItemType>,
    pub warehouses: HashMap<i64, Warehouse>,
}

impl Catalog {
    pub fn item(&self, id: i64) -> Result<&Item> {
        self.items.get(&id).ok_or(Error::UnknownRecord("Articolul"))
    }

    pub fn item_type(&self, item: i64) -> Result<&ItemType> {
        self.types
            .get(&self.item(item)?.item_type)
            .ok_or(Error::UnknownRecord("Tipul de articol"))
    }

    pub fn warehouse(&self, id: i64) -> Result<&Warehouse> {
        self.warehouses
            .get(&id)
            .ok_or(Error::UnknownRecord("Gestiunea"))
    }

    pub fn stocked(&self, item: i64) -> bool {
        self.item_type(item).is_ok_and(|t| !t.unstocked)
    }

    /// Whether the stock of the item is followed piece by piece in that place.
    pub fn tracks(&self, warehouse: i64, item: i64) -> bool {
        let followed = |w: &Warehouse| w.kind == WarehouseKind::QuantityValue;
        self.stocked(item)
            && (warehouse == IN_USE || self.warehouses.get(&warehouse).is_some_and(followed))
    }

    pub fn at_sale_price(&self, warehouse: i64) -> bool {
        self.warehouses
            .get(&warehouse)
            .is_some_and(|w| w.at_sale_price || w.kind == WarehouseKind::GlobalValue)
    }

    pub fn accounts(&self, warehouse: i64, item: i64) -> Result<Accounts> {
        let kind = self.item_type(item)?;
        let missing = Error::Refused("Tipul articolului nu are contul de cheltuieli sau de stoc");
        let (Some(stock), Some(expense)) = (&kind.account, &kind.expense_account) else {
            return Err(missing);
        };
        let own = |symbol: &Symbol| {
            self.warehouses
                .get(&warehouse)
                .map_or_else(|| symbol.clone(), |w| w.analytic(symbol))
        };
        let or =
            |symbol: &Option<Symbol>, usual: &str| symbol.clone().map_or_else(|| usual.parse(), Ok);
        Ok(Accounts {
            stock: own(stock),
            expense: own(expense),
            markup: own(&or(&kind.difference_account, "378")?),
            vat: own(&or(&kind.vat_account, "4428")?),
        })
    }

    /// The sale value with VAT of pieces and the VAT inside it, if the place keeps it.
    pub fn retail(
        &self,
        warehouse: i64,
        item: i64,
        quantity: Quantity,
        price: Option<Price>,
    ) -> Result<Option<(Money, Money)>> {
        if !self.at_sale_price(warehouse) {
            return Ok(None);
        }
        let article = self.item(item)?;
        let price = price
            .filter(|p| *p != Price::ZERO)
            .or(article.price_with_vat.filter(|p| *p != Price::ZERO));
        let Some(price) = price else { return Ok(None) };
        let rate = self.retail_rate(warehouse, item)?;
        Ok(Some(retail_value(quantity, price, rate)?))
    }

    /// The same at the price and rate that a validated document keeps.
    fn retail_at(
        &self,
        warehouse: i64,
        item: i64,
        quantity: Quantity,
        terms: Option<SaleTerms>,
    ) -> Result<Option<(Money, Money)>> {
        match terms {
            None => self.retail(warehouse, item, quantity, None),
            Some((price, _)) if price == Price::ZERO || !self.at_sale_price(warehouse) => Ok(None),
            Some((price, rate)) => Ok(Some(retail_value(quantity, price, rate)?)),
        }
    }

    /// What a document has to keep of the catalog. A missing price stays missing.
    pub(crate) fn sale_terms(&self, warehouse: i64, item: i64) -> Result<Option<SaleTerms>> {
        if !self.at_sale_price(warehouse) {
            return Ok(None);
        }
        let price = self.item(item)?.price_with_vat.unwrap_or_default();
        Ok(Some((price, self.retail_rate(warehouse, item)?)))
    }

    pub(crate) fn retail_rate(&self, warehouse: i64, item: i64) -> Result<Percent> {
        let article = self.item(item)?;
        Ok(self
            .warehouses
            .get(&warehouse)
            .and_then(|w| w.vat)
            .or(article.vat)
            .unwrap_or(Percent::ZERO))
    }
}

/// The value at a sale price with VAT, and the VAT in it.
fn retail_value(quantity: Quantity, price: Price, rate: Percent) -> Result<(Money, Money)> {
    // The stock pages compute this from the price of today. What books it checks the limit.
    let retail = quantity.times_shown(price);
    let vat = retail.scaled(rate.units(), 10_000 + rate.units())?;
    Ok((retail, vat))
}

/// The stock after every validated document, with how it got there.
#[derive(Default)]
pub struct Book {
    pub movements: Vec<Movement>,
    pub postings: Vec<Posting>,
    pub(crate) piles: BTreeMap<(i64, i64), Pile>,
}

struct Engine<'a> {
    method: StockMethod,
    /// The methods still to come into force, with their first day.
    methods: VecDeque<(NaiveDate, StockMethod)>,
    catalog: &'a Catalog,
    deductible_vat: Symbol,
    /// The last received price of each item in any warehouse.
    prices: HashMap<i64, (Value, i64)>,
    book: Book,
    /// Of the movement being made.
    trace: Trace,
    /// The line that is being applied, for the pieces that it brings to a place.
    arrival: Option<Origin>,
    /// What each validated sale line took, to take again.
    kept: HashMap<i64, KeptSale>,
    /// The months still to come whose stock step is booked.
    booked: VecDeque<Booked>,
    /// The day until which the sales that hold pieces back are counted.
    held_until: Option<NaiveDate>,
    /// The text of the entries of the stroke being made, when it is not the usual one.
    text: Option<String>,
}

type Before = (i64, Value);

impl Engine<'_> {
    /// Under the average cost, the lots of an older method become a single one.
    fn follow_method(&mut self, date: NaiveDate) {
        while let Some((_, method)) = self.methods.pop_front_if(|(since, _)| *since <= date) {
            self.method = method;
            if method != StockMethod::Average {
                continue;
            }
            for (&(warehouse, _), pile) in &mut self.book.piles {
                if warehouse == IN_USE {
                    continue;
                }
                let mut merged: VecDeque<Lot> = VecDeque::new();
                for lot in pile.lots.drain(..) {
                    match merged.iter_mut().find(|m| m.tag == lot.tag) {
                        Some(sum) => {
                            sum.quantity += lot.quantity;
                            sum.value += lot.value;
                            (sum.origin, sum.arrival) = (None, None);
                        }
                        None => merged.push_back(lot),
                    }
                }
                pile.lots = merged;
            }
        }
    }

    fn snapshot(&mut self, key: (i64, i64)) -> Before {
        let pile = self.book.piles.entry(key).or_default();
        (pile.quantity(), pile.value())
    }

    fn put(
        &mut self,
        date: NaiveDate,
        key: (i64, i64),
        quantity: i64,
        value: Value,
        origin: Option<Origin>,
        tag: Option<i64>,
    ) -> Result<()> {
        if quantity > 0 {
            self.prices.insert(key.1, (value, quantity));
        }
        self.trace.receipt = origin;
        self.trace.lot = tag;
        let arrival = self.arrival;
        let pile = self.book.piles.entry(key).or_default();
        // What is in use is never averaged: each voucher line keeps its own price.
        let method = if key.0 == IN_USE {
            StockMethod::Fifo
        } else {
            self.method
        };
        let lot = Lot {
            date,
            quantity,
            value,
            origin,
            arrival,
            tag,
        };
        pile.receive(method, lot)
    }

    /// Puts pieces in, those of each part with its own lot and receipt.
    fn put_parts(
        &mut self,
        date: NaiveDate,
        key: (i64, i64),
        quantity: i64,
        value: Value,
        origin: Option<Origin>,
        parts: &[Part],
    ) -> Result<()> {
        if let [only] = parts {
            return self.put(date, key, quantity, value, origin, only.lot);
        }
        let known: Money = parts.iter().map(|p| p.value.cost).sum();
        let retail = !(value.markup.is_zero() && value.vat.is_zero());
        let mut left = (quantity, value);
        for (at, part) in parts.iter().enumerate() {
            let mut own = left.1.portion(part.quantity, left.0)?;
            // The pieces of a lot keep their cost. Their sale value goes by the piece.
            if known == value.cost && at + 1 < parts.len() {
                if retail {
                    own.markup += own.cost - part.value.cost;
                }
                own.cost = part.value.cost;
            }
            self.put(date, key, part.quantity, own, part.origin, part.lot)?;
            self.trace.parts.push(Part {
                value: own,
                ..*part
            });
            left = (left.0 - part.quantity, left.1 - own);
        }
        // The last price is that of the whole line.
        if quantity > 0 {
            self.prices.insert(key.1, (value, quantity));
            self.book.piles.entry(key).or_default().received = Some((value, quantity));
        }
        self.trace.receipt = origin;
        self.trace.lot = None;
        Ok(())
    }

    /// The parts of a line that brings pieces in: one for each lot that it names.
    fn incoming(&mut self, stroke: &Stroke, origin: Option<Origin>) -> Vec<Part> {
        let part = |lot, quantity| Part {
            lot,
            origin,
            quantity,
            value: Value::default(),
        };
        let named: i64 = stroke.shares.iter().map(|s| s.quantity).sum();
        self.trace.uneven = !stroke.shares.is_empty() && named != stroke.quantity;
        let mut left = stroke.quantity;
        let mut parts = Vec::new();
        for share in &stroke.shares {
            let quantity = share.quantity.min(left);
            if quantity > 0 {
                parts.push(part(share.pick.lot, quantity));
                left -= quantity;
            }
        }
        if left > 0 || parts.is_empty() {
            parts.push(part(stroke.pick.lot, left));
        }
        parts
    }

    fn take(
        &mut self,
        key: (i64, i64),
        quantity: i64,
        pick: Pick,
        shares: &[Share],
    ) -> Result<Value> {
        let fallback = self.prices.get(&key.1).copied();
        let pile = self.book.piles.entry(key).or_default();
        if shares.is_empty() {
            self.trace.unnamed = pick == Pick::default();
            let first = pile.lots.front().map(|l| l.origin);
            self.trace.unchosen =
                pick == Pick::default() && pile.lots.iter().any(|l| Some(l.origin) != first);
            self.trace.missing = pile.held(pick) < quantity;
            let from = &mut self.trace.from;
            let value = pile.issue(self.method, quantity, fallback, pick, from)?;
            self.trace.lot = pick.lot.or_else(|| one_lot(from));
            return Ok(value);
        }
        let named: i64 = shares.iter().map(|s| s.quantity).sum();
        self.trace.uneven = named != quantity;
        let rest = Share {
            pick,
            quantity: quantity - named,
        };
        let mut left = quantity;
        let mut taken = Value::default();
        for share in shares.iter().chain([&rest]) {
            let part = share.quantity.min(left);
            if part <= 0 {
                continue;
            }
            self.trace.unnamed |= share.pick == Pick::default();
            self.trace.missing |= pile.held(share.pick) < part;
            let before = self.trace.from.len();
            let from = &mut self.trace.from;
            let value = pile.issue(self.method, part, fallback, share.pick, from)?;
            let own = &from[before..];
            let origin = own.first().and_then(|t| t.origin);
            self.trace.parts.push(Part {
                lot: share.pick.lot.or_else(|| one_lot(own)),
                origin: origin.filter(|_| own.iter().all(|t| t.origin == origin)),
                quantity: part,
                value,
            });
            taken += value;
            left -= part;
        }
        // The next price is that of the whole line.
        pile.issued = Some((taken, quantity));
        Ok(taken)
    }

    /// Holds back the pieces that validated sales took, so that what comes before them does not.
    /// `queue` is what is still to be applied, from `date` on.
    ///
    /// The costs of a booked month must not follow what is typed or taken back after it. What
    /// goes out of such a month sees the sales up to its end, and of the later ones what they
    /// held when the month was booked.
    fn hold_kept(&mut self, date: NaiveDate, queue: &VecDeque<Operation>) {
        if self.held_until.is_some_and(|until| date <= until) {
            return;
        }
        while self.booked.pop_front_if(|b| b.last < date).is_some() {}
        for pile in self.book.piles.values_mut() {
            pile.held_back.clear();
        }
        let booked = self.booked.pop_front();
        let until = booked.as_ref().map_or(NaiveDate::MAX, |b| b.last);
        self.held_until = Some(until);
        let piles = &mut self.book.piles;
        let mut hold = |place: (i64, i64), key: LotKey, quantity: i64| {
            // Pieces that an average cost has mixed are not told apart: what comes in later
            // would be held back from what goes out before it.
            if key.arrival.is_some() {
                let pile = piles.entry(place).or_default();
                *pile.held_back.entry(key).or_default() += quantity;
            }
        };
        for held in booked.into_iter().flat_map(|b| b.held) {
            hold((held.warehouse, held.item), held.key, held.quantity);
        }
        let sales = queue
            .iter()
            .take_while(|o| o.date <= until)
            .filter(|o| o.source == Source::Sale);
        for stroke in sales.flat_map(|o| &o.strokes) {
            let kept = self.kept.get(&stroke.line);
            for keep in kept.into_iter().flat_map(|k| &k.parts) {
                hold((stroke.warehouse, stroke.item), keep.key, keep.quantity);
            }
        }
    }

    /// The issue of a validated sale: the pieces it took at its validation.
    fn take_kept(&mut self, key: (i64, i64), quantity: i64, kept: &KeptSale) -> Result<()> {
        let fallback = self.prices.get(&key.1).copied();
        let pile = self.book.piles.entry(key).or_default();
        let missing = pile.missing;
        let from = &mut self.trace.from;
        pile.issue_kept(self.method, quantity, fallback, kept, from)?;
        self.trace.missing = pile.missing > missing;
        self.trace.kept = true;
        self.trace.lot = one_lot(from);
        if from.len() > 1 {
            self.trace.parts = from
                .iter()
                .map(|t| Part {
                    lot: t.tag,
                    origin: t.origin,
                    quantity: t.quantity.units(),
                    value: t.value,
                })
                .collect();
        }
        Ok(())
    }

    fn unit(&mut self, key: (i64, i64), quantity: i64) -> Result<Value> {
        let fallback = self.prices.get(&key.1).copied();
        let pile = self.book.piles.entry(key).or_default();
        pile.unit(quantity, fallback)
    }

    /// Notes the movement and gives back the change of the value.
    fn record(
        &mut self,
        operation: &Operation,
        stroke: &Stroke,
        key: (i64, i64),
        before: Before,
    ) -> Value {
        let after = self.snapshot(key);
        let value = after.1 - before.1;
        let trace = std::mem::take(&mut self.trace);
        // Without markup and VAT on top, and only while there was stock to average.
        let (held, worth) = before;
        let average = (self.method == StockMethod::Average
            && key.0 != IN_USE
            && after.0 < held
            && held > 0
            && !trace.missing
            && !trace.kept
            && worth.markup.is_zero()
            && worth.vat.is_zero())
        .then(|| unit_price(worth.cost, Quantity::from_units(held)));
        self.book.movements.push(Movement {
            average,
            lot: trace.lot,
            from: trace.from,
            receipt: trace.receipt,
            parts: trace.parts,
            uneven: trace.uneven,
            unnamed: trace.unnamed,
            unchosen: trace.unchosen,
            missing: trace.missing,
            date: operation.date,
            source: operation.source,
            document: operation.document,
            line: stroke.line,
            number: operation.number.clone(),
            partner: operation.partner.clone(),
            warehouse: key.0,
            item: key.1,
            quantity: Quantity::from_units(after.0 - before.0),
            value,
            before: Quantity::from_units(before.0),
            compared: Quantity::from_units(trace.compared.unwrap_or(before.0)),
            sale: stroke.sale,
        });
        value
    }

    fn post(&mut self, operation: &Operation, debit: &Symbol, credit: &Symbol, amount: Money) {
        self.post_on(operation, operation.date, debit, credit, amount);
    }

    fn post_on(
        &mut self,
        operation: &Operation,
        date: NaiveDate,
        debit: &Symbol,
        credit: &Symbol,
        amount: Money,
    ) {
        let explanation = match (&self.text, operation.source) {
            (Some(text), _) => text.clone(),
            (None, Source::Sale) => format!("Ieșire - {}", operation.partner),
            (None, Source::Stock(StockKind::Consumption)) => {
                format!("Bon consum - {}", operation.notes)
                    .trim_end()
                    .to_owned()
            }
            (None, Source::Stock(StockKind::Count)) => "Diferențe la inventar".to_owned(),
            (None, source) => source.label().to_owned(),
        };
        self.push(operation, date, debit, credit, amount, explanation);
    }

    fn post_as(
        &mut self,
        operation: &Operation,
        debit: &Symbol,
        credit: &Symbol,
        amount: Money,
        explanation: String,
    ) {
        self.push(
            operation,
            operation.date,
            debit,
            credit,
            amount,
            explanation,
        );
    }

    fn push(
        &mut self,
        operation: &Operation,
        date: NaiveDate,
        debit: &Symbol,
        credit: &Symbol,
        amount: Money,
        explanation: String,
    ) {
        if amount.is_zero() || debit == credit {
            return;
        }
        self.book.postings.push(Posting {
            from: (operation.source, operation.document),
            optional: false,
            date,
            document: operation.number.clone(),
            debit: debit.clone(),
            credit: credit.clone(),
            amount,
            explanation,
        });
    }

    /// A transfer is booked even between equal accounts, raising both of their turnovers.
    fn post_transfer(
        &mut self,
        operation: &Operation,
        debit: &Symbol,
        credit: &Symbol,
        amount: Money,
        code: &str,
        optional: bool,
    ) {
        if !amount.is_zero() {
            self.book.postings.push(Posting {
                from: (operation.source, operation.document),
                optional,
                date: operation.date,
                document: operation.number.clone(),
                debit: debit.clone(),
                credit: credit.clone(),
                amount,
                explanation: format!("Transfer articole ({code})"),
            });
        }
    }

    /// Books a change of the value against an expense account: `607=371` when stock goes out.
    fn discharge(&mut self, op: &Operation, of: &Accounts, expense: &Symbol, change: Value) {
        self.discharge_markup(op, of, change);
        self.post(op, expense, &of.stock, -change.cost);
    }

    /// The markup and the VAT not yet due of goods that leave a warehouse at sale price.
    fn discharge_markup(&mut self, op: &Operation, of: &Accounts, change: Value) {
        let what = "Descărcare adaos".to_owned();
        self.post_as(op, &of.markup, &of.stock, -change.markup, what);
        let what = "Descărcare TVA neexigibilă".to_owned();
        self.post_as(op, &of.vat, &of.stock, -change.vat, what);
    }

    /// Books a change of the value into the stock account: `371=607` when stock comes in.
    fn load(&mut self, op: &Operation, of: &Accounts, from: &Symbol, change: Value) {
        self.post(op, &of.stock, from, change.cost);
        self.load_markup(
            op,
            of,
            change,
            ["Adaos", "TVA neexigibilă"].map(str::to_owned),
        );
    }

    fn load_markup(&mut self, op: &Operation, of: &Accounts, change: Value, texts: [String; 2]) {
        let [markup, vat] = texts;
        self.post_as(op, &of.stock, &of.markup, change.markup, markup);
        self.post_as(op, &of.stock, &of.vat, change.vat, vat);
    }

    fn apply(&mut self, operation: &Operation) -> Result<()> {
        self.follow_method(operation.date);
        // A production names the product on each of its entries.
        let product = (operation.source == Source::Stock(StockKind::Production))
            .then(|| {
                let item = self.catalog.item(operation.product?).ok()?;
                Some(format!("{} ({})", item.name, item.code))
            })
            .flatten();
        for stroke in &operation.strokes {
            let what = if stroke.line == 0 { "Prod." } else { "Cons." };
            self.text = product.as_ref().map(|p| format!("{what} {p}"));
            self.stroke(operation, stroke)?;
        }
        self.text = None;
        Ok(())
    }

    fn stroke(&mut self, op: &Operation, stroke: &Stroke) -> Result<()> {
        let catalog = self.catalog;
        let key = (stroke.warehouse, stroke.item);
        let quantity = stroke.quantity;
        let pieces = Quantity::from_units(quantity);
        let origin = Some(Origin::of(op.source, op.document, stroke.line));
        self.arrival = origin;
        // Under the intermittent inventory only receipts and stocktakings are followed.
        if self.method == StockMethod::Intermittent && key.0 != IN_USE {
            match &stroke.action {
                Action::Receive(_) | Action::Revalue(_) | Action::Empty => {}
                Action::Count { price, .. } => {
                    return self.count_periodically(op, stroke, *price);
                }
                _ => return Ok(()),
            }
        }
        let before = self.snapshot(key);
        let (pick, shares) = (stroke.pick, stroke.shares.as_slice());
        self.trace = Trace::default();
        let accounts = || catalog.accounts(key.0, key.1);
        match &stroke.action {
            Action::Receive(value) => {
                let parts = self.incoming(stroke, origin);
                self.put_parts(op.date, key, quantity, *value, origin, &parts)?;
                self.record(op, stroke, key, before);
            }
            Action::Load(cost, terms) => {
                let retail = catalog.retail_at(key.0, key.1, pieces, *terms)?;
                let value = Value::split(*cost, retail);
                let parts = self.incoming(stroke, origin);
                self.put_parts(op.date, key, quantity, value, origin, &parts)?;
                let change = self.record(op, stroke, key, before);
                let of = accounts()?;
                let from = stroke.account.as_ref().unwrap_or(&of.expense);
                self.load(op, &of, from, change);
            }
            Action::Issue => {
                let kept = (op.source == Source::Sale)
                    .then(|| self.kept.get(&stroke.line).cloned())
                    .flatten();
                match kept {
                    Some(kept) => self.take_kept(key, quantity, &kept)?,
                    None => {
                        self.take(key, quantity, pick, shares)?;
                    }
                }
                let change = self.record(op, stroke, key, before);
                if key.0 == IN_USE {
                    let what = format!("Casare {}", catalog.item(key.1)?.name);
                    self.post_as(op, &"999".parse()?, &"8035".parse()?, -change.cost, what);
                } else {
                    let of = accounts()?;
                    let expense = stroke.account.as_ref().unwrap_or(&of.expense);
                    self.discharge(op, &of, expense, change);
                }
            }
            Action::Empty => {
                if before.0 > 0 {
                    self.take(key, before.0, Pick::default(), &[])?;
                    let change = self.record(op, stroke, key, before);
                    let of = accounts()?;
                    self.discharge(op, &of, &of.expense, change);
                }
            }
            Action::Rebase {
                numerator,
                denominator,
                terms,
            } => {
                if before.0 <= 0 {
                    return Ok(());
                }
                let shop = catalog.at_sale_price(key.0);
                let pile = self.book.piles.entry(key).or_default();
                let mut cost = before.1.cost.scaled(*numerator, *denominator)? - pile.value().cost;
                let mut pieces: i64 = pile.lots.iter().map(|l| l.quantity).sum();
                for lot in &mut pile.lots {
                    let share = cost.scaled(lot.quantity, pieces.max(1))?;
                    lot.value.cost += share;
                    cost -= share;
                    pieces -= lot.quantity;
                }
                pile.rest.cost += cost;
                if shop && let Some((price, rate)) = terms {
                    let retail = Quantity::from_units(before.0).times(*price)?;
                    pile.reprice(retail, *rate)?;
                }
                let after = pile.value();
                self.record(op, stroke, key, before);
                let of = accounts()?;
                // The VAT that leaves or enters the cost is booked against its account, not
                // against expenses, so that it is paid to the state or deducted.
                let vat = self.deductible_vat.clone();
                let status = if numerator > denominator {
                    "neplătitor"
                } else {
                    "plătitor"
                };
                let code = &catalog.item(key.1)?.code;
                self.text = Some(format!("Inventar trecere la {status} de TVA ({code})"));
                if [before.1, after]
                    .iter()
                    .all(|v| v.markup.is_zero() && v.vat.is_zero())
                {
                    let change = after - before.1;
                    if change.cost.is_negative() {
                        self.discharge(op, &of, &vat, change);
                    } else {
                        self.load(op, &of, &vat, change);
                    }
                } else {
                    self.discharge(op, &of, &vat, -before.1);
                    self.load(op, &of, &vat, after);
                }
                self.text = None;
            }
            Action::Refund => {
                let value = self.unit(key, quantity)?;
                let parts = self.incoming(stroke, origin);
                self.put_parts(op.date, key, quantity, value, origin, &parts)?;
                let change = self.record(op, stroke, key, before);
                let of = accounts()?;
                self.discharge(op, &of, &of.expense, change);
            }
            Action::Return(value) => {
                let taken = self.take(key, quantity, pick, shares)?;
                self.book.piles.entry(key).or_default().rest += taken - *value;
                self.record(op, stroke, key, before);
            }
            Action::Move {
                to,
                retail,
                revalued,
            } => {
                let taken = self.take(key, quantity, pick, shares)?;
                // The pieces keep their receipt when they all came from one.
                let first = self.trace.from.first().and_then(|t| t.origin);
                let kept = first.filter(|_| self.trace.from.iter().all(|t| t.origin == first));
                let mut parts = self.trace.parts.clone();
                if parts.is_empty() {
                    parts.push(Part {
                        lot: pick.lot,
                        origin: kept,
                        quantity,
                        value: taken,
                    });
                }
                let change = self.record(op, stroke, key, before);
                let source = accounts()?;
                self.discharge_markup(op, &source, change);
                let arrived = self.snapshot(*to);
                if to.0 == IN_USE {
                    let what = format!("Dare în fol. - {}", op.notes).trim_end().to_owned();
                    self.post_as(op, &source.expense, &source.stock, taken.cost, what);
                    let what = format!("Dare în folosință {}", catalog.item(key.1)?.name);
                    self.post_as(op, &"8035".parse()?, &"999".parse()?, taken.cost, what);
                    let value = Value::cost(taken.cost);
                    // What is in use keeps the voucher line that put it there, so that a
                    // scrapping can name it, as the reference program does.
                    let used = Some(Origin::Stock(stroke.line));
                    let parts: Vec<Part> =
                        parts.iter().map(|p| Part { origin: used, ..*p }).collect();
                    self.put_parts(op.date, *to, quantity, value, used, &parts)?;
                    self.record(op, stroke, *to, arrived);
                    return Ok(());
                }
                let retail = match retail {
                    Some(stored) => Some(*stored),
                    None => catalog.retail(to.0, to.1, pieces, None)?,
                };
                let cost = revalued.unwrap_or(taken.cost);
                let value = Value::split(cost, retail);
                let target = catalog.accounts(to.0, to.1)?;
                if op.source == Source::Stock(StockKind::Transfer) && revalued.is_some() {
                    // As the reference program, with a new price the old value goes out by the expense
                    // account and the new one comes in by it.
                    let out = "Transfer descărcare - preț vechi".to_owned();
                    self.post_as(op, &source.expense, &source.stock, taken.cost, out);
                    let into = "Transfer încărcare - preț nou".to_owned();
                    self.post_as(op, &target.stock, &target.expense, cost, into);
                } else if op.source == Source::Stock(StockKind::Transfer) {
                    let code = &catalog.item(key.1)?.code;
                    // Only the entry between equal stock accounts is optional. A change of
                    // item type stays booked, and so does what goes into a global-value
                    // warehouse, which needs the turnover for its coefficient.
                    let optional = catalog.tracks(to.0, to.1)
                        && target.stock.synthetic() == source.stock.synthetic();
                    let (into, out_of) = (&target.stock, &source.stock);
                    self.post_transfer(op, into, out_of, taken.cost, code, optional);
                } else {
                    self.post(op, &target.stock, &source.stock, taken.cost);
                    self.post(op, &target.stock, &target.expense, cost - taken.cost);
                }
                let texts = ["Adaos", "TVA neexigibilă"].map(str::to_owned);
                self.load_markup(op, &target, value, texts);
                if catalog.tracks(to.0, to.1) {
                    self.put_parts(op.date, *to, quantity, value, kept, &parts)?;
                    self.record(op, stroke, *to, arrived);
                }
            }
            Action::Adjust(amount) => {
                self.book.piles.entry(key).or_default().rest -= Value::cost(*amount);
                let change = self.record(op, stroke, key, before);
                let of = accounts()?;
                self.discharge(op, &of, &of.expense, change);
            }
            Action::Revalue(value) => {
                self.book
                    .piles
                    .entry(key)
                    .or_default()
                    .revalue(*value, None)?;
                self.record(op, stroke, key, before);
            }
            Action::Reprice(price, rate) => {
                // Nothing to reprice where the article is not.
                if before.0 <= 0 {
                    return Ok(());
                }
                if catalog.at_sale_price(key.0) {
                    let retail = Quantity::from_units(before.0).times(*price)?;
                    let rate = match rate {
                        Some(rate) => *rate,
                        None => catalog.retail_rate(key.0, key.1)?,
                    };
                    let pile = self.book.piles.entry(key).or_default();
                    pile.reprice(retail, rate)?;
                }
                let change = self.record(op, stroke, key, before);
                let of = accounts()?;
                let name = &catalog.item(key.1)?.name;
                let texts = ["Adaos", "TVA neex."].map(|w| format!("{w} sch. preț {name}"));
                self.load_markup(op, &of, change, texts);
            }
            Action::Count {
                price,
                terms,
                carried,
                sale,
            } => {
                // A counted lot is compared with its own pieces.
                let held = match pick.lot {
                    Some(tag) => self.book.piles.entry(key).or_default().tagged(tag),
                    None => before.0,
                };
                self.trace.compared = Some(held);
                let difference = quantity - held;
                let gained = Quantity::from_units(difference);
                if difference > 0 {
                    let cost = if *price == Price::ZERO {
                        self.unit(key, difference)?.cost
                    } else {
                        gained.times(*price)?
                    };
                    let retail = catalog.retail_at(key.0, key.1, gained, *terms)?;
                    let value = Value::split(cost, retail);
                    self.put(op.date, key, difference, value, origin, pick.lot)?;
                } else if difference < 0 {
                    self.take(key, -difference, pick, &[])?;
                }
                let pile = self.book.piles.entry(key).or_default();
                let left = Quantity::from_units(pile.quantity());
                if left.units() > 0
                    && let Some(carried) = carried
                {
                    // A price typed on a lot is the price of that lot alone.
                    let change = match pick.lot {
                        Some(tag) => {
                            let pieces = Quantity::from_units(pile.tagged(tag));
                            pieces.times(*carried)? - pile.tagged_cost(tag)
                        }
                        None => left.times(*carried)? - pile.value().cost,
                    };
                    pile.revalue(Value::cost(change), pick.lot)?;
                }
                // The difference is booked at the old sale price, then the new one on what
                // is left, as the minute of a price change.
                let counted = self.snapshot(key);
                if let Some((price, rate)) = sale
                    && left.units() > 0
                    && catalog.at_sale_price(key.0)
                {
                    let pile = self.book.piles.entry(key).or_default();
                    pile.reprice(left.times(*price)?, *rate)?;
                }
                let repriced = self.snapshot(key);
                self.record(op, stroke, key, before);
                let of = accounts()?;
                let change = counted.1 - before.1;
                if change.total().is_negative() {
                    self.discharge(op, &of, &of.expense, change);
                } else {
                    self.load(op, &of, &of.expense, change);
                }
                let name = &catalog.item(key.1)?.name;
                let texts = ["Adaos", "TVA neex."].map(|w| format!("{w} sch. preț {name}"));
                self.load_markup(op, &of, repriced.1 - counted.1, texts);
            }
        }
        Ok(())
    }

    /// The stocktaking of the intermittent inventory: what is counted is the stock from now
    /// on. It goes into the books, and out again on the first day of the next month unless
    /// the company has another method by then.
    fn count_periodically(&mut self, op: &Operation, stroke: &Stroke, price: Price) -> Result<()> {
        let key = (stroke.warehouse, stroke.item);
        let quantity = stroke.quantity;
        let value = if price == Price::ZERO {
            self.unit(key, quantity)?.cost
        } else {
            Quantity::from_units(quantity).times(price)?
        };
        let before = self.snapshot(key);
        self.trace = Trace::default();
        self.book
            .piles
            .entry(key)
            .or_default()
            .forget(stroke.pick.lot);
        if quantity > 0 {
            let origin = Some(Origin::of(op.source, op.document, stroke.line));
            let value = Value::cost(value);
            self.put(op.date, key, quantity, value, origin, stroke.pick.lot)?;
        }
        self.record(op, stroke, key, before);
        let of = self.catalog.accounts(stroke.warehouse, stroke.item)?;
        self.post(op, &of.stock, &of.expense, value);
        let next = Month::of(op.date).next().first_day();
        let later = self.methods.iter().take_while(|(since, _)| *since <= next);
        if later.last().map_or(self.method, |m| m.1) == StockMethod::Intermittent {
            self.post_on(op, next, &of.expense, &of.stock, value);
        }
        Ok(())
    }

    /// Whether the stock is enough for everything that the operation takes.
    fn covers(&self, operation: &Operation) -> bool {
        let mut wanted: BTreeMap<(i64, i64), i64> = BTreeMap::new();
        for stroke in &operation.strokes {
            if matches!(stroke.action, Action::Issue | Action::Move { .. }) {
                *wanted.entry((stroke.warehouse, stroke.item)).or_default() += stroke.quantity;
            }
        }
        wanted
            .iter()
            .all(|(key, quantity)| self.book.piles.get(key).map_or(0, Pile::quantity) >= *quantity)
    }
}

/// The lot of pieces that a receipt named, when they are all of one.
fn one_lot(from: &[Taken]) -> Option<i64> {
    let lot = from.first()?.tag;
    lot.filter(|_| from.iter().all(|t| t.tag == lot))
}

/// The price of one piece.
pub(crate) fn unit_price(value: Money, quantity: Quantity) -> Price {
    if quantity == Quantity::ZERO {
        return Price::ZERO;
    }
    let sign: i128 = if quantity.is_negative() { -1 } else { 1 };
    let units = divide(
        i128::from(value.bani()) * 100_000 * sign,
        i128::from(quantity.units()) * sign,
    );
    Price::from_units(i64::try_from(units).unwrap_or(0))
}

#[derive(Debug, Clone, Serialize)]
pub struct StockLevel {
    pub warehouse: i64,
    pub item: i64,
    pub quantity: Quantity,
    /// Value divided by quantity.
    pub price: Price,
    pub value: Money,
}

/// The markup of each validated sale and of each of its lines with stock.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Markups {
    pub documents: BTreeMap<i64, Money>,
    pub lines: BTreeMap<i64, Money>,
}

impl Ledger {
    pub(crate) fn catalog(&self) -> Result<Catalog> {
        Ok(Catalog {
            items: self.items()?.into_iter().map(|i| (i.id, i)).collect(),
            types: self
                .item_types()?
                .into_iter()
                .map(|t| (t.code.clone(), t))
                .collect(),
            warehouses: self.warehouses()?.into_iter().map(|w| (w.id, w)).collect(),
        })
    }

    /// Computes the stock. `preview` also counts a stock document that is not validated.
    pub fn stock_book(&self, preview: Option<i64>) -> Result<Book> {
        self.stock_book_until(preview, None)
    }

    /// The stock as it was at the end of a day.
    pub(crate) fn stock_book_until(
        &self,
        preview: Option<i64>,
        until: Option<NaiveDate>,
    ) -> Result<Book> {
        let catalog = self.catalog()?;
        let mut operations = self.trade_operations(&catalog)?;
        operations.extend(self.stock_operations(&catalog, preview)?);
        operations.sort_by_key(|o| (o.date, o.rank, o.source, o.document));
        let mut queue: VecDeque<Operation> = operations.into();
        let mut engine = Engine {
            method: StockMethod::default(),
            methods: self.stock_methods()?.into(),
            catalog: &catalog,
            deductible_vat: self.vat_accounts()?.deductible,
            prices: HashMap::new(),
            trace: Trace::default(),
            arrival: None,
            kept: self.kept_takes()?,
            booked: self.booked_months()?,
            held_until: None,
            text: None,
            book: Book {
                movements: Vec::new(),
                postings: Vec::new(),
                piles: BTreeMap::new(),
            },
        };
        // The later sales hold their pieces back also from a report of an earlier day.
        while let Some(first) = queue.front()
            && until.is_none_or(|day| first.date <= day)
        {
            engine.hold_kept(first.date, &queue);
            // Internal operations of a day run as soon as their stock is there.
            let at = if first.rank == rank::INTERNAL {
                let same = |o: &&Operation| (o.date, o.rank) == (first.date, first.rank);
                queue
                    .iter()
                    .take_while(same)
                    .position(|o| engine.covers(o))
                    .unwrap_or(0)
            } else {
                0
            };
            if let Some(operation) = queue.remove(at) {
                engine.apply(&operation)?;
            }
        }
        Ok(engine.book)
    }

    fn trade_operations(&self, catalog: &Catalog) -> Result<Vec<Operation>> {
        let mut statement = self.conn.prepare(
            "SELECT d.id, d.direction, d.number, d.date, p.name FROM document d
             JOIN partner p ON p.id = d.partner
             WHERE d.account IS NOT NULL AND d.date >= coalesce(
                     (SELECT value || '-01' FROM setting WHERE key = 'start_month'), '')
                 AND EXISTS (
                 SELECT 1 FROM document_line l JOIN warehouse w ON w.id = l.warehouse
                 WHERE l.document = d.id AND w.kind = 'quantity')",
        )?;
        type Head = (i64, Direction, String, NaiveDate, String);
        let heads: Vec<Head> = statement
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut operations = Vec::new();
        let lots = self.chosen_lots(false)?;
        let picks = self.chosen_receipts(false)?;
        let shares = self.chosen_shares(Lines::Trade)?;
        // One query for each document would take most of the time of a company with many.
        let mut all_lines = self.lines_of_goods()?;
        let with_extras = self.documents_with_extras()?;
        for (document, direction, number, date, partner) in heads {
            let lines = all_lines.remove(&document).unwrap_or_default();
            let costs = line_costs(&lines)?;
            let extras = if with_extras.contains(&document) {
                self.landed_extras(document, &lines)?
            } else {
                vec![Money::ZERO; lines.len()]
            };
            let reversed = if lines.iter().any(|l| l.note_line.is_some()) {
                self.reversed(document)?
            } else {
                HashMap::new()
            };
            let mut by_rank: BTreeMap<u8, Vec<Stroke>> = BTreeMap::new();
            for ((line, cost), extra) in lines.iter().zip(costs).zip(extras) {
                let cost = cost + extra;
                let (Some(warehouse), Some(item)) = (line.warehouse, line.item) else {
                    continue;
                };
                if !catalog.tracks(warehouse, item) {
                    continue;
                }
                let quantity = line.quantity.units();
                let value = Value::split(cost, line.retail.zip(line.retail_vat));
                // The delivery note moved these pieces. A purchase invoice can still change
                // what they cost.
                if line.note_line.is_some() {
                    let (booked, vat) = reversed.get(&line.id).copied().unwrap_or_default();
                    let difference = cost - booked - line.deductibility.kept_out(vat)?;
                    if direction == Direction::In && !difference.is_zero() {
                        // Goods that went to expense at once carry no markup.
                        let marked = catalog.at_sale_price(warehouse)
                            && !line.account.as_str().starts_with('6');
                        let markup = if marked { -difference } else { Money::ZERO };
                        let change = Value {
                            markup,
                            ..Value::cost(difference)
                        };
                        by_rank.entry(rank::PRICE).or_default().push(Stroke {
                            line: line.id,
                            warehouse,
                            item,
                            quantity: 0,
                            account: None,
                            sale: Money::ZERO,
                            action: Action::Revalue(change),
                            pick: Pick::default(),
                            shares: Vec::new(),
                        });
                    }
                    continue;
                }
                let (rank, action) = match (direction, quantity > 0) {
                    (Direction::In, true) => (rank::RECEIPT, Action::Receive(value)),
                    (Direction::In, false) => (rank::ISSUE, Action::Return(-value)),
                    (Direction::Out, true) => (rank::ISSUE, Action::Issue),
                    (Direction::Out, false) => (rank::RECEIPT, Action::Refund),
                };
                by_rank.entry(rank).or_default().push(Stroke {
                    line: line.id,
                    warehouse,
                    item,
                    quantity: quantity.abs(),
                    account: None,
                    sale: line.value,
                    action,
                    pick: Pick {
                        lot: lots.get(&line.id).copied(),
                        receipt: picks.get(&line.id).copied(),
                    },
                    shares: shares.get(&line.id).cloned().unwrap_or_default(),
                });
            }
            let source = match direction {
                Direction::In => Source::Purchase,
                Direction::Out => Source::Sale,
            };
            operations.extend(by_rank.into_iter().map(|(rank, strokes)| Operation {
                date,
                rank,
                source,
                document,
                number: number.clone(),
                partner: partner.clone(),
                notes: String::new(),
                product: None,
                strokes,
            }));
        }
        Ok(operations)
    }

    fn stock_operations(&self, catalog: &Catalog, preview: Option<i64>) -> Result<Vec<Operation>> {
        let mut operations = Vec::new();
        let lots = self.chosen_lots(true)?;
        let picks = self.chosen_receipts(true)?;
        let shares = self.chosen_shares(Lines::Stock)?;
        let apart_shares = self.chosen_shares(Lines::Product)?;
        let product_lots = self.product_lots()?;
        let counted = self.count_types()?;
        let prices = self.count_prices()?;
        let revalued = self.transfer_values()?;
        let long = self.long_productions()?;
        let days = self.consumption_days()?;
        for document in self.counted_stock_documents(preview)? {
            let header = &document.header;
            let kind = header.kind;
            let lines = self.stored_stock_lines(document.id)?;
            // A production of a long cycle counts its consumption line by line, and its
            // product only once the whole document is validated.
            let apart = long.contains(&document.id);
            let previewed = preview == Some(document.id);
            let place = |warehouse: Option<i64>| {
                warehouse
                    .or(header.warehouse)
                    .ok_or(Error::MissingField("Gestiunea"))
            };
            let stroke = |line: i64, warehouse, item, quantity, action| Stroke {
                line,
                warehouse,
                item,
                quantity,
                account: None,
                sale: Money::ZERO,
                action,
                pick: Pick {
                    lot: lots.get(&line).copied(),
                    receipt: picks.get(&line).copied(),
                },
                shares: shares.get(&line).cloned().unwrap_or_default(),
            };
            let count_type = counted.get(&document.id).copied();
            // The strokes by the day on which they count.
            let mut dated: BTreeMap<NaiveDate, Vec<Stroke>> = BTreeMap::new();
            // A price change without a warehouse counts in all those at sale price.
            let everywhere = kind == StockKind::Price && header.warehouse.is_none();
            if everywhere {
                let mut shops: Vec<&Warehouse> = catalog
                    .warehouses
                    .values()
                    .filter(|w| w.at_sale_price && w.kind == WarehouseKind::QuantityValue)
                    .collect();
                shops.sort_by(|a, b| a.code.cmp(&b.code));
                for line in &lines {
                    for shop in &shops {
                        let action = Action::Reprice(line.price, line.sale_rate);
                        let new = stroke(line.id, shop.id, line.item, 0, action);
                        dated.entry(header.date).or_default().push(new);
                    }
                }
            }
            for line in &lines {
                if everywhere {
                    break;
                }
                let quantity = line.quantity.units();
                let item = line.item;
                // Scrapping has no warehouse: the objects are in use.
                let warehouse = match kind {
                    StockKind::Scrap => IN_USE,
                    _ => place(line.warehouse)?,
                };
                let date = match days.get(&line.id) {
                    Some((date, done)) if apart => {
                        if !(*done || previewed) {
                            continue;
                        }
                        *date
                    }
                    _ => header.date,
                };
                let mut new = match kind {
                    StockKind::Opening => {
                        let retail = match line.retail.zip(line.retail_vat) {
                            Some(stored) => Some(stored),
                            None => {
                                catalog.retail(warehouse, item, line.quantity, Some(line.price))?
                            }
                        };
                        let value = Value::split(line.value, retail);
                        stroke(line.id, warehouse, item, quantity, Action::Receive(value))
                    }
                    StockKind::Transfer => {
                        let target = header.target.ok_or(Error::MissingField("Gestiunea"))?;
                        let action = Action::Move {
                            to: (target, line.target.unwrap_or(item)),
                            retail: line.retail.zip(line.retail_vat),
                            revalued: revalued.get(&line.id).copied(),
                        };
                        stroke(line.id, warehouse, item, quantity, action)
                    }
                    StockKind::Use => {
                        let action = Action::Move {
                            to: (IN_USE, item),
                            retail: None,
                            revalued: None,
                        };
                        stroke(line.id, warehouse, item, quantity, action)
                    }
                    // What a storno of a sale gives back comes in like goods returned.
                    StockKind::Production if quantity < 0 => {
                        stroke(line.id, warehouse, item, -quantity, Action::Refund)
                    }
                    StockKind::Scrap | StockKind::Consumption | StockKind::Production => {
                        stroke(line.id, warehouse, item, quantity, Action::Issue)
                    }
                    StockKind::Disassembly => {
                        let action = Action::Load(line.value, line.terms());
                        stroke(line.id, warehouse, item, quantity, action)
                    }
                    StockKind::Special if quantity < 0 => {
                        stroke(line.id, warehouse, item, -quantity, Action::Issue)
                    }
                    StockKind::Special => {
                        let action = Action::Load(line.value, line.terms());
                        stroke(line.id, warehouse, item, quantity, action)
                    }
                    StockKind::Count => {
                        let counted = prices.get(&line.id);
                        let action = match count_type {
                            Some(CountType::Intermittent) => Action::Empty,
                            Some(change) => {
                                let rate = match line.sale_rate {
                                    Some(rate) => rate,
                                    None => catalog.item(item)?.vat.unwrap_or(Percent::ZERO),
                                };
                                let gross = 10_000 + rate.units();
                                let (numerator, denominator, rate) = if change == CountType::ToPayer
                                {
                                    (10_000, gross, rate)
                                } else {
                                    (gross, 10_000, Percent::ZERO)
                                };
                                let terms = match line.sale_price {
                                    Some(price) => Some((price, rate)),
                                    None => catalog
                                        .item(item)?
                                        .price_with_vat
                                        .map(|price| (price, rate)),
                                };
                                Action::Rebase {
                                    numerator,
                                    denominator,
                                    terms: terms.filter(|t| t.0 != Price::ZERO),
                                }
                            }
                            None => {
                                let carried = counted.and_then(|c| c.0).filter(|book| {
                                    line.price != Price::ZERO && line.price != *book
                                });
                                let sale = counted.and_then(|c| c.1).filter(|p| *p != Price::ZERO);
                                let rate = match line.sale_rate {
                                    Some(rate) => Some(rate),
                                    None if sale.is_some() => {
                                        Some(catalog.retail_rate(warehouse, item)?)
                                    }
                                    None => None,
                                };
                                Action::Count {
                                    price: line.price,
                                    terms: line.terms(),
                                    carried: carried.map(|_| line.price),
                                    sale: sale.zip(rate),
                                }
                            }
                        };
                        stroke(line.id, warehouse, item, quantity, action)
                    }
                    StockKind::Adjustment => {
                        stroke(line.id, warehouse, item, 0, Action::Adjust(line.value))
                    }
                    StockKind::Price => {
                        let action = Action::Reprice(line.price, line.sale_rate);
                        stroke(line.id, warehouse, item, 0, action)
                    }
                };
                if kind == StockKind::Special {
                    new.account.clone_from(&line.account);
                }
                dated.entry(date).or_default().push(new);
            }
            // The header item is what a production makes and what a disassembly takes
            // apart. A service made by a sale has no stock of its own.
            if matches!(kind, StockKind::Production | StockKind::Disassembly) {
                let item = header.item.ok_or(Error::MissingField("Articol"))?;
                let warehouse = place(None)?;
                let quantity = header.quantity.units();
                let pick = Pick {
                    lot: product_lots.get(&document.id).copied(),
                    receipt: None,
                };
                let header_stroke = |action| Stroke {
                    pick,
                    shares: apart_shares.get(&document.id).cloned().unwrap_or_default(),
                    ..stroke(0, warehouse, item, quantity, action)
                };
                let made = (!apart || document.validated || previewed) && quantity > 0;
                if kind == StockKind::Disassembly {
                    let taken = header_stroke(Action::Issue);
                    dated.entry(header.date).or_default().insert(0, taken);
                } else if made && catalog.stocked(item) {
                    let cost = header.quantity.times(header.price)?;
                    let action = Action::Load(cost, self.product_terms(document.id)?);
                    dated
                        .entry(header.date)
                        .or_default()
                        .push(header_stroke(action));
                }
            }
            let rank = match kind {
                StockKind::Opening => rank::OPENING,
                StockKind::Price => rank::PRICE,
                StockKind::Transfer
                | StockKind::Production
                | StockKind::Disassembly
                | StockKind::Use => rank::INTERNAL,
                StockKind::Consumption | StockKind::Scrap => rank::ISSUE,
                StockKind::Special if lines.iter().any(|l| l.quantity.is_negative()) => rank::ISSUE,
                StockKind::Special => rank::RECEIPT,
                StockKind::Adjustment => rank::ADJUSTMENT,
                StockKind::Count => rank::COUNT,
            };
            operations.extend(dated.into_iter().map(|(date, strokes)| Operation {
                date,
                rank,
                source: Source::Stock(kind),
                document: document.id,
                number: header.number.clone(),
                partner: String::new(),
                notes: header.notes.clone(),
                product: header.item,
                strokes,
            }));
        }
        Ok(operations)
    }

    fn product_terms(&self, document: i64) -> Result<Option<SaleTerms>> {
        let (price, rate): (Option<Price>, Option<Percent>) = self.conn.query_row(
            "SELECT sale_price, sale_rate FROM stock_doc WHERE id = ?1",
            [document],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(price.zip(rate))
    }

    /// What is in the quantity-value warehouses after all validated documents.
    pub fn current_stock(&self) -> Result<Vec<StockLevel>> {
        self.stock_levels(false)
    }

    /// The same; `moved` adds the articles that had movements and have nothing left.
    pub fn stock_levels(&self, moved: bool) -> Result<Vec<StockLevel>> {
        self.levels(moved, false)
    }

    /// The inventory objects that are in use, by article.
    pub fn objects_in_use(&self) -> Result<Vec<StockLevel>> {
        self.levels(false, true)
    }

    fn levels(&self, moved: bool, in_use: bool) -> Result<Vec<StockLevel>> {
        let mut levels = Vec::new();
        for ((warehouse, item), pile) in self.stock_book(None)?.piles {
            let quantity = Quantity::from_units(pile.quantity());
            let value = pile.value().total();
            if (warehouse == IN_USE) != in_use
                || !in_use && !self.sees_warehouse(warehouse)
                || !moved && quantity == Quantity::ZERO && value.is_zero()
            {
                continue;
            }
            levels.push(StockLevel {
                warehouse,
                item,
                quantity,
                price: unit_price(value, quantity),
                value,
            });
        }
        Ok(levels)
    }

    /// Sale value without VAT minus the cost of the pieces.
    pub fn sale_markups(&self) -> Result<Markups> {
        let mut markups = Markups::default();
        for movement in self.stock_book(None)?.movements {
            if movement.source != Source::Sale {
                continue;
            }
            // Pieces given back have a negative sale value and add to the value of the stock.
            let markup = movement.sale + movement.value.cost;
            *markups.documents.entry(movement.document).or_default() += markup;
            *markups.lines.entry(movement.line).or_default() += markup;
        }
        Ok(markups)
    }

    /// Whether what the documents took short came in all the same, with a later date.
    pub(crate) fn covered_later(&self, book: &Book, picked: impl Fn(Source, i64) -> bool) -> bool {
        let mut short = book
            .movements
            .iter()
            .filter(|m| m.shortage() != 0 && picked(m.source, m.document));
        short.all(|m| {
            let pile = book.piles.get(&(m.warehouse, m.item));
            pile.is_some_and(|p| p.missing == 0)
        })
    }

    /// One warning for each line of the documents that took more than the stock had.
    pub(crate) fn shortage_warnings(
        &self,
        book: &Book,
        picked: impl Fn(Source, i64) -> bool,
    ) -> Result<Vec<String>> {
        let catalog = self.catalog()?;
        let mut warnings = Vec::new();
        for movement in &book.movements {
            let missing = movement.shortage();
            if missing == 0 || !picked(movement.source, movement.document) {
                continue;
            }
            warnings.push(format!(
                "{}: {}: stoc insuficient. Stoc curent {}, de descărcat {}, diferență {}",
                movement.number,
                catalog.item(movement.item)?.name,
                movement.before,
                Quantity::from_units(-movement.quantity.units()),
                Quantity::from_units(missing),
            ));
        }
        Ok(warnings)
    }

    /// Refuses to change the stock of a time whose costs are already booked.
    pub(crate) fn require_unbooked_stock(&self, date: NaiveDate) -> Result<()> {
        let month: Option<String> = self
            .conn
            .query_row(
                "SELECT month FROM closing_step WHERE step = ?1 AND month >= ?2
                 ORDER BY month LIMIT 1",
                params![Step::Stock.code(), Month::of(date).to_string()],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(month) = month {
            return Err(Error::StockBooked(month.parse::<Month>()?.title()));
        }
        // Nothing books the costs of a month that was closed without the stock step.
        match self.closed_through()? {
            Some(closed) if Month::of(date) <= closed => {
                Err(Error::StockMonthClosed(closed.title()))
            }
            _ => Ok(()),
        }
    }
}
