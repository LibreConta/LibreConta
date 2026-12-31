//! A sale whose client has the company's own tax code: the self-invoice of art. 319 alin. (8)
//! of the Tax Code for a supply to oneself (art. 270 alin. (4), art. 271 alin. (4)).
//!
//! There is nobody to collect from and there is no income. Only the VAT is booked, as an
//! expense: OMFP 1802/2014, account 635 debits the VAT collected for goods and services used
//! for other than the business (4427). The stock leaves at its cost as for any sale. The
//! sales journal, return 300 and the "facturi" of return 394 take it from the document.

use std::collections::BTreeMap;

use rusqlite::OptionalExtension;

use crate::document::{Direction, Document, Line};
use crate::ledger::{Ledger, NewEntry};
use crate::{Error, Result};

impl Ledger {
    /// The tax code of the company that owns these books.
    pub fn set_own_tax_code(&mut self, code: &str) {
        self.own_tax_code = digits(code);
    }

    /// Whether a new validation of this sale makes a self-invoice. A delivery note is not an
    /// invoice, and a foreign code with the same digits is somebody else.
    pub(crate) fn is_self_sale(&self, document: &Document) -> Result<bool> {
        let header = &document.header;
        if header.direction != Direction::Out || header.kind == "A" || self.own_tax_code.is_empty()
        {
            return Ok(false);
        }
        let partner: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT country, tax_code FROM partner WHERE id = ?1",
                [header.partner],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(partner
            .is_some_and(|(country, code)| country == "RO" && digits(&code) == self.own_tax_code))
    }

    /// Whether the document was validated as a self-invoice.
    pub fn is_self_invoice(&self, document: i64) -> Result<bool> {
        let sql = "SELECT 1 FROM self_invoice WHERE document = ?1";
        Ok(self.conn.prepare_cached(sql)?.exists([document])?)
    }

    /// The entries of a self-invoice: `635 = 4427` for each rate.
    pub(crate) fn self_invoice_entries(
        &self,
        document: &Document,
        lines: &[Line],
    ) -> Result<Vec<NewEntry>> {
        let header = &document.header;
        if header.cash_vat {
            return Err(Error::Invalid(format!(
                "{}: o autofactură nu aplică TVA la încasare. Debifați TVA I",
                header.number
            )));
        }
        let expense = self.auto_accounts()?.taxes.parse()?;
        let collected = self.vat_accounts()?.collected;
        let mut rates = BTreeMap::new();
        for line in lines {
            *rates.entry(line.rate).or_insert(crate::money::Money::ZERO) += line.vat;
        }
        let mut entries = Vec::new();
        for (rate, vat) in rates {
            if vat.is_zero() {
                continue;
            }
            let rate = rate.to_string();
            let rate = rate.trim_end_matches('0').trim_end_matches('.');
            entries.push(NewEntry {
                date: header.date,
                document: header.number.clone(),
                debit: Clone::clone(&expense),
                credit: collected.clone(),
                amount: vat,
                explanation: format!("TVA {rate}% autofactură"),
                kind: "Ieșiri".to_owned(),
            });
        }
        Ok(entries)
    }
}

fn digits(code: &str) -> String {
    code.chars().filter(char::is_ascii_digit).collect()
}
