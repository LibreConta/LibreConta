//! What a new document of a partner starts with, and when TVA I is ticked.

use chrono::{Days, NaiveDate};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::document::Direction;
use crate::fx::{Zone, zone_of};
use crate::ledger::{Actor, Ledger, log, put_setting};
use crate::money::Money;
use crate::partner::{MAX_DUE_DAYS, PartnerStatus};
use crate::{Error, Result};

/// Whether the VAT of a document of this type can wait for the money. A delivery note, a
/// reverse charge and documents without VAT to deduct or collect never do (Codul fiscal
/// art. 282 (6) and 297 (3)). The screens have the same list.
pub(crate) fn waits_for_payment(kind: &str) -> bool {
    ![
        "A", "T", "S", "D", "d", "U", "H", "n", "N", "E", "O", "Z", "W", "X", "Y", "s",
    ]
    .contains(&kind)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TradeOptions {
    /// The company applies cash VAT, so new sales and purchases start with TVA I ticked.
    pub cash_vat: bool,
    /// The suppliers that apply cash VAT, as the user checked them.
    pub cash_vat_suppliers: Vec<i64>,
}

/// What a new document of a partner starts with.
#[derive(Debug, Clone, Serialize)]
pub struct PartnerDefaults {
    pub cash_vat: bool,
    pub due: NaiveDate,
    pub status: PartnerStatus,
    /// What the validated documents still have unpaid.
    pub balance: Money,
    pub limit: Money,
}

impl Ledger {
    pub fn trade_options(&self) -> Result<TradeOptions> {
        let mut statement = self
            .conn
            .prepare("SELECT partner FROM cash_vat_partner ORDER BY partner")?;
        let suppliers = statement
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(TradeOptions {
            cash_vat: self.options()?.cash_vat,
            cash_vat_suppliers: suppliers,
        })
    }

    pub fn save_trade_options(&mut self, actor: &Actor, options: &TradeOptions) -> Result<()> {
        let tx = self.write()?;
        put_setting(
            &tx,
            "option.cash_vat",
            if options.cash_vat { "1" } else { "0" },
        )?;
        tx.execute("DELETE FROM cash_vat_partner", [])?;
        for supplier in &options.cash_vat_suppliers {
            self.party(Direction::In, *supplier)?;
            tx.execute(
                "INSERT OR IGNORE INTO cash_vat_partner VALUES (?1)",
                [supplier],
            )?;
        }
        log(&tx, actor, "setări comerciale", "")?;
        tx.commit()?;
        Ok(())
    }

    fn status(&self, partner: i64) -> Result<(String, PartnerStatus, Money, u32)> {
        self.conn
            .query_row(
                "SELECT name, status, balance_limit, due_days FROM partner WHERE id = ?1",
                [partner],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Terțul"))
    }

    fn partner_balance(&self, partner: i64, except: Option<i64>) -> Result<Money> {
        Ok(self.conn.query_row(
            "SELECT coalesce(sum(owed - (SELECT coalesce(sum(amount), 0) FROM payment
                     WHERE document = d.id)), 0)
             FROM document d WHERE partner = ?1 AND owed IS NOT NULL AND id IS NOT ?2",
            params![partner, except],
            |r| r.get(0),
        )?)
    }

    pub fn partner_defaults(&self, partner: i64, date: NaiveDate) -> Result<PartnerDefaults> {
        let (_, status, limit, days) = self.status(partner)?;
        let options = self.trade_options()?;
        let (customer, country): (bool, String) = self.conn.query_row(
            "SELECT kind = 'C', country FROM partner WHERE id = ?1",
            [partner],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        // A company with cash VAT waits for its own payment whatever the supplier applies.
        // Supplies to abroad, acquisitions from there and imports are not deferred
        // (art. 282 (6) and 297 (3)).
        let cash_vat = zone_of(&country) == Zone::Domestic
            && (options.cash_vat || !customer && options.cash_vat_suppliers.contains(&partner));
        Ok(PartnerDefaults {
            cash_vat,
            due: date
                .checked_add_days(Days::new(days.min(MAX_DUE_DAYS).into()))
                .ok_or(Error::OutOfRange("Scadent"))?,
            status,
            balance: self.partner_balance(partner, None)?,
            limit,
        })
    }
}
