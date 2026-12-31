//! The tax pages of the month closing beyond the calculation itself: the purchases that
//! cannot be deducted, the bonus of OUG 153/2020, the rate of the micro tax and the
//! printed calculation.

use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::Result;
use crate::employee::Contract;
use crate::ledger::{Actor, Ledger, log, put_setting};
use crate::money::Money;
use crate::period::Month;
use crate::salary::share;
use crate::tax::{Regime, TaxRow, TaxStatement, rate};
use crate::{Error, decimal::divide};

/// The purchases of the quarter with VAT that cannot be deducted.
#[derive(Debug, Clone, Serialize)]
pub struct NonDeductible {
    /// The expense of the lines `Nedeductibil 50%`, halved.
    pub half: Money,
    /// The expense of the lines `Nedeductibil integral`.
    pub full: Money,
    /// They stand in the calculation, unless the accountant took them out.
    pub applied: bool,
}

/// What the accountant types for the bonus. Empty amounts come from the books.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BonusInput {
    /// `Capital social subscris`.
    pub subscribed: Option<Money>,
    /// `Capital propriu contabil` of the year.
    pub equity: Option<Money>,
    /// `Capital propriu ajustat` of the year, of the year before and of 2020.
    pub adjusted: Option<Money>,
    pub previous: Money,
    pub base_2020: Money,
}

/// The percentage of the bonus and how it follows.
#[derive(Debug, Clone, Serialize)]
pub struct Bonus {
    pub year: i32,
    pub input: BonusInput,
    pub subscribed: Money,
    pub equity: Money,
    pub adjusted: Money,
    pub percent: u32,
    /// The yearly tax that the percentage applies to.
    pub tax: Money,
    pub value: Money,
    /// One line for each condition, for the window of the formula.
    pub steps: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MicroAdvice {
    /// Contracts of employment or mandate at the end of the quarter.
    pub employees: u32,
    /// Income of the year so far.
    pub income: Money,
    pub percent: u32,
    pub reason: String,
    pub warning: Option<String>,
}

/// A line of the printed calculation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReportRow {
    pub number: usize,
    pub account: String,
    pub name: String,
    pub turnover: Money,
    pub excluded: Money,
    pub taxable: Money,
}

/// A block of the printed calculation, with its total.
#[derive(Debug, Clone, Serialize)]
pub struct ReportBlock {
    pub title: &'static str,
    pub rows: Vec<ReportRow>,
    pub turnover: Money,
    pub excluded: Money,
    pub taxable: Money,
}

/// `Registrul de evidență fiscală` of the profit tax (art. 19 (7)), or the calculation of the
/// micro tax.
#[derive(Debug, Clone, Serialize)]
pub struct TaxReport {
    pub title: &'static str,
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub rate_label: &'static str,
    pub rate: u32,
    pub blocks: Vec<ReportBlock>,
    /// The computation under the table: what it is, how much and whether it stands out.
    pub figures: Vec<(&'static str, Money, bool)>,
}

const FIRST_BONUS_YEAR: i32 = 2021;
const LAST_BONUS_YEAR: i32 = 2025;

/// Art. I (1) b) of OUG 153/2020: the percentage of a yearly growth of adjusted equity.
fn growth_percent(growth_hundredths: i64) -> u32 {
    match growth_hundredths {
        ..=0 => 0,
        1..=500 => 5,
        501..=1000 => 6,
        1001..=1500 => 7,
        1501..=2000 => 8,
        2001..=2500 => 9,
        _ => 10,
    }
}

/// The growth from `base` to `value` in hundredths of a percent; none without a base.
fn growth(value: Money, base: Money) -> Option<i64> {
    (base > Money::ZERO).then(|| {
        let parts = i128::from(value.bani() - base.bani()) * 10_000;
        i64::try_from(divide(parts, i128::from(base.bani()))).unwrap_or(i64::MAX)
    })
}

fn percent_text(hundredths: i64) -> String {
    let sign = if hundredths < 0 { "-" } else { "" };
    let value = hundredths.unsigned_abs();
    format!("{sign}{}.{:02}%", value / 100, value % 100)
}

impl Ledger {
    pub fn non_deductible(&self) -> Result<NonDeductible> {
        let month = self.current_month()?;
        if !month.is_quarter_end() {
            return Err(Error::QuarterEndOnly);
        }
        let (from, to) = (self.tax_period_start(month)?, month.last_day());
        let half = self.half_deductible(from, to, false)?;
        let all = self.half_deductible(from, to, true)?;
        let half: Money = half.into_values().sum();
        let all: Money = all.into_values().sum();
        Ok(NonDeductible {
            half,
            full: all - half,
            applied: self.non_deductible_applied(month)?,
        })
    }

