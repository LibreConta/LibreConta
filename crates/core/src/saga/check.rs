//! Compares the new books with the old ones: the turnover of every account in every month,
//! summed from the rows of the old journal without going through what was made of them.

use std::collections::BTreeMap;

use rusqlite::params;

use super::books::shown;
use super::{Taking, Turnovers};
use crate::money::Money;
use crate::period::Month;
use crate::{Error, Result};

/// The most differences that a message names.
const NAMED: usize = 20;
/// Smaller ones come from the rounding of the unit prices.
const ROUNDING: i64 = 100;

impl Taking<'_> {
    /// Refuses when one account differs in one month.
    pub(super) fn compare(&mut self) -> Result<()> {
        let mut old = Turnovers::new();
        self.source.read("REGISTRU", |r| {
            if r.int("ID_NOTA") < 0 {
                return Ok(());
            }
            let Some(date) = r.date("DATA") else {
                return Ok(());
            };
            let month = Month::of(date).to_string();
            let amount = r.money("SUMA")?.bani();
            // The head of a compound row has `%` on one side, its lines leave the other empty.
            let mut add = |account: String, debit: i64, credit: i64| {
                if !matches!(account.as_str(), "" | "%") {
                    let sums = old.entry((month.clone(), account)).or_default();
                    sums.0 += debit;
                    sums.1 += credit;
                }
            };
            add(r.text("CONT_D"), amount, 0);
            add(r.text("CONT_C"), 0, amount);
            Ok(())
        })?;
        let mut opening = Turnovers::new();
        self.source.read("CONTURI", |r| {
            let sides = (r.money("DEB_PREC")?.bani(), r.money("CRED_PREC")?.bani());
            if sides != (0, 0) {
                opening.insert((String::new(), r.text("CONT")), sides);
            }
            Ok(())
        })?;

        let mut new = Turnovers::new();
        let mut statement = self.tx.prepare(
            "SELECT substr(date, 1, 7), account, sum(debit), sum(credit) FROM (
                 SELECT date, debit AS account, amount AS debit, 0 AS credit FROM entry
                 UNION ALL SELECT date, credit, 0, amount FROM entry)
             GROUP BY 1, 2",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            new.insert((row.get(0)?, row.get(1)?), (row.get(2)?, row.get(3)?));
        }
        let mut here = Turnovers::new();
        let mut statement = self
            .tx
            .prepare("SELECT account, debit_prior, credit_prior FROM opening")?;
        let mut rows = statement.query(params![])?;
        while let Some(row) = rows.next()? {
            here.insert((String::new(), row.get(0)?), (row.get(1)?, row.get(2)?));
        }

        let mut differences = Vec::new();
        for (old, new) in [(&opening, &here), (&old, &new)] {
            let mut keys: Vec<_> = old.keys().chain(new.keys()).collect();
            keys.sort();
            keys.dedup();
            for key in keys {
                let was = old.get(key).copied().unwrap_or_default();
                let is = new.get(key).copied().unwrap_or_default();
                if was != is {
                    differences.push(difference(key, was, is));
                }
            }
        }
        if !differences.is_empty() {
            let more = differences.len().saturating_sub(NAMED);
            differences.truncate(NAMED);
            if more > 0 {
                differences.push(format!("și încă {more}"));
            }
            differences.insert(
                0,
                "Preluarea s-a oprit: rulajele nu sunt egale cu cele din SAGA C".to_owned(),
            );
            return Err(super::stopped(differences));
        }
        let (debit, credit) = new
            .values()
            .fold((0, 0), |sum, v| (sum.0 + v.0, sum.1 + v.1));
        let accounts: std::collections::BTreeSet<&String> = new.keys().map(|k| &k.1).collect();
        let months: std::collections::BTreeSet<&String> = new.keys().map(|k| &k.0).collect();
        self.report.accounts = accounts.len();
        self.report.months = months.len();
        self.report.debit = Money::from_bani(debit);
        self.report.credit = Money::from_bani(credit);
        Ok(())
    }
}

