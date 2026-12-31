//! What can be done from a purchase: a consumption or put-into-use voucher, and the sale
//! prices and markup of the goods.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::catalog::WarehouseKind;
use crate::decimal::{Percent, Price, Quantity, divide};
use crate::document::{Direction, Document, Line, line_costs};
use crate::ledger::{Actor, Ledger, NewEntry, insert_entry, log};
use crate::money::Money;
use crate::stock::{StockKind, unit_price};
use crate::stock_doc::{NewStockLine, StockHeader};
use crate::{Error, Result};

/// What a voucher can take of a purchase line.
#[derive(Debug, Clone)]
pub struct VoucherLine {
    pub warehouse: i64,
    pub item: i64,
    /// What no voucher of this purchase took yet.
    pub quantity: Quantity,
}

/// A voucher made from a purchase.
#[derive(Debug, Clone, Serialize)]
pub struct Voucher {
    pub id: i64,
    pub kind: StockKind,
    pub number: String,
    pub date: NaiveDate,
}

/// The goods of a purchase line with what they cost and sell for.
#[derive(Debug, Clone, Serialize)]
pub struct Markup {
    pub line: i64,
    pub item: i64,
    pub name: String,
    /// The acquisition cost of one piece.
    pub cost: Price,
    pub price_with_vat: Price,
    /// Sale price without VAT minus cost, for one piece.
    pub markup: Price,
    /// The markup over the cost.
    pub percent: Percent,
    pub rate: Percent,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SalePrice {
    pub item: i64,
    pub price_with_vat: Price,
}

/// The voucher of the free lines of one account, as its window has it. An empty field takes
/// that of the purchase, and no account takes them all.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FreeVoucher {
    pub use_of_objects: bool,
    pub account: Option<Symbol>,
    pub date: Option<NaiveDate>,
    pub number: String,
}

/// What the sale price of one article is worked out from: its two prices and the lowest,
/// average and highest price of its purchases, without VAT.
#[derive(Debug, Clone, Serialize)]
pub struct PricePanel {
    pub name: String,
    pub vat: Percent,
    pub price_with_vat: Price,
    /// The second price, without VAT.
    pub second: Option<Price>,
    pub min: Option<Price>,
    pub average: Option<Price>,
    pub max: Option<Price>,
}

/// The two sale prices as typed: the first with VAT, the second without.
#[derive(Debug, Clone, Deserialize)]
pub struct PriceChoice {
    pub price_with_vat: Price,
    #[serde(default)]
    pub second: Option<Price>,
}

/// The general price of an article that the second price stands in.
const SECOND_PRICE: &str = "SELECT rowid FROM item_price
    WHERE item = ?1 AND partner IS NULL AND grp IS NULL ORDER BY rowid LIMIT 1";

fn voucher_kind(use_of_objects: bool) -> StockKind {
    if use_of_objects {
        StockKind::Use
    } else {
        StockKind::Consumption
    }
}

impl Ledger {
    /// The lines of a validated purchase that can be consumed, or given into use.
    pub fn voucher_lines(&self, document: i64, use_of_objects: bool) -> Result<Vec<VoucherLine>> {
        let header = self.document(document)?;
        if !header.validated || header.header.direction != Direction::In {
            return Ok(Vec::new());
        }
        let catalog = self.catalog()?;
        let mut taken = self.conn.prepare(
            "SELECT coalesce(sum(s.quantity), 0) FROM purchase_voucher v
             JOIN stock_doc d ON d.id = v.voucher JOIN stock_line s ON s.doc = d.id
             WHERE v.document = ?1 AND s.item = ?2 AND d.warehouse = ?3 AND d.kind = ?4",
        )?;
        let mut used: BTreeMap<(i64, i64), i64> = BTreeMap::new();
        let mut lines = Vec::new();
        for line in self.lines(document)? {
            let (Some(warehouse), Some(item)) = (line.warehouse, line.item) else {
                continue;
            };
            let kind = catalog.item_type(item)?;
            let object = kind.account.as_ref().is_some_and(|a| a.belongs_to("303"));
            let fits = if use_of_objects {
                object
            } else {
                kind.consumable && !object
            };
            if !fits
                || line.quantity.units() <= 0
                || catalog.warehouse(warehouse)?.kind != WarehouseKind::QuantityValue
            {
                continue;
            }
            let code = voucher_kind(use_of_objects).code();
            let key = (warehouse, item);
            let left = match used.get(&key) {
                Some(left) => *left,
                None => taken.query_row(params![document, item, warehouse, code], |r| r.get(0))?,
            };
            let covered = left.min(line.quantity.units());
            used.insert(key, left - covered);
            let quantity = line.quantity.units() - covered;
            if quantity > 0 {
                lines.push(VoucherLine {
                    warehouse,
                    item,
                    quantity: Quantity::from_units(quantity),
                });
            }
        }
        Ok(lines)
    }

