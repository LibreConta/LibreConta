//! What belongs in the acquisition cost of purchased goods besides their own price: the
//! associated invoices (transport and the like) and, for imports, duty, commission and
//! excise.

use std::collections::HashSet;

use rusqlite::params;
use serde::Serialize;

use crate::account::Symbol;
use crate::document::{Direction, Document, DocumentFilter, Line, line_costs};
use crate::ledger::{Actor, Ledger, NewEntry, log};
use crate::money::Money;
use crate::{Error, Result};

/// A purchase whose value can be spread over the goods of another one.
#[derive(Debug, Clone, Serialize)]
pub struct CostDocument {
    pub id: i64,
    pub number: String,
    pub partner: String,
    pub value: Money,
    pub linked: bool,
}

/// What a line of a purchase costs when it goes into stock, and the VAT that is not part of
/// that cost. The receiving note prints both.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Acquisition {
    pub value: Money,
    pub vat: Money,
}

/// Splits `amount` by the weights. The parts add up to the amount.
pub(crate) fn spread(amount: Money, weights: &[Money]) -> Result<Vec<Money>> {
    let total: Money = weights.iter().copied().sum();
    let mut shares = vec![Money::ZERO; weights.len()];
    if total.is_zero() {
        return Ok(shares);
    }
    let mut running = Money::ZERO;
    let mut given = Money::ZERO;
    for (share, weight) in shares.iter_mut().zip(weights) {
        running += *weight;
        let upto = amount.scaled(running.bani(), total.bani())?;
        *share = upto - given;
        given = upto;
    }
    Ok(shares)
}

/// Whether a line takes a share of the associated costs: goods of a warehouse, or a free
/// line on the goods account 371, as in the reference program.
pub(crate) fn takes_costs(line: &Line) -> bool {
    line.warehouse.is_some() || line.account.belongs_to("371")
}

/// Splits the cost of an associated invoice as the reference program does: each part is rounded on its own,
/// and what the rounding leaves goes to the last line.
pub(crate) fn spread_to_last(amount: Money, weights: &[Money]) -> Result<Vec<Money>> {
    let total: Money = weights.iter().copied().sum();
    let mut shares = vec![Money::ZERO; weights.len()];
    let Some(last) = weights.iter().rposition(|w| !w.is_zero()) else {
        return Ok(shares);
    };
    if total.is_zero() {
        return Ok(shares);
    }
    let mut given = Money::ZERO;
    for (share, weight) in shares.iter_mut().zip(weights).take(last) {
        *share = amount.scaled(weight.bani(), total.bani())?;
        given += *share;
    }
    shares[last] = amount - given;
    Ok(shares)
}

impl Ledger {
    fn linked_costs(&self, goods: i64) -> Result<Vec<i64>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT cost FROM cost_link WHERE goods = ?1 ORDER BY cost")?;
        let rows = statement.query_map([goods], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What the associated invoices cost, by the account that they booked.
    fn associated(&self, goods: i64) -> Result<Vec<(Symbol, Money)>> {
        let mut sums: Vec<(Symbol, Money)> = Vec::new();
        for cost in self.linked_costs(goods)? {
            let lines = self.lines(cost)?;
            for (line, amount) in lines.iter().zip(line_costs(&lines)?) {
                match sums.iter_mut().find(|(a, _)| *a == line.account) {
                    Some((_, sum)) => *sum += amount,
                    None => sums.push((line.account.clone(), amount)),
                }
            }
        }
        Ok(sums)
    }

    /// The share of the associated invoices of each line, by the value of the goods: of
    /// those linked from the list and of those typed inside the purchase.
    pub fn allocations(&self, goods: i64, lines: &[Line]) -> Result<Vec<Money>> {
        let mut shares = self.linked_allocations(goods, lines)?;
        for (share, typed) in shares.iter_mut().zip(self.typed_allocations(goods, lines)?) {
            *share += typed;
        }
        Ok(shares)
    }

    fn linked_allocations(&self, goods: i64, lines: &[Line]) -> Result<Vec<Money>> {
        let total: Money = self.associated(goods)?.iter().map(|(_, m)| *m).sum();
        let weights: Vec<Money> = lines
            .iter()
            .map(|l| if takes_costs(l) { l.value } else { Money::ZERO })
            .collect();
        spread_to_last(total, &weights)
    }

    /// Everything that each line costs on top of its own value and VAT. The transport of a
    /// tariff position is not here: it only raises the VAT base, and the cost comes with
    /// the carrier's invoice, which is associated and booked.
    pub(crate) fn landed_extras(&self, document: i64, lines: &[Line]) -> Result<Vec<Money>> {
        let mut extras = self.allocations(document, lines)?;
        for (extra, line) in extras.iter_mut().zip(lines) {
            if let Some(fx) = self.line_fx(line.id)? {
                *extra += fx.duty + fx.commission + fx.excise;
            }
        }
        Ok(extras)
    }

    /// The acquisition cost of each line, as the stock has it.
    pub fn acquisitions(&self, document: i64, lines: &[Line]) -> Result<Vec<Acquisition>> {
        let costs = line_costs(lines)?;
        let extras = self.landed_extras(document, lines)?;
        Ok(lines
            .iter()
            .zip(costs)
            .zip(extras)
            .map(|((line, cost), extra)| Acquisition {
                value: cost + extra,
                // The VAT that cannot be deducted is in the cost already.
                vat: line.vat - (cost - line.value),
            })
            .collect())
    }

    /// The documents that can have such extras.
    pub(crate) fn documents_with_extras(&self) -> Result<HashSet<i64>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT goods FROM cost_link UNION SELECT goods FROM associated_document
             UNION SELECT l.document FROM line_fx f JOIN document_line l ON l.id = f.line",
        )?;
        let rows = statement.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Moves the associated cost from the account of its invoice to the accounts of the
    /// goods. Nothing is booked when the invoice already used the account of the goods.
    pub(crate) fn landed_reclass(
        &self,
        document: &Document,
        lines: &[Line],
    ) -> Result<Vec<NewEntry>> {
        // The typed invoices go on the accounts of the goods from the start.
        let shares = self.linked_allocations(document.id, lines)?;
        let mut into: Vec<(Symbol, Money)> = Vec::new();
        for (line, share) in lines.iter().zip(shares) {
            if share.is_zero() {
                continue;
            }
            match into.iter_mut().find(|(a, _)| *a == line.account) {
                Some((_, sum)) => *sum += share,
                None => into.push((line.account.clone(), share)),
            }
        }
        if into.is_empty() {
            return Ok(Vec::new());
        }
        let mut from = self.associated(document.id)?;
        let mut entries = Vec::new();
        for (goods, mut wanted) in into {
            for (account, left) in &mut from {
                if wanted.is_zero() {
                    break;
                }
                let part = wanted.min(*left);
                if part.is_zero() {
                    continue;
                }
                wanted -= part;
                *left -= part;
                if *account != goods {
                    entries.push(NewEntry {
                        date: document.header.date,
                        document: document.header.number.clone(),
                        debit: goods.clone(),
                        credit: account.clone(),
                        amount: part,
                        explanation: format!("Cost asociat {}", document.partner_name),
                        kind: "Intrări".to_owned(),
                    });
                }
            }
        }
        Ok(entries)
    }

