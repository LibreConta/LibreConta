//! Purchases and sales in foreign currency. `document_line` keeps the amounts in lei, so
//! the stock, the journals and the reports work as for documents in lei. `line_fx` keeps
//! what was typed in the currency.
//!
//! Goods are booked at the reception rate and the VAT at the rate of the invoice.

use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::currency::{Rate, currency_code, in_lei};
use crate::decimal::Price;
use crate::delivery::piece;
use crate::document::{
    Direction, Document, DocumentFilter, DocumentHeader, Line, NewLine, entries, line_amounts,
    vat_groups,
};
use crate::landed::{spread, spread_to_last};
use crate::ledger::{Actor, Ledger, NewEntry, log};
use crate::money::Money;
use crate::stock::unit_price;
use crate::{Error, Result};

/// Where the partner is, which drives the VAT of a document in currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Zone {
    Domestic,
    Eu,
    Outside,
}

pub fn zone_of(country: &str) -> Zone {
    match country {
        "RO" => Zone::Domestic,
        code if crate::vat::EU.contains(&code) => Zone::Eu,
        _ => Zone::Outside,
    }
}

/// Sales without VAT: reverse charge, delivery out of scope or exempt with deduction.
fn untaxed_sale(kind: &str) -> bool {
    matches!(kind, "T" | "E" | "N" | "S" | "D" | "d" | "W" | "n" | "s")
}

