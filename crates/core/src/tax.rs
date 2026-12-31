//! Impozit pe profit and impozit pe veniturile microîntreprinderilor as a step of the
//! quarter closing. Rates and limits are in `data/tax-rates.tsv`.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::closing::Step;
use crate::currency::Rate;
use crate::decimal::divide;
use crate::ledger::{Actor, Entry, Ledger, NewEntry, log, put_setting};
use crate::money::Money;
use crate::options::AutoAccounts;
use crate::period::Month;
use crate::{Error, Result};

const RATES: &str = include_str!("../data/tax-rates.tsv");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Regime {
    #[default]
    Profit,
    Micro,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaxSettings {
    pub regime: Regime,
    /// The percentage of the micro tax where the law gives more than one.
    pub micro_rate: u32,
    /// The first day of the calculation when it is not 1 January.
    pub since: Option<NaiveDate>,
}

/// What the accountant types for a quarter.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaxInput {
    /// The non-deductible expense or non-taxable income of an account.
    pub excluded: BTreeMap<String, Money>,
    /// Losses of earlier years that are still to recover.
    pub losses: Money,
    pub reserve: Money,
    /// `Sumă deductibilă` of the micro base.
    pub base_deduction: Money,
    /// `Sumă dedusă din impozit`.
    pub tax_deduction: Money,
    /// Replaces the computed sponsorship.
    pub sponsorship: Option<Money>,
    pub bonus: Money,
    /// Items treated as income or expense that are not on classes 6 and 7.
    pub manual: Vec<ManualRow>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManualRow {
    pub name: String,
    pub income: bool,
    pub amount: Money,
}

/// What the month-closing screen shows of the year so far.
#[derive(Debug, Clone, Serialize)]
pub struct Turnover {
    /// The credit turnover of accounts 70, from 1 January.
    pub lei: Money,
    /// In euro at the rate of `rate_date`; empty without a stored rate.
    pub euro: Option<Money>,
    /// 31 December of the year before.
    pub rate_date: NaiveDate,
    /// The bases of the sales journal from 1 January.
    pub vat: Money,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaxRow {
    pub account: String,
    pub name: String,
    pub income: bool,
    pub turnover: Money,
    /// Non-deductible expense or non-taxable income.
    pub excluded: Money,
    /// The booked tax itself, which is no part of the calculation.
    pub tax: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct TaxStatement {
    pub regime: Regime,
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub rows: Vec<TaxRow>,
    /// What the micro tax counts beside the income: discounts received and, in the last
    /// quarter, the net exchange gain (art. 53 (2)).
    pub additions: Vec<TaxRow>,
    pub income: Money,
    /// With the booked profit tax, as the table shows it.
    pub expenses: Money,
    pub taxable_income: Money,
    pub deductible_expenses: Money,
    /// What was spent for protocol, how much of it can be deducted and what cannot.
    pub protocol: Money,
    pub protocol_limit: Money,
    pub protocol_over: Money,
    /// The donations of the period, and the most that the tax can be lowered with.
    pub donations: Money,
    pub sponsorship_limit: Money,
    pub gross_profit: Money,
    pub losses_used: Money,
    /// The taxable profit, or the taxable income of a micro company.
    pub base: Money,
    pub rate: u32,
    pub tax: Money,
    /// The tax of the screen and of the register: negative for a loss, as the reference program shows it.
    /// Nothing is owed or booked from it.
    pub tax_shown: Money,
    pub sponsorship: Money,
    /// Already booked on 691 or 698 in the period.
    pub booked: Money,
    /// What validation books, in whole lei.
    pub due: Money,
    pub validated: bool,
    pub input: TaxInput,
}

impl TaxStatement {
    /// The taxable profit, or the loss as it is: the tax that is taken back follows from it.
    pub(crate) fn profit_shown(&self) -> Money {
        if self.gross_profit.is_negative() {
            self.gross_profit
        } else {
            self.base
        }
    }
}

/// The value of a rate in a year.
pub(crate) fn rate(name: &str, year: i32) -> Result<&'static str> {
    RATES
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let (key, since, value) = (fields.next()?, fields.next()?, fields.next()?);
            (key == name && since.parse::<i32>().ok()? <= year).then_some(value)
        })
        .next_back()
        .ok_or(Error::Refused(
            "Programul nu are cotele de impozit pentru anul acesta",
        ))
}