    /// The validated purchases that can be associated with this one.
    pub fn cost_documents(&self, goods: i64) -> Result<Vec<CostDocument>> {
        let linked = self.linked_costs(goods)?;
        let typed = self.associated_documents()?;
        let filter = DocumentFilter {
            validated: Some(true),
            ..DocumentFilter::default()
        };
        let mut taken = self
            .conn
            .prepare("SELECT goods FROM cost_link WHERE cost = ?1")?;
        let mut found = Vec::new();
        for document in self.documents(Direction::In, &filter)? {
            let elsewhere: Vec<i64> = taken
                .query_map([document.id], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            if document.id == goods
                || typed.contains(&document.id)
                || elsewhere.iter().any(|&g| g != goods)
            {
                continue;
            }
            if document.header.kind == "A" || self.moves_stock(document.id)? {
                continue;
            }
            let value = line_costs(&self.lines(document.id)?)?.into_iter().sum();
            found.push(CostDocument {
                id: document.id,
                number: document.header.number.clone(),
                partner: document.partner_name.clone(),
                value,
                linked: linked.contains(&document.id),
            });
        }
        Ok(found)
    }

    /// Replaces the associated invoices of an unvalidated purchase.
    pub fn associate_costs(&mut self, actor: &Actor, goods: i64, costs: &[i64]) -> Result<()> {
        let tx = self.write()?;
        let document = self.document(goods)?;
        self.open_document(actor, &document)?;
        if document.header.direction != Direction::In {
            return Err(Error::Refused("Facturile asociate țin de intrări"));
        }
        if !costs.is_empty() && !self.lines(goods)?.iter().any(takes_costs) {
            return Err(Error::Refused(
                "Documentul nu are linii de stoc peste care să se repartizeze costul",
            ));
        }
        let allowed = self.cost_documents(goods)?;
        tx.execute("DELETE FROM cost_link WHERE goods = ?1", [goods])?;
        for cost in costs {
            if !allowed.iter().any(|c| c.id == *cost) {
                return Err(Error::Refused("Factura aleasă nu poate fi asociată"));
            }
            tx.execute(
                "INSERT OR IGNORE INTO cost_link VALUES (?1, ?2)",
                params![goods, cost],
            )?;
        }
        log(&tx, actor, "facturi asociate", &document.header.number)?;
        tx.commit()?;
        Ok(())
    }

    /// The associated invoices must still be validated when the goods are.
    pub(crate) fn check_cost_links(&self, goods: &Document) -> Result<()> {
        for cost in self.linked_costs(goods.id)? {
            if !self.document(cost)?.validated {
                return Err(Error::Refused(
                    "O factură asociată nu este validată. Validați-o mai întâi",
                ));
            }
        }
        Ok(())
    }

    /// An associated invoice stays validated while the goods are.
    pub(crate) fn require_cost_free(&self, cost: i64) -> Result<()> {
        let used = "SELECT 1 FROM cost_link c JOIN document d ON d.id = c.goods
                    WHERE c.cost = ?1 AND d.account IS NOT NULL";
        if self.conn.prepare(used)?.exists([cost])? {
            return Err(Error::Refused(
                "Factura este asociată unei intrări validate. Devalidați intrarea mai întâi",
            ));
        }
        Ok(())
    }

    pub(crate) fn require_cost_unlinked(&self, cost: i64) -> Result<()> {
        let used = "SELECT 1 FROM cost_link WHERE cost = ?1";
        if self.conn.prepare(used)?.exists([cost])? {
            return Err(Error::Refused(
                "Factura este asociată unei intrări. Anulați mai întâi asocierea",
            ));
        }
        Ok(())
    }
}
