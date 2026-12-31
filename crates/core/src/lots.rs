//! Lots with their expiry, the choice of what an issue takes (a lot, or with manual
//! discharge a receipt), and what an item has besides its own row.

use std::collections::{BTreeMap, HashSet};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::currency::Rate;
use crate::d394::product_codes;
use crate::decimal::{Price, Quantity};
use crate::document::Direction;
use crate::ledger::{Actor, Ledger, StockMethod, log};
use crate::master::delete_record;
use crate::stock::{Book, IN_USE, Origin, Pick, Pile, Share, Source, StockKind, Value, unit_price};
use crate::{Error, Result};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemFlags {
    pub item: i64,
    /// Followed by lot and expiry, when the company follows lots.
    pub lots: bool,
    /// The product code of declaration 394 for a reverse charge.
    pub d394_code: String,
}

/// What a line takes out or brings in, as typed.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Chosen {
    pub lot: String,
    pub expiry: Option<NaiveDate>,
    /// The receipt to take from, with manual discharge.
    pub receipt: String,
    /// When the pieces come from more than one lot or receipt: what each of them gives. The
    /// fields above are empty then.
    pub parts: Vec<ChosenPart>,
    /// What the user typed about the lot, when a line brings it in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<LotDetails>,
}

/// The pieces of a line that come from one lot or receipt.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChosenPart {
    pub lot: String,
    pub expiry: Option<NaiveDate>,
    pub receipt: String,
    pub quantity: Quantity,
}

/// What a lot has besides its code and expiry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LotDetails {
    /// The alert shows from this many days before the expiry; 0 for no alert.
    pub alert_days: u32,
    /// The invoice shows it.
    pub notes: String,
    /// The day on which the lot was made.
    pub made: Option<NaiveDate>,
}

/// A lot of an article, as its window shows it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Lot {
    pub id: i64,
    pub item: i64,
    pub code: String,
    pub expiry: Option<NaiveDate>,
    #[serde(flatten)]
    pub details: LotDetails,
}

/// Something in stock that an issue can take.
#[derive(Debug, Clone, Serialize)]
pub struct Available {
    pub lot: String,
    pub expiry: Option<NaiveDate>,
    pub receipt: String,
    /// The number of the document that brought it in.
    pub number: String,
    pub date: NaiveDate,
    pub quantity: Quantity,
    /// Value divided by quantity.
    pub price: Price,
}

/// The stock of one lot, or of the pieces without one.
pub(crate) type LotStock = (Option<(String, Option<NaiveDate>)>, Quantity, Value);

/// Quantity and value of each lot, and of the pieces without one.
pub(crate) type LotSums = BTreeMap<Option<i64>, (i64, Value)>;

/// The pieces of a pile by lot. What no lot holds goes with the pieces without one.
pub(crate) fn lot_sums(pile: &Pile) -> LotSums {
    let mut by_lot = LotSums::new();
    for lot in &pile.lots {
        let sum = by_lot.entry(lot.tag).or_default();
        sum.0 += lot.quantity;
        sum.1 += lot.value;
    }
    let held: i64 = by_lot.values().map(|v| v.0).sum();
    let known = by_lot.values().fold(Value::default(), |sum, v| sum + v.1);
    let (quantity, value) = (pile.quantity() - held, pile.value() - known);
    if quantity != 0 || value != Value::default() {
        let sum = by_lot.entry(None).or_default();
        sum.0 += quantity;
        sum.1 += value;
    }
    by_lot
}

/// The table of the choices of one kind of line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lines {
    Trade,
    Stock,
    /// The product in the header of a disassembly, by the document.
    Product,
}

impl Lines {
    const fn tables(self) -> (&'static str, &'static str) {
        match self {
            Lines::Trade => ("line_lot", "line_pick"),
            Lines::Stock | Lines::Product => ("stock_line_lot", "stock_line_pick"),
        }
    }

    const fn parts(self) -> &'static str {
        match self {
            Lines::Trade => "line_part",
            Lines::Stock => "stock_line_part",
            Lines::Product => "stock_doc_part",
        }
    }
}