/// The euro rate of the last banking day of a year, for the years that are known.
fn euro_at_year_end(year: i32) -> Option<Rate> {
    let start = format!("euro_year_end\t{year}\t");
    let value = RATES.lines().find_map(|line| line.strip_prefix(&start))?;
    value.parse().ok()
}

/// A percentage of an amount, with up to two decimals in the percentage.
fn percent_of(amount: Money, percent: &str) -> Result<Money> {
    let units: Money = percent.parse()?;
    let value = divide(i128::from(amount.bani()) * i128::from(units.bani()), 10_000);
    i64::try_from(value)
        .map(Money::from_bani)
        .map_err(|_| Error::TooLarge)
}

pub(crate) fn whole(amount: Money) -> Money {
    let lei = divide(i128::from(amount.bani()), 100) * 100;
    Money::from_bani(i64::try_from(lei).unwrap_or(0))
}

fn listed(list: &str, account: &str) -> bool {
    list.split(' ').any(|p| account.starts_with(p))
}

/// The setting with the losses that a year leaves to the next ones.
fn losses_after(year: i32) -> String {
    format!("tax.losses.{year}")
}

impl Ledger {
    pub fn tax_settings(&self) -> Result<TaxSettings> {
        Ok(TaxSettings {
            regime: match self.setting("tax.regime")?.as_deref() {
                Some("micro") => Regime::Micro,
                _ => Regime::Profit,
            },
            micro_rate: self
                .setting("tax.micro_rate")?
                .and_then(|r| r.parse().ok())
                .unwrap_or(1),
            since: self.setting("tax.since")?.and_then(|d| d.parse().ok()),
        })
    }

    /// What the company pays in a month. Before the first day of a profit tax that starts
    /// inside the year it paid the micro tax.
    pub(crate) fn regime_of(&self, month: Month) -> Result<Regime> {
        let settings = self.tax_settings()?;
        Ok(match settings.since {
            Some(since)
                if settings.regime == Regime::Profit
                    && month.year() == since.year()
                    && month.first_day() < since =>
            {
                Regime::Micro
            }
            _ => settings.regime,
        })
    }

    pub fn save_tax_settings(&mut self, actor: &Actor, settings: &TaxSettings) -> Result<()> {
        if !matches!(settings.micro_rate, 1 | 3) {
            return Err(Error::OutOfRange("Cota micro"));
        }
        let tx = self.write()?;
        let regime = match settings.regime {
            Regime::Profit => "profit",
            Regime::Micro => "micro",
        };
        put_setting(&tx, "tax.regime", regime)?;
        put_setting(&tx, "tax.micro_rate", &settings.micro_rate.to_string())?;
        let since = settings.since.map(|d| d.to_string()).unwrap_or_default();
        put_setting(&tx, "tax.since", &since)?;
        log(&tx, actor, "setări impozit", regime)?;
        tx.commit()?;
        Ok(())
    }

    /// What was typed for the quarter, and whether it is only a proposal: before anything
    /// is typed, the profit tax takes the losses and the amounts of the last earlier
    /// quarter of the year, because its calculation is cumulative, or else the losses that
    /// the year before left. Art. 31 (1) lets them be used for five years; the program does
    /// not follow the age of each part.
    fn tax_input(&self, month: Month, profit: bool) -> Result<(TaxInput, bool)> {
        let read = |month: Month| -> Result<Option<TaxInput>> {
            let text = self.setting(&format!("tax.input.{month}"))?;
            Ok(text.map(|t| serde_json::from_str(&t).unwrap_or_default()))
        };
        if let Some(typed) = read(month)? {
            return Ok((typed, false));
        }
        let quarter = month.first_day().month0() / 3 + 1;
        for earlier in (1..quarter).rev().filter(|_| profit) {
            if let Some(before) = read(Month::new(month.year(), earlier * 3)?)? {
                let proposal = TaxInput {
                    losses: before.losses,
                    excluded: before.excluded,
                    ..TaxInput::default()
                };
                return Ok((proposal, true));
            }
        }
        let left = self.setting(&losses_after(month.year() - 1))?;
        if let Some(left) = left.filter(|_| profit) {
            let proposal = TaxInput {
                losses: left.parse()?,
                ..TaxInput::default()
            };
            return Ok((proposal, true));
        }
        Ok((TaxInput::default(), false))
    }