    /// As in the reference program, the amounts are filled in without a question.
    pub(crate) fn non_deductible_applied(&self, month: Month) -> Result<bool> {
        Ok(self
            .setting(&format!("tax.nondeductible.{month}"))?
            .is_none_or(|v| v == "1"))
    }

    pub fn apply_non_deductible(&mut self, actor: &Actor, applied: bool) -> Result<()> {
        let month = self.current_month()?;
        if self.step_id(month, crate::closing::Step::Tax)?.is_some() {
            return Err(Error::AlreadyValidated(month.title()));
        }
        let tx = self.write()?;
        let value = if applied { "1" } else { "0" };
        put_setting(&tx, &format!("tax.nondeductible.{month}"), value)?;
        log(&tx, actor, "cheltuieli nedeductibile", &month.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// The equity of the books at a date, and the adjusted one of art. I (5) of OUG
    /// 153/2020. Income and expenses that are not closed yet belong to equity too.
    fn equity(&self, date: NaiveDate) -> Result<(Money, Money, Money)> {
        let balances = self.leaf_balances(date, |s| {
            let s = s.as_str();
            s.starts_with(['6', '7']) || ["10", "11", "12"].iter().any(|p| s.starts_with(p))
        })?;
        let credit = |prefix: &str| -> Money {
            balances
                .iter()
                .filter(|(s, _)| s.as_str().starts_with(prefix))
                .map(|(_, net)| -*net)
                .sum()
        };
        let equity: Money = balances.iter().map(|(_, net)| -*net).sum();
        let subscribed = credit("1011") + credit("1012");
        let paid: Money = ["1012", "1015", "1016", "1017", "1018", "104", "106"]
            .iter()
            .map(|p| credit(p))
            .sum();
        let carried = credit("117").max(Money::ZERO);
        Ok((subscribed, equity, paid + carried))
    }

    fn bonus_input(&self, year: i32) -> Result<BonusInput> {
        Ok(self
            .setting(&format!("tax.bonus.{year}"))?
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default())
    }

    pub fn save_bonus_input(&mut self, actor: &Actor, input: &BonusInput) -> Result<()> {
        let amounts = [
            input.subscribed.unwrap_or_default(),
            input.previous,
            input.base_2020,
        ];
        if amounts.into_iter().any(Money::is_negative) {
            return Err(Error::OutOfRange("Suma"));
        }
        let year = self.current_month()?.year();
        let text = serde_json::to_string(input).map_err(|_| Error::TooLarge)?;
        let tx = self.write()?;
        put_setting(&tx, &format!("tax.bonus.{year}"), &text)?;
        log(&tx, actor, "bonificație OUG 153/2020", &year.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// The bonus of the year, at the closing of December.
    pub fn bonus(&self) -> Result<Bonus> {
        let month = self.current_month()?;
        let year = month.year();
        if !(FIRST_BONUS_YEAR..=LAST_BONUS_YEAR).contains(&year) {
            return Err(Error::Refused(
                "Reducerea din OUG 153/2020 se aplică numai anilor fiscali 2021-2025",
            ));
        }
        if !month.is_year_end() {
            return Err(Error::Refused(
                "Reducerea din OUG 153/2020 se calculează la închiderea lunii decembrie",
            ));
        }
        let input = self.bonus_input(year)?;
        let (book_subscribed, book_equity, book_adjusted) = self.equity(month.last_day())?;
        let subscribed = input.subscribed.unwrap_or(book_subscribed);
        let equity = input.equity.unwrap_or(book_equity);
        let adjusted = input.adjusted.unwrap_or(book_adjusted);

        let mut percent = 0;
        let positive = equity > Money::ZERO && equity.bani() * 2 >= subscribed.bani();
        let mut steps = vec![format!(
            "a) Capital propriu contabil {equity} lei, pozitiv și cel puțin jumătate din \
             capitalul social subscris ({subscribed} lei): {}",
            if positive { "2%" } else { "nu, 0%" }
        )];
        if positive {
            percent += 2;
        }
        let yearly = growth(adjusted, input.previous);
        let part = yearly.map_or(0, growth_percent);
        steps.push(match yearly {
            None => "b) Lipsește capitalul propriu ajustat al anului precedent: 0%".to_owned(),
            Some(g) => format!(
                "b) Creștere față de anul precedent: ({adjusted} - {}) / {} = {}: {}",
                input.previous,
                input.previous,
                percent_text(g),
                if positive {
                    format!("{part}%")
                } else {
                    "0%, condiția a) nu este îndeplinită".to_owned()
                }
            ),
        });
        let minimum: i64 = match year {
            2022 => 500,
            2023 => 1_000,
            2024 => 1_500,
            2025 => 2_000,
            _ => i64::MAX,
        };
        let since_2020 = growth(adjusted, input.base_2020);
        let third = year >= 2022 && since_2020.is_some_and(|g| g >= minimum);
        steps.push(match since_2020 {
            _ if year < 2022 => "c) Se aplică din 2022: 0%".to_owned(),
            None => "c) Lipsește capitalul propriu ajustat din 2020: 0%".to_owned(),
            Some(g) => format!(
                "c) Creștere față de 2020: {} (pragul anului {year}: {}): {}",
                percent_text(g),
                percent_text(minimum),
                if third && positive { "3%" } else { "0%" }
            ),
        });
        if positive {
            percent += part + if third { 3 } else { 0 };
        }

        let statement = self.tax_statement()?;
        let tax = self.yearly_tax(&statement)?;
        let value = whole_lei(share(tax, i64::from(percent), 100)?);
        steps.push(format!(
            "Reducere = {percent}% x {tax} lei (impozitul anului după sumele deduse) = {value} lei"
        ));
        Ok(Bonus {
            year,
            input,
            subscribed,
            equity,
            adjusted,
            percent,
            tax,
            value,
            steps,
        })
    }

    /// Art. I (12): the profit tax of the year after what was subtracted from it, or the
    /// micro tax of all its quarters.
    fn yearly_tax(&self, statement: &TaxStatement) -> Result<Money> {
        let own = (statement.tax - statement.input.tax_deduction - statement.sponsorship)
            .max(Money::ZERO);
        if statement.regime == Regime::Profit {
            return Ok(own);
        }
        let month = self.current_month()?;
        let payable = self.auto_accounts()?.income_tax_payable;
        let before: Money = self
            .entries(
                month.year_start(),
                statement.from.pred_opt().unwrap_or(statement.from),
            )?
            .iter()
            .filter(|e| e.credit.belongs_to(&payable))
            .map(|e| e.amount)
            .sum();
        Ok(own + before)
    }

    /// The percentage of the micro tax of the quarter that ends in the current month, from
    /// art. 51 Cod fiscal, with the number of employees that art. 47 (1) g) asks for.
    pub fn micro_advice(&self) -> Result<MicroAdvice> {
        self.micro_advice_of(self.current_month()?)
    }

    pub(crate) fn micro_advice_of(&self, month: Month) -> Result<MicroAdvice> {
        let (year, end) = (month.year(), month.last_day());
        let count = self
            .employees()?
            .iter()
            .filter(|e| matches!(e.contract, Contract::Permanent | Contract::Administrator))
            .filter(|e| e.hired.is_some_and(|d| d <= end) && e.last_day.is_none_or(|d| d >= end))
            .count();
        let employees = u32::try_from(count).unwrap_or(u32::MAX);
        let from = month.year_start().max(self.require_start()?.year_start());
        let income: Money = -self
            .result_turnover(from, end)?
            .into_iter()
            .filter(|(account, _)| account.starts_with('7'))
            .map(|(_, net)| net)
            .sum::<Money>();
        let rates = rate("micro_rates", year)?;
        let (percent, reason) = if rates.contains(' ') {
            // 2025: 3% above 60 000 euro at the rate of the end of the year before.
            match self.closing_rate("EUR", Month::new(year - 1, 12)?)? {
                Some(eur) => {
                    let limit = Money::from_bani(60_000 * 100);
                    if income > crate::currency::in_lei(limit, eur.rate)? {
                        (3, format!("venituri {income} lei, peste 60 000 euro"))
                    } else {
                        (1, format!("venituri {income} lei, cel mult 60 000 euro"))
                    }
                }
                None => (
                    1,
                    "lipsește cursul euro de la sfârșitul anului precedent pentru plafonul de \
                     60 000 euro"
                        .to_owned(),
                ),
            }
        } else {
            (
                rates.parse().map_err(|_| Error::TooLarge)?,
                format!("cota unică de {rates}% din {year}"),
            )
        };
        let warning = (employees == 0).then(|| {
            "Nu există niciun salariat la sfârșitul trimestrului: o microîntreprindere trebuie să \
             aibă cel puțin unul (art. 47 (1) lit. g)); altfel datorează impozit pe profit."
                .to_owned()
        });
        Ok(MicroAdvice {
            employees,
            income,
            percent,
            reason,
            warning,
        })
    }

    /// The printed calculation of the tax of a quarter: each account with its turnover, what is
    /// left out of it and what remains, then how the tax follows.
    pub fn tax_report(&self, month: Month) -> Result<TaxReport> {
        let t = self.tax_statement_of(month)?;
        let mut number = 0;
        let mut block = |title: &'static str, rows: Vec<&TaxRow>| -> ReportBlock {
            let rows: Vec<ReportRow> = rows
                .into_iter()
                .map(|r| {
                    number += 1;
                    ReportRow {
                        number,
                        account: r.account.clone(),
                        name: r.name.clone(),
                        turnover: r.turnover,
                        excluded: r.excluded,
                        taxable: r.turnover - r.excluded,
                    }
                })
                .collect();
            ReportBlock {
                title,
                turnover: rows.iter().map(|r| r.turnover).sum(),
                excluded: rows.iter().map(|r| r.excluded).sum(),
                taxable: rows.iter().map(|r| r.taxable).sum(),
                rows,
            }
        };
        let own = |income: bool| t.rows.iter().filter(move |r| r.income == income);
        let added = |income: bool| t.additions.iter().filter(move |r| r.income == income);
        if t.regime == Regime::Profit {
            return Ok(TaxReport {
                title: "Registru de evidență fiscală",
                from: t.from,
                to: t.to,
                rate_label: "Procent impozit pe profit",
                rate: t.rate,
                blocks: vec![
                    block("Cheltuieli", own(false).collect()),
                    block("Venituri", own(true).collect()),
                ],
                figures: vec![
                    ("Profit brut", t.gross_profit, false),
                    ("Rezerva legală", t.input.reserve, false),
                    ("Pierdere din anii precedenți", t.input.losses, false),
                    ("Pierdere recuperată", t.losses_used, false),
                    ("Profit impozabil", t.profit_shown(), true),
                    ("Impozit pe profit", t.tax_shown, true),
                    ("Sumă dedusă din impozit", t.input.tax_deduction, false),
                    ("Sponsorizare dedusă din impozit", t.sponsorship, false),
                    ("Bonificație", t.input.bonus, false),
                    ("Impozit pe profit contabilizat", t.booked, false),
                    ("Impozit pe profit de înregistrat", t.due, true),
                ],
            });
        }
        let mut blocks = Vec::new();
        if added(false).next().is_some() {
            blocks.push(block("Cheltuieli", added(false).collect()));
        }
        blocks.push(block("Venituri", own(true).chain(added(true)).collect()));
        Ok(TaxReport {
            title: "Calcul impozit pe venit",
            from: t.from,
            to: t.to,
            rate_label: "Procent impozit pe venit",
            rate: t.rate,
            blocks,
            figures: vec![
                ("Sumă deductibilă", t.input.base_deduction, false),
                ("Baza impozabilă", t.base, false),
                ("Impozit pe venit", t.tax, true),
                ("Sumă dedusă din impozit", t.input.tax_deduction, false),
                ("Bonificație", t.input.bonus, false),
                ("Impozit pe venit contabilizat", t.booked, false),
                ("Impozit pe venit de înregistrat", t.due, true),
            ],
        })
    }

    /// The first day of the calculation of the quarter that ends in a month.
    pub(crate) fn tax_period_start(&self, month: Month) -> Result<NaiveDate> {
        let settings = self.tax_settings()?;
        let year = month.year();
        let start = if settings.regime == Regime::Profit {
            settings
                .since
                .filter(|d| d.year() == year)
                .unwrap_or_else(|| month.year_start())
        } else {
            Month::new(year, month.first_day().month() - 2)?.first_day()
        };
        Ok(start.max(self.require_start()?.year_start()))
    }
}

fn whole_lei(amount: Money) -> Money {
    let lei = divide(i128::from(amount.bani()), 100) * 100;
    Money::from_bani(i64::try_from(lei).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn growth_bands_of_the_ordinance() {
        for (hundredths, percent) in [
            (-100, 0),
            (0, 0),
            (1, 5),
            (500, 5),
            (501, 6),
            (1000, 6),
            (1500, 7),
            (2000, 8),
            (2500, 9),
            (2501, 10),
        ] {
            assert_eq!(growth_percent(hundredths), percent, "{hundredths}");
        }
        assert_eq!(
            growth(Money::from_bani(120), Money::from_bani(100)),
            Some(2000)
        );
        assert_eq!(growth(Money::from_bani(120), Money::ZERO), None);
        assert_eq!(percent_text(-50), "-0.50%");
    }
}
