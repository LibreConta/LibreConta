//! VAT: the adjustment of the deferred VAT accounts before the closing, the pro-rata of
//! return 300 and its informative values.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::Serialize;

use crate::Result;
use crate::account::Symbol;
use crate::decimal::{Percent, divide};
use crate::declaration::Fields;
use crate::document::Direction;
use crate::ledger::{Ledger, VatMode};
use crate::money::Money;
use crate::period::Month;

/// An entry that brings a deferred VAT account to what the unsettled invoices hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VatAdjustment {
    /// Usually `4428.TP` of purchases or `4428.TI` of sales.
    pub account: Symbol,
    /// The balance on the side of the account.
    pub balance: Money,
    /// What the unsettled invoices and the opening balance account for.
    pub expected: Money,
    pub debit: Symbol,
    pub credit: Symbol,
    pub amount: Money,
}

/// An informative value of return 300 about VAT that is not chargeable yet.
#[derive(Debug, Clone, Serialize)]
pub struct ReturnInformation {
    pub key: &'static str,
    pub label: &'static str,
    pub computed: i64,
    pub value: i64,
}

/// `valoare_a` to `tva_b1` of the schema, with their labels.
const INFORMATION: [(&str, &str); 8] = [
    (
        "valoare_a",
        "Livrări cu TVA neexigibilă la final de perioadă: valoare",
    ),
    (
        "tva_a",
        "Livrări cu TVA neexigibilă la final de perioadă: TVA",
    ),
    ("valoare_a1", "din care din ultimele 6 luni: valoare"),
    ("tva_a1", "din care din ultimele 6 luni: TVA"),
    (
        "valoare_b",
        "Achiziții cu TVA neexigibilă la final de perioadă: valoare",
    ),
    (
        "tva_b",
        "Achiziții cu TVA neexigibilă la final de perioadă: TVA",
    ),
    ("valoare_b1", "din care din ultimele 6 luni: valoare"),
    ("tva_b1", "din care din ultimele 6 luni: TVA"),
];

/// The purchase types whose VAT follows the pro-rata.
const PRO_RATA_TYPES: [&str; 2] = ["P", "I"];

impl Ledger {
    /// The differences between the deferred VAT accounts and the unsettled invoices at
    /// the end of the current month. Invoices of before the books are in the opening
    /// balance, which counts for what no invoice of the program explains.
    pub fn vat_adjustments(&self) -> Result<Vec<VatAdjustment>> {
        if self.settings()?.vat == VatMode::None {
            return Ok(Vec::new());
        }
        let month = self.current_month()?;
        let start = self.require_start()?.first_day();
        let before = start.pred_opt().unwrap_or(start);
        let opening = self.opening()?;
        let mut found = Vec::new();
        let vat = self.vat_accounts()?;
        for (account, direction, general) in [
            (vat.deferred_paid, Direction::In, vat.deductible),
            (vat.deferred_collected, Direction::Out, vat.collected),
        ] {
            if self.account(&account).is_err() {
                continue;
            }
            // Debit for purchases, credit for sales.
            let side = |net: Money| match direction {
                Direction::In => net,
                Direction::Out => -net,
            };
            let balance = side(
                self.leaf_balances(month.last_day(), |s| *s == account)?
                    .into_iter()
                    .map(|(_, net)| net)
                    .sum(),
            );
            let initial = side(
                opening
                    .iter()
                    .filter(|o| o.account == account)
                    .map(|o| o.prior.net())
                    .sum(),
            );
            let waiting =
                |day: NaiveDate| -> Result<Money> { Ok(self.unsettled(direction, day)?[0].1) };
            let expected = waiting(month.last_day())? + initial - waiting(before)?;
            let difference = balance - expected;
            if difference.is_zero() {
                continue;
            }
            // Too much waiting on 4428 is chargeable now, too little was taken too early.
            let release = matches!(direction, Direction::In) != difference.is_negative();
            let (debit, credit) = if release {
                (general, account.clone())
            } else {
                (account.clone(), general)
            };
            found.push(VatAdjustment {
                account,
                balance,
                expected,
                debit,
                credit,
                amount: difference.abs(),
            });
        }
        Ok(found)
    }

    /// The VAT of the purchases under pro-rata that may not be deducted, in whole lei.
    pub(crate) fn pro_rata_kept(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        pro_rata: Percent,
    ) -> Result<i64> {
        if pro_rata.units() >= 10_000 {
            return Ok(0);
        }
        let vat: Money = self
            .vat_journal(Direction::In, from, to)?
            .rows
            .iter()
            .filter(|r| PRO_RATA_TYPES.contains(&r.kind.as_str()))
            .map(|r| r.paid.unwrap_or(r.amounts).vat - r.nondeductible)
            .sum();
        let kept = divide(
            i128::from(vat.bani()) * i128::from(10_000 - pro_rata.units()),
            1_000_000,
        );
        Ok(i64::try_from(kept).unwrap_or(0))
    }

    /// The informative values of a period, computed and as the user typed them
    /// (`info:valoare_a` in the fields of return 300).
    pub fn return_information(&self, month: Month) -> Result<Vec<ReturnInformation>> {
        let (_, to, _) = self.declaration_period(month)?;
        let fields = self.declaration_fields("300", &month.to_string())?;
        self.return_information_of(to, &fields)
    }

    pub(crate) fn return_information_of(
        &self,
        to: NaiveDate,
        fields: &Fields,
    ) -> Result<Vec<ReturnInformation>> {
        let mut computed = BTreeMap::new();
        for (direction, names) in [
            (Direction::Out, &INFORMATION[..4]),
            (Direction::In, &INFORMATION[4..]),
        ] {
            let sums = self.unsettled(direction, to)?;
            for (pair, (base, vat)) in names.chunks(2).zip(sums) {
                computed.insert(pair[0].0, crate::vat::lei(base)?);
                computed.insert(pair[1].0, crate::vat::lei(vat)?);
            }
        }
        Ok(INFORMATION
            .iter()
            .map(|&(key, label)| {
                let computed = computed.get(key).copied().unwrap_or(0);
                let typed = fields
                    .get(&format!("info:{key}"))
                    .and_then(|v| v.trim().parse().ok());
                ReturnInformation {
                    key,
                    label,
                    computed,
                    value: typed.unwrap_or(computed),
                }
            })
            .collect())
    }
}