#[derive(Debug, Clone, Serialize)]
pub struct DocumentFx {
    pub currency: String,
    /// The rate of the invoice date.
    pub rate: Rate,
    pub reception_rate: Rate,
    pub duty_account: Option<Symbol>,
    pub commission_account: Option<Symbol>,
    pub excise_account: Option<Symbol>,
    pub vat_account: Option<Symbol>,
    /// Set by validation.
    pub owed: Option<Money>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FxHeader {
    #[serde(flatten)]
    pub header: DocumentHeader,
    pub currency: String,
    /// Copies the reception rate when empty.
    #[serde(default)]
    pub rate: Option<Rate>,
    /// The stored rate of the date when empty.
    #[serde(default)]
    pub reception_rate: Option<Rate>,
    #[serde(default)]
    pub duty_account: Option<Symbol>,
    #[serde(default)]
    pub commission_account: Option<Symbol>,
    #[serde(default)]
    pub excise_account: Option<Symbol>,
    #[serde(default)]
    pub vat_account: Option<Symbol>,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct LineFx {
    /// In the currency, like `value` and `vat`.
    pub price: Price,
    pub value: Money,
    pub vat: Money,
    /// The rest are in lei.
    pub transport: Money,
    pub duty: Money,
    pub commission: Money,
    pub excise: Money,
    pub vat_base: Money,
    pub tariff: Option<i64>,
}

/// A line in the currency. The extra amounts are in lei.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct NewFxLine {
    #[serde(flatten)]
    pub line: NewLine,
    #[serde(default)]
    pub transport: Option<Money>,
    #[serde(default)]
    pub duty: Option<Money>,
    #[serde(default)]
    pub commission: Option<Money>,
    #[serde(default)]
    pub excise: Option<Money>,
    #[serde(default)]
    pub vat_base: Option<Money>,
    #[serde(default)]
    pub tariff: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TariffPosition {
    pub id: i64,
    pub code: String,
    pub transport: Money,
    pub duty: Money,
    pub commission: Money,
    pub excise: Money,
    /// The VAT of the declaration, when it differs from the computed one.
    pub vat: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct FxDocument {
    #[serde(flatten)]
    pub document: Document,
    pub currency: String,
    pub rate: Rate,
    pub reception_rate: Rate,
    pub zone: Zone,
    pub value_fx: Money,
    pub vat_fx: Money,
    pub total_fx: Money,
    pub unpaid_fx: Money,
    /// The duty, commission, excise and transport of the lines, which the reference program counts in the
    /// total in lei.
    pub charges: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct FxLineView {
    #[serde(flatten)]
    pub line: Line,
    pub fx: LineFx,
}

fn fx_from_row(row: &Row<'_>) -> rusqlite::Result<DocumentFx> {
    Ok(DocumentFx {
        currency: row.get("currency")?,
        rate: row.get("rate")?,
        reception_rate: row.get("reception_rate")?,
        duty_account: row.get("duty_account")?,
        commission_account: row.get("commission_account")?,
        excise_account: row.get("excise_account")?,
        vat_account: row.get("vat_account")?,
        owed: row.get("owed")?,
    })
}

impl Ledger {
    pub fn document_fx(&self, document: i64) -> Result<Option<DocumentFx>> {
        Ok(self
            .conn
            .query_row(
                "SELECT * FROM document_fx WHERE document = ?1",
                [document],
                fx_from_row,
            )
            .optional()?)
    }

    pub fn currency_of(&self, document: i64) -> Result<Option<String>> {
        Ok(self.document_fx(document)?.map(|fx| fx.currency))
    }

    pub(crate) fn require_lei(&self, document: i64) -> Result<()> {
        match self.currency_of(document)? {
            Some(_) => Err(Error::Refused(
                "Documentul este în valută. Folosiți ecranul în valută",
            )),
            None => Ok(()),
        }
    }

    pub fn line_fx(&self, line: i64) -> Result<Option<LineFx>> {
        Ok(self
            .conn
            .query_row("SELECT * FROM line_fx WHERE line = ?1", [line], |r| {
                Ok(LineFx {
                    price: r.get("price")?,
                    value: r.get("value")?,
                    vat: r.get("vat")?,
                    transport: r.get("transport")?,
                    duty: r.get("duty")?,
                    commission: r.get("commission")?,
                    excise: r.get("excise")?,
                    vat_base: r.get("vat_base")?,
                    tariff: r.get("tariff")?,
                })
            })
            .optional()?)
    }

    fn partner_tax(&self, partner: i64) -> Result<(String, String)> {
        self.conn
            .query_row(
                "SELECT country, tax_code FROM partner WHERE id = ?1",
                [partner],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Terțul"))
    }

    pub fn zone_of_partner(&self, partner: i64) -> Result<Zone> {
        Ok(zone_of(&self.partner_tax(partner)?.0))
    }

    /// A purchase from outside the EU whose VAT is paid at customs.
    pub(crate) fn is_import(&self, document: &Document) -> Result<bool> {
        let header = &document.header;
        Ok(header.direction == Direction::In
            && !matches!(header.kind.as_str(), "T" | "A" | "N" | "E")
            && self.zone_of_partner(header.partner)? == Zone::Outside)
    }

    /// Value, VAT and total in the currency.
    fn fx_totals(&self, document: i64) -> Result<(Money, Money, Money)> {
        let (value, vat): (Money, Money) = self.conn.query_row(
            "SELECT coalesce(sum(f.value), 0), coalesce(sum(f.vat), 0)
             FROM line_fx f JOIN document_line l ON l.id = f.line WHERE l.document = ?1",
            [document],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok((value, vat, value + vat))
    }

    /// What is owed to the partner in the currency. A reverse charge and an import are owed
    /// the value without VAT; a VAT that the books put on the supplier is owed with it.
    fn owed_in_currency(&self, document: &Document) -> Result<Money> {
        let header = &document.header;
        let (value, _, total) = self.fx_totals(document.id)?;
        let net = self.reverse_charged(header)? || self.is_import(document)?;
        Ok(if header.kind == "A" {
            Money::ZERO
        } else if net {
            value
        } else {
            total
        })
    }

    /// What a validated document still has unpaid in its currency.
    pub fn unpaid_fx(&self, document: i64) -> Result<Money> {
        let Some(owed) = self.document_fx(document)?.and_then(|fx| fx.owed) else {
            return Ok(Money::ZERO);
        };
        let paid: Money = self.conn.query_row(
            "SELECT coalesce(sum(f.amount), 0) FROM payment_fx f
             JOIN payment p ON p.id = f.payment WHERE p.document = ?1",
            [document],
            |r| r.get(0),
        )?;
        Ok(owed - paid)
    }

    fn fx_view(&self, document: Document, fx: DocumentFx) -> Result<FxDocument> {
        let (value_fx, vat_fx, total_fx) = self.fx_totals(document.id)?;
        let charges = self.conn.query_row(
            "SELECT coalesce(sum(f.duty + f.commission + f.excise + f.transport), 0)
             FROM line_fx f JOIN document_line l ON l.id = f.line WHERE l.document = ?1",
            [document.id],
            |r| r.get(0),
        )?;
        Ok(FxDocument {
            currency: fx.currency,
            rate: fx.rate,
            reception_rate: fx.reception_rate,
            zone: self.zone_of_partner(document.header.partner)?,
            value_fx,
            vat_fx,
            total_fx,
            unpaid_fx: self.unpaid_fx(document.id)?,
            charges,
            document,
        })
    }

    pub fn fx_documents(
        &self,
        direction: Direction,
        filter: &DocumentFilter,
    ) -> Result<Vec<FxDocument>> {
        let mut found = Vec::new();
        for document in self.documents(direction, filter)? {
            if let Some(fx) = self.document_fx(document.id)? {
                found.push(self.fx_view(document, fx)?);
            }
        }
        Ok(found)
    }

    pub fn fx_document(&self, id: i64) -> Result<(FxDocument, Vec<FxLineView>)> {
        let fx = self
            .document_fx(id)?
            .ok_or(Error::UnknownRecord("Documentul în valută"))?;
        let document = self.fx_view(self.document(id)?, fx)?;
        let mut lines = Vec::new();
        for line in self.lines(id)? {
            let fx = self.line_fx(line.id)?.unwrap_or_default();
            lines.push(FxLineView { line, fx });
        }
        Ok((document, lines))
    }

    /// Adds a header in currency when `id` is empty, or else changes that one.
    pub fn save_fx_document(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        new: &FxHeader,
    ) -> Result<Document> {
        let tx = self.write()?;
        let currency = currency_code(&new.currency)?;
        let old = id
            .map(|id| {
                self.document_fx(id)?
                    .ok_or(Error::UnknownRecord("Documentul în valută"))
            })
            .transpose()?;
        let mut header = new.header.clone();
        let zone = self.zone_of_partner(header.partner)?;
        // Purchases from the EU are under reverse charge.
        // Set when the document is made. Chosen back to an invoice afterwards, it stays so, as
        // in the reference program.
        if id.is_none()
            && header.direction == Direction::In
            && zone == Zone::Eu
            && header.kind.is_empty()
        {
            "T".clone_into(&mut header.kind);
        }
        if header.cash_vat && zone != Zone::Domestic {
            header.cash_vat = false;
        }
        let kept = old.as_ref().filter(|o| o.currency == currency);
        let typed = new.reception_rate.or(new.rate);
        let reception = self.rate_or_stored(
            typed.or(kept.map(|o| o.reception_rate)),
            &currency,
            header.date,
        )?;
        let rate = new.rate.unwrap_or(reception);
        if rate.units() <= 0 {
            return Err(Error::OutOfRange("Curs"));
        }
        for account in [
            &new.duty_account,
            &new.commission_account,
            &new.excise_account,
            &new.vat_account,
        ]
        .into_iter()
        .flatten()
        {
            self.account(account)?;
        }
        let id = self.put_document(&tx, actor, id, &header, true)?;
        tx.execute(
            "INSERT INTO document_fx (document, currency, rate, reception_rate, duty_account,
                 commission_account, excise_account, vat_account)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (document) DO UPDATE SET (currency, rate, reception_rate, duty_account,
                 commission_account, excise_account, vat_account)
             = (?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                currency,
                rate,
                reception,
                new.duty_account,
                new.commission_account,
                new.excise_account,
                new.vat_account
            ],
        )?;
        // The lines follow a changed rate, type or partner.
        let document = self.document(id)?;
        if document.validated {
            return Err(Error::Validated(document.header.number));
        }
        for line in self.lines(id)? {
            if let Some(fx) = self.line_fx(line.id)? {
                self.put_fx_amounts(&tx, &document, &line, fx, None)?;
            }
        }
        self.spread_tariffs(&tx, id)?;
        tx.commit()?;
        self.document(id)
    }

    /// Computes the lei of a line from its currency amounts and writes both.
    fn put_fx_amounts(
        &self,
        tx: &Transaction<'_>,
        document: &Document,
        line: &Line,
        mut fx: LineFx,
        typed_base: Option<Money>,
    ) -> Result<()> {
        let header = &document.header;
        let rates = self
            .document_fx(document.id)?
            .ok_or(Error::UnknownRecord("Documentul în valută"))?;
        let purchase = header.direction == Direction::In;
        let computed = in_lei(
            fx.value,
            if purchase {
                rates.reception_rate
            } else {
                rates.rate
            },
        )?;
        let typed: (Option<Money>, Option<Money>) = tx
            .query_row(
                "SELECT value, vat FROM line_fx_lei
                 WHERE line = ?1 AND rate = ?2 AND reception_rate = ?3",
                params![line.id, rates.rate, rates.reception_rate],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .unwrap_or_default();
        let value = typed.0.unwrap_or(computed);
        let vat = if self.is_import(document)? {
            fx.vat = Money::ZERO;
            fx.vat_base =
                typed_base.unwrap_or(value + fx.transport + fx.duty + fx.commission + fx.excise);
            fx.vat_base.scaled(line.rate.units(), 10_000)?
        } else {
            let excise = if purchase { fx.excise } else { Money::ZERO };
            fx.vat_base = in_lei(fx.value, rates.rate)? + excise;
            let zone = self.zone_of_partner(header.partner)?;
            if zone != Zone::Domestic && self.reverse_charged(header)? {
                fx.vat_base.scaled(line.rate.units(), 10_000)?
            } else {
                in_lei(fx.vat, rates.rate)?
            }
        };
        let vat = typed.1.unwrap_or(vat);
        tx.execute(
            "UPDATE document_line SET value = ?2, vat = ?3, total = ?4, price = ?5 WHERE id = ?1",
            params![
                line.id,
                value,
                vat,
                value + vat,
                unit_price(value, line.quantity)
            ],
        )?;
        tx.execute(
            "INSERT INTO line_fx (line, price, value, vat, transport, duty, commission, excise,
                 vat_base, tariff)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT (line) DO UPDATE SET (price, value, vat, transport, duty, commission,
                 excise, vat_base, tariff) = (?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                line.id,
                fx.price,
                fx.value,
                fx.vat,
                fx.transport,
                fx.duty,
                fx.commission,
                fx.excise,
                fx.vat_base,
                fx.tariff
            ],
        )?;
        Ok(())
    }

    pub(crate) fn write_fx_line(
        &self,
        tx: &Transaction<'_>,
        document: &Document,
        id: Option<i64>,
        new: &NewFxLine,
        checked: bool,
    ) -> Result<i64> {
        let typed = &new.line;
        let header = &document.header;
        let import = self.is_import(document)?;
        let taxed = !(import || header.direction == Direction::Out && untaxed_sale(&header.kind));
        // The names, accounts and warehouse follow the rules of a line in lei.
        let mut base = typed.clone();
        (base.value, base.vat, base.total) = (None, None, None);
        let mut line = self.complete_line(document, &base)?;
        let amounts = [typed.value, typed.vat, typed.total];
        let (value, vat, _) = line_amounts(typed.quantity, typed.price, line.rate, amounts, taxed)?;
        let backwards = typed.value.is_some() || typed.total.is_some();
        let price = if backwards && value != typed.quantity.times(typed.price)? {
            unit_price(value, typed.quantity)
        } else {
            typed.price
        };
        if let Some(position) = new.tariff {
            let sql = "SELECT 1 FROM tariff_position WHERE id = ?1 AND document = ?2";
            if !self.conn.prepare(sql)?.exists([position, document.id])? {
                return Err(Error::UnknownRecord("Poziția tarifară"));
            }
        }
        let extras = [new.transport, new.duty, new.commission, new.excise];
        if extras.iter().flatten().any(|m| m.is_negative()) {
            return Err(Error::OutOfRange("Taxe"));
        }
        if let Some(id) = id {
            line.id = id;
            self.check_taken(id, &line)?;
            // A changed line is computed again; lei typed before do not fit it any more.
            tx.execute("DELETE FROM line_fx_lei WHERE line = ?1", [id])?;
        }
        line.id = self.insert_line(tx, document.id, id, &line, checked.then_some(typed))?;
        let fx = LineFx {
            price,
            value,
            vat,
            transport: new.transport.unwrap_or_default(),
            duty: if import {
                new.duty.unwrap_or_default()
            } else {
                Money::ZERO
            },
            commission: if import {
                new.commission.unwrap_or_default()
            } else {
                Money::ZERO
            },
            excise: new.excise.unwrap_or_default(),
            vat_base: Money::ZERO,
            tariff: new.tariff,
        };
        self.put_fx_amounts(tx, document, &line, fx, new.vat_base)?;
        Ok(line.id)
    }

    /// Adds a line in currency when `id` is empty, or else changes that one.
    pub fn save_fx_line(
        &mut self,
        actor: &Actor,
        document: i64,
        id: Option<i64>,
        new: &NewFxLine,
    ) -> Result<i64> {
        let tx = self.write()?;
        let header = self.document(document)?;
        self.open_document(actor, &header)?;
        if self.currency_of(document)?.is_none() {
            return Err(Error::UnknownRecord("Documentul în valută"));
        }
        if let Some(id) = id {
            self.require_line(document, id)?;
        }
        let id = self.write_fx_line(&tx, &header, id, new, true)?;
        self.spread_tariffs(&tx, document)?;
        let detail = format!("{} {}", header.header.number, new.line.quantity);
        log(&tx, actor, "salvare linie", &detail)?;
        tx.commit()?;
        Ok(id)
    }

    /// Keeps lei typed over the computed value and VAT of a line in currency. Empty for the
    /// computed ones.
    pub fn set_fx_line_lei(
        &mut self,
        actor: &Actor,
        document: i64,
        line: i64,
        value: Option<Money>,
        vat: Option<Money>,
    ) -> Result<()> {
        let tx = self.write()?;
        let header = self.document(document)?;
        self.open_document(actor, &header)?;
        self.require_line(document, line)?;
        let found = self
            .lines(document)?
            .into_iter()
            .find(|l| l.id == line)
            .ok_or(Error::UnknownRecord("Linia"))?;
        let fx = self
            .line_fx(line)?
            .ok_or(Error::UnknownRecord("Documentul în valută"))?;
        // Typed lei keep the side of the line: a returned quantity has negative ones.
        let sign = found.quantity.units().signum();
        if [value, vat]
            .iter()
            .flatten()
            .any(|m| m.bani().signum() == -sign)
        {
            return Err(Error::OutOfRange("Suma în lei"));
        }
        // The VAT base of an import that was typed stays; else it follows the value.
        let base = self.is_import(&header)?.then_some(fx.vat_base);
        let base = base.filter(|_| value.is_none());
        self.keep_line_lei(&tx, &header, &found, value, vat, base)?;
        self.spread_tariffs(&tx, document)?;
        let detail = format!("{} {line}", header.header.number);
        log(&tx, actor, "sume în lei ale liniei", &detail)?;
        tx.commit()?;
        Ok(())
    }

    /// Keeps the lei that are not the currency amounts at the rates, and computes the line
    /// with them.
    pub(crate) fn keep_line_lei(
        &self,
        tx: &Transaction<'_>,
        document: &Document,
        line: &Line,
        value: Option<Money>,
        vat: Option<Money>,
        typed_base: Option<Money>,
    ) -> Result<()> {
        let fx = self
            .line_fx(line.id)?
            .ok_or(Error::UnknownRecord("Documentul în valută"))?;
        let rates = self
            .document_fx(document.id)?
            .ok_or(Error::UnknownRecord("Documentul în valută"))?;
        tx.execute("DELETE FROM line_fx_lei WHERE line = ?1", [line.id])?;
        if value.is_some() || vat.is_some() {
            tx.execute(
                "INSERT INTO line_fx_lei VALUES (?1, ?2, ?3, ?4, ?5)",
                params![line.id, rates.rate, rates.reception_rate, value, vat],
            )?;
        }
        self.put_fx_amounts(tx, document, line, fx, typed_base)
    }

    /// A new line, in lei or in the currency of the document.
    pub(crate) fn add_line(
        &self,
        tx: &Transaction<'_>,
        document: &Document,
        new: &NewLine,
        typed: bool,
    ) -> Result<i64> {
        if self.currency_of(document.id)?.is_some() {
            let new = NewFxLine {
                line: new.clone(),
                ..NewFxLine::default()
            };
            self.write_fx_line(tx, document, None, &new, typed)
        } else {
            let line = self.complete_line(document, new)?;
            self.insert_line(tx, document.id, None, &line, typed.then_some(new))
        }
    }

    /// Lowers the currency value of each line by its share of a discount.
    pub(crate) fn lower_fx_lines(
        &self,
        tx: &Transaction<'_>,
        document: i64,
        discounted: &[(&Line, &crate::discount::DiscountShare)],
    ) -> Result<()> {
        let header = self.document(document)?;
        for (line, share) in discounted {
            let Some(mut fx) = self.line_fx(line.id)? else {
                continue;
            };
            let value = fx.value - share.discount;
            fx.vat = fx.vat.scaled(value.bani(), fx.value.bani())?;
            fx.value = value;
            fx.price = unit_price(value, line.quantity);
            self.put_fx_amounts(tx, &header, line, fx, None)?;
        }
        Ok(())
    }

    pub fn tariff_positions(&self, document: i64) -> Result<Vec<TariffPosition>> {
        let mut statement = self.conn.prepare(
            "SELECT id, code, transport, duty, commission, excise, coalesce(v.vat, 0)
             FROM tariff_position t LEFT JOIN tariff_vat v ON v.position = t.id
             WHERE document = ?1 ORDER BY id",
        )?;
        let rows = statement.query_map([document], |r| {
            Ok(TariffPosition {
                id: r.get(0)?,
                code: r.get(1)?,
                transport: r.get(2)?,
                duty: r.get(3)?,
                commission: r.get(4)?,
                excise: r.get(5)?,
                vat: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Splits each tariff position between its lines by their value, as the reference program does; what
    /// the rounding leaves goes to the last line. Lines without value share it equally.
    pub(crate) fn spread_tariffs(&self, tx: &Transaction<'_>, document: i64) -> Result<()> {
        let positions = self.tariff_positions(document)?;
        if positions.is_empty() {
            return Ok(());
        }
        let header = self.document(document)?;
        let lines = self.lines(document)?;
        for position in positions {
            let mut members = Vec::new();
            for line in &lines {
                if let Some(fx) = self.line_fx(line.id)?
                    && fx.tariff == Some(position.id)
                {
                    members.push((line, fx));
                }
            }
            let mut weights: Vec<Money> = members.iter().map(|(_, fx)| fx.value).collect();
            if weights.iter().all(|w| w.is_zero()) {
                weights = vec![Money::from_bani(1); members.len()];
            }
            let transport = spread_to_last(position.transport, &weights)?;
            let duty = spread_to_last(position.duty, &weights)?;
            let commission = spread_to_last(position.commission, &weights)?;
            let excise = spread_to_last(position.excise, &weights)?;
            let vat = spread_to_last(position.vat, &weights)?;
            for (at, (line, mut fx)) in members.into_iter().enumerate() {
                (fx.transport, fx.duty) = (transport[at], duty[at]);
                (fx.commission, fx.excise) = (commission[at], excise[at]);
                self.put_fx_amounts(tx, &header, line, fx, None)?;
                if !position.vat.is_zero() && self.is_import(&header)? {
                    tx.execute(
                        "UPDATE document_line SET vat = ?2, total = value + ?2 WHERE id = ?1",
                        params![line.id, vat[at]],
                    )?;
                }
            }
        }
        Ok(())
    }

    /// Adds a tariff position when `id` is empty, or else changes that one.
    pub fn save_tariff_position(
        &mut self,
        actor: &Actor,
        document: i64,
        id: Option<i64>,
        position: &TariffPosition,
    ) -> Result<()> {
        let tx = self.write()?;
        let header = self.document(document)?;
        self.open_document(actor, &header)?;
        if !self.is_import(&header)? {
            return Err(Error::Refused(
                "Pozițiile tarifare țin de importurile din afara UE",
            ));
        }
        let code = position.code.trim();
        if code.is_empty() {
            return Err(Error::MissingField("Poziție tarifară"));
        }
        let amounts = [
            position.transport,
            position.duty,
            position.commission,
            position.excise,
        ];
        if amounts.iter().any(|m| m.is_negative()) || position.vat.is_negative() {
            return Err(Error::OutOfRange("Taxe"));
        }
        tx.execute(
            "INSERT INTO tariff_position (id, document, code, transport, duty, commission, excise)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (id) DO UPDATE SET (code, transport, duty, commission, excise)
             = (?3, ?4, ?5, ?6, ?7) WHERE document = ?2",
            params![
                id,
                document,
                code,
                position.transport,
                position.duty,
                position.commission,
                position.excise
            ],
        )
        .map_err(crate::master::taken(code))?;
        tx.execute(
            "INSERT INTO tariff_vat
             SELECT id, ?3 FROM tariff_position WHERE document = ?1 AND code = ?2
             ON CONFLICT (position) DO UPDATE SET vat = excluded.vat",
            params![document, code, position.vat],
        )?;
        self.spread_tariffs(&tx, document)?;
        log(&tx, actor, "poziție tarifară", &header.header.number)?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_tariff_position(&mut self, actor: &Actor, document: i64, id: i64) -> Result<()> {
        let tx = self.write()?;
        let header = self.document(document)?;
        self.open_document(actor, &header)?;
        tx.execute(
            "DELETE FROM tariff_position WHERE id = ?1 AND document = ?2",
            [id, document],
        )?;
        log(
            &tx,
            actor,
            "ștergere poziție tarifară",
            &header.header.number,
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The currency amounts of an invoice line taken from a delivery note.
    pub(crate) fn copy_line_fx(
        &self,
        tx: &Transaction<'_>,
        note_line: i64,
        line: i64,
        before: i64,
        quantity: i64,
        whole: i64,
    ) -> Result<()> {
        let Some(from) = self.line_fx(note_line)? else {
            return Ok(());
        };
        let document: i64 = tx.query_row(
            "SELECT document FROM document_line WHERE id = ?1",
            [line],
            |r| r.get(0),
        )?;
        let header = self.document(document)?;
        let found = self
            .lines(document)?
            .into_iter()
            .find(|l| l.id == line)
            .ok_or(Error::UnknownRecord("Linia"))?;
        let fx = LineFx {
            value: piece(from.value, before, quantity, whole)?,
            vat: piece(from.vat, before, quantity, whole)?,
            tariff: None,
            ..from
        };
        self.put_fx_amounts(tx, &header, &found, fx, None)
    }

    /// Gives a copy of a document the currency of the original and its amounts times `sign`:
    /// 1 for a duplicate, -1 for a storno.
    pub(crate) fn copy_document_fx(
        &self,
        tx: &Transaction<'_>,
        from: i64,
        to: i64,
        sign: i64,
    ) -> Result<()> {
        if self.document_fx(from)?.is_none() {
            return Ok(());
        }
        tx.execute(
            "INSERT INTO document_fx SELECT ?2, currency, rate, reception_rate, duty_account,
                 commission_account, excise_account, vat_account, NULL
             FROM document_fx WHERE document = ?1",
            [from, to],
        )?;
        for (old, new) in self.lines(from)?.iter().zip(self.lines(to)?) {
            tx.execute(
                "INSERT INTO line_fx SELECT ?2, price, ?3 * value, ?3 * vat, ?3 * transport,
                     ?3 * duty, ?3 * commission, ?3 * excise, ?3 * vat_base, NULL
                 FROM line_fx WHERE line = ?1",
                [old.id, new.id, sign],
            )?;
        }
        Ok(())
    }

    /// The entries of a document in currency. An import books the customs amounts.
    pub(crate) fn fx_entries(
        &self,
        document: &Document,
        account: &Symbol,
        lines: &[Line],
        fx: &DocumentFx,
        import: bool,
    ) -> Result<Vec<NewEntry>> {
        let header = &document.header;
        let name = &document.partner_name;
        let purchase = header.direction == Direction::In;
        let mut made = if import {
            Vec::new()
        } else {
            entries(
                document,
                account,
                lines,
                &self.options()?,
                &self.vat_accounts()?,
                self.reverse_charged(header)?,
            )?
        };
        if !purchase {
            return Ok(made);
        }
        let mut add = |debit: &Symbol, credit: &Symbol, amount: Money, explanation: String| {
            if !amount.is_zero() {
                made.push(NewEntry {
                    date: header.date,
                    document: header.number.clone(),
                    debit: debit.clone(),
                    credit: credit.clone(),
                    amount,
                    explanation,
                    kind: "Intrări".to_owned(),
                });
            }
        };
        let extras: Vec<LineFx> = lines
            .iter()
            .map(|l| Ok(self.line_fx(l.id)?.unwrap_or_default()))
            .collect::<Result<_>>()?;
        // Sums by the account of the line, in the order of the lines.
        let by_account = |amount: &dyn Fn(usize) -> Money| {
            let mut sums: Vec<(&Symbol, Money)> = Vec::new();
            for (at, line) in lines.iter().enumerate() {
                match sums.iter_mut().find(|(a, _)| **a == line.account) {
                    Some((_, sum)) => *sum += amount(at),
                    None => sums.push((&line.account, amount(at))),
                }
            }
            sums
        };
        let symbol = |typed: &Option<Symbol>, usual: &str| -> Result<Symbol> {
            typed.clone().map_or_else(|| usual.parse(), Ok)
        };
        if import {
            for (own, amount) in by_account(&|at| lines[at].value) {
                add(own, account, amount, format!("Intrare {name}"));
            }
        }
        let duty = symbol(&fx.duty_account, "446")?;
        let commission = symbol(&fx.commission_account, "446")?;
        let excise = symbol(&fx.excise_account, "446")?;
        for (own, amount) in by_account(&|at| extras[at].duty) {
            add(own, &duty, amount, format!("Taxă vamă {name}"));
        }
        for (own, amount) in by_account(&|at| extras[at].commission) {
            add(own, &commission, amount, format!("Comision vamă {name}"));
        }
        for (own, amount) in by_account(&|at| extras[at].excise) {
            add(own, &excise, amount, format!("Accize {name}"));
        }
        if import {
            let deductible = self.vat_accounts()?.deductible;
            // VAT paid at customs is owed to "Creditori diverși" unless a line says otherwise.
            let creditors = self.auto_accounts()?.other_creditors;
            let usual = if creditors.is_empty() {
                "462"
            } else {
                &creditors
            };
            let customs = symbol(&fx.vat_account, usual)?;
            for group in vat_groups(lines)? {
                let rate = group.rate.to_string();
                let rate = rate.trim_end_matches('0').trim_end_matches('.');
                add(
                    &deductible,
                    &customs,
                    group.vat,
                    format!("TVA {rate} {name}"),
                );
            }
            for (at, line) in lines.iter().enumerate() {
                let kept = line.deductibility.kept_out(line.vat)?;
                let what = format!("TVA nedeductibil {name}");
                add(&lines[at].account, &deductible, kept, what);
            }
        }
        Ok(made)
    }

    /// Notes what is owed in the currency, and the currency of the entries that touch the
    /// partner account.
    pub(crate) fn book_document_fx(
        &self,
        tx: &Transaction<'_>,
        document: &Document,
        account: &Symbol,
    ) -> Result<()> {
        let header = &document.header;
        let fx = self
            .document_fx(document.id)?
            .ok_or(Error::UnknownRecord("Documentul în valută"))?;
        let owed = self.owed_in_currency(document)?;
        // A partner on a class 5 account is paid at once.
        let direct = account.as_str().starts_with('5');
        tx.execute(
            "UPDATE document_fx SET owed = ?2 WHERE document = ?1",
            params![document.id, if direct { Money::ZERO } else { owed }],
        )?;
        if owed.is_zero() || direct && !self.keeps_money_currency(account)? {
            return Ok(());
        }
        let purchase = header.direction == Direction::In;
        let rate = if purchase { fx.reception_rate } else { fx.rate };
        // The entries on the partner side, signed as debits.
        let touching: Vec<(i64, Money)> = self
            .document_entries(document.id)?
            .into_iter()
            .filter_map(|e| {
                if e.debit == *account {
                    Some((e.id, e.amount))
                } else if e.credit == *account {
                    Some((e.id, -e.amount))
                } else {
                    None
                }
            })
            .collect();
        let weights: Vec<Money> = touching.iter().map(|(_, amount)| *amount).collect();
        let signed = if purchase { -owed } else { owed };
        for ((entry, _), part) in touching.iter().zip(spread(signed, &weights)?) {
            tx.execute(
                "INSERT INTO entry_fx VALUES (?1, ?2, ?3, ?4, ?5)",
                params![entry, account, fx.currency, part, rate],
            )?;
        }
        Ok(())
    }
}
