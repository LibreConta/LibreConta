//! The point of sale: receipts typed article by article, booked one by one or together,
//! and the sales of a fiscal Z report.

use chrono::NaiveDate;
use rusqlite::{Transaction, params};
use serde::{Deserialize, Serialize};

use crate::catalog::WarehouseKind;
use crate::decimal::{Price, Quantity};
use crate::document::{Direction, Document, DocumentHeader, NewLine};
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::{Error, Result};

/// A receipt has one screen of articles.
const MAX_LINES: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PosLine {
    pub item: i64,
    pub quantity: Quantity,
    /// With VAT, as on the receipt. The sale price of the item when empty.
    #[serde(default)]
    pub price: Option<Price>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewReceipt {
    pub date: NaiveDate,
    pub partner: i64,
    pub warehouse: i64,
    pub lines: Vec<PosLine>,
    /// Kept aside, to be booked together with others.
    #[serde(default)]
    pub accumulate: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Receipt {
    pub id: i64,
    pub date: NaiveDate,
    pub partner: i64,
    pub warehouse: i64,
    /// `Nr. bon`: in the order in which the receipts were typed.
    pub number: i64,
    pub total: Money,
    pub cash: Money,
    pub tickets: Money,
    pub card: Money,
    /// `Ok`: goes into the next sale made of receipts.
    pub ok: bool,
    /// A command file was made for the cash register.
    pub printed: bool,
    pub lines: Vec<PosLine>,
}

/// What can be changed at a receipt that waits: how it was paid, and the tick. The rest of the
/// total is cash.
#[derive(Debug, Clone, Deserialize)]
pub struct ReceiptChange {
    pub tickets: Money,
    pub card: Money,
    pub ok: bool,
}

/// The sales of a Z report and what their validation warns about.
#[derive(Debug, Clone, Serialize)]
pub struct ZRecorded {
    pub documents: Vec<Document>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Recorded {
    /// The sale made, unless the receipt was kept aside.
    pub document: Option<Document>,
    pub receipt: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ZKind {
    #[default]
    Goods,
    Services,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ZLine {
    /// The fictitious customer of one way of collecting, with a class 5 account.
    pub partner: i64,
    pub rate: crate::decimal::Percent,
    /// With VAT.
    pub total: Money,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ZReport {
    pub date: NaiveDate,
    pub number: String,
    #[serde(default)]
    pub kind: ZKind,
    /// A global-value warehouse, when the goods leave one.
    #[serde(default)]
    pub warehouse: Option<i64>,
    /// How many receipts the report closes, for form 394.
    #[serde(default)]
    pub receipts: Option<i64>,
    pub lines: Vec<ZLine>,
}

fn receipt_header(partner: i64, date: NaiveDate, number: String) -> DocumentHeader {
    DocumentHeader {
        direction: Direction::Out,
        kind: "B".to_owned(),
        number,
        partner,
        cash_vat: false,
        date,
        due: None,
        spv_id: String::new(),
        document_date: None,
        notes: String::new(),
        agent: None,
    }
}

impl Ledger {
    /// The sale lines of receipt articles, with the price kept as the receipt shows it.
    fn receipt_lines(
        &self,
        warehouse: i64,
        lines: &[PosLine],
    ) -> Result<Vec<(NewLine, Price, Money)>> {
        if lines.is_empty() {
            return Err(Error::MissingField("Articol"));
        }
        if lines.len() > MAX_LINES {
            return Err(Error::TooLarge);
        }
        let catalog = self.catalog()?;
        if catalog.warehouse(warehouse)?.kind != WarehouseKind::QuantityValue {
            return Err(Error::Refused("Alegeți o gestiune cantitativ-valorică"));
        }
        let mut sale = Vec::new();
        for line in lines {
            let item = catalog.item(line.item)?;
            let price = line
                .price
                .or(item.price_with_vat)
                .filter(|p| *p != Price::ZERO)
                .ok_or(Error::Report(vec![format!(
                    "{}: nu are preț de vânzare",
                    item.name
                )]))?;
            if line.quantity.units() <= 0 || price.is_negative() {
                return Err(Error::OutOfRange("Cantitate"));
            }
            let total = line.quantity.times(price)?;
            let new = NewLine {
                item_type: Some(item.item_type.clone()),
                warehouse: Some(warehouse),
                item: Some(line.item),
                quantity: line.quantity,
                total: Some(total),
                ..NewLine::default()
            };
            sale.push((new, price, total));
        }
        Ok(sale)
    }

    fn sell(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        header: &DocumentHeader,
        lines: &[NewLine],
        typed: bool,
    ) -> Result<i64> {
        let id = self.put_document(tx, actor, None, header, false)?;
        let document = self.document(id)?;
        for new in lines {
            let mut line = self.complete_line(&document, new)?;
            line.id = self.insert_line(tx, id, None, &line, typed.then_some(new))?;
            self.follow_packaging(tx, actor, id, &line)?;
        }
        Ok(id)
    }

    /// Records a receipt as a sale of its own, or keeps it aside.
    pub fn record_receipt(&mut self, actor: &Actor, new: &NewReceipt) -> Result<Recorded> {
        let tx = self.write()?;
        self.check_date(actor, new.date)?;
        self.party(Direction::Out, new.partner)?;
        self.usable_partner(Some(actor), new.partner)?;
        let lines = self.receipt_lines(new.warehouse, &new.lines)?;
        // The till sells at the price of the article; a typed one is a change.
        let catalog = self.catalog()?;
        for (line, (_, price, _)) in new.lines.iter().zip(&lines) {
            if catalog.item(line.item)?.price_with_vat != Some(*price) {
                self.require_price_right()?;
            }
        }
        let recorded = if new.accumulate {
            tx.execute(
                "INSERT INTO pos_receipt (date, partner, warehouse, number)
                 SELECT ?1, ?2, ?3, coalesce(max(number), 0) + 1 FROM pos_receipt",
                params![new.date, new.partner, new.warehouse],
            )?;
            let receipt = tx.last_insert_rowid();
            for (position, (line, (_, price, _))) in new.lines.iter().zip(&lines).enumerate() {
                tx.execute(
                    "INSERT INTO pos_line VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![receipt, position as i64, line.item, line.quantity, price],
                )?;
            }
            log(&tx, actor, "bon de casă în așteptare", &receipt.to_string())?;
            (None, Some(receipt))
        } else {
            let header = receipt_header(new.partner, new.date, String::new());
            let lines: Vec<NewLine> = lines.into_iter().map(|(l, _, _)| l).collect();
            (Some(self.sell(&tx, actor, &header, &lines, false)?), None)
        };
        tx.commit()?;
        Ok(Recorded {
            document: recorded.0.map(|id| self.document(id)).transpose()?,
            receipt: recorded.1,
        })
    }

    /// The receipts not yet booked as a sale, of the warehouses that the user sees.
    pub fn pending_receipts(&self) -> Result<Vec<Receipt>> {
        let mut receipts = self.all_pending_receipts()?;
        receipts.retain(|r| self.sees_warehouse(r.warehouse));
        Ok(receipts)
    }

    fn all_pending_receipts(&self) -> Result<Vec<Receipt>> {
        let mut statement = self.conn.prepare(
            "SELECT id, date, partner, warehouse, number, tickets, card, ok, command <> ''
             FROM pos_receipt WHERE document IS NULL ORDER BY date, id",
        )?;
        let mut receipts: Vec<Receipt> = statement
            .query_map([], |r| {
                Ok(Receipt {
                    id: r.get(0)?,
                    date: r.get(1)?,
                    partner: r.get(2)?,
                    warehouse: r.get(3)?,
                    number: r.get(4)?,
                    total: Money::ZERO,
                    cash: Money::ZERO,
                    tickets: r.get(5)?,
                    card: r.get(6)?,
                    ok: r.get(7)?,
                    printed: r.get(8)?,
                    lines: Vec::new(),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut lines = self.conn.prepare(
            "SELECT item, quantity, price FROM pos_line WHERE receipt = ?1 ORDER BY position",
        )?;
        // The deposit of the packaging is collected with the articles.
        let deposits = self.sgr_deposits()?;
        for receipt in &mut receipts {
            receipt.lines = lines
                .query_map([receipt.id], |r| {
                    Ok(PosLine {
                        item: r.get(0)?,
                        quantity: r.get(1)?,
                        price: Some(r.get(2)?),
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            for line in &receipt.lines {
                receipt.total += line.quantity.times(line.price.unwrap_or_default())?;
                if let Some(deposit) = deposits.get(&line.item) {
                    receipt.total += line.quantity.times(*deposit)?;
                }
            }
            receipt.cash = receipt.total - receipt.tickets - receipt.card;
        }
        Ok(receipts)
    }

    /// A receipt that waits, for a user who sees its warehouse.
    pub(crate) fn pending_receipt(&self, id: i64) -> Result<Receipt> {
        self.pending_receipts()?
            .into_iter()
            .find(|r| r.id == id)
            .ok_or(Error::UnknownRecord("Bonul în așteptare"))
    }

    /// The sale of one receipt that waits.
    pub(crate) fn sale_of_receipt(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        receipt: &Receipt,
    ) -> Result<i64> {
        let lines: Vec<NewLine> = self
            .receipt_lines(receipt.warehouse, &receipt.lines)?
            .into_iter()
            .map(|(line, _, _)| line)
            .collect();
        let header = receipt_header(receipt.partner, receipt.date, String::new());
        self.sell(tx, actor, &header, &lines, false)
    }

    /// How a receipt that waits was paid, and whether it goes into the next sale.
    pub fn change_receipt(
        &mut self,
        actor: &Actor,
        id: i64,
        new: &ReceiptChange,
    ) -> Result<Receipt> {
        let tx = self.write()?;
        let receipt = self.pending_receipt(id)?;
        if new.tickets.is_negative()
            || new.card.is_negative()
            || new.tickets + new.card > receipt.total
        {
            return Err(Error::Refused(
                "Tichetele și cardul nu pot depăși totalul bonului",
            ));
        }
        tx.execute(
            "UPDATE pos_receipt SET tickets = ?2, card = ?3, ok = ?4 WHERE id = ?1",
            params![id, new.tickets, new.card, new.ok],
        )?;
        log(
            &tx,
            actor,
            "modificare bon de casă",
            &receipt.number.to_string(),
        )?;
        tx.commit()?;
        self.pending_receipt(id)
    }

    pub fn delete_receipt(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        tx.execute(
            "DELETE FROM pos_receipt WHERE id = ?1 AND document IS NULL",
            [id],
        )?;
        log(&tx, actor, "ștergere bon de casă", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// Books the chosen receipts as one sale. Equal items at equal prices add up.
    pub fn post_receipts(
        &mut self,
        actor: &Actor,
        ids: &[i64],
        date: NaiveDate,
    ) -> Result<Document> {
        let tx = self.write()?;
        let chosen: Vec<Receipt> = self
            .all_pending_receipts()?
            .into_iter()
            .filter(|r| ids.contains(&r.id))
            .collect();
        let Some(first) = chosen.first() else {
            return Err(Error::Refused("Alegeți bonurile de înregistrat"));
        };
        let (partner, warehouse) = (first.partner, first.warehouse);
        if chosen
            .iter()
            .any(|r| (r.partner, r.warehouse) != (partner, warehouse))
        {
            return Err(Error::Refused(
                "Bonurile au clienți sau gestiuni diferite. Înregistrați-le pe rând",
            ));
        }
        let mut merged: Vec<PosLine> = Vec::new();
        for line in chosen.iter().flat_map(|r| &r.lines) {
            match merged
                .iter_mut()
                .find(|m| m.item == line.item && m.price == line.price)
            {
                Some(same) => {
                    same.quantity =
                        Quantity::from_units(same.quantity.units() + line.quantity.units());
                }
                None => merged.push(line.clone()),
            }
        }
        let lines: Vec<NewLine> = self
            .receipt_lines(warehouse, &merged)?
            .into_iter()
            .map(|(l, _, _)| l)
            .collect();
        let header = receipt_header(partner, date, String::new());
        let document = self.sell(&tx, actor, &header, &lines, false)?;
        // `Nr. bonuri` of the sale.
        tx.execute(
            "INSERT INTO sale_extra (document, receipts) VALUES (?1, ?2)
             ON CONFLICT (document) DO UPDATE SET receipts = ?2",
            params![document, chosen.len() as i64],
        )?;
        for receipt in &chosen {
            tx.execute(
                "UPDATE pos_receipt SET document = ?2 WHERE id = ?1",
                [receipt.id, document],
            )?;
        }
        tx.commit()?;
        self.document(document)
    }

    /// One validated sale for each way of collecting, under the number of the Z report.
    /// The class 5 account of its customer records the collection.
    pub fn record_z_report(&mut self, actor: &Actor, report: &ZReport) -> Result<ZRecorded> {
        let tx = self.write()?;
        self.check_date(actor, report.date)?;
        let number = report.number.trim().to_owned();
        if number.is_empty() {
            return Err(Error::MissingField("Număr raport Z"));
        }
        if report.lines.is_empty() || report.lines.len() > MAX_LINES {
            return Err(Error::MissingField("Sume"));
        }
        let used: bool = tx
            .prepare("SELECT 1 FROM document WHERE direction = 'out' AND number = ?1")?
            .exists([&number])?;
        if used {
            actor.confirm(format!(
                "Numărul {number} este folosit de o altă ieșire. Salvați datele?"
            ))?;
        }
        let shop = report
            .warehouse
            .map(|id| {
                self.warehouses()?
                    .into_iter()
                    .find(|w| w.id == id && w.kind == WarehouseKind::GlobalValue)
                    .ok_or(Error::Refused("Alegeți o gestiune global-valorică"))
            })
            .transpose()?;
        let (income, what) = match report.kind {
            ZKind::Goods => ("707", "Vânzare mărfuri"),
            ZKind::Services => ("704", "Prestări servicii"),
        };
        let mut partners: Vec<i64> = Vec::new();
        for line in &report.lines {
            if !partners.contains(&line.partner) {
                partners.push(line.partner);
            }
        }
        // The number is shared by the documents of one report on purpose.
        let agreed = Actor {
            confirmed: true,
            ..actor.clone()
        };
        let mut made = Vec::new();
        for partner in partners {
            let party = self.party(Direction::Out, partner)?;
            if !party.account.as_str().starts_with('5') {
                return Err(Error::Report(vec![format!(
                    "{}: contul clientului trebuie să fie de clasa 5 (5311, 5125, 5328)",
                    party.name
                )]));
            }
            let mut lines = Vec::new();
            for line in report.lines.iter().filter(|l| l.partner == partner) {
                if line.total.is_zero() {
                    continue;
                }
                let account = match (&shop, report.kind) {
                    (Some(shop), ZKind::Goods) => shop.analytic(&income.parse()?),
                    _ => income.parse()?,
                };
                lines.push(NewLine {
                    name: format!("{what} Z {number}"),
                    rate: Some(line.rate),
                    quantity: Quantity::from_units(1_000),
                    total: Some(line.total),
                    account: Some(account),
                    warehouse: shop.as_ref().map(|s| s.id),
                    ..NewLine::default()
                });
            }
            if lines.is_empty() {
                continue;
            }
            let header = receipt_header(partner, report.date, number.clone());
            made.push(self.sell(&tx, &agreed, &header, &lines, true)?);
        }
        // Every document counts for one receipt at least, so the first one has the rest.
        let others = made.len() as i64 - 1;
        if let (Some(receipts), Some(first)) = (report.receipts, made.first())
            && receipts > others + 1
        {
            tx.execute(
                "INSERT INTO sale_extra (document, receipts) VALUES (?1, ?2)
                 ON CONFLICT (document) DO UPDATE SET receipts = ?2",
                params![first, receipts - others],
            )?;
        }
        let warnings = self.validate_within(&tx, &agreed, &made)?.warnings;
        log(&tx, actor, "raport Z", &number)?;
        tx.commit()?;
        Ok(ZRecorded {
            documents: made
                .into_iter()
                .map(|id| self.document(id))
                .collect::<Result<_>>()?,
            warnings,
        })
    }
}
