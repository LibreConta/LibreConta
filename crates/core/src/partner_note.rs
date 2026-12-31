//! What the hover note of a partner shows: the tax code, the balance of today and whether it
//! pays VAT.

use chrono::NaiveDate;
use serde::Serialize;

use crate::Result;
use crate::account::Symbol;
use crate::ledger::Ledger;
use crate::money::Money;
use crate::partner::PartnerKind;
use crate::period::year_start;

#[derive(Debug, Clone, Serialize)]
pub struct PartnerNote {
    pub id: i64,
    pub tax_code: String,
    /// What a customer owes, or what is owed to a supplier, on its account.
    pub balance: Money,
    /// The tax code starts with the letters of the country, as a VAT payer's does.
    pub vat_payer: bool,
    /// The supplier is recorded as applying cash VAT.
    pub cash_vat: bool,
}

/// What the hover note of an account shows.
#[derive(Debug, Clone, Serialize)]
pub struct AccountNote {
    pub name: String,
    /// What the account holds today, on its own side.
    pub balance: Money,
    /// `D` or `C`.
    pub side: &'static str,
}

impl Ledger {
    pub fn account_note(&self, symbol: &Symbol, today: NaiveDate) -> Result<AccountNote> {
        let account = self.account(symbol)?;
        let net = match self.start_month()? {
            Some(start) => {
                let from = year_start(today).max(start.first_day());
                let sums = self.sums(from, today.max(from))?;
                // A synthetic account holds what its analytic ones do.
                sums.iter()
                    .filter(|(other, _)| other.belongs_to(symbol.as_str()))
                    .map(|(_, s)| (s.prior + s.current).net())
                    .fold(Money::ZERO, |all, one| all + one)
            }
            None => Money::ZERO,
        };
        Ok(AccountNote {
            name: account.name,
            balance: if net.is_negative() { -net } else { net },
            side: if net.is_negative() { "C" } else { "D" },
        })
    }

    pub fn partner_notes(&self, kind: PartnerKind, today: NaiveDate) -> Result<Vec<PartnerNote>> {
        let sums = match self.start_month()? {
            Some(start) => {
                let from = year_start(today).max(start.first_day());
                Some(self.sums(from, today.max(from))?)
            }
            None => None,
        };
        let cash_vat = self.trade_options()?.cash_vat_suppliers;
        let notes = self.partners(kind)?.into_iter().map(|partner| {
            let net = partner
                .account
                .as_ref()
                .and_then(|account| sums.as_ref()?.get(account))
                .map_or(Money::ZERO, |s| (s.prior + s.current).net());
            let tax_code = partner.tax_code.trim().to_uppercase();
            let country = match partner.country.trim() {
                "" => "RO".to_owned(),
                country => country.to_uppercase(),
            };
            PartnerNote {
                id: partner.id,
                balance: match kind {
                    PartnerKind::Customer => net,
                    PartnerKind::Supplier => -net,
                },
                vat_payer: tax_code.starts_with(&country),
                cash_vat: cash_vat.contains(&partner.id),
                tax_code,
            }
        });
        Ok(notes.collect())
    }
}
