//! The opening balances, the calculation of the profit tax and the recipes, as SAGA keeps them.

use std::collections::{BTreeMap, HashSet};

use rusqlite::Connection;

use super::super::link::RETURN;
use super::{Cell, Left, Maker, ONLY_HERE, Own, Row, Unit};
use crate::ledger::Ledger;
use crate::period::Month;
use crate::tax::Regime;
use crate::{Error, Result};

/// The number of the note with the opening balances, the same in every database of SAGA.
pub(in crate::saga) const OPENING_NOTE: i64 = -1;

/// The one record with the opening balances.
pub(in crate::saga) fn opening_own() -> Own {
    Own("opening", String::new())
}

/// The saved returns 300. SAGA makes its own again, so they are there only to be held against
/// those that come.
pub(super) fn returns(conn: &Connection) -> Result<Vec<Unit>> {
    let mut read = conn.prepare(
        "SELECT s.period, r.row, r.base, r.vat FROM d300_saved s
         LEFT JOIN d300_row r ON r.period = s.period ORDER BY 1, 2",
    )?;
    let mut months: BTreeMap<Month, Vec<(&'static str, Cell)>> = BTreeMap::new();
    let mut rows = read.query([])?;
    while let Some(r) = rows.next()? {
        let period: String = r.get(0)?;
        let cells = months.entry(period.parse()?).or_insert_with(|| {
            // One without any sum is a return too.
            vec![("", Cell::text(period.clone()))]
        });
        if let Some(name) = r.get::<_, Option<String>>(1)? {
            let (base, vat): (i64, i64) = (r.get(2)?, r.get(3)?);
            cells.push(("", Cell::text(format!("{name}: {base} / {vat}"))));
        }
    }
    let units = months.into_iter().map(|(month, cells)| Unit {
        own: Own(RETURN, month.to_string()),
        title: format!("Declarația 300 din {}", month.first_day().format("%m.%Y")),
        rows: vec![Row::new(ONLY_HERE, cells)],
        entries: Vec::new(),
    });
    Ok(units.collect())
}

/// The accounts of the standard chart here that SAGA does not have and that nothing uses, as
/// 6351: SAGA proposes to take such an account away again.
pub(in crate::saga) fn idle_accounts(
    ledger: &Ledger,
    units: &[Unit],
    there: impl Fn(&str) -> bool,
) -> Result<HashSet<Own>> {
    let mut idle = HashSet::new();
    for unit in units.iter().filter(|u| u.own.0 == "account") {
        let symbol = unit.own.1.as_str();
        let Cell::Text(name) = unit.rows[0].cell("DENUMIRE") else {
            continue;
        };
        if there(symbol) || !crate::chart::is_standard(symbol, name) {
            continue;
        }
        let named = "SELECT 1 FROM setting WHERE ' ' || value || ' ' LIKE '% ' || ?1 || ' %'";
        if ledger.conn.prepare_cached(named)?.exists([symbol])? {
            continue;
        }
        match ledger.require_unused_account(&symbol.parse()?) {
            Ok(()) => {
                idle.insert(unit.own.clone());
            }
            Err(error @ Error::Database(_)) => return Err(error),
            Err(_) => (),
        }
    }
    Ok(idle)
}

impl Maker<'_> {
    /// SAGA keeps the opening balances twice: beside each account, and as entries against 891
    /// on the day before the start. Only books that start in January were seen there.
    pub(super) fn opening(&mut self) -> Result<Option<Unit>> {
        let (Some(start), lines) = (self.ledger.start_month()?, self.ledger.opening()?) else {
            return Ok(None);
        };
        if lines.is_empty() {
            return Ok(None);
        }
        let own = opening_own();
        if !start.is_january() || lines.iter().any(|l| l.initial != l.prior) {
            let mut cells = vec![("DATA", Cell::Day(start.first_day()))];
            for line in &lines {
                cells.push(("", Cell::text(line.account.as_str())));
                for side in [line.initial, line.prior] {
                    cells.push(("", Cell::money(side.debit)));
                    cells.push(("", Cell::money(side.credit)));
                }
            }
            return Ok(Some(Unit {
                own,
                title: format!(
                    "Soldurile preluate în cursul anului, la {}",
                    start.first_day().format("%d.%m.%Y")
                ),
                rows: vec![Row::new(ONLY_HERE, cells)],
                entries: Vec::new(),
            }));
        }
        let outside = lines.iter().filter(|l| l.account.is_off_balance()).count();
        if outside > 0 {
            self.left.insert(
                "solduri inițiale în afara bilanțului (trec numai la cont, fără articol contabil)",
                outside,
            );
        }
        let mut entries = self.ledger.opening_entries()?;
        // Against 999 stand those outside the balance sheet, of which no example was seen.
        entries.retain(|e| e.debit.as_str() == "891" || e.credit.as_str() == "891");
        entries.sort_by_key(|e| e.credit.as_str() != "891");
        let rows = entries
            .into_iter()
            .map(|e| Row {
                // The name that the account had then.
                first: vec![("EXPLICATIE", Cell::text(e.explanation))],
                ..Row::new(
                    "REGISTRU",
                    vec![
                        ("ID_NOTA", Cell::Of(own.clone())),
                        ("SUMA", Cell::money(e.amount)),
                        ("DATA", Cell::Day(e.date)),
                        ("CONT_D", Cell::text(e.debit.as_str())),
                        ("CONT_C", Cell::text(e.credit.as_str())),
                        ("ID_CONT_D", Cell::text(e.debit.as_str())),
                        ("ID_CONT_C", Cell::text(e.credit.as_str())),
                        ("FEL_D", Cell::text("Preluare")),
                        ("VALIDAT", Cell::text("l")),
                        ("TIP", Cell::text("A")),
                    ],
                )
            })
            .collect();
        Ok(Some(Unit {
            own,
            title: "Soldurile inițiale".to_owned(),
            rows,
            entries: Vec::new(),
        }))
    }

    /// The accounts behind the profit tax of a quarter, and the day from which it counts. Of
    /// the income tax of a micro company no example was seen.
    pub(super) fn tax_rows(&mut self, month: Month) -> Result<(Option<Cell>, Vec<Row>)> {
        let statement = match self.ledger.tax_statement_of(month) {
            Ok(statement) if statement.regime == Regime::Profit => Some(statement),
            Err(error @ (Error::Database(_) | Error::Io(_))) => return Err(error),
            _ => None,
        };
        let Some(statement) = statement else {
            *self
                .left
                .entry("calcule de impozit (a trecut numai nota lor contabilă)")
                .or_default() += 1;
            return Ok((None, Vec::new()));
        };
        let (number, year) = (
            i64::from(chrono::Datelike::month(&month.first_day())),
            i64::from(month.year()),
        );
        let mut rows = Vec::new();
        for line in &statement.rows {
            if line.account.is_empty() {
                *self
                    .left
                    .entry("rânduri scrise de mână în calculul impozitului")
                    .or_default() += 1;
                continue;
            }
            let cells = vec![
                ("LUNA", Cell::Number(number, 0)),
                ("an", Cell::Number(year, 0)),
                ("CONT", Cell::text(line.account.clone())),
                ("DENUMIRE", Cell::text(line.name.clone())),
                ("SUMA", Cell::money(line.turnover)),
                ("NEDED", Cell::money(line.excluded)),
                ("IMPOZITAT", Cell::money(line.turnover - line.excluded)),
                ("INDICE", Cell::text("A")),
            ];
            // SAGA keeps the sums of the moment when the tax was booked. Of them only the tax
            // itself says whether it was booked anew.
            let (cells, first) = if line.tax {
                (cells, Vec::new())
            } else {
                (Vec::new(), cells)
            };
            rows.push(Row {
                first,
                ..Row::new("INCH_CV", cells)
            });
        }
        let input = &statement.input;
        let more = [
            input.losses,
            input.reserve,
            input.tax_deduction,
            input.bonus,
        ];
        if more.iter().any(|m| !m.is_zero()) || !statement.sponsorship.is_zero() {
            *self
                .left
                .entry("pierderi, rezerve, sponsorizări și bonificații din calculul impozitului")
                .or_default() += 1;
        }
        Ok((Some(Cell::Day(statement.from)), rows))
    }

    /// The components of each product stand with its article.
    pub(super) fn recipes(&self, units: &mut [Unit]) -> Result<()> {
        let mut read = self.ledger.conn.prepare(
            "SELECT r.item, r.component, r.quantity, p.warehouse FROM recipe r
             LEFT JOIN recipe_place p ON p.item = r.item AND p.component = r.component
             ORDER BY r.item, r.component",
        )?;
        let mut rows = read.query([])?;
        while let Some(r) = rows.next()? {
            let (item, component): (i64, i64) = (r.get(0)?, r.get(1)?);
            let (code, name, kind) = self.items.get(&component).cloned().unwrap_or_default();
            let (place, place_name) = self.place(r.get(3)?);
            let own = Own::of("item", item);
            if let Some(unit) = units.iter_mut().find(|u| u.own == own) {
                unit.rows.push(Row::new(
                    "ART_ANTE",
                    vec![
                        ("COD_ART", Cell::text(self.item_code(item))),
                        ("OPERATIE", Cell::text(code)),
                        ("CANTITATE", Cell::number(r.get(2)?, 3)),
                        ("DENUMIRE", Cell::text(name)),
                        (
                            "DEN_TIP",
                            Cell::text(self.types.get(&kind).cloned().unwrap_or_default()),
                        ),
                        ("GESTIUNE", place),
                        ("DEN_GEST", place_name),
                        ("UM", Cell::text(self.unit(component))),
                    ],
                ));
            }
        }
        Ok(())
    }

    /// What an archive leaves behind beside [`Maker::left`]. In a linked company these came
    /// from SAGA itself.
    pub fn lists_left(&self) -> Result<Left> {
        let mut left = Left::new();
        for (what, sql) in [
            ("salariați", "SELECT count(*) FROM employee"),
            (
                "cecuri și bilete la ordin (au trecut numai notele lor contabile)",
                "SELECT count(*) FROM instrument",
            ),
            ("mașini", "SELECT count(*) FROM vehicle"),
            ("foi de parcurs", "SELECT count(*) FROM trip"),
            ("mementouri", "SELECT count(*) FROM reminder"),
            ("acționari", "SELECT count(*) FROM shareholder"),
            ("filiale", "SELECT count(*) FROM branch"),
            (
                "coduri și prețuri pe clienți",
                "SELECT (SELECT count(*) FROM item_code) + (SELECT count(*) FROM item_price)",
            ),
            ("adrese de livrare", "SELECT count(*) FROM delivery_place"),
            (
                "agenți (au trecut numai pe terți și pe documente)",
                "SELECT count(*) FROM agent",
            ),
            (
                "grupe (au trecut numai codurile lor)",
                "SELECT count(*) FROM grp",
            ),
            ("loturi", "SELECT count(*) FROM lot"),
            (
                "deconturi 300 salvate (se fac din nou în SAGA C)",
                "SELECT count(*) FROM d300_saved",
            ),
        ] {
            let count: i64 = self.ledger.conn.query_row(sql, [], |r| r.get(0))?;
            let count = usize::try_from(count).unwrap_or(0);
            if count > 0 {
                left.insert(what, count);
            }
        }
        Ok(left)
    }
}