    /// Keeps what was typed for the quarter that ends in the current month.
    pub fn save_tax_input(&mut self, actor: &Actor, input: &TaxInput) -> Result<()> {
        let month = self.current_month()?;
        if self.step_id(month, Step::Tax)?.is_some() {
            return Err(Error::AlreadyValidated(month.title()));
        }
        let amounts = [
            input.losses,
            input.reserve,
            input.base_deduction,
            input.tax_deduction,
            input.bonus,
            input.sponsorship.unwrap_or_default(),
        ];
        if amounts.into_iter().any(Money::is_negative) {
            return Err(Error::OutOfRange("Suma"));
        }
        if input.manual.len() > 100 || input.manual.iter().any(|m| m.name.trim().is_empty()) {
            return Err(Error::MissingField("Denumirea rândului adăugat"));
        }
        let text = serde_json::to_string(input).map_err(|_| Error::TooLarge)?;
        let tx = self.write()?;
        put_setting(&tx, &format!("tax.input.{month}"), &text)?;
        log(&tx, actor, "calcul impozit", &month.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// Debit minus credit of the income and expense accounts, without the entries that
    /// close them.
    pub(crate) fn result_turnover(
        &self,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<BTreeMap<String, Money>> {
        let closing = self.settings()?.result_account;
        let mut turnover: BTreeMap<String, Money> = BTreeMap::new();
        for entry in self.entries(from, to)? {
            for (own, other, amount) in [
                (&entry.debit, &entry.credit, entry.amount),
                (&entry.credit, &entry.debit, -entry.amount),
            ] {
                let closes = other.synthetic() == "121" || other == &closing;
                if own.as_str().starts_with(['6', '7']) && !closes {
                    *turnover.entry(own.as_str().to_owned()).or_default() += amount;
                }
            }
        }
        turnover.retain(|_, m| !m.is_zero());
        Ok(turnover)
    }

    /// Half of what purchase lines marked N50 put on expense accounts, and with `full` all
    /// of what the lines marked I put there.
    pub(crate) fn half_deductible(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        full: bool,
    ) -> Result<BTreeMap<String, Money>> {
        let mut statement = self.conn.prepare(
            "SELECT l.account, l.value, l.vat, l.deductibility FROM document_line l
             JOIN document d ON d.id = l.document
             WHERE d.direction = 'in' AND d.owed IS NOT NULL AND d.date BETWEEN ?1 AND ?2
                 AND l.deductibility IN ('N50', 'I') AND l.account LIKE '6%'",
        )?;
        let mut halves: BTreeMap<String, Money> = BTreeMap::new();
        let mut rows = statement.query(params![from, to])?;
        while let Some(row) = rows.next()? {
            let (value, vat): (Money, Money) = (row.get(1)?, row.get(2)?);
            let cost = match row.get::<_, String>(3)?.as_str() {
                "N50" => (value + vat.scaled(1, 2)?).scaled(1, 2)?,
                _ if full => value + vat,
                _ => continue,
            };
            *halves.entry(row.get(0)?).or_default() += cost;
        }
        Ok(halves)
    }

    pub fn closing_turnover(&self) -> Result<Turnover> {
        self.closing_turnover_of(self.current_month()?)
    }

    pub(crate) fn closing_turnover_of(&self, month: Month) -> Result<Turnover> {
        let to = month.last_day();
        let from = month.year_start().max(self.require_start()?.year_start());
        let lei = -self
            .result_turnover(from, to)?
            .into_iter()
            .filter(|(account, _)| account.starts_with("70"))
            .map(|(_, net)| net)
            .sum::<Money>();
        // One rate for the whole year: that of 31 December of the year before.
        let year_end = month.year_start().pred_opt().ok_or(Error::InvalidPeriod)?;
        let rate = match self.rate_of_day("EUR", year_end)? {
            Some(stored) => Some(stored.rate),
            None => euro_at_year_end(year_end.year()),
        };
        let euro = rate.and_then(|rate| crate::currency::in_currency(lei, rate).ok());
        let vat = self
            .vat_journal(crate::document::Direction::Out, from, to)?
            .rows
            .iter()
            .filter(|r| !r.mirrored() && !r.deposit)
            .map(|r| r.amounts.base)
            .sum();
        Ok(Turnover {
            lei,
            euro,
            vat,
            rate_date: year_end,
        })
    }

    /// The regime by which the tax of a quarter is computed. A quarter that is over keeps
    /// the one that its entry shows, also when the company has changed it since.
    pub fn regime_booked(&self, month: Month) -> Result<Regime> {
        if month < self.current_month()? {
            let auto = self.auto_accounts()?;
            for entry in self.step_entries_of(month, Step::Tax)? {
                if entry.debit.belongs_to(&auto.profit_tax) {
                    return Ok(Regime::Profit);
                }
                if entry.debit.belongs_to(&auto.income_tax) {
                    return Ok(Regime::Micro);
                }
            }
            return self.regime_of(month);
        }
        Ok(self.tax_settings()?.regime)
    }

    /// The calculation of the quarter that ends in the current month.
    pub fn tax_statement(&self) -> Result<TaxStatement> {
        self.tax_statement_of(self.current_month()?)
    }

    /// The calculation of a quarter, the current one or one that is over.
    pub fn tax_statement_of(&self, month: Month) -> Result<TaxStatement> {
        if !month.is_quarter_end() {
            return Err(Error::QuarterEndOnly);
        }
        if month < self.require_start()? || month > self.current_month()? {
            return Err(Error::InvalidPeriod);
        }
        let settings = TaxSettings {
            regime: self.regime_booked(month)?,
            ..self.tax_settings()?
        };
        let year = month.year();
        let to = month.last_day();
        let profit = settings.regime == Regime::Profit;
        let (mut input, proposed) = self.tax_input(month, profit)?;
        // Profit is computed from the start of the year, micro income for the quarter.
        let start = if profit {
            settings
                .since
                .filter(|d| d.year() == year)
                .unwrap_or_else(|| month.year_start())
        } else {
            Month::new(year, month.first_day().month() - 2)?.first_day()
        };
        let from = start.max(self.require_start()?.year_start());
        let turnover = self.result_turnover(from, to)?;
        let halves = if self.non_deductible_applied(month)? {
            self.half_deductible(from, to, true)?
        } else {
            BTreeMap::new()
        };
        let cars = self.car_depreciation_over_limit(from, to)?;
        let names: BTreeMap<String, String> = self
            .accounts()?
            .into_iter()
            .map(|a| (a.symbol.to_string(), a.name))
            .collect();

        let mut booked = Money::ZERO;
        let auto = self.auto_accounts()?;
        let tax_account = if profit {
            &auto.profit_tax
        } else {
            &auto.income_tax
        };
        let mut rows = Vec::new();
        for (account, net) in &turnover {
            let symbol: Symbol = account.parse()?;
            if symbol.belongs_to(tax_account) {
                booked += *net;
                // Art. 25 (4) a): the tax itself is an expense that cannot be deducted.
                if profit {
                    rows.push(TaxRow {
                        account: account.clone(),
                        name: names.get(account).cloned().unwrap_or_default(),
                        income: false,
                        turnover: *net,
                        excluded: *net,
                        tax: true,
                    });
                }
                continue;
            }
            let income = account.starts_with('7');
            let amount = if income { -*net } else { *net };
            let excluded = match (profit, income) {
                (true, true) if listed(rate("profit_untaxed", year)?, account) => amount,
                (true, false) if listed(rate("profit_nondeductible", year)?, account) => amount,
                (true, false) => {
                    let half = halves.get(account).copied().unwrap_or_default();
                    half + cars.get(account).copied().unwrap_or_default()
                }
                (false, true) if listed(rate("micro_excluded", year)?, account) => amount,
                _ => Money::ZERO,
            };
            rows.push(TaxRow {
                account: account.clone(),
                name: names.get(account).cloned().unwrap_or_default(),
                income,
                turnover: amount,
                excluded,
                tax: false,
            });
        }
        // As in the reference program, the account of the tax stands in the table also with nothing on it.
        if profit && !rows.iter().any(|r| r.tax) {
            rows.push(TaxRow {
                account: tax_account.clone(),
                name: names.get(tax_account.as_str()).cloned().unwrap_or_default(),
                income: false,
                turnover: Money::ZERO,
                excluded: Money::ZERO,
                tax: true,
            });
            rows.sort_by(|a, b| a.account.cmp(&b.account));
        }
        rows.extend(input.manual.iter().map(|m| TaxRow {
            account: String::new(),
            name: m.name.clone(),
            income: m.income,
            turnover: m.amount,
            excluded: Money::ZERO,
            tax: false,
        }));
        let sum = |rows: &[TaxRow], income: bool, pick: fn(&TaxRow) -> Money| -> Money {
            rows.iter().filter(|r| r.income == income).map(pick).sum()
        };
        let income = sum(&rows, true, |r| r.turnover);
        let expenses = sum(&rows, false, |r| r.turnover);

        // Art. 25 (3) a): 2% of the accounting profit plus the tax and the protocol expenses.
        let protocol: Money = rows
            .iter()
            .filter(|r| AutoAccounts::takes(&auto.protocol, &r.account))
            .map(|r| r.turnover)
            .sum();
        let protocol_limit = if profit {
            let profit = income - expenses + booked;
            percent_of(profit + protocol, rate("protocol_limit", year)?)?.max(Money::ZERO)
        } else {
            Money::ZERO
        };
        let mut over = (protocol - protocol_limit).max(Money::ZERO);
        for row in rows.iter_mut().filter(|r| !r.tax) {
            let protocol = profit && AutoAccounts::takes(&auto.protocol, &row.account);
            if protocol {
                row.excluded = over.min(row.turnover);
                over -= row.excluded;
            }
            // A proposal does not replace what the program computes by itself.
            if let Some(typed) = input.excluded.get(&row.account) {
                if !proposed {
                    row.excluded = *typed;
                } else if !protocol && row.excluded.is_zero() {
                    row.excluded = (*typed).min(row.turnover).max(Money::ZERO);
                }
            }
        }
        if proposed {
            input.excluded.clear();
        }
        let taxable_income = income - sum(&rows, true, |r| r.excluded);
        let deductible_expenses = expenses - sum(&rows, false, |r| r.excluded);

        let mut statement = TaxStatement {
            regime: settings.regime,
            from,
            to,
            income,
            expenses,
            taxable_income,
            deductible_expenses,
            protocol,
            protocol_limit,
            booked,
            validated: self.step_id(month, Step::Tax)?.is_some(),
            ..TaxStatement::default()
        };
        if profit {
            // What the accountant left as non-deductible, which can be more than the limit asks.
            statement.protocol_over = rows
                .iter()
                .filter(|r| !r.tax && AutoAccounts::takes(&auto.protocol, &r.account))
                .map(|r| r.excluded)
                .sum();
            statement.gross_profit = taxable_income - deductible_expenses;
            let after_reserve = (statement.gross_profit - input.reserve).max(Money::ZERO);
            statement.losses_used = input
                .losses
                .min(percent_of(after_reserve, rate("loss_limit", year)?)?);
            statement.base = after_reserve - statement.losses_used;
            let percent = rate("profit_rate", year)?;
            statement.rate = percent.parse().map_err(|_| Error::TooLarge)?;
            statement.tax = percent_of(statement.base, percent)?;
            statement.tax_shown = if statement.gross_profit.is_negative() {
                percent_of(statement.gross_profit, percent)?
            } else {
                statement.tax
            };
            let turnover_70: Money = rows
                .iter()
                .filter(|r| r.account.starts_with("70"))
                .map(|r| r.turnover)
                .sum();
            statement.sponsorship_limit =
                percent_of(turnover_70, rate("sponsorship_turnover", year)?)?
                    .min(percent_of(statement.tax, rate("sponsorship_tax", year)?)?)
                    .max(Money::ZERO);
            let spent: Money = rows
                .iter()
                .filter(|r| AutoAccounts::takes(&auto.donations, &r.account))
                .map(|r| r.turnover)
                .sum();
            statement.donations = spent;
            statement.sponsorship = input
                .sponsorship
                .unwrap_or_else(|| spent.min(statement.sponsorship_limit));
        } else {
            let mut additions: Vec<TaxRow> = turnover
                .iter()
                .filter(|(a, _)| a.starts_with("609"))
                .map(|(account, net)| TaxRow {
                    account: account.clone(),
                    name: names.get(account).cloned().unwrap_or_default(),
                    income: false,
                    turnover: -*net,
                    excluded: Money::ZERO,
                    tax: false,
                })
                .collect();
            if additions.iter().map(|r| r.turnover).sum::<Money>() <= Money::ZERO {
                additions.clear();
            }
            // Art. 53 (2) b): the last quarter adds what the exchange gains of the year
            // exceed the exchange losses with. Art. 53 (1) h) left the gains out.
            if month.is_year_end() {
                let year_start = month.year_start().max(self.require_start()?.year_start());
                let exchange = -self
                    .result_turnover(year_start, to)?
                    .iter()
                    .filter(|(a, _)| a.starts_with("765") || a.starts_with("665"))
                    .map(|(_, m)| *m)
                    .sum::<Money>();
                if exchange > Money::ZERO {
                    additions.push(TaxRow {
                        account: "765 - 665".to_owned(),
                        name: "Diferențe favorabile de curs ale anului, nete".to_owned(),
                        income: true,
                        turnover: exchange,
                        excluded: Money::ZERO,
                        tax: false,
                    });
                }
            }
            let added: Money = additions.iter().map(|r| r.turnover).sum();
            statement.base = (taxable_income + added - input.base_deduction).max(Money::ZERO);
            statement.additions = additions;
            let allowed = rate("micro_rates", year)?;
            // Without a choice of the accountant the law decides.
            let chosen = match self.setting("tax.micro_rate")? {
                Some(_) => settings.micro_rate.to_string(),
                None => self.micro_advice_of(month)?.percent.to_string(),
            };
            let percent = allowed
                .split(' ')
                .find(|r| *r == chosen)
                .or_else(|| allowed.split(' ').next())
                .ok_or(Error::TooLarge)?;
            statement.rate = percent.parse().map_err(|_| Error::TooLarge)?;
            statement.tax = percent_of(statement.base, percent)?;
            statement.tax_shown = statement.tax;
        }
        let owed = whole(statement.tax - input.tax_deduction - statement.sponsorship - input.bonus)
            .max(Money::ZERO);
        statement.due = owed - booked;
        // Art. 19 (2): the profit tax is cumulative from the start of the year. What an
        // earlier quarter booked too much is reversed at the end of the year, like declaration
        // 101 does. The micro tax is of one quarter.
        if !profit || month.first_day().month() != 12 {
            statement.due = statement.due.max(Money::ZERO);
        }
        statement.rows = rows;
        statement.input = input;
        // December settles the year with the annual tax of declaration 101 (row 48),
        // which is computed from rows in whole lei.
        if profit && month.is_year_end() {
            let annual = self.d101_values(year, &statement)?;
            let annual = annual.get("P48").copied().unwrap_or_default();
            statement.due = annual - statement.booked;
        }
        Ok(statement)
    }

    /// `Validez`: books the tax of the quarter, `691=4411` or `698=4418` unless
    /// "Conturi automate" names others.
    pub fn close_tax(&mut self, actor: &Actor) -> Result<Vec<Entry>> {
        let tx = self.write()?;
        let statement = self.tax_statement()?;
        let month = self.current_month()?;
        let auto = self.auto_accounts()?;
        let (debit, credit, text) = match statement.regime {
            Regime::Profit => (
                auto.profit_tax,
                auto.profit_tax_payable,
                "Impozit pe profit",
            ),
            Regime::Micro => (
                auto.income_tax,
                auto.income_tax_payable,
                "Impozit pe veniturile microîntreprinderilor",
            ),
        };
        let debit: Symbol = debit.parse()?;
        let entries = if statement.due.is_zero() {
            Vec::new()
        } else {
            vec![NewEntry {
                date: month.last_day(),
                document: String::new(),
                debit: debit.clone(),
                credit: credit.parse()?,
                amount: statement.due,
                explanation: text.to_owned(),
                kind: "Închidere".to_owned(),
            }]
        };
        if statement.regime == Regime::Profit && month.is_year_end() {
            let loss = (-statement.gross_profit).max(Money::ZERO);
            let left = statement.input.losses - statement.losses_used + loss;
            put_setting(&tx, &losses_after(month.year()), &left.to_string())?;
        }
        self.record_with(
            tx,
            actor,
            month,
            Step::Tax,
            vec![(None, entries)],
            |tx, made| match made {
                [] => Ok(()),
                _ => self.close_again(tx, actor, month, &debit),
            },
        )
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn rates_follow_the_year() {
        assert_eq!(rate("loss_limit", 2023).unwrap(), "100");
        assert_eq!(rate("loss_limit", 2026).unwrap(), "70");
        assert_eq!(rate("micro_rates", 2025).unwrap(), "1 3");
        assert_eq!(rate("micro_rates", 2027).unwrap(), "1");
        assert!(rate("micro_rates", 2024).is_err());
    }
}