impl Taking<'_> {
    /// Compares what the accounts do not show: what is unpaid on each document and what
    /// stands in each warehouse. The books are right already, so this only reports.
    pub(super) fn compare_records(&mut self) -> Result<()> {
        let mut found = Vec::new();
        self.unpaid(&mut found)?;
        self.stock_on_hand(&mut found)?;
        self.revaluations(&mut found)?;
        let more = found.len().saturating_sub(NAMED);
        found.truncate(NAMED);
        if more > 0 {
            found.push(format!("și încă {more} diferențe"));
        }
        self.report.differs.extend(found);
        Ok(())
    }

    fn unpaid(&mut self, found: &mut Vec<String>) -> Result<()> {
        let source = self.source;
        let mut compared = 0;
        for (table, id, column, foreign) in [
            ("INTRARI", "ID_INTRARE", "NEACHITAT", false),
            ("IESIRI", "ID_IESIRE", "NEACHITAT", false),
            ("INTRD", "ID_INTRARE", "NEACHITAT_VAL", true),
            ("EXPORT", "ID_IESIRE", "NEACHITAT", true),
            ("INTRARI_ASOC", "ID_INTRARE", "NEACHITAT_VAL", false),
        ] {
            source.read(table, |r| {
                let Some(&document) = self.documents.get(&r.int(id)) else {
                    return Ok(());
                };
                let was = r.money(column)?;
                let foreign = foreign || self.ledger.document_fx(document)?.is_some();
                let is = if foreign {
                    self.ledger.unpaid_fx(document)?
                } else {
                    self.ledger.document(document)?.unpaid
                };
                compared += 1;
                if was != is && !r.text("VALIDAT").is_empty() {
                    let number = self.ledger.document(document)?.header.number;
                    found.push(format!(
                        "Documentul {number}: neachitat {was} în SAGA C, {is} aici"
                    ));
                }
                Ok(())
            })?;
        }
        self.report.documents = compared;
        Ok(())
    }

    fn stock_on_hand(&mut self, found: &mut Vec<String>) -> Result<()> {
        // Quantity in thousandths and value in ten-thousandths of a leu.
        let mut old: BTreeMap<(i64, i64), (i64, i64)> = BTreeMap::new();
        self.source.read("MISCARI", |r| {
            let place = self.warehouse(&r.text("GESTIUNE"), "")?;
            if let (Some(item), Some(place)) = (self.item(&r.text("COD_ART")), place) {
                let quantity = r.scaled("CANTITATE", 3)?;
                let value = if quantity < 0 {
                    -r.scaled("SUMA_DESC", 4)?
                } else {
                    let cost = i128::from(quantity) * i128::from(r.scaled("PRET", 4)?) / 1000;
                    i64::try_from(cost).map_err(|_| Error::TooLarge)?
                };
                let sum = old.entry((item, place)).or_default();
                sum.0 += quantity;
                sum.1 += value;
            }
            Ok(())
        })?;
        let book = self.ledger.stock_book(None)?;
        let mut new: BTreeMap<(i64, i64), (i64, i64)> = BTreeMap::new();
        for movement in &book.movements {
            if movement.warehouse != crate::stock::IN_USE {
                let sum = new.entry((movement.item, movement.warehouse)).or_default();
                sum.0 += movement.quantity.units();
                sum.1 += movement.value.cost.bani();
            }
        }
        let keys: std::collections::BTreeSet<_> = old.keys().chain(new.keys()).copied().collect();
        self.report.stock = keys.len();
        for key in keys {
            let was = old.get(&key).copied().unwrap_or_default();
            let is = new.get(&key).copied().unwrap_or_default();
            // Issues of the open month have no cost yet in the old program.
            let cost = (was.1 + 50).div_euclid(100);
            if was.0 != is.0 || (cost - is.1).abs() > ROUNDING && self.all_costs_booked()? {
                let name: String = self.tx.query_row(
                    "SELECT i.code || ' ' || i.name || ', ' || w.name FROM item i, warehouse w
                     WHERE i.id = ?1 AND w.id = ?2",
                    [key.0, key.1],
                    |r| r.get(0),
                )?;
                found.push(format!(
                    "Stocul {name}: {} la {} în SAGA C, {} la {} aici",
                    crate::decimal::Quantity::from_units(was.0),
                    Money::from_bani(cost),
                    crate::decimal::Quantity::from_units(is.0),
                    Money::from_bani(is.1)
                ));
            }
        }
        Ok(())
    }

    /// What each month-end revaluation changed on the accounts of the partners.
    fn revaluations(&mut self, found: &mut Vec<String>) -> Result<()> {
        self.source.read("DC", |r| {
            let account = r.text("CONT");
            let Some(month) = super::books::month_of(r, "LUNA", "an") else {
                return Ok(());
            };
            if account.starts_with('5') || !self.notes.contains_key(&r.int("ID")) {
                return Ok(());
            }
            let was = r.money("DIFERENTE")?;
            let is: Money = self.tx.query_row(
                "SELECT coalesce(sum(r.difference), 0) FROM revalued_document r
                 JOIN document d ON d.id = r.document
                 WHERE r.month = ?1 AND d.account = ?2",
                params![month.to_string(), account],
                |r| r.get(0),
            )?;
            if was != is {
                found.push(format!(
                    "Reevaluarea contului {account} din {month}: {was} în SAGA C, {is} pe documente"
                ));
            }
            Ok(())
        })?;
        Ok(())
    }

    /// Whether every month with documents has its stock step.
    fn all_costs_booked(&self) -> Result<bool> {
        Ok(self.tx.query_row(
            "SELECT coalesce((SELECT max(month) FROM closing_step WHERE step = 'stock'), '')
                 >= coalesce((SELECT max(substr(date, 1, 7)) FROM (
                        SELECT date FROM stock_doc UNION ALL
                        SELECT d.date FROM document d JOIN document_line l ON l.document = d.id
                        WHERE l.item IS NOT NULL)), '')",
            [],
            |r| r.get(0),
        )?)
    }
}

fn difference(key: &(String, String), was: (i64, i64), is: (i64, i64)) -> String {
    let (month, account) = key;
    let when = if month.is_empty() {
        "la preluare".to_owned()
    } else {
        format!("în {}", shown(month))
    };
    let money = Money::from_bani;
    format!(
        "Contul {account} {when}: în SAGA C debit {} credit {}, aici debit {} credit {}",
        money(was.0),
        money(was.1),
        money(is.0),
        money(is.1)
    )
}
