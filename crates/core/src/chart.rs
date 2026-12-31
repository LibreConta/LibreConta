//! The chart of accounts of each "Tip contabilitate" and its refresh after the type changes.
//! Companies follow OMFP 1802/2014, non-profit legal persons OMFP 3103/2017 (annex 1, chapter
//! 8, point 344). The charts of non-bank financial institutions (BNR) and of insurance
//! brokers (ASF) are not here, so those types keep the chart of companies. OMFP 170/2015
//! (single-entry bookkeeping) has no chart of accounts.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{ErrorCode, OptionalExtension, params};
use serde::Serialize;

use crate::account::Symbol;
use crate::ledger::{Actor, Ledger, STATUTORY_CHART, log, put_setting};
use crate::{Error, Result};

const NONPROFIT_CHART: &str = include_str!("../data/chart-omfp-3103.tsv");

/// Accounts that the program books to on its own and that not every chart has.
const PROGRAM_ACCOUNTS: [&str; 6] = ["4428.M", "4428.TI", "4428.TP", "457", "461.SGR", "999"];

#[derive(Debug, Clone, Default, Serialize)]
pub struct ChartChange {
    /// Standard accounts under a name of one's own that got their type back.
    pub retyped: Vec<ChartAccount>,
    pub added: Vec<ChartAccount>,
    pub renamed: Vec<ChartRename>,
    pub removed: Vec<ChartAccount>,
    /// Accounts that the new chart lacks and that stay, with the reason.
    pub kept: Vec<ChartKept>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChartAccount {
    pub symbol: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChartRename {
    pub symbol: String,
    pub old: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChartKept {
    pub symbol: String,
    pub name: String,
    pub reason: &'static str,
}

struct Line {
    symbol: &'static str,
    function: &'static str,
    name: &'static str,
}

fn lines(data: &'static str) -> impl Iterator<Item = Line> {
    data.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let mut fields = l.split('\t');
            Some(Line {
                symbol: fields.next()?,
                function: fields.next()?,
                name: fields.next()?,
            })
        })
}

/// Whether an account stands in a standard chart, under the name that it has there.
pub(crate) fn is_standard(symbol: &str, name: &str) -> bool {
    lines(STATUTORY_CHART)
        .chain(lines(NONPROFIT_CHART))
        .any(|l| l.symbol == symbol && l.name == name)
}

/// The analytic of 121 of a revenue or of the profit tax of a non-profit person. Expenses
/// have no rule in the chart, so they close to the result account of the settings.
fn nonprofit_result(symbol: &str) -> Option<&'static str> {
    match symbol.get(..2)? {
        "73" => Some("1211"),
        "79" => Some("1212"),
        "69" | "70" | "71" | "72" | "74" | "75" | "76" | "78" => Some("1213"),
        _ => None,
    }
}