    /// The lines without an article on an account of materials or objects of inventory
    /// that are not consumed yet. Their whole invoiced quantity is used.
    pub fn free_consumption(&self, document: i64, use_of_objects: bool) -> Result<Vec<Line>> {
        let header = self.document(document)?;
        if !header.validated || header.header.direction != Direction::In {
            return Ok(Vec::new());
        }
        let wanted: &[&str] = if use_of_objects {
            &["303"]
        } else {
            &["301", "302"]
        };
        let mut booked = self.conn.prepare(
            "SELECT 1 FROM document_entry x JOIN entry e ON e.id = x.entry
             WHERE x.document = ?1 AND e.credit = ?2",
        )?;
        let mut lines = Vec::new();
        for line in self.lines(document)? {
            let account = line.account.as_str();
            if line.item.is_none()
                && line.value > Money::ZERO
                && wanted.iter().any(|w| account.starts_with(w))
                && !booked.exists(params![document, line.account])?
            {
                lines.push(line);
            }
        }
        Ok(lines)
    }

    /// Books the consumption of the free lines, or their putting into use with
    /// `8035=999`: one entry for each line, with its name, as the reference program. The entries belong to
    /// the purchase and go when it is devalidated.
    pub fn book_free_consumption(
        &mut self,
        actor: &Actor,
        document: i64,
        voucher: &FreeVoucher,
    ) -> Result<Vec<Line>> {
        let tx = self.write()?;
        let purchase = self.document(document)?;
        let header = &purchase.header;
        let date = voucher.date.unwrap_or(header.date);
        if date < header.date {
            return Err(Error::Refused("Bonul nu poate fi înainte de factură"));
        }
        self.check_date(actor, date)?;
        let mut lines = self.free_consumption(document, voucher.use_of_objects)?;
        lines.retain(|l| voucher.account.as_ref().is_none_or(|a| *a == l.account));
        if lines.is_empty() {
            return Err(Error::Refused("Nu sunt linii de dat în consum"));
        }
        let number = match voucher.number.trim() {
            "" => header.number.clone(),
            typed => typed.to_owned(),
        };
        let what = if voucher.use_of_objects {
            "Dare în folosință"
        } else {
            "Consum"
        };
        let all = self.lines(document)?;
        let costs = line_costs(&all)?;
        for (line, amount) in all.iter().zip(costs) {
            if !lines.iter().any(|l| l.id == line.id) {
                continue;
            }
            // 301 goes to 601, 3022 to 6022, 303 to 603.
            let stock = &line.account;
            let synthetic = stock.as_str().split('.').next().unwrap_or_default();
            let expense: Symbol = format!("6{}", &synthetic[1..]).parse()?;
            let mut pairs = vec![(expense, stock.clone())];
            if voucher.use_of_objects {
                pairs.push(("8035".parse()?, "999".parse()?));
            }
            for (debit, credit) in pairs {
                self.check_pair(&debit, &credit)?;
                let entry = NewEntry {
                    date,
                    document: number.clone(),
                    debit,
                    credit,
                    amount,
                    explanation: line.name.clone(),
                    kind: "Diverse".to_owned(),
                };
                let entry = insert_entry(&tx, &entry, None)?;
                tx.execute(
                    "INSERT INTO document_entry VALUES (?1, ?2)",
                    [document, entry],
                )?;
            }
        }
        log(&tx, actor, what, &header.number)?;
        tx.commit()?;
        Ok(lines)
    }

