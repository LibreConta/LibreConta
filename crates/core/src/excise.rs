//! The excise of a sale in lei: "Cont debit accize", "Cont credit accize" and "Accize".

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::document::{Direction, Document};
use crate::ledger::{Actor, Ledger, NewEntry, log};
use crate::money::Money;
use crate::{Error, Result};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SaleExcise {
    pub debit: String,
    pub credit: String,
    pub amount: Money,
}

impl Ledger {
    pub fn sale_excise(&self, document: i64) -> Result<SaleExcise> {
        let found = self
            .conn
            .query_row(
                "SELECT debit, credit, amount FROM sale_excise WHERE document = ?1",
                [document],
                |r| {
                    Ok(SaleExcise {
                        debit: r.get(0)?,
                        credit: r.get(1)?,
                        amount: r.get(2)?,
                    })
                },
            )
            .optional()?;
        Ok(found.unwrap_or_default())
    }

    /// Keeps the excise of an unvalidated sale in lei. A zero amount takes it away.
    pub fn save_sale_excise(
        &mut self,
        actor: &Actor,
        document: i64,
        excise: &SaleExcise,
    ) -> Result<()> {
        let tx = self.write()?;
        let found = self.document(document)?;
        self.open_document(actor, &found)?;
        if found.header.direction != Direction::Out || self.currency_of(document)?.is_some() {
            return Err(Error::Refused("Accizele se completează pe ieșirile în lei"));
        }
        let (debit, credit) = (excise.debit.trim(), excise.credit.trim());
        if debit.is_empty() != credit.is_empty() {
            return Err(Error::MissingField("Conturile de accize"));
        }
        tx.execute("DELETE FROM sale_excise WHERE document = ?1", [document])?;
        if !excise.amount.is_zero() {
            if !debit.is_empty() {
                let (debit, credit): (Symbol, Symbol) = (debit.parse()?, credit.parse()?);
                self.check_pair(&debit, &credit)?;
            }
            tx.execute(
                "INSERT INTO sale_excise VALUES (?1, ?2, ?3, ?4)",
                params![document, debit, credit, excise.amount],
            )?;
        }
        let detail = format!("{} {}", found.header.number, excise.amount);
        log(&tx, actor, "accize", &detail)?;
        tx.commit()?;
        Ok(())
    }

    /// The entry that validation books for the excise, when its accounts are filled in.
    pub(crate) fn excise_entry(&self, document: &Document) -> Result<Option<NewEntry>> {
        if document.header.direction != Direction::Out {
            return Ok(None);
        }
        let excise = self.sale_excise(document.id)?;
        if excise.amount.is_zero() || excise.debit.is_empty() {
            return Ok(None);
        }
        Ok(Some(NewEntry {
            date: document.header.date,
            document: document.header.number.clone(),
            debit: excise.debit.parse()?,
            credit: excise.credit.parse()?,
            amount: excise.amount,
            explanation: format!("Accize {}", document.partner_name),
            kind: "Ieșiri".to_owned(),
        }))
    }
}
