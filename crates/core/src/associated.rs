//! The transport invoice typed inside a purchase ("Facturi asociate"). It is an invoice of
//! its own, with its supplier, due date, payments and place in the statements and
//! declarations, but not a line of the list of purchases. It is booked with the purchase,
//! on the day of the purchase, straight on the accounts of the goods.

use std::collections::{BTreeMap, HashSet};

use chrono::NaiveDate;
use rusqlite::{Transaction, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::currency::{Rate, currency_code};
use crate::decimal::{Percent, Price, Quantity};
use crate::document::{Direction, Document, DocumentHeader, Line, NewLine, line_costs};
use crate::fx::NewFxLine;
use crate::landed::{spread, spread_to_last, takes_costs};
use crate::ledger::{Actor, Entry, Ledger, log};
use crate::money::Money;
use crate::period::Month;
use crate::vat::standard_rate;
use crate::{Error, Result};

/// The account of the line until the goods say which one.
const GOODS: &str = "371";

/// The currency and rate of an associated invoice; its reception is at the same rate.
fn keep_currency(tx: &Transaction<'_>, document: i64, currency: &str, rate: Rate) -> Result<()> {
    tx.execute(
        "INSERT INTO document_fx (document, currency, rate, reception_rate)
         VALUES (?1, ?2, ?3, ?3)",
        params![document, currency, rate],
    )?;
    Ok(())
}

#[derive(Debug, Clone, Deserialize)]
pub struct AssociatedInput {
    pub number: String,
    pub partner: i64,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub cash_vat: bool,
    pub date: NaiveDate,
    #[serde(default)]
    pub due: Option<NaiveDate>,
    /// Without VAT.
    pub value: Money,
    /// The standard rate of the date when empty.
    #[serde(default)]
    pub rate: Option<Percent>,
    /// In lei; computed at the rate when empty.
    #[serde(default)]
    pub vat: Option<Money>,
    /// The currency of `value`; lei when empty.
    #[serde(default)]
    pub currency: String,
    /// Lei for one unit of the currency; the stored rate of the date when empty.
    #[serde(default)]
    pub exchange: Option<Rate>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Associated {
    #[serde(flatten)]
    pub document: Document,
    pub rate: Percent,
    /// Of one typed in a currency: its value and rate there.
    pub currency: Option<String>,
    pub value_fx: Money,
    pub exchange: Option<Rate>,
}

impl Ledger {
    fn associated_of(&self, goods: i64) -> Result<Vec<i64>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT document FROM associated_document WHERE goods = ?1 ORDER BY document",
        )?;
        let rows = statement.query_map([goods], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn goods_of(&self, document: i64) -> Result<Option<i64>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT goods FROM associated_document WHERE document = ?1")?;
        let mut rows = statement.query_map([document], |r| r.get(0))?;
        Ok(rows.next().transpose()?)
    }

    /// The entries as the N.C. of a document shows them: a purchase with those of its typed
    /// invoices, the goods before the VAT.
    pub fn document_note(&self, id: i64) -> Result<Vec<Entry>> {
        let mut entries = self.document_entries(id)?;
        let typed = self.associated_of(id)?;
        if !typed.is_empty() {
            for invoice in typed {
                entries.extend(self.document_entries(invoice)?);
            }
            entries.sort_by_key(|e| e.debit.to_string());
        }
        Ok(entries)
    }

    /// The documents that belong inside a purchase, to be left out of the list.
    pub fn associated_documents(&self) -> Result<HashSet<i64>> {
        let mut statement = self
            .conn
            .prepare("SELECT document FROM associated_document")?;
        let rows = statement.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn associated_invoices(&self, goods: i64) -> Result<Vec<Associated>> {
        self.associated_of(goods)?
            .into_iter()
            .map(|id| {
                let lines = self.lines(id)?;
                let fx = self.document_fx(id)?;
                let mut value_fx = Money::ZERO;
                for line in &lines {
                    value_fx += self.line_fx(line.id)?.unwrap_or_default().value;
                }
                Ok(Associated {
                    document: self.document(id)?,
                    rate: lines.first().map_or(Percent::ZERO, |line| line.rate),
                    value_fx,
                    exchange: fx.as_ref().map(|fx| fx.rate),
                    currency: fx.map(|fx| fx.currency),
                })
            })
            .collect()
    }

    /// The purchase that a typed invoice can be added to or changed on.
    fn open_goods(&self, actor: &Actor, goods: i64) -> Result<Document> {
        let found = self.document(goods)?;
        self.open_document(actor, &found)?;
        if found.header.direction != Direction::In
            || found.header.kind == "A"
            || self.goods_of(goods)?.is_some()
        {
            return Err(Error::Refused("Facturile asociate țin de intrări"));
        }
        Ok(found)
    }

    /// Adds a transport invoice inside a purchase when `id` is empty, or changes it.
    pub fn save_associated(
        &mut self,
        actor: &Actor,
        goods: i64,
        id: Option<i64>,
        input: &AssociatedInput,
    ) -> Result<i64> {
        let tx = self.write()?;
        let found = self.open_goods(actor, goods)?;
        if id.is_some_and(|id| !matches!(self.goods_of(id), Ok(Some(of)) if of == goods)) {
            return Err(Error::UnknownRecord("Factura asociată"));
        }
        if input.number.trim().is_empty() {
            return Err(Error::MissingField("Nr. doc."));
        }
        if input.value <= Money::ZERO || input.vat.is_some_and(Money::is_negative) {
            return Err(Error::OutOfRange("Valoare"));
        }
        // It is booked with the purchase, so its journal is that of the same month.
        if Month::of(input.date) != Month::of(found.header.date) {
            return Err(Error::Refused(
                "Factura asociată are data în aceeași lună cu intrarea",
            ));
        }
        if !self.lines(goods)?.iter().any(takes_costs) {
            return Err(Error::Refused(
                "Documentul nu are linii de stoc peste care să se repartizeze costul",
            ));
        }
        let currency = match input.currency.trim() {
            "" => None,
            text => Some(currency_code(text)?).filter(|code| code != "RON"),
        };
        let header = DocumentHeader {
            direction: Direction::In,
            kind: input.kind.clone(),
            number: input.number.clone(),
            partner: input.partner,
            cash_vat: input.cash_vat,
            date: input.date,
            due: input.due,
            spv_id: String::new(),
            document_date: None,
            notes: String::new(),
            agent: None,
        };
        let document = self.put_document(&tx, actor, id, &header, currency.is_some())?;
        // It takes no number of the receiving notes of the list.
        tx.execute(
            "UPDATE document SET internal = NULL WHERE id = ?1",
            [document],
        )?;
        tx.execute(
            "INSERT INTO associated_document VALUES (?1, ?2)
             ON CONFLICT (document) DO NOTHING",
            [document, goods],
        )?;
        let rate = input.rate.unwrap_or_else(|| standard_rate(input.date));
        let account: Symbol = GOODS.parse()?;
        tx.execute("DELETE FROM document_line WHERE document = ?1", [document])?;
        tx.execute("DELETE FROM document_fx WHERE document = ?1", [document])?;
        match currency {
            None => {
                let vat = match input.vat {
                    Some(vat) => vat,
                    None => input.value.scaled(rate.units(), 10_000)?,
                };
                self.put_associated_line(&tx, actor, document, &account, rate, input.value, vat)?;
            }
            Some(currency) => {
                let exchange = self.rate_or_stored(input.exchange, &currency, input.date)?;
                keep_currency(&tx, document, &currency, exchange)?;
                let document = self.document(document)?;
                let line = self.put_associated_fx(&tx, &document, &account, rate, input.value)?;
                if input.vat.is_some() {
                    self.keep_line_lei(&tx, &document, &line, None, input.vat, None)?;
                }
            }
        }
        let detail = format!("{} {}", found.header.number, input.number.trim());
        log(&tx, actor, "factură asociată", &detail)?;
        tx.commit()?;
        Ok(document)
    }

    #[allow(clippy::too_many_arguments)]
    fn put_associated_line(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        document: i64,
        account: &Symbol,
        rate: Percent,
        value: Money,
        vat: Money,
    ) -> Result<()> {
        let line = NewLine {
            name: "Cost asociat".to_owned(),
            unit: "BUC".to_owned(),
            rate: Some(rate),
            quantity: Quantity::from_units(1_000),
            price: Price::from_units(value.bani().checked_mul(100).ok_or(Error::TooLarge)?),
            value: Some(value),
            vat: Some(vat),
            total: Some(value + vat),
            account: Some(account.clone()),
            ..NewLine::default()
        };
        self.put_document_line(tx, actor, document, None, &line)?;
        Ok(())
    }

    /// The one line of an associated invoice in a currency.
    fn put_associated_fx(
        &self,
        tx: &Transaction<'_>,
        document: &Document,
        account: &Symbol,
        rate: Percent,
        value: Money,
    ) -> Result<Line> {
        let new = NewFxLine {
            line: NewLine {
                name: "Cost asociat".to_owned(),
                unit: "BUC".to_owned(),
                rate: Some(rate),
                quantity: Quantity::from_units(1_000),
                price: Price::from_units(value.bani().checked_mul(100).ok_or(Error::TooLarge)?),
                value: Some(value),
                account: Some(account.clone()),
                ..NewLine::default()
            },
            ..NewFxLine::default()
        };
        let id = self.write_fx_line(tx, document, None, &new, true)?;
        self.lines(document.id)?
            .into_iter()
            .find(|l| l.id == id)
            .ok_or(Error::UnknownRecord("Linia"))
    }

    pub fn delete_associated(&mut self, actor: &Actor, goods: i64, id: i64) -> Result<()> {
        let tx = self.write()?;
        let found = self.open_goods(actor, goods)?;
        if self.goods_of(id)? != Some(goods) {
            return Err(Error::UnknownRecord("Factura asociată"));
        }
        self.drop_associated_document(&tx, actor, id)?;
        log(
            &tx,
            actor,
            "ștergere factură asociată",
            &found.header.number,
        )?;
        tx.commit()?;
        Ok(())
    }

    fn drop_associated_document(&self, tx: &Transaction<'_>, actor: &Actor, id: i64) -> Result<()> {
        let number = self.document(id)?.header.number;
        if self.has_payments(id)? {
            return Err(Error::HasPayments(number));
        }
        self.require_not_at_anaf(actor, id, &number)?;
        tx.execute("DELETE FROM document WHERE id = ?1", [id])?;
        Ok(())
    }

    /// The typed invoices go with the purchase that is deleted.
    pub(crate) fn delete_all_associated(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        goods: i64,
    ) -> Result<()> {
        for id in self.associated_of(goods)? {
            self.drop_associated_document(tx, actor, id)?;
        }
        Ok(())
    }

    /// The share of each goods line in each typed invoice.
    fn associated_shares(&self, goods: i64, lines: &[Line]) -> Result<Vec<(i64, Vec<Money>)>> {
        let weights: Vec<Money> = lines
            .iter()
            .map(|l| if takes_costs(l) { l.value } else { Money::ZERO })
            .collect();
        self.associated_of(goods)?
            .into_iter()
            .map(|id| {
                let cost = line_costs(&self.lines(id)?)?.into_iter().sum();
                Ok((id, spread_to_last(cost, &weights)?))
            })
            .collect()
    }

    /// What the typed invoices put on each line of the goods.
    pub(crate) fn typed_allocations(&self, goods: i64, lines: &[Line]) -> Result<Vec<Money>> {
        let mut sums = vec![Money::ZERO; lines.len()];
        for (_, shares) in self.associated_shares(goods, lines)? {
            for (sum, share) in sums.iter_mut().zip(shares) {
                *sum += share;
            }
        }
        Ok(sums)
    }

    /// Books the typed invoices of a purchase that is being validated: one line for each
    /// account of the goods, dated as the purchase.
    pub(crate) fn validate_associated(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        goods: &Document,
        warnings: &mut Vec<String>,
    ) -> Result<()> {
        let lines = self.lines(goods.id)?;
        for (id, shares) in self.associated_shares(goods.id, &lines)? {
            let found = self.document(id)?;
            if Month::of(found.header.date) != Month::of(goods.header.date) {
                return Err(Error::Refused(
                    "Factura asociată are data în aceeași lună cu intrarea",
                ));
            }
            let mut by_account: BTreeMap<Symbol, Money> = BTreeMap::new();
            for (line, share) in lines.iter().zip(shares) {
                if !share.is_zero() {
                    *by_account.entry(line.account.clone()).or_default() += share;
                }
            }
            let own = self.lines(id)?;
            let rate = own.first().map_or(Percent::ZERO, |l| l.rate);
            let value: Money = own.iter().map(|l| l.value).sum();
            let vat: Money = own.iter().map(|l| l.vat).sum();
            let weights: Vec<Money> = by_account.values().copied().collect();
            let (values, taxes) = (spread(value, &weights)?, spread(vat, &weights)?);
            if !weights.is_empty() {
                let in_currency = self.document_fx(id)?.is_some();
                let mut foreign = Money::ZERO;
                for line in &own {
                    foreign += self.line_fx(line.id)?.unwrap_or_default().value;
                }
                let parts = spread(foreign, &weights)?;
                tx.execute("DELETE FROM document_line WHERE document = ?1", [id])?;
                let document = self.document(id)?;
                for (((account, value), vat), part) in
                    by_account.keys().zip(values).zip(taxes).zip(parts)
                {
                    if in_currency {
                        let line = self.put_associated_fx(tx, &document, account, rate, part)?;
                        // The lei of the parts add up to those of the whole.
                        self.keep_line_lei(tx, &document, &line, Some(value), Some(vat), None)?;
                    } else {
                        self.put_associated_line(tx, actor, id, account, rate, value, vat)?;
                    }
                }
            }
            self.validate_document(tx, actor, id, warnings)?;
            // Booked with the purchase: on its date, with the texts that say so.
            let name = found.partner_name.clone();
            for entry in self.document_entries(id)? {
                let text = if entry.explanation.starts_with("Intrare") {
                    entry.explanation.replacen("Intrare", "Intrare asoc.", 1)
                } else if entry.explanation.starts_with("TVA ")
                    && entry.explanation.ends_with(&name)
                {
                    format!("TVA {name}")
                } else {
                    entry.explanation.clone()
                };
                tx.execute(
                    "UPDATE entry SET date = ?2, explanation = ?3 WHERE id = ?1",
                    params![entry.id, goods.header.date, text],
                )?;
            }
        }
        Ok(())
    }

    /// Whether a document is booked only together with the purchase it is typed in.
    pub(crate) fn require_not_associated(&self, document: i64) -> Result<()> {
        if let Some(goods) = self.goods_of(document)?
            && !self.document(goods)?.validated
        {
            return Err(Error::Refused(
                "Factura asociată se validează odată cu intrarea ei",
            ));
        }
        Ok(())
    }

    /// The typed invoice stays validated while its purchase is.
    pub(crate) fn require_goods_open(&self, document: i64) -> Result<()> {
        if let Some(goods) = self.goods_of(document)?
            && self.document(goods)?.validated
        {
            return Err(Error::Refused(
                "Factura asociată se devalidează odată cu intrarea ei",
            ));
        }
        Ok(())
    }

    /// The typed invoices of a purchase, for its devalidation.
    pub(crate) fn validated_associated(&self, goods: i64) -> Result<Vec<i64>> {
        let mut found = Vec::new();
        for id in self.associated_of(goods)? {
            if self.document(id)?.validated {
                found.push(id);
            }
        }
        Ok(found)
    }

    /// What each purchase of the list has put on its goods, for the column "Repartizat".
    pub fn distributed_costs(&self) -> Result<BTreeMap<i64, Money>> {
        let goods: Vec<i64> = self
            .conn
            .prepare("SELECT goods FROM associated_document UNION SELECT goods FROM cost_link")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        goods
            .into_iter()
            .map(|id| {
                let lines = self.lines(id)?;
                let total = self.allocations(id, &lines)?.into_iter().sum();
                Ok((id, total))
            })
            .collect()
    }
}