    /// `Bon de consum...`: the vouchers of what a purchase brought and none of its vouchers
    /// took yet, for materials and for objects of inventory, one for each warehouse. They
    /// are dated as the purchase and left unvalidated, so that they can be changed first.
    /// When there is nothing left, those made before.
    pub fn make_vouchers(&mut self, actor: &Actor, document: i64) -> Result<Vec<Voucher>> {
        let tx = self.write()?;
        let purchase = self.document(document)?;
        let header = &purchase.header;
        if !purchase.validated {
            return Err(Error::NotValidated(header.number.clone()));
        }
        let catalog = self.catalog()?;
        let date = header.date.format("%d.%m.%Y");
        let mut made = Vec::new();
        for (use_of_objects, text) in [
            (false, "Consum factura"),
            (true, "Ob. inv. aferente facturii"),
        ] {
            let mut places: BTreeMap<i64, Vec<VoucherLine>> = BTreeMap::new();
            for line in self.voucher_lines(document, use_of_objects)? {
                places.entry(line.warehouse).or_default().push(line);
            }
            for (warehouse, lines) in places {
                let header = StockHeader {
                    kind: voucher_kind(use_of_objects),
                    number: String::new(),
                    date: header.date,
                    warehouse: Some(warehouse),
                    target: None,
                    item: None,
                    quantity: Quantity::ZERO,
                    price: Price::ZERO,
                    notes: format!("{text} {}/{date}", header.number),
                };
                self.require_unbooked_stock(header.date)?;
                let voucher = self.put_stock_document(&tx, actor, None, &header)?;
                for line in lines {
                    self.usable_item(line.item)?;
                    let new = NewStockLine {
                        item: line.item,
                        quantity: line.quantity,
                        ..NewStockLine::default()
                    };
                    let new = self.complete_stock_line(&catalog, &header, &new)?;
                    self.write_stock_line(&tx, voucher, None, &new)?;
                }
                tx.execute(
                    "INSERT INTO purchase_voucher VALUES (?1, ?2)",
                    [voucher, document],
                )?;
                made.push(voucher);
            }
        }
        if made.is_empty() {
            made = self.purchase_vouchers(document)?;
        }
        let vouchers = made
            .into_iter()
            .map(|id| {
                let header = self.stock_document(id)?.0.header;
                Ok(Voucher {
                    id,
                    kind: header.kind,
                    number: header.number,
                    date: header.date,
                })
            })
            .collect::<Result<_>>()?;
        tx.commit()?;
        Ok(vouchers)
    }

