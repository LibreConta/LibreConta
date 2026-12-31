use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::account::{Function, Sides, Symbol};
use crate::catalog::GroupCategory;
use crate::journal_origin::JournalLine;
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::period::{Month, year_start};
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Grade 1 and grade 2 synthetic accounts, as they are used.
    #[default]
    Synthetic,
    /// Grade 2 accounts summed into their grade 1 account.
    Grade1,
    Analytic,
}

impl Level {
    /// The synthetic account in whose row an account is summed.
    fn group(self, symbol: &Symbol) -> &str {
        match self {
            Level::Grade1 => symbol.grade1(),
            _ => symbol.synthetic(),
        }
    }
}

/// What a balance counts, by the activity of the entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Activities {
    #[default]
    All,
    /// Only what belongs to one of them (`Toate activitățile` set to one).
    One(i64),
    /// All, and under each account what belongs to each (`Defalcată pe activități`).
    Split,
}

#[derive(Debug, Clone, Default)]
pub struct TrialBalanceOptions {
    pub level: Level,
    /// Account prefixes whose analytics are listed. For an analytic balance, an
    /// empty list means all of them.
    pub with_analytics: Vec<String>,
    /// Account prefixes whose analytics are left out of an analytic balance.
    pub without_analytics: Vec<String>,
    pub off_balance: bool,
    /// The sums in this currency instead of those in lei.
    pub currency: Option<String>,
    pub activities: Activities,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Columns {
    /// Balance on 1 January.
    pub initial: Sides,
    /// Balance on the day before the period.
    pub opening: Sides,
    /// Total sums before the period, including the initial balance.
    pub prior: Sides,
    /// Turnover in the period.
    pub current: Sides,
    /// Turnover from 1 January to the end of the period.
    pub year: Sides,
    pub total: Sides,
    #[serde(rename = "final")]
    pub closing: Sides,
}

impl std::ops::AddAssign<&Columns> for Columns {
    fn add_assign(&mut self, other: &Columns) {
        self.initial += other.initial;
        self.opening += other.opening;
        self.prior += other.prior;
        self.current += other.current;
        self.year += other.year;
        self.total += other.total;
        self.closing += other.closing;
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TrialBalanceRow {
    pub account: String,
    pub name: String,
    pub function: Function,
    /// A breakdown of the synthetic row above it, left out of the totals.
    pub detail: bool,
    /// The code of the activity, on a row that is only its part of the account above.
    pub activity: String,
    #[serde(flatten)]
    pub columns: Columns,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrialBalance {
    pub rows: Vec<TrialBalanceRow>,
    pub totals: Columns,
    pub balanced: bool,
    /// Entries that pair a balance sheet account with an off-balance account.
    pub mixed_entries: i64,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Sums {
    pub(crate) initial: Sides,
    pub(crate) prior: Sides,
    pub(crate) current: Sides,
}

impl Sums {
    pub(crate) fn add(&mut self, other: Sums) {
        self.initial += other.initial;
        self.prior += other.prior;
        self.current += other.current;
    }

    /// Adds an amount of the period itself, or of the part of the year before it.
    pub(crate) fn count(&mut self, inside: bool, amount: Sides) {
        if inside {
            self.current += amount;
        } else {
            self.prior += amount;
        }
    }

    fn columns(self, function: Function) -> Columns {
        let total = self.prior + self.current;
        Columns {
            initial: function.split(self.initial.net()),
            opening: function.split(self.prior.net()),
            prior: self.prior,
            current: self.current,
            year: Sides::new(
                total.debit - self.initial.debit,
                total.credit - self.initial.credit,
            ),
            total,
            closing: function.split(total.net()),
        }
    }

    pub(crate) fn is_empty(self) -> bool {
        self.initial.is_zero() && self.prior.is_zero() && self.current.is_zero()
    }
}

#[derive(Debug, Clone, Default)]
pub struct SheetOptions {
    pub counterpart: Option<Symbol>,
    pub kind: Option<String>,
    pub per_document: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SheetLine {
    /// The entry of the line; with lines summed by document, the first of them.
    pub id: i64,
    pub date: NaiveDate,
    pub document: String,
    pub explanation: String,
    pub kind: String,
    pub account: Symbol,
    pub counterpart: Symbol,
    #[serde(flatten)]
    pub amount: Sides,
    pub balance: Sides,
    /// Posted straight on a synthetic account that has analytics.
    pub on_synthetic: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccountSheet {
    pub account: Symbol,
    pub name: String,
    pub opening: Sides,
    /// Total sums before the interval, from 1 January.
    pub prior: Sides,
    pub lines: Vec<SheetLine>,
    pub turnover: Sides,
    pub total: Sides,
    pub closing: Sides,
}

#[derive(Debug, Clone, Serialize)]
pub struct GeneralLedgerAccount {
    pub account: String,
    pub name: String,
    pub opening: Sides,
    pub months: Vec<GeneralLedgerMonth>,
    pub closing: Sides,
}

#[derive(Debug, Clone, Serialize)]
pub struct GeneralLedgerMonth {
    pub month: Month,
    pub debit: BTreeMap<String, Money>,
    pub credit: BTreeMap<String, Money>,
    pub turnover: Sides,
    pub balance: Sides,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InventoryRow {
    pub account: String,
    pub name: String,
    /// The balance on the side of the account, negative when it is contrary.
    pub book: Money,
    pub counted: Money,
    pub difference: Money,
    pub reason: String,
}

/// A synthetic account's sums and the analytics listed under it.
type Group<'a> = (Sums, Vec<(&'a Symbol, Sums)>);

/// What belongs to an activity, by the account row that it is a part of.
type Parts<'a> = BTreeMap<(&'a str, i64), Sums>;

struct Names(HashMap<String, (String, Function)>);

impl Names {
    fn function(&self, symbol: &str) -> Function {
        self.0.get(symbol).map_or(Function::Both, |(_, f)| *f)
    }

    fn name(&self, symbol: &str) -> String {
        self.0
            .get(symbol)
            .map(|(n, _)| n.clone())
            .unwrap_or_default()
    }
}

impl Ledger {
    fn names(&self) -> Result<Names> {
        let accounts = self.accounts()?;
        Ok(Names(
            accounts
                .into_iter()
                .map(|a| (a.symbol.into(), (a.name, a.function)))
                .collect(),
        ))
    }

    /// Debit and credit sums per account in the interval, without opening balances.
    fn turnover(&self, from: NaiveDate, to: Option<NaiveDate>) -> Result<HashMap<Symbol, Sides>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT account, sum(debit), sum(credit) FROM (
                 SELECT debit AS account, amount AS debit, 0 AS credit FROM entry
                 WHERE date >= ?1 AND date <= ?2
                 UNION ALL
                 SELECT credit, 0, amount FROM entry WHERE date >= ?1 AND date <= ?2
             ) GROUP BY account",
        )?;
        let Some(to) = to.filter(|to| *to >= from) else {
            return Ok(HashMap::new());
        };
        let rows = statement.query_map([from, to], |r| {
            Ok((r.get(0)?, Sides::new(r.get(1)?, r.get(2)?)))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn sums(&self, from: NaiveDate, to: NaiveDate) -> Result<BTreeMap<Symbol, Sums>> {
        let mut sums = self.sums_of_moved(from, to)?;
        sums.retain(|_, s| !s.is_empty());
        Ok(sums)
    }

    /// The sums also of the accounts whose entries cancel each other.
    pub(crate) fn sums_of_moved(
        &self,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<BTreeMap<Symbol, Sums>> {
        let start = self.require_start()?;
        if to < from || year_start(from) != year_start(to) || to < start.first_day() {
            return Err(Error::InvalidPeriod);
        }
        let mut sums: BTreeMap<Symbol, Sums> = BTreeMap::new();
        let january = year_start(to);
        let starting_year = january == start.year_start();
        for line in self.opening()? {
            if line.initial.is_zero() && line.prior.is_zero() {
                continue;
            }
            let sum = sums.entry(line.account).or_default();
            if starting_year {
                sum.initial = line.initial;
                sum.prior = line.prior;
            } else {
                sum.initial = line.prior;
            }
        }
        if !starting_year {
            for (symbol, sides) in self.turnover(start.first_day(), january.pred_opt())? {
                sums.entry(symbol).or_default().initial += sides;
            }
            for (symbol, sum) in &mut sums {
                sum.initial = self.account(symbol)?.function.split(sum.initial.net());
                sum.prior = sum.initial;
            }
            // An account of the years before is there only with a balance.
            sums.retain(|_, sum| !sum.initial.is_zero());
        }
        for (symbol, sides) in self.turnover(january, from.pred_opt())? {
            sums.entry(symbol).or_default().prior += sides;
        }
        for (symbol, sides) in self.turnover(from, Some(to))? {
            sums.entry(symbol).or_default().current += sides;
        }
        Ok(sums)
    }

    /// Net balance (debit minus credit) of each account used directly in entries.
    pub(crate) fn leaf_balances(
        &self,
        date: NaiveDate,
        pick: impl Fn(&Symbol) -> bool,
    ) -> Result<Vec<(Symbol, Money)>> {
        let sums = self.sums(Month::of(date).first_day(), date)?;
        Ok(sums
            .into_iter()
            .filter(|(symbol, _)| pick(symbol))
            .map(|(symbol, s)| (symbol, (s.prior + s.current).net()))
            .filter(|(_, net)| !net.is_zero())
            .collect())
    }

    pub fn trial_balance(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        options: &TrialBalanceOptions,
    ) -> Result<TrialBalance> {
        let names = self.names()?;
        let currency = options.currency.as_deref();
        // The reference program lists an account that was used, also when its sums are zero.
        let mut sums = match currency {
            Some(currency) => self.currency_sums(currency, from, to)?,
            None => self.sums_of_moved(from, to)?,
        };
        let mut parts = match options.activities {
            Activities::All => BTreeMap::new(),
            _ => self.activity_sums(from, to, currency)?,
        };
        if let Activities::One(id) = options.activities {
            sums = std::mem::take(&mut parts)
                .into_iter()
                .filter(|((_, activity), _)| *activity == id)
                .map(|((symbol, _), sum)| (symbol, sum))
                .collect();
        }
        sums.retain(|symbol, _| options.off_balance || !symbol.is_off_balance());
        let activities: BTreeMap<i64, (String, String)> = self
            .groups(GroupCategory::Activities)?
            .into_iter()
            .map(|g| (g.id, (g.code, g.name)))
            .collect();
        let starts = |list: &[String], s: &Symbol| {
            list.iter()
                .any(|p| !p.is_empty() && s.as_str().starts_with(p.as_str()))
        };

        let analytic = options.level == Level::Analytic;
        let listed = |s: &Symbol| {
            s.is_analytic()
                && (starts(&options.with_analytics, s)
                    || analytic && options.with_analytics.is_empty())
                && !(analytic && starts(&options.without_analytics, s))
        };
        let mut groups: BTreeMap<&str, Group<'_>> = BTreeMap::new();
        for (symbol, sum) in &sums {
            let (total, details) = groups.entry(options.level.group(symbol)).or_default();
            total.add(*sum);
            if listed(symbol) {
                details.push((symbol, *sum));
            }
        }
        let mut shares: Parts<'_> = BTreeMap::new();
        for ((symbol, activity), sum) in &parts {
            let row = if listed(symbol) {
                symbol.as_str()
            } else {
                options.level.group(symbol)
            };
            shares.entry((row, *activity)).or_default().add(*sum);
        }

        let mut rows = Vec::new();
        let mut totals = Columns::default();
        let mut push = |account: &str, sum: Sums, detail: bool| {
            let function = names.function(account);
            let columns = sum.columns(function);
            if !detail {
                totals += &columns;
            }
            rows.push(TrialBalanceRow {
                account: account.to_owned(),
                name: names.name(account),
                function,
                detail,
                activity: String::new(),
                columns,
            });
            for ((_, id), share) in shares.range((account, i64::MIN)..=(account, i64::MAX)) {
                let (code, name) = activities.get(id).cloned().unwrap_or_default();
                rows.push(TrialBalanceRow {
                    account: account.to_owned(),
                    name,
                    function,
                    detail: true,
                    activity: code,
                    columns: share.columns(function),
                });
            }
        };
        for (key, (sum, details)) in groups {
            push(key, sum, false);
            for (symbol, sum) in details {
                push(symbol.as_str(), sum, true);
            }
        }
        // As the reference program, an analytic whose sums came to nothing is not listed, its account is.
        rows.retain(|r| {
            let c = &r.columns;
            let sums = [c.initial, c.prior, c.current, c.total, c.closing];
            !r.detail || !sums.into_iter().all(Sides::is_zero)
        });

        let mixed_entries = self.conn.query_row(
            "SELECT count(*) FROM entry WHERE date BETWEEN ?1 AND ?2
             AND (substr(debit, 1, 1) IN ('8', '9')) <> (substr(credit, 1, 1) IN ('8', '9'))",
            [year_start(to), to],
            |r| r.get(0),
        )?;
        let balanced = [
            totals.initial,
            totals.prior,
            totals.current,
            totals.total,
            totals.closing,
        ]
        .into_iter()
        .all(Sides::is_balanced);
        Ok(TrialBalance {
            rows,
            totals,
            balanced,
            mixed_entries,
        })
    }

    /// The account with its analytics, movement by movement.
    pub fn account_sheet(
        &self,
        account: &Symbol,
        from: NaiveDate,
        to: NaiveDate,
        options: &SheetOptions,
    ) -> Result<AccountSheet> {
        let info = self.account(account)?;
        let covers = |s: &Symbol| {
            s.belongs_to(account.as_str())
                || (account.as_str().len() == 3 && s.grade1() == account.as_str())
        };
        let mut before = Sums::default();
        // Direct lines stand out only once an analytic has sums of its own, as in the reference program.
        let mut has_analytics = false;
        for (symbol, sum) in self.sums(from, to)? {
            if covers(&symbol) {
                before.add(sum);
                has_analytics |= symbol != *account && !sum.is_empty();
            }
        }
        let mut lines: Vec<SheetLine> = Vec::new();
        let mut turnover = Sides::default();
        let mut net = before.prior.net();
        for entry in self.entries(from, to)? {
            let sides = [
                (&entry.debit, &entry.credit, Sides::debit(entry.amount)),
                (&entry.credit, &entry.debit, Sides::credit(entry.amount)),
            ];
            for (own, counterpart, amount) in sides {
                let wanted = covers(own)
                    && options
                        .counterpart
                        .as_ref()
                        .is_none_or(|c| counterpart.belongs_to(c.as_str()))
                    && options.kind.as_ref().is_none_or(|k| *k == entry.kind);
                if !wanted {
                    continue;
                }
                turnover += amount;
                net += amount.net();
                let balance = info.function.split(net);
                let on_synthetic = has_analytics && own == account;
                match lines.last_mut() {
                    Some(last)
                        if options.per_document
                            && last.date == entry.date
                            && last.document == entry.document
                            && last.counterpart == *counterpart =>
                    {
                        last.amount += amount;
                        last.balance = balance;
                        last.on_synthetic |= on_synthetic;
                    }
                    _ => lines.push(SheetLine {
                        id: entry.id,
                        date: entry.date,
                        document: entry.document.clone(),
                        explanation: entry.explanation.clone(),
                        kind: entry.kind.clone(),
                        account: own.clone(),
                        counterpart: counterpart.clone(),
                        amount,
                        balance,
                        on_synthetic,
                    }),
                }
            }
        }
        Ok(AccountSheet {
            account: account.clone(),
            name: info.name,
            opening: info.function.split(before.prior.net()),
            prior: before.prior,
            lines,
            turnover,
            total: before.prior + turnover,
            closing: info.function.split(net),
        })
    }

    /// Every entry in the interval, in date order.
    pub fn journal_register(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        kind: Option<&str>,
        off_balance: bool,
    ) -> Result<Vec<JournalLine>> {
        let mut entries = self.entries(from, to)?;
        entries.retain(|e| {
            kind.is_none_or(|k| e.kind == k)
                && (off_balance || !(e.debit.is_off_balance() || e.credit.is_off_balance()))
        });
        let marks = self.origins(from, to)?;
        Ok(entries
            .into_iter()
            .map(|entry| JournalLine {
                auto: marks.of(entry.id),
                entry,
            })
            .collect())
    }

    /// The general ledger: monthly turnover of each account by counterpart.
    pub fn general_ledger(
        &self,
        only: Option<&Symbol>,
        from: NaiveDate,
        to: NaiveDate,
        synthetic: bool,
    ) -> Result<Vec<GeneralLedgerAccount>> {
        let names = self.names()?;
        let key = |s: &Symbol| {
            if synthetic {
                s.synthetic().to_owned()
            } else {
                s.as_str().to_owned()
            }
        };
        let wanted = |s: &Symbol| only.is_none_or(|o| s.belongs_to(o.as_str()));

        let mut opening: BTreeMap<String, Money> = BTreeMap::new();
        for (symbol, sum) in self.sums(from, to)? {
            if wanted(&symbol) {
                *opening.entry(key(&symbol)).or_default() += sum.prior.net();
            }
        }
        type Counterparts = (BTreeMap<String, Money>, BTreeMap<String, Money>);
        let mut months: BTreeMap<(String, Month), Counterparts> = BTreeMap::new();
        for entry in self.entries(from, to)? {
            let month = Month::of(entry.date);
            let (debit, credit) = (key(&entry.debit), key(&entry.credit));
            if wanted(&entry.debit) {
                let sums = &mut months.entry((debit.clone(), month)).or_default().0;
                *sums.entry(credit.clone()).or_default() += entry.amount;
            }
            if wanted(&entry.credit) {
                let sums = &mut months.entry((credit, month)).or_default().1;
                *sums.entry(debit).or_default() += entry.amount;
            }
        }
        let mut accounts = Vec::new();
        for (account, opening) in opening {
            let function = names.function(&account);
            let mut net = opening;
            let mut lines = Vec::new();
            let mut month = Month::of(from);
            while month.first_day() <= to {
                if let Some((debit, credit)) = months.remove(&(account.clone(), month)) {
                    let turnover = Sides::new(
                        debit.values().copied().sum(),
                        credit.values().copied().sum(),
                    );
                    net += turnover.net();
                    lines.push(GeneralLedgerMonth {
                        month,
                        debit,
                        credit,
                        turnover,
                        balance: function.split(net),
                    });
                }
                month = month.next();
            }
            accounts.push(GeneralLedgerAccount {
                name: names.name(&account),
                account,
                opening: function.split(opening),
                months: lines,
                closing: function.split(net),
            });
        }
        Ok(accounts)
    }

    /// The inventory register of a year: the balance sheet accounts used in it, with their
    /// value in the books next to the counted one.
    pub fn inventory_register(&self, year: i32) -> Result<Vec<InventoryRow>> {
        let (from, to) = (Month::new(year, 1)?, Month::new(year, 12)?);
        let options = TrialBalanceOptions::default();
        let balance = self.trial_balance(from.first_day(), to.last_day(), &options)?;
        let mut statement = self
            .conn
            .prepare("SELECT account, counted, reason FROM inventory_count WHERE year = ?1")?;
        let counts: HashMap<String, (Money, String)> = statement
            .query_map([year], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(balance
            .rows
            .into_iter()
            .filter(|row| !row.account.starts_with(['6', '7']))
            .map(|row| {
                let book = row.columns.closing.debit + row.columns.closing.credit;
                let (counted, reason) = counts
                    .get(&row.account)
                    .cloned()
                    .unwrap_or((book, String::new()));
                InventoryRow {
                    account: row.account,
                    name: row.name,
                    book,
                    counted,
                    difference: counted - book,
                    reason,
                }
            })
            .collect())
    }

    /// Keeps the counted value of an account. The value of the books needs no record.
    pub fn save_inventory_count(
        &mut self,
        actor: &Actor,
        year: i32,
        account: &Symbol,
        counted: Money,
        reason: &str,
    ) -> Result<()> {
        let rows = self.inventory_register(year)?;
        let row = rows
            .iter()
            .find(|r| r.account == account.as_str())
            .ok_or_else(|| Error::UnknownAccount(account.to_string()))?;
        let reason = reason.trim();
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM inventory_count WHERE year = ?1 AND account = ?2",
            params![year, account],
        )?;
        if counted != row.book || !reason.is_empty() {
            tx.execute(
                "INSERT INTO inventory_count VALUES (?1, ?2, ?3, ?4)",
                params![year, account, counted, reason],
            )?;
        }
        log(
            &tx,
            actor,
            "registrul inventar",
            &format!("{year} {account} {counted}"),
        )?;
        tx.commit()?;
        Ok(())
    }
}