impl Ledger {
    pub fn item_flags(&self) -> Result<Vec<ItemFlags>> {
        let mut statement = self
            .conn
            .prepare("SELECT item, lots, d394_code FROM item_flag ORDER BY item")?;
        let rows = statement.query_map([], |r| {
            Ok(ItemFlags {
                item: r.get(0)?,
                lots: r.get(1)?,
                d394_code: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_item_flags(&mut self, actor: &Actor, flags: &ItemFlags) -> Result<()> {
        let tx = self.write()?;
        let name = self.catalog()?.item(flags.item)?.name.clone();
        let code = flags.d394_code.trim();
        if !code.is_empty() && !product_codes().any(|c| c.0 == code) {
            return Err(Error::OutOfRange("Cod taxare inversă D394"));
        }
        tx.execute(
            "INSERT INTO item_flag VALUES (?1, ?2, ?3)
             ON CONFLICT (item) DO UPDATE SET (lots, d394_code) = (?2, ?3)",
            params![flags.item, flags.lots, code],
        )?;
        log(&tx, actor, "detalii articol", &name)?;
        tx.commit()?;
        Ok(())
    }

    /// The one reverse-charge product code of the items of a document.
    pub(crate) fn reverse_code_of(&self, document: i64) -> Result<String> {
        let mut statement = self.conn.prepare(
            "SELECT DISTINCT f.d394_code FROM document_line l
             JOIN item_flag f ON f.item = l.item
             WHERE l.document = ?1 AND f.d394_code <> ''",
        )?;
        let codes: Vec<String> = statement
            .query_map([document], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(match codes.as_slice() {
            [only] => only.clone(),
            _ => String::new(),
        })
    }

    /// The sale price in lei of an item priced in currency, at the rate of a day. The
    /// price is taken as euro.
    pub fn currency_price(&self, item: i64, date: NaiveDate) -> Result<(Rate, Price)> {
        let price = self
            .catalog()?
            .item(item)?
            .price
            .ok_or(Error::MissingField("Preț vânzare"))?;
        let rate = self.rate_or_stored(None, "EUR", date)?;
        Ok((rate, price.scaled(rate.units(), 1_000_000)?))
    }

    /// The sale prices with VAT of an item that are for everyone, besides its own: the
    /// ones a transfer to a shop offers.
    pub fn general_prices(&self, item: i64) -> Result<Vec<Price>> {
        let article = self.catalog()?.item(item)?.clone();
        let rate = match article.vat {
            Some(rate) => rate,
            None => self.default_vat()?,
        };
        let mut statement = self.conn.prepare(
            "SELECT price FROM item_price WHERE item = ?1 AND partner IS NULL AND grp IS NULL",
        )?;
        let prices: Vec<Price> = statement
            .query_map([item], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        prices
            .into_iter()
            .map(|p| p.scaled(10_000 + rate.units(), 10_000))
            .collect()
    }

    pub(crate) fn put_lot_item(&self, tx: &Transaction<'_>, item: i64, lots: bool) -> Result<()> {
        tx.execute(
            "INSERT INTO item_flag VALUES (?1, ?2, '')
             ON CONFLICT (item) DO UPDATE SET lots = ?2",
            params![item, lots],
        )?;
        Ok(())
    }

    /// The items followed by lot; none when the company does not follow lots.
    pub(crate) fn lot_items(&self) -> Result<HashSet<i64>> {
        if !self.options()?.lot_tracking {
            return Ok(HashSet::new());
        }
        let mut statement = self
            .conn
            .prepare("SELECT item FROM item_flag WHERE lots ORDER BY item")?;
        let rows = statement.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The lot of an item by its code, made when it is new.
    pub(crate) fn lot_of(
        &self,
        tx: &Transaction<'_>,
        item: i64,
        code: &str,
        expiry: Option<NaiveDate>,
    ) -> Result<i64> {
        let code = code.trim();
        if code.is_empty() || code.len() > 50 {
            return Err(Error::MissingField("Lot"));
        }
        let found: Option<(i64, Option<NaiveDate>)> = tx
            .query_row(
                "SELECT id, expiry FROM lot WHERE item = ?1 AND code = ?2",
                params![item, code],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match found {
            Some((id, old)) => {
                if let (Some(new), Some(old)) = (expiry, old)
                    && new != old
                {
                    return Err(Error::Rule(format!(
                        "Lotul {code} are valabilitatea {}",
                        old.format("%d.%m.%Y")
                    )));
                }
                if expiry.is_some() && old.is_none() {
                    tx.execute(
                        "UPDATE lot SET expiry = ?2 WHERE id = ?1",
                        params![id, expiry],
                    )?;
                }
                Ok(id)
            }
            None => {
                tx.execute(
                    "INSERT INTO lot (item, code, expiry) VALUES (?1, ?2, ?3)",
                    params![item, code, expiry],
                )?;
                Ok(tx.last_insert_rowid())
            }
        }
    }

    pub(crate) fn set_stock_lot(
        &self,
        tx: &Transaction<'_>,
        line: i64,
        lot: Option<i64>,
    ) -> Result<()> {
        tx.execute("DELETE FROM stock_line_lot WHERE line = ?1", [line])?;
        if let Some(lot) = lot {
            tx.execute("INSERT INTO stock_line_lot VALUES (?1, ?2)", [line, lot])?;
        }
        Ok(())
    }

    /// The lots named on the lines of purchases and sales, then of stock documents.
    pub(crate) fn chosen_lots(&self, stock: bool) -> Result<BTreeMap<i64, i64>> {
        let lines = if stock { Lines::Stock } else { Lines::Trade };
        self.pairs(&format!("SELECT line, lot FROM {}", lines.tables().0))
    }

    pub(crate) fn chosen_receipts(&self, stock: bool) -> Result<BTreeMap<i64, Origin>> {
        let lines = if stock { Lines::Stock } else { Lines::Trade };
        let mut statement = self
            .conn
            .prepare(&format!("SELECT line, receipt FROM {}", lines.tables().1))?;
        let rows =
            statement.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        let mut picks = BTreeMap::new();
        for row in rows {
            let (line, key) = row?;
            if let Some(origin) = Origin::parse(&key) {
                picks.insert(line, origin);
            }
        }
        Ok(picks)
    }

    /// What each lot or receipt gives to the lines that take from more than one.
    pub(crate) fn chosen_shares(&self, lines: Lines) -> Result<BTreeMap<i64, Vec<Share>>> {
        let mut statement = self.conn.prepare(&format!(
            "SELECT line, lot, receipt, quantity FROM {} ORDER BY line, place",
            lines.parts()
        ))?;
        let mut rows = statement.query([])?;
        let mut shares: BTreeMap<i64, Vec<Share>> = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let receipt: String = row.get(2)?;
            shares.entry(row.get(0)?).or_default().push(Share {
                pick: Pick {
                    lot: row.get(1)?,
                    receipt: Origin::parse(&receipt),
                },
                quantity: row.get(3)?,
            });
        }
        Ok(shares)
    }

    pub(crate) fn product_lots(&self) -> Result<BTreeMap<i64, i64>> {
        self.pairs("SELECT doc, lot FROM stock_doc_lot")
    }

    fn pairs(&self, sql: &str) -> Result<BTreeMap<i64, i64>> {
        let mut statement = self.conn.prepare(sql)?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The code and expiry of every lot.
    pub(crate) fn lot_names(&self) -> Result<BTreeMap<i64, (String, Option<NaiveDate>)>> {
        let mut statement = self.conn.prepare("SELECT id, code, expiry FROM lot")?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The stock of a pile split by lot.
    pub(crate) fn lots_of(&self, pile: &Pile) -> Result<Vec<LotStock>> {
        let names = self.lot_names()?;
        Ok(lot_sums(pile)
            .into_iter()
            .map(|(tag, (quantity, value))| {
                let lot = tag.and_then(|id| names.get(&id).cloned());
                (lot, Quantity::from_units(quantity), value)
            })
            .collect())
    }

    /// What an issue of an item from a warehouse can take now.
    pub fn available(&self, item: i64, warehouse: i64) -> Result<Vec<Available>> {
        self.available_until(item, warehouse, None)
    }

    /// The same at the end of a day, for a document of that day.
    pub(crate) fn available_until(
        &self,
        item: i64,
        warehouse: i64,
        until: Option<NaiveDate>,
    ) -> Result<Vec<Available>> {
        let book = self.stock_book_until(None, until)?;
        let names = self.lot_names()?;
        let followed = self.lot_items()?.contains(&item);
        let Some(pile) = book.piles.get(&(warehouse, item)) else {
            return Ok(Vec::new());
        };
        let numbers: BTreeMap<Origin, &str> = book
            .movements
            .iter()
            .filter_map(|m| Some((m.receipt?, m.number.as_str())))
            .collect();
        let mut found: Vec<Available> = Vec::new();
        for lot in &pile.lots {
            let (code, expiry) = lot
                .tag
                .and_then(|id| names.get(&id).cloned())
                .unwrap_or_default();
            // A lot is chosen as a whole; a receipt one by one.
            if followed {
                if code.is_empty() {
                    continue;
                }
                if let Some(same) = found.iter_mut().find(|a| a.lot == code) {
                    let value = same.quantity.times(same.price)? + lot.value.total();
                    same.quantity = Quantity::from_units(same.quantity.units() + lot.quantity);
                    same.price = unit_price(value, same.quantity);
                    continue;
                }
            }
            let quantity = Quantity::from_units(lot.quantity);
            found.push(Available {
                lot: code,
                expiry,
                receipt: if followed {
                    String::new()
                } else {
                    lot.origin.map(Origin::key).unwrap_or_default()
                },
                number: lot
                    .origin
                    .and_then(|o| numbers.get(&o))
                    .map_or_else(String::new, |n| (*n).to_owned()),
                date: lot.date,
                quantity,
                price: unit_price(lot.value.total(), quantity),
            });
        }
        // The lot that expires first comes first.
        found.sort_by_key(|a| (a.expiry.unwrap_or(NaiveDate::MAX), a.date));
        Ok(found)
    }

    /// The choice of each line of a purchase or sale, or of a stock document.
    pub fn line_choices(&self, document: i64, stock: bool) -> Result<BTreeMap<i64, Chosen>> {
        let lots = self.lot_names()?;
        let chosen = self.chosen_lots(stock)?;
        let picks = self.chosen_receipts(stock)?;
        let shares = self.chosen_shares(if stock { Lines::Stock } else { Lines::Trade })?;
        let ids: Vec<i64> = if stock {
            let lines = self.stored_stock_lines(document)?;
            lines.iter().map(|l| l.id).collect()
        } else {
            self.lines(document)?.iter().map(|l| l.id).collect()
        };
        let mut choices = BTreeMap::new();
        for id in ids {
            if let Some(parts) = shares.get(&id) {
                let choice = Chosen {
                    parts: parts.iter().map(|s| chosen_part(s, &lots)).collect(),
                    ..Chosen::default()
                };
                choices.insert(id, choice);
                continue;
            }
            let (code, expiry) = chosen
                .get(&id)
                .and_then(|lot| lots.get(lot).cloned())
                .unwrap_or_default();
            let receipt = picks.get(&id).map(|o| o.key()).unwrap_or_default();
            if !code.is_empty() || !receipt.is_empty() {
                let choice = Chosen {
                    lot: code,
                    expiry,
                    receipt,
                    ..Chosen::default()
                };
                choices.insert(id, choice);
            }
        }
        Ok(choices)
    }

    /// The id of a lot that an issue names: one that the article has already.
    fn known_lot(&self, tx: &Transaction<'_>, item: i64, code: &str) -> Result<i64> {
        tx.query_row(
            "SELECT id FROM lot WHERE item = ?1 AND code = ?2",
            params![item, code.trim()],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Error::UnknownRecord("Lotul"))
    }

    /// Forgets from where a line takes, for a line that got another article or warehouse.
    pub(crate) fn drop_choice(&self, tx: &Transaction<'_>, lines: Lines, line: i64) -> Result<()> {
        let (lots, picks) = lines.tables();
        for table in [lots, picks, lines.parts()] {
            tx.execute(&format!("DELETE FROM {table} WHERE line = ?1"), [line])?;
        }
        Ok(())
    }

    /// A storno gives the pieces back to the lots that they left, and takes those of a
    /// purchase out of the receipt that the purchase made.
    pub(crate) fn copy_lots(&self, tx: &Transaction<'_>, from: i64, to: i64) -> Result<()> {
        let bought = self.document(from)?.header.direction == Direction::In;
        let named = self.stock_method_on(self.document(to)?.header.date)? == StockMethod::Manual;
        for (old, new) in self.lines(from)?.iter().zip(self.lines(to)?) {
            let ids = [old.id, new.id];
            tx.execute(
                "INSERT INTO line_lot SELECT ?2, lot FROM line_lot WHERE line = ?1",
                ids,
            )?;
            tx.execute(
                "INSERT INTO line_part SELECT ?2, place, lot, receipt, quantity FROM line_part
                 WHERE line = ?1",
                ids,
            )?;
            if bought && named && old.item.is_some() && old.quantity.units() > 0 {
                tx.execute(
                    "INSERT INTO line_pick VALUES (?1, ?2)",
                    params![new.id, Origin::Trade(old.id).key()],
                )?;
            }
        }
        Ok(())
    }

    /// Writes from which lots or receipts a line takes its quantity.
    fn put_parts(
        &self,
        tx: &Transaction<'_>,
        lines: Lines,
        line: i64,
        item: i64,
        quantity: Quantity,
        parts: &[&ChosenPart],
    ) -> Result<()> {
        let table = lines.parts();
        tx.execute(&format!("DELETE FROM {table} WHERE line = ?1"), [line])?;
        if parts.iter().any(|p| p.quantity.is_negative()) {
            return Err(Error::OutOfRange("Cantitate descărcată"));
        }
        let taken: i64 = parts.iter().map(|p| p.quantity.units()).sum();
        let wanted = quantity.units().abs();
        if taken != wanted {
            let problem = if taken < wanted {
                "nu este acoperită"
            } else {
                "este depășită"
            };
            return Err(Error::Rule(format!(
                "Cantitatea de descărcat {problem}: {} din {}",
                Quantity::from_units(taken),
                Quantity::from_units(wanted)
            )));
        }
        for (place, part) in (1_i64..).zip(parts) {
            let lot = if part.lot.trim().is_empty() {
                None
            } else {
                Some(self.known_lot(tx, item, &part.lot)?)
            };
            let receipt = known_receipt(&part.receipt)?;
            if lot.is_none() && receipt.is_empty() {
                return Err(Error::MissingField("Lot"));
            }
            tx.execute(
                &format!("INSERT INTO {table} VALUES (?1, ?2, ?3, ?4, ?5)"),
                params![line, place, lot, receipt, part.quantity],
            )?;
        }
        Ok(())
    }

    /// Writes the lot or the receipt of one line. A line that brings pieces in names a lot,
    /// a new one or a known one; a line that takes them out names known ones, and can share
    /// its quantity among them.
    #[allow(clippy::too_many_arguments)]
    fn put_choice(
        &self,
        tx: &Transaction<'_>,
        lines: Lines,
        line: i64,
        item: i64,
        quantity: Quantity,
        incoming: bool,
        chosen: &Chosen,
    ) -> Result<()> {
        let (lots, picks) = lines.tables();
        let parts: Vec<&ChosenPart> = chosen
            .parts
            .iter()
            .filter(|p| p.quantity != Quantity::ZERO)
            .collect();
        self.drop_choice(tx, lines, line)?;
        if parts.len() > 1 {
            return self.put_parts(tx, lines, line, item, quantity, &parts);
        }
        let mut chosen = chosen.clone();
        if let [only] = parts.as_slice() {
            // Checked like the others; one row then says it for the whole line.
            self.put_parts(tx, lines, line, item, quantity, &parts)?;
            self.drop_choice(tx, lines, line)?;
            chosen.lot.clone_from(&only.lot);
            chosen.expiry = None;
            chosen.receipt.clone_from(&only.receipt);
        }
        let code = chosen.lot.trim();
        if !code.is_empty() {
            let id = if incoming {
                self.lot_of(tx, item, code, chosen.expiry)?
            } else {
                self.known_lot(tx, item, code)?
            };
            tx.execute(&format!("INSERT INTO {lots} VALUES (?1, ?2)"), [line, id])?;
        }
        let receipt = known_receipt(&chosen.receipt)?;
        if !receipt.is_empty() {
            tx.execute(
                &format!("INSERT INTO {picks} VALUES (?1, ?2)"),
                params![line, receipt],
            )?;
        }
        Ok(())
    }

    /// Asks before an article gets a new lot, and writes what was typed about the lot.
    fn put_lot_details(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        item: i64,
        chosen: &Chosen,
    ) -> Result<()> {
        let code = chosen.lot.trim();
        if code.is_empty() {
            return Ok(());
        }
        let known = "SELECT 1 FROM lot WHERE item = ?1 AND code = ?2";
        if !tx.prepare(known)?.exists(params![item, code])? {
            actor.confirm(format!(
                "Lotul „{code}” nu este introdus la acest articol. Îl adăugați?"
            ))?;
        }
        if let Some(details) = &chosen.details {
            let lot = self.lot_of(tx, item, code, chosen.expiry)?;
            write_details(tx, lot, details)?;
        }
        Ok(())
    }

    /// The lots of an article, the one that expires first at the top.
    pub fn lots(&self, item: i64) -> Result<Vec<Lot>> {
        let mut statement = self.conn.prepare(
            "SELECT id, item, code, expiry, alert_days, notes, made FROM lot WHERE item = ?1
             ORDER BY expiry IS NULL, expiry, code",
        )?;
        let rows = statement.query_map([item], |r| {
            Ok(Lot {
                id: r.get(0)?,
                item: r.get(1)?,
                code: r.get(2)?,
                expiry: r.get(3)?,
                details: LotDetails {
                    alert_days: r.get(4)?,
                    notes: r.get(5)?,
                    made: r.get(6)?,
                },
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Adds a lot to an article, or changes one when it has an id.
    pub fn save_lot(&mut self, actor: &Actor, lot: &Lot) -> Result<i64> {
        let tx = self.write()?;
        let name = self.catalog()?.item(lot.item)?.name.clone();
        let code = lot.code.trim();
        if code.is_empty() || code.len() > 50 {
            return Err(Error::MissingField("Cod lot"));
        }
        let same = "SELECT 1 FROM lot WHERE item = ?1 AND code = ?2 AND id <> ?3";
        if tx.prepare(same)?.exists(params![lot.item, code, lot.id])? {
            return Err(Error::Rule(format!("Articolul are deja lotul {code}")));
        }
        let id = if lot.id == 0 {
            self.lot_of(&tx, lot.item, code, lot.expiry)?
        } else {
            let changed = tx.execute(
                "UPDATE lot SET (code, expiry) = (?3, ?4) WHERE id = ?1 AND item = ?2",
                params![lot.id, lot.item, code, lot.expiry],
            )?;
            if changed == 0 {
                return Err(Error::UnknownRecord("Lotul"));
            }
            lot.id
        };
        write_details(&tx, id, &lot.details)?;
        log(&tx, actor, "salvare lot", &format!("{name}: {code}"))?;
        tx.commit()?;
        Ok(id)
    }

    /// Only a lot that no document names can go.
    pub fn delete_lot(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let code: String = tx
            .query_row("SELECT code FROM lot WHERE id = ?1", [id], |r| r.get(0))
            .optional()?
            .ok_or(Error::UnknownRecord("Lotul"))?;
        delete_record(
            &tx,
            actor,
            "DELETE FROM lot WHERE id = ?1",
            id,
            "ștergere lot",
            format!("lotul {code}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The lots in stock whose alert has begun, with the pieces left of them.
    pub(crate) fn expiring_lots(&self, today: NaiveDate) -> Result<Vec<ExpiringLot>> {
        let mut statement = self.conn.prepare(
            "SELECT l.id, l.code, l.expiry, i.name, l.notes FROM lot l JOIN item i ON i.id = l.item
             WHERE l.alert_days > 0 AND l.expiry <= date(?1, '+' || l.alert_days || ' days')
             ORDER BY l.expiry, i.name, l.code",
        )?;
        let mut found: Vec<(i64, ExpiringLot)> = statement
            .query_map([today], |r| {
                let lot = ExpiringLot {
                    code: r.get(1)?,
                    expiry: r.get(2)?,
                    item: r.get(3)?,
                    notes: r.get(4)?,
                    left: Quantity::ZERO,
                };
                Ok((r.get(0)?, lot))
            })?
            .collect::<rusqlite::Result<_>>()?;
        if found.is_empty() || !self.options()?.lot_tracking {
            return Ok(Vec::new());
        }
        let mut left: BTreeMap<i64, i64> = BTreeMap::new();
        for ((warehouse, _), pile) in &self.stock_book(None)?.piles {
            if *warehouse == IN_USE || !self.sees_warehouse(*warehouse) {
                continue;
            }
            for lot in &pile.lots {
                if let Some(tag) = lot.tag {
                    *left.entry(tag).or_default() += lot.quantity;
                }
            }
        }
        found.retain_mut(|(id, lot)| {
            lot.left = Quantity::from_units(left.get(id).copied().unwrap_or(0));
            lot.left.units() > 0
        });
        Ok(found.into_iter().map(|(_, lot)| lot).collect())
    }

    pub fn choose_line(
        &mut self,
        actor: &Actor,
        document: i64,
        line: i64,
        chosen: &Chosen,
    ) -> Result<()> {
        let tx = self.write()?;
        let header = self.document(document)?;
        self.open_document(actor, &header)?;
        let found = self
            .lines(document)?
            .into_iter()
            .find(|l| l.id == line)
            .ok_or(Error::UnknownRecord("Linia"))?;
        let item = found
            .item
            .ok_or(Error::Refused("Loturile țin de liniile cu articol"))?;
        let incoming = (header.header.direction == Direction::In) != found.quantity.is_negative();
        if incoming {
            self.put_lot_details(&tx, actor, item, chosen)?;
        }
        let quantity = found.quantity;
        self.put_choice(&tx, Lines::Trade, line, item, quantity, incoming, chosen)?;
        log(&tx, actor, "lot pe linie", &header.header.number)?;
        tx.commit()?;
        Ok(())
    }

    pub fn choose_stock_line(
        &mut self,
        actor: &Actor,
        document: i64,
        line: i64,
        chosen: &Chosen,
    ) -> Result<()> {
        let tx = self.write()?;
        let (header, lines) = self.stock_document(document)?;
        if header.validated {
            return Err(Error::Validated(header.header.number));
        }
        self.check_date(actor, header.header.date)?;
        let found = lines
            .into_iter()
            .find(|l| l.id == line)
            .ok_or(Error::UnknownRecord("Linia"))?;
        let incoming = match header.header.kind {
            StockKind::Opening | StockKind::Disassembly => true,
            StockKind::Special => !found.quantity.is_negative(),
            _ => false,
        };
        // A counted lot can be one that the books do not know yet.
        let incoming = incoming || header.header.kind == StockKind::Count;
        if incoming {
            self.put_lot_details(&tx, actor, found.item, chosen)?;
        }
        let (item, quantity) = (found.item, found.quantity);
        self.put_choice(&tx, Lines::Stock, line, item, quantity, incoming, chosen)?;
        log(&tx, actor, "lot pe linie", &header.header.number)?;
        tx.commit()?;
        Ok(())
    }

    /// The lot of the product of a production, or of what a disassembly takes apart.
    pub fn choose_product_lot(
        &mut self,
        actor: &Actor,
        document: i64,
        chosen: &Chosen,
    ) -> Result<()> {
        let tx = self.write()?;
        let header = self.stock_document(document)?.0;
        if header.validated {
            return Err(Error::Validated(header.header.number));
        }
        self.check_date(actor, header.header.date)?;
        let item = header.header.item.ok_or(Error::MissingField("Articol"))?;
        tx.execute("DELETE FROM stock_doc_lot WHERE doc = ?1", [document])?;
        tx.execute("DELETE FROM stock_doc_part WHERE line = ?1", [document])?;
        // A disassembly takes its product out of stock, from one or more lots or receipts.
        let parts: Vec<&ChosenPart> = chosen
            .parts
            .iter()
            .filter(|p| p.quantity != Quantity::ZERO)
            .collect();
        if !parts.is_empty() {
            if header.header.kind != StockKind::Disassembly {
                return Err(Error::Refused("Produsul obținut are un singur lot"));
            }
            let quantity = header.header.quantity;
            self.put_parts(&tx, Lines::Product, document, item, quantity, &parts)?;
        } else if !chosen.lot.trim().is_empty() {
            self.put_lot_details(&tx, actor, item, chosen)?;
            let lot = self.lot_of(&tx, item, &chosen.lot, chosen.expiry)?;
            tx.execute("INSERT INTO stock_doc_lot VALUES (?1, ?2)", [document, lot])?;
        }
        log(&tx, actor, "lot pe produs", &header.header.number)?;
        tx.commit()?;
        Ok(())
    }

    /// The lot of the product of a stock document, or the lots and receipts that a
    /// disassembly takes it from.
    pub fn product_choice(&self, document: i64) -> Result<Option<Chosen>> {
        let names = self.lot_names()?;
        if let Some(shares) = self.chosen_shares(Lines::Product)?.get(&document) {
            return Ok(Some(Chosen {
                parts: shares.iter().map(|s| chosen_part(s, &names)).collect(),
                ..Chosen::default()
            }));
        }
        let lot = self.product_lots()?.get(&document).copied();
        let named = lot.and_then(|id| names.get(&id).cloned());
        Ok(named.map(|(lot, expiry)| Chosen {
            lot,
            expiry,
            ..Chosen::default()
        }))
    }

    /// The lots of the lines of a sale as its paper names them: each lot once for a line.
    pub(crate) fn printed_lots(&self, document: i64) -> Result<BTreeMap<i64, Vec<PrintedLot>>> {
        let lots = self.chosen_lots(false)?;
        let shares = self.chosen_shares(Lines::Trade)?;
        let mut known = self
            .conn
            .prepare("SELECT code, expiry, made, notes FROM lot WHERE id = ?1")?;
        let mut printed = BTreeMap::new();
        for line in self.lines(document)? {
            let mut sums: Vec<(i64, i64)> = Vec::new();
            for share in shares.get(&line.id).into_iter().flatten() {
                let Some(lot) = share.pick.lot else { continue };
                match sums.iter_mut().find(|s| s.0 == lot) {
                    Some(sum) => sum.1 += share.quantity,
                    None => sums.push((lot, share.quantity)),
                }
            }
            if let Some(lot) = lots.get(&line.id) {
                sums.push((*lot, line.quantity.units().abs()));
            }
            let mut own = Vec::new();
            for (lot, quantity) in sums {
                own.push(known.query_row([lot], |r| {
                    Ok(PrintedLot {
                        code: r.get(0)?,
                        expiry: r.get(1)?,
                        made: r.get(2)?,
                        notes: r.get(3)?,
                        quantity: Quantity::from_units(quantity),
                    })
                })?);
            }
            if !own.is_empty() {
                printed.insert(line.id, own);
            }
        }
        Ok(printed)
    }

    /// Refuses a validation that leaves a lot or a receipt unchosen. `picked` says which
    /// documents of the book are being validated.
    pub(crate) fn require_choices(
        &self,
        book: &Book,
        picked: impl Fn(Source, i64) -> bool,
    ) -> Result<()> {
        let followed = self.lot_items()?;
        let methods = self.stock_methods()?;
        let manual = |date: NaiveDate| {
            let method = methods.iter().rev().find(|(since, _)| *since <= date);
            method.is_some_and(|(_, m)| *m == StockMethod::Manual)
        };
        if followed.is_empty() && !methods.iter().any(|(_, m)| *m == StockMethod::Manual) {
            return Ok(());
        }
        let catalog = self.catalog()?;
        let mut problems = Vec::new();
        for movement in &book.movements {
            if !picked(movement.source, movement.document) || movement.warehouse == IN_USE {
                continue;
            }
            let lots = followed.contains(&movement.item);
            let name = || {
                catalog
                    .item(movement.item)
                    .map_or_else(|_| String::new(), |i| i.name.clone())
            };
            let number = &movement.number;
            // A stocktaking compares with the books and chooses nothing.
            if movement.source == Source::Stock(StockKind::Count) {
                continue;
            }
            if movement.uneven {
                problems.push(format!(
                    "{number}: {}: împărțiți din nou cantitatea pe loturi sau intrări",
                    name()
                ));
            } else if lots && movement.quantity.units() > 0 && movement.without_lot() {
                problems.push(format!("{number}: {}: completați lotul", name()));
            } else if lots && movement.quantity.units() < 0 && movement.unnamed {
                problems.push(format!("{number}: {}: alegeți lotul", name()));
            } else if lots && movement.missing {
                problems.push(format!(
                    "{number}: {}: lotul ales nu are destule bucăți",
                    name()
                ));
            } else if !movement.parts.is_empty() && movement.missing {
                problems.push(format!(
                    "{number}: {}: o intrare aleasă nu are destule bucăți",
                    name()
                ));
            } else if !lots && manual(movement.date) && movement.unchosen {
                problems.push(format!(
                    "{number}: {}: alegeți intrarea din care se descarcă",
                    name()
                ));
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(Error::Report(problems))
        }
    }
}

/// A lot below its article on an invoice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PrintedLot {
    pub code: String,
    pub quantity: Quantity,
    pub expiry: Option<NaiveDate>,
    pub made: Option<NaiveDate>,
    pub notes: String,
}

/// A lot whose alert has begun.
pub(crate) struct ExpiringLot {
    pub item: String,
    pub code: String,
    pub expiry: NaiveDate,
    pub notes: String,
    pub left: Quantity,
}

fn chosen_part(share: &Share, lots: &BTreeMap<i64, (String, Option<NaiveDate>)>) -> ChosenPart {
    let lot = share.pick.lot.and_then(|id| lots.get(&id).cloned());
    let (lot, expiry) = lot.unwrap_or_default();
    ChosenPart {
        lot,
        expiry,
        receipt: share.pick.receipt.map(Origin::key).unwrap_or_default(),
        quantity: Quantity::from_units(share.quantity),
    }
}

/// The key of a receipt as the tables keep it, or nothing when none is named.
fn known_receipt(key: &str) -> Result<String> {
    if key.is_empty() {
        return Ok(String::new());
    }
    let origin = Origin::parse(key).ok_or(Error::UnknownRecord("Intrarea"))?;
    Ok(origin.key())
}

fn write_details(tx: &Transaction<'_>, lot: i64, details: &LotDetails) -> Result<()> {
    let notes = details.notes.trim();
    if details.alert_days > 3_650 {
        return Err(Error::OutOfRange("Zile alertă"));
    }
    if notes.chars().count() > 200 {
        return Err(Error::OutOfRange("Explicație (cel mult 200 de caractere)"));
    }
    tx.execute(
        "UPDATE lot SET (alert_days, notes, made) = (?2, ?3, ?4) WHERE id = ?1",
        params![lot, details.alert_days, notes, details.made],
    )?;
    Ok(())
}