impl Ledger {
    /// Brings the chart of accounts to the one of the accounting type. An account with
    /// entries, balances or any other use stays; a name that the user typed stays, but a
    /// standard account gets its type back.
    pub fn update_chart(&mut self, actor: &Actor) -> Result<ChartChange> {
        // Everything is done in one transaction, so that a "no" leaves the chart as it was.
        let tx = self.write()?;
        let nonprofit = self.options()?.accounting_type == "nonprofit";
        let target = if nonprofit {
            NONPROFIT_CHART
        } else {
            STATUTORY_CHART
        };
        let mut known: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for line in lines(STATUTORY_CHART).chain(lines(NONPROFIT_CHART)) {
            known.entry(line.symbol).or_default().insert(line.name);
        }
        let mut wanted = BTreeSet::new();
        let mut change = ChartChange::default();
        for line in lines(target) {
            wanted.insert(line.symbol);
            let current: Option<(String, String)> = tx
                .query_row(
                    "SELECT name, function FROM account WHERE symbol = ?1",
                    [line.symbol],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            match current {
                None => {
                    tx.execute(
                        "INSERT INTO account (symbol, function, name) VALUES (?1, ?2, ?3)",
                        [line.symbol, line.function, line.name],
                    )?;
                    change.added.push(ChartAccount {
                        symbol: line.symbol.to_owned(),
                        name: line.name.to_owned(),
                    });
                }
                Some((name, function)) => {
                    // Only a name from a chart is replaced, not one that the user typed.
                    let statutory = known
                        .get(line.symbol)
                        .is_some_and(|names| names.contains(name.as_str()));
                    // Under a name of one's own a standard account still gets its type back,
                    // as in the reference program.
                    if !statutory && function != line.function {
                        tx.execute(
                            "UPDATE account SET function = ?2 WHERE symbol = ?1",
                            [line.symbol, line.function],
                        )?;
                        change.retyped.push(ChartAccount {
                            symbol: line.symbol.to_owned(),
                            name: name.clone(),
                        });
                    }
                    if statutory && (name != line.name || function != line.function) {
                        tx.execute(
                            "UPDATE account SET name = ?2, function = ?3 WHERE symbol = ?1",
                            [line.symbol, line.name, line.function],
                        )?;
                        if name != line.name {
                            change.renamed.push(ChartRename {
                                symbol: line.symbol.to_owned(),
                                old: name,
                                name: line.name.to_owned(),
                            });
                        }
                    }
                }
            }
        }

        // Income, expenses and exchange differences close and book as the chart says.
        let mut auto = self.auto_accounts()?;
        let swap = [
            (&mut auto.exchange_loss, "6651", "665"),
            (&mut auto.exchange_gain, "7651", "765"),
        ];
        for (account, commercial, other) in swap {
            let (from, to) = if nonprofit {
                (commercial, other)
            } else {
                (other, commercial)
            };
            if account.as_str() == from {
                *account = to.to_owned();
            }
        }
        put_setting(&tx, "auto.exchange_loss", &auto.exchange_loss)?;
        put_setting(&tx, "auto.exchange_gain", &auto.exchange_gain)?;
        let result = self.settings()?.result_account;
        if nonprofit {
            if result.as_str() == "121" {
                put_setting(&tx, "result_account", "1211")?;
            }
            for line in lines(target).filter(|l| l.symbol.starts_with(['6', '7'])) {
                if let Some(closing) = nonprofit_result(line.symbol) {
                    tx.execute(
                        "UPDATE account SET closing_account = ?2
                         WHERE symbol = ?1 AND closing_account IS NULL",
                        [line.symbol, closing],
                    )?;
                }
            }
        } else {
            if !wanted.contains(result.as_str()) && result.synthetic().starts_with("121") {
                put_setting(&tx, "result_account", "121")?;
            }
            tx.execute(
                "UPDATE account SET closing_account = NULL
                 WHERE closing_account IN ('1211', '1212', '1213')",
                [],
            )?;
        }

        // What settings name is in use, though no foreign key says so.
        let mut named: BTreeSet<String> = PROGRAM_ACCOUNTS.map(str::to_owned).into();
        {
            let mut statement = tx.prepare(
                "SELECT value FROM setting WHERE key GLOB 'auto.*' OR key GLOB 'treasury*'
                     OR key IN ('result_account', 'payroll.accounts')",
            )?;
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                let value: String = row.get(0)?;
                named.extend(value.split_whitespace().map(str::to_owned));
            }
        }
        let extra: Vec<(String, String)> = {
            let mut statement = tx.prepare(
                "SELECT symbol, name FROM account ORDER BY length(symbol) DESC, symbol DESC",
            )?;
            let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (symbol, name) in extra {
            // An account of the user's own, or one renamed by the user, is not touched.
            if wanted.contains(symbol.as_str())
                || !known
                    .get(symbol.as_str())
                    .is_some_and(|names| names.contains(name.as_str()))
            {
                continue;
            }
            let keep = |reason| ChartKept {
                symbol: symbol.clone(),
                name: name.clone(),
                reason,
            };
            if named.contains(&symbol) {
                change.kept.push(keep("îl folosește programul"));
                continue;
            }
            let children: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM account WHERE symbol GLOB ?1 || '.*'
                     OR length(?1) = 3 AND symbol GLOB ?1 || '[0-9]'
                     OR closing_account = ?1)
                     OR EXISTS (SELECT 1 FROM efactura_item_link WHERE account = ?1)
                     OR EXISTS (SELECT 1 FROM saft_account_code WHERE account = ?1)",
                [&symbol],
                |r| r.get(0),
            )?;
            if children {
                change.kept.push(keep("are analitice sau legături"));
                continue;
            }
            // Every other use is a foreign key, which refuses the deletion.
            match tx.execute("DELETE FROM account WHERE symbol = ?1", params![symbol]) {
                Ok(_) => change.removed.push(ChartAccount {
                    symbol: symbol.clone(),
                    name: name.clone(),
                }),
                Err(rusqlite::Error::SqliteFailure(error, _))
                    if error.code == ErrorCode::ConstraintViolation =>
                {
                    change.kept.push(keep("are operațiuni sau solduri"));
                }
                Err(error) => return Err(Error::from(error)),
            }
        }
        change.removed.reverse();
        change.kept.reverse();

        if change.added.is_empty()
            && change.renamed.is_empty()
            && change.removed.is_empty()
            && change.retyped.is_empty()
        {
            return Ok(change);
        }
        actor.confirm(format!(
            "Planul de conturi se actualizează: {} conturi noi, {} redenumite, {} șterse, \
             {} cu tipul refăcut, {} păstrate deși lipsesc din planul nou. Conturile cu \
             operațiuni nu se șterg. Continuați?",
            change.added.len(),
            change.renamed.len(),
            change.removed.len(),
            change.retyped.len(),
            change.kept.len()
        ))?;
        log(
            &tx,
            actor,
            "actualizare plan de conturi",
            &format!(
                "+{} ~{} -{}",
                change.added.len(),
                change.renamed.len(),
                change.removed.len()
            ),
        )?;
        tx.commit()?;
        Ok(change)
    }

    /// The account of an exchange loss or gain, from "Conturi automate".
    pub(crate) fn exchange_account(&self, loss: bool) -> Result<Symbol> {
        let accounts = self.auto_accounts()?;
        let symbol = if loss {
            accounts.exchange_loss
        } else {
            accounts.exchange_gain
        };
        symbol.parse()
    }
}