    fn purchase_vouchers(&self, document: i64) -> Result<Vec<i64>> {
        let mut statement = self
            .conn
            .prepare("SELECT voucher FROM purchase_voucher WHERE document = ?1 ORDER BY voucher")?;
        let rows = statement.query_map([document], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Devalidating a purchase deletes the vouchers made from it.
    pub(crate) fn remove_purchase_vouchers(
        &self,
        tx: &Transaction<'_>,
        document: i64,
    ) -> Result<()> {
        for voucher in self.purchase_vouchers(document)? {
            let found = self.stock_document(voucher)?.0;
            // The user may have moved it into a month whose costs are booked.
            if found.validated {
                self.require_unbooked_stock(found.header.date)?;
            }
            tx.execute("DELETE FROM stock_doc WHERE id = ?1", [voucher])?;
        }
        Ok(())
    }

    /// The markup of each purchase line with stock that has a sale price.
    pub fn purchase_markups(&self, document: &Document) -> Result<Vec<Markup>> {
        if document.header.direction != Direction::In {
            return Ok(Vec::new());
        }
        let catalog = self.catalog()?;
        let lines = self.lines(document.id)?;
        let costs = line_costs(&lines)?;
        let extras = self.landed_extras(document.id, &lines)?;
        let mut markups = Vec::new();
        for ((line, cost), extra) in lines.iter().zip(costs).zip(extras) {
            let (Some(warehouse), Some(item)) = (line.warehouse, line.item) else {
                continue;
            };
            let article = catalog.item(item)?;
            let price_with_vat = line
                .sale_price
                .filter(|p| *p != Price::ZERO)
                .or(article.price_with_vat)
                .unwrap_or_default();
            let rate = catalog
                .warehouse(warehouse)?
                .vat
                .or(article.vat)
                .unwrap_or(line.rate);
            let cost = unit_price(cost + extra, line.quantity);
            let net = price_with_vat.scaled(10_000, 10_000 + rate.units())?;
            let markup = if price_with_vat == Price::ZERO {
                Price::ZERO
            } else {
                Price::from_units(net.units() - cost.units())
            };
            let percent = if cost == Price::ZERO {
                0
            } else {
                let units = divide(
                    i128::from(markup.units()) * 10_000,
                    i128::from(cost.units().abs()),
                );
                i64::try_from(units).unwrap_or(0)
            };
            markups.push(Markup {
                line: line.id,
                item,
                name: line.name.clone(),
                cost,
                price_with_vat,
                markup,
                percent: Percent::from_units(percent),
                rate,
            });
        }
        Ok(markups)
    }

    /// The sale price with VAT that gives a markup over the cost of one piece.
    pub fn price_for_markup(cost: Price, percent: Percent, rate: Percent) -> Result<Price> {
        cost.scaled(10_000 + percent.units(), 10_000)?
            .scaled(10_000 + rate.units(), 10_000)
    }

    pub fn price_panel(&self, item: i64) -> Result<PricePanel> {
        let article = self.item(item)?;
        let vat = article.vat.map_or_else(|| self.default_vat(), Ok)?;
        let second = self
            .conn
            .query_row(
                &format!("SELECT price FROM item_price WHERE rowid = ({SECOND_PRICE})"),
                [item],
                |r| r.get(0),
            )
            .optional()?;
        let mut statement = self.conn.prepare(
            "SELECT l.quantity, l.value FROM document_line l
             JOIN document d ON d.id = l.document
             WHERE d.direction = 'in' AND l.item = ?1 AND l.quantity > 0 AND l.value > 0",
        )?;
        let bought: Vec<(Quantity, Money)> = statement
            .query_map([item], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let prices = bought.iter().map(|&(q, v)| unit_price(v, q));
        let pieces = bought.iter().map(|b| b.0.units()).sum();
        let average = (!bought.is_empty()).then(|| {
            let value = bought.iter().map(|b| b.1).sum();
            unit_price(value, Quantity::from_units(pieces))
        });
        Ok(PricePanel {
            name: article.name,
            vat,
            price_with_vat: article.price_with_vat.unwrap_or_default(),
            second,
            min: prices.clone().min(),
            average,
            max: prices.max(),
        })
    }

    pub fn save_price_panel(
        &mut self,
        actor: &Actor,
        item: i64,
        chosen: &PriceChoice,
    ) -> Result<()> {
        let tx = self.write()?;
        if chosen.price_with_vat.is_negative() || chosen.second.is_some_and(Price::is_negative) {
            return Err(Error::OutOfRange("Preț vânzare"));
        }
        let name = self.item(item)?.name;
        self.set_sale_price(&tx, item, chosen.price_with_vat)?;
        let old: Option<i64> = tx
            .query_row(SECOND_PRICE, [item], |r| r.get(0))
            .optional()?;
        match (old, chosen.second) {
            (Some(row), Some(price)) => {
                tx.execute(
                    "UPDATE item_price SET price = ?2 WHERE rowid = ?1",
                    params![row, price],
                )?;
            }
            (Some(row), None) => {
                tx.execute("DELETE FROM item_price WHERE rowid = ?1", [row])?;
            }
            (None, Some(price)) => {
                tx.execute(
                    "INSERT INTO item_price (item, price) VALUES (?1, ?2)",
                    params![item, price],
                )?;
            }
            (None, None) => {}
        }
        log(&tx, actor, "calcul preț de vânzare", &name)?;
        tx.commit()?;
        Ok(())
    }

    /// Writes the computed sale prices to the items.
    pub fn set_sale_prices(&mut self, actor: &Actor, prices: &[SalePrice]) -> Result<()> {
        let tx = self.write()?;
        for wanted in prices {
            if wanted.price_with_vat.is_negative() {
                return Err(Error::OutOfRange("Preț vânzare"));
            }
            self.set_sale_price(&tx, wanted.item, wanted.price_with_vat)?;
        }
        log(
            &tx,
            actor,
            "calcul preț de vânzare",
            &prices.len().to_string(),
        )?;
        tx.commit()?;
        Ok(())
    }
}
