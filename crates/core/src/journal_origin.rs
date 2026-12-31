//! The column `Auto` of the journal register: what made an entry.

use std::collections::HashMap;

use chrono::NaiveDate;
use serde::Serialize;

use crate::Result;
use crate::ledger::{Entry, Ledger};

// The letters of the reference program: `A` a document or a line of cash or bank, `S` the stock steps, `I`
// the other closing steps and the revaluation, `X` a deferral and what else the program made.

/// An entry of the journal register. `auto` is empty for what somebody typed in the journal.
#[derive(Debug, Clone, Serialize)]
pub struct JournalLine {
    #[serde(flatten)]
    pub entry: Entry,
    pub auto: String,
}

/// The entries of a period that the program made, with their mark.
pub(crate) struct Marks(HashMap<i64, String>);

impl Marks {
    pub(crate) fn of(&self, entry: i64) -> String {
        self.0.get(&entry).cloned().unwrap_or_default()
    }
}

impl Ledger {
    pub(crate) fn origins(&self, from: NaiveDate, to: NaiveDate) -> Result<Marks> {
        let mut statement = self.conn.prepare_cached(
            "SELECT e.id, CASE
                 WHEN e.id IN (SELECT c.entry FROM closing_entry c JOIN closing_step s
                     ON s.id = c.step WHERE s.step IN ('stock', 'discharge')) THEN 'S'
                 WHEN e.id IN (SELECT entry FROM closing_entry
                     UNION ALL SELECT entry FROM trade_step_entry WHERE step = 'revaluation')
                     THEN 'I'
                 WHEN e.kind IN ('Casa', 'Banca', 'Deconturi', 'Casa - valută', 'Banca - valută')
                     OR e.id IN (SELECT entry FROM document_entry
                         UNION ALL SELECT vat_entry FROM payment WHERE vat_entry IS NOT NULL
                         UNION ALL SELECT difference FROM payment_fx
                             WHERE difference IS NOT NULL) THEN 'A'
                 ELSE 'X' END
             FROM entry e WHERE e.date BETWEEN ?1 AND ?2 AND (e.kind IN
                 ('Casa', 'Banca', 'Deconturi', 'Casa - valută', 'Banca - valută') OR e.id IN (
                 SELECT entry FROM document_entry
                 UNION ALL SELECT vat_entry FROM payment WHERE vat_entry IS NOT NULL
                 UNION ALL SELECT difference FROM payment_fx WHERE difference IS NOT NULL
                 UNION ALL SELECT entry FROM closing_entry
                 UNION ALL SELECT entry FROM trade_step_entry
                 UNION ALL SELECT entry FROM payroll_entry
                 UNION ALL SELECT entry FROM income_entry
                 UNION ALL SELECT entry FROM asset_depreciation
                 UNION ALL SELECT entry FROM asset_event_entry
                 UNION ALL SELECT entry FROM dividend_entry
                 UNION ALL SELECT entry FROM per_diem_expense))",
        )?;
        let rows = statement.query_map([from, to], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(Marks(rows.collect::<rusqlite::Result<_>>()?))
    }
}
