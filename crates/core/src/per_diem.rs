//! Travel allowances: the days of a trip, the part that is free of tax, the payment and
//! the taxable part that goes to the payroll.

use chrono::{NaiveDate, NaiveDateTime, TimeDelta};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::currency::Rate;
use crate::decimal::Price;
use crate::employee::{Employee, SalaryKind};
use crate::fx_treasury::FxCashLine;
use crate::ledger::{Actor, Ledger, NewEntry, insert_entry, log};
use crate::money::Money;
use crate::payroll::{ItemRequest, LineInput};
use crate::period::Month;
use crate::{Error, Result};

const TABLE: &str = include_str!("../data/per-diem.tsv");
pub const HOME: &str = "România";
/// The pay item `Diurnă impozabilă`.
const TAXABLE_ITEM: usize = 3;
/// Travel, detachment and transfer expenses.
const TRAVEL_EXPENSE: &str = "625";
const FORMAT: &str = "%Y-%m-%dT%H:%M";

/// The allowance that the Government sets for public institutions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LegalRate {
    pub country: &'static str,
    pub currency: &'static str,
    pub amount: Money,
    pub since: NaiveDate,
}

pub fn legal_rates() -> Vec<LegalRate> {
    TABLE
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|line| {
            let mut fields = line.split('\t');
            Some(LegalRate {
                country: fields.next()?,
                currency: fields.next()?,
                amount: fields.next()?.parse().ok()?,
                since: fields.next()?.parse().ok()?,
            })
        })
        .collect()
}

fn legal_rate(country: &str, date: NaiveDate) -> Result<LegalRate> {
    legal_rates()
        .into_iter()
        .filter(|r| r.country == country && r.since <= date)
        .max_by_key(|r| r.since)
        .ok_or_else(|| {
            Error::Rule(format!(
                "Programul nu are diurna legală pentru {country} la data {}",
                date.format("%d.%m.%Y")
            ))
        })
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewPerDiem {
    pub employee: i64,
    pub country: String,
    /// The currency of the legal allowance of the country when empty.
    #[serde(default)]
    pub currency: String,
    /// `2026-03-02T08:00`. Abroad, the moment the border was crossed or the plane left.
    pub departure: String,
    pub arrival: String,
    /// Lei for one unit of the currency. Required for a foreign currency.
    #[serde(default)]
    pub rate: Option<Price>,
    /// The granted amount for a day. The free daily amount when empty.
    #[serde(default)]
    pub granted: Option<Money>,
    #[serde(default)]
    pub account: Option<Symbol>,
    #[serde(default)]
    pub paid_on: Option<NaiveDate>,
    #[serde(default)]
    pub purpose: String,
    #[serde(default)]
    pub destination: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PerDiemAmounts {
    pub hours: i64,
    /// Days of the trip, counted in halves.
    pub half_days: i64,
    /// The legal allowance for a day, in the currency.
    pub legal: Money,
    /// The granted amount for a day, in the currency.
    pub granted: Money,
    /// In lei, for the whole trip.
    pub total: Money,
    pub exempt: Money,
    pub taxable: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct PerDiem {
    pub id: i64,
    pub employee: i64,
    pub name: String,
    pub country: String,
    pub currency: String,
    pub departure: String,
    pub arrival: String,
    pub rate: Price,
    #[serde(flatten)]
    pub amounts: PerDiemAmounts,
    pub account: Symbol,
    pub paid_on: Option<NaiveDate>,
    /// What the program paid, in lei.
    pub paid: Money,
    pub purpose: String,
    pub destination: String,
}

fn moment(text: &str) -> Result<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text, FORMAT).map_err(|_| Error::InvalidPeriod)
}

/// The half days of a trip, each with the month in which its 24 hours start. At home a
/// last part counts as a day from 12 hours. Abroad it counts half up to 12 hours.
fn days(departure: NaiveDateTime, arrival: NaiveDateTime, home: bool) -> Result<Vec<(Month, i64)>> {
    let minutes = (arrival - departure).num_minutes();
    if minutes <= 0 || minutes > 366 * 24 * 60 {
        return Err(Error::InvalidPeriod);
    }
    let (full, rest) = (minutes / 1_440, minutes % 1_440);
    let last = match (home, rest) {
        (_, 0) => 0,
        (true, r) if r >= 720 => 2,
        (true, _) => 0,
        (false, r) if r > 720 => 2,
        (false, _) => 1,
    };
    let mut months: Vec<(Month, i64)> = Vec::new();
    for day in 0..=full {
        let halves = if day == full { last } else { 2 };
        if halves == 0 {
            continue;
        }
        let month = Month::of((departure + TimeDelta::days(day)).date());
        match months.last_mut() {
            Some((m, sum)) if *m == month => *sum += halves,
            _ => months.push((month, halves)),
        }
    }
    Ok(months)
}

impl Ledger {
    /// The free part is, month by month, the lower of 2.5 times the legal allowance and of
    /// three base salaries spread over the working days of the month (art. 76 of the Tax
    /// Code).
    pub fn per_diem_amounts(&self, new: &NewPerDiem) -> Result<(PerDiemAmounts, String, Price)> {
        let (departure, arrival) = (moment(&new.departure)?, moment(&new.arrival)?);
        let home = new.country == HOME;
        let legal = legal_rate(&new.country, departure.date())?;
        let currency = match new.currency.trim() {
            "" => legal.currency.to_owned(),
            code => code.to_uppercase(),
        };
        let rate = match (currency.as_str(), new.rate) {
            ("RON", _) => Price::from_units(10_000),
            (_, Some(rate)) if rate.units() > 0 && rate.units() < 1_000_000_000 => rate,
            _ => return Err(Error::MissingField("Curs la data plecării")),
        };
        // Art. 76: the legal allowance in its own currency, also when another one is paid.
        let legal_exchange = if legal.currency == currency {
            rate
        } else if legal.currency == "RON" {
            Price::from_units(10_000)
        } else {
            let stored = self.rate_or_stored(None, legal.currency, departure.date())?;
            Price::from_units(stored.units() / 100)
        };
        let months = days(departure, arrival, home)?;
        let half_days: i64 = months.iter().map(|(_, h)| h).sum();
        let employee = self.employee(new.employee)?;
        let ceiling_lei = legal
            .amount
            .scaled(5, 2)?
            .scaled(legal_exchange.units(), 10_000)?;
        // The most that is free of tax for a day, in the currency of the trip.
        let ceiling = ceiling_lei.scaled(10_000, rate.units())?;
        let mut exempt = Money::ZERO;
        for &(month, halves) in &months {
            let working = self.working_days(month)?.len() as i64;
            let salary = base_salary(&employee, working)?;
            let by_salary = salary.scaled(1, working.max(1))?.scaled(3 * halves, 2)?;
            exempt += ceiling_lei.scaled(halves, 2)?.min(by_salary);
        }
        // Without a typed amount, the trip is granted exactly what is free of tax.
        let granted = match new.granted {
            Some(amount) if amount < Money::ZERO || amount.bani() > 100_000_000 => {
                return Err(Error::OutOfRange("Diurna zilnică acordată"));
            }
            Some(amount) => amount,
            None if half_days == 0 => Money::ZERO,
            None => {
                let daily = exempt.scaled(2, half_days)?;
                Money::from_bani(
                    daily
                        .scaled(10_000, rate.units())?
                        .bani()
                        .min(ceiling.bani()),
                )
            }
        };
        let total = granted.scaled(half_days, 2)?.scaled(rate.units(), 10_000)?;
        let exempt = exempt.min(total);
        let amounts = PerDiemAmounts {
            hours: (arrival - departure).num_hours(),
            half_days,
            legal: legal.amount,
            granted,
            total,
            exempt,
            taxable: total - exempt,
        };
        Ok((amounts, currency, rate))
    }

    pub fn per_diems(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<PerDiem>> {
        let mut statement = self.conn.prepare(&format!(
            "{PER_DIEMS} WHERE substr(d.departure, 1, 10) BETWEEN ?1 AND ?2 ORDER BY d.departure"
        ))?;
        let rows = statement.query_map([from, to], per_diem_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn per_diem(&self, id: i64) -> Result<PerDiem> {
        self.conn
            .query_row(
                &format!("{PER_DIEMS} WHERE d.id = ?1"),
                [id],
                per_diem_from_row,
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Diurna"))
    }

    pub fn save_per_diem(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        new: &NewPerDiem,
    ) -> Result<i64> {
        let tx = self.write()?;
        if let Some(id) = id
            && !self.per_diem(id)?.paid.is_zero()
        {
            return Err(Error::Rule(
                "Diurna are plăți. Ștergeți-le mai întâi".to_owned(),
            ));
        }
        let (amounts, currency, rate) = self.per_diem_amounts(new)?;
        let employee = self.employee(new.employee)?;
        let account = match &new.account {
            Some(account) => account.clone(),
            None => format!("542.{}", employee.code).parse()?,
        };
        if !account.belongs_to("542") {
            return Err(Error::WrongAnalytic(account.to_string(), "542"));
        }
        let name = format!("{} {}", employee.name, employee.first_name);
        self.ensure_account(&tx, actor, &account, &name)?;
        tx.execute(
            "INSERT INTO per_diem VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12,
                 ?13, ?14, ?15, ?16, ?17)
             ON CONFLICT (id) DO UPDATE SET employee = ?2, country = ?3, currency = ?4,
                 departure = ?5, arrival = ?6, rate = ?7, granted = ?8, half_days = ?9,
                 legal = ?10, exempt = ?11, total = ?12, taxable = ?13, account = ?14,
                 paid_on = ?15, purpose = ?16, destination = ?17",
            params![
                id,
                new.employee,
                new.country,
                currency,
                new.departure,
                new.arrival,
                rate,
                amounts.granted,
                amounts.half_days,
                amounts.legal,
                amounts.exempt,
                amounts.total,
                amounts.taxable,
                account,
                new.paid_on,
                new.purpose.trim(),
                new.destination.trim()
            ],
        )?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        log(&tx, actor, "diurnă", &format!("{name} {}", new.departure))?;
        tx.commit()?;
        Ok(id)
    }

    pub fn delete_per_diem(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let record = self.per_diem(id)?;
        if !record.paid.is_zero() {
            actor.confirm("Diurna are plăți. Ștergeți și notele de plată?".to_owned())?;
        }
        let dates: Vec<NaiveDate> = self
            .conn
            .prepare(
                "SELECT e.date FROM per_diem_payment p JOIN entry e ON e.id = p.entry
                 WHERE p.per_diem = ?1",
            )?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for date in dates {
            self.check_date(actor, date)?;
        }
        tx.execute(
            "DELETE FROM entry WHERE id IN
                 (SELECT entry FROM per_diem_payment WHERE per_diem = ?1)",
            [id],
        )?;
        tx.execute("DELETE FROM per_diem WHERE id = ?1", [id])?;
        log(&tx, actor, "ștergere diurnă", &record.name)?;
        tx.commit()?;
        Ok(())
    }

    /// Whether the taxable part of the month of the payment is already on the payroll.
    fn taxable_on_payroll(&self, record: &PerDiem) -> Result<bool> {
        let Some(paid_on) = record.paid_on else {
            return Ok(false);
        };
        let month = Month::of(paid_on);
        let Some(payroll) = self.payrolls()?.into_iter().find(|p| p.month == month) else {
            return Ok(false);
        };
        Ok(!record.amounts.taxable.is_zero()
            && self
                .payroll_lines(payroll.id)?
                .iter()
                .any(|l| l.employee == record.employee && !l.input.items[TAXABLE_ITEM].is_zero()))
    }

    /// The taxable per diem paid in the month goes on the payroll of the month by itself,
    /// as `Actualizare date` does in the reference program. Not when it is paid as a net amount, which only
    /// `Trec în stat` turns into its gross value.
    pub(crate) fn add_taxable_per_diem(
        &self,
        month: Month,
        typed: &mut Vec<(i64, LineInput)>,
    ) -> Result<()> {
        if self.payroll_options()?.per_diem_net {
            return Ok(());
        }
        let mut statement = self.conn.prepare(
            "SELECT employee, sum(taxable) FROM per_diem WHERE substr(paid_on, 1, 7) = ?1
             GROUP BY employee HAVING sum(taxable) > 0",
        )?;
        let paid = statement
            .query_map([month.to_string()], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<(i64, Money)>>>()?;
        for (employee, amount) in paid {
            // Salary amounts are whole lei.
            let amount = Money::from_bani(amount.scaled(1, 100)?.bani() * 100);
            match typed.iter_mut().find(|(e, _)| *e == employee) {
                Some((_, input)) => input.items[TAXABLE_ITEM] = amount,
                None => {
                    let mut input = LineInput::default();
                    input.items[TAXABLE_ITEM] = amount;
                    typed.push((employee, input));
                }
            }
        }
        Ok(())
    }

    /// Pays from a currency account: the amount is in the currency of the trip, and the
    /// entry takes the rate of the day of payment. As the reference program, once, and no expense is
    /// booked: the decont of the trip does that.
    fn pay_in_currency(
        &mut self,
        actor: &Actor,
        id: i64,
        date: NaiveDate,
        account: &Symbol,
        amount: Option<Money>,
        rate: Option<Rate>,
    ) -> Result<()> {
        let tx = self.write()?;
        let record = self.per_diem(id)?;
        if record.currency == "RON" {
            return Err(Error::Refused("Diurna este în lei. Alegeți un cont în lei"));
        }
        if record.paid_on.is_some() || !record.paid.is_zero() {
            return Err(Error::Refused("Diurna este deja plătită"));
        }
        let in_currency = |lei: Money| lei.scaled(10_000, record.rate.units());
        let left = in_currency(record.amounts.total)?;
        let amount = match amount {
            Some(amount) => amount,
            None => in_currency(record.amounts.exempt)?,
        };
        if amount <= Money::ZERO || amount > left {
            return Err(Error::PaymentAmount(left));
        }
        let line = FxCashLine {
            account: account.clone(),
            date,
            number: format!("DIU{id}"),
            currency: record.currency.clone(),
            rate,
            debit: record.account.clone(),
            credit: account.clone(),
            amount,
            explanation: format!("Diurnă {}", record.name),
            partner: None,
            settle: Vec::new(),
            project: None,
        };
        let entry = self.put_fx_cash_line(&tx, actor, &line)?;
        tx.execute("INSERT INTO per_diem_payment VALUES (?1, ?2)", [id, entry])?;
        tx.execute(
            "UPDATE per_diem SET paid_on = ?2 WHERE id = ?1",
            params![id, date],
        )?;
        log(
            &tx,
            actor,
            "plată diurnă",
            &format!("{} {amount} {}", record.name, record.currency),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Books `542 = account`, and `625 = 542` for what of it is free of tax. Only the free
    /// part is proposed, because the taxable part is paid with the salary: once it is on a
    /// payroll, no more than the free part can be paid here.
    pub fn pay_per_diem(
        &mut self,
        actor: &Actor,
        id: i64,
        date: NaiveDate,
        account: &Symbol,
        amount: Option<Money>,
    ) -> Result<()> {
        self.pay_per_diem_at(actor, id, date, account, amount, None)
    }

    /// `pay_per_diem` with the rate of the day of payment, for a currency account; without
    /// one, the stored rate is taken.
    pub fn pay_per_diem_at(
        &mut self,
        actor: &Actor,
        id: i64,
        date: NaiveDate,
        account: &Symbol,
        amount: Option<Money>,
        rate: Option<Rate>,
    ) -> Result<()> {
        if self.keeps_money_currency(account)? {
            return self.pay_in_currency(actor, id, date, account, amount, rate);
        }
        let tx = self.write()?;
        let record = self.per_diem(id)?;
        if record.paid.is_zero() && record.paid_on.is_some() {
            return Err(Error::Rule(
                "Data plății a fost completată manual. Plata este înregistrată în altă parte"
                    .to_owned(),
            ));
        }
        let free = (record.amounts.exempt - record.paid).max(Money::ZERO);
        let left = if self.taxable_on_payroll(&record)? {
            free
        } else {
            record.amounts.total - record.paid
        };
        let amount = amount.unwrap_or(free);
        if amount <= Money::ZERO || amount > left {
            return Err(Error::PaymentAmount(left));
        }
        self.check_date(actor, date)?;
        self.require_treasury(account)?;
        if self.keeps_money_currency(&record.account)? {
            return Err(Error::Refused(
                "Contul diurnei este ținut în valută. Alegeți un analitic în lei",
            ));
        }
        self.check_pair(&record.account, account)?;
        let new =
            |debit: &Symbol, credit: &Symbol, amount, explanation: &str, kind: &str| NewEntry {
                date,
                document: format!("DIU{id}"),
                debit: debit.clone(),
                credit: credit.clone(),
                amount,
                explanation: format!("{explanation} {}", record.name),
                kind: kind.to_owned(),
            };
        let kind = crate::treasury::kind_of(account);
        let payment = insert_entry(
            &tx,
            &new(&record.account, account, amount, "Plată diurnă", kind),
            None,
        )?;
        tx.execute(
            "INSERT INTO per_diem_payment VALUES (?1, ?2)",
            [id, payment],
        )?;
        let spent = amount.min(free);
        if !spent.is_zero() {
            let travel: Symbol = TRAVEL_EXPENSE.parse()?;
            self.check_pair(&travel, &record.account)?;
            let expense = insert_entry(
                &tx,
                &new(
                    &travel,
                    &record.account,
                    spent,
                    "Diurnă neimpozabilă",
                    "Deconturi",
                ),
                None,
            )?;
            tx.execute(
                "INSERT INTO per_diem_payment VALUES (?1, ?2)",
                [id, expense],
            )?;
            tx.execute(
                "INSERT INTO per_diem_expense VALUES (?1, ?2)",
                [payment, expense],
            )?;
        }
        tx.execute(
            "UPDATE per_diem SET paid_on = coalesce(paid_on, ?2) WHERE id = ?1",
            params![id, date],
        )?;
        log(
            &tx,
            actor,
            "plată diurnă",
            &format!("{} {amount}", record.name),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Puts the taxable per diem that the employee was paid in the month on the payroll of
    /// that month, as `Diurnă impozabilă`. Repeating it gives the same amount.
    pub fn per_diem_to_payroll(&mut self, actor: &Actor, id: i64) -> Result<Money> {
        let record = self.per_diem(id)?;
        if record.amounts.taxable.is_zero() {
            return Err(Error::Rule("Diurna nu are parte impozabilă".to_owned()));
        }
        let month = Month::of(record.paid_on.ok_or(Error::MissingField("Data plății"))?);
        let amount: Money = self.conn.query_row(
            "SELECT coalesce(sum(taxable), 0) FROM per_diem
                 WHERE employee = ?1 AND substr(paid_on, 1, 7) = ?2",
            params![record.employee, month.to_string()],
            |r| r.get(0),
        )?;
        // Salary amounts are whole lei.
        let amount = Money::from_bani(amount.scaled(1, 100)?.bani() * 100);
        let payroll = self
            .payrolls()?
            .into_iter()
            .find(|p| p.month == month)
            .ok_or_else(|| {
                Error::Rule(format!(
                    "Nu există stat de salarii pentru {}. Creați-l, apoi repetați",
                    month.title()
                ))
            })?;
        let line = self
            .payroll_lines(payroll.id)?
            .into_iter()
            .find(|l| l.employee == record.employee)
            .ok_or_else(|| Error::Rule("Salariatul nu este în statul lunii".to_owned()))?;
        // `Transmite diurna impozabilă în stat ca sumă netă`: the gross value that raises
        // the net pay by the per diem.
        let amount = if self.payroll_options()?.per_diem_net {
            let wanted = ItemRequest {
                item: TAXABLE_ITEM,
                kind: None,
                percent: None,
                net: Some(amount),
            };
            self.pay_item_value(payroll.id, record.employee, &wanted)?
        } else {
            amount
        };
        let present = line.input.items[TAXABLE_ITEM];
        let mut replaced = if present.is_zero() || present == amount {
            String::new()
        } else {
            format!(" Suma de {present} lei din stat se înlocuiește.")
        };
        // What the cash already gave above the free part would be paid a second time.
        let over: Money = self
            .per_diems(
                month.first_day() - chrono::Months::new(12),
                month.last_day(),
            )?
            .iter()
            .filter(|d| d.employee == record.employee && d.paid_on.map(Month::of) == Some(month))
            .map(|d| (d.paid - d.amounts.exempt).max(Money::ZERO))
            .sum();
        if !over.is_zero() {
            replaced.push_str(&format!(
                " Din diurnă s-au plătit deja {over} lei peste partea neimpozabilă: salariul îi \
                 plătește a doua oară, iar suma rămâne de recuperat de pe contul 542."
            ));
        }
        actor.confirm(format!(
            "Treceți diurna impozabilă de {amount} lei în statul de salarii din {}?{replaced}",
            month.title()
        ))?;
        let mut input = line.input;
        input.items[TAXABLE_ITEM] = amount;
        self.save_payroll_line(actor, payroll.id, record.employee, &input)?;
        Ok(amount)
    }
}

fn base_salary(employee: &Employee, working_days: i64) -> Result<Money> {
    let salary = match employee.salary_kind {
        SalaryKind::Monthly | SalaryKind::Plan => employee.salary,
        SalaryKind::Hourly => employee
            .hourly
            .scaled(i64::from(employee.daily_hours) * working_days, 1)?,
    };
    if salary <= Money::ZERO {
        return Err(Error::Rule(
            "Salariatul nu are salariu de bază. Completați-l în Salariați".to_owned(),
        ));
    }
    Ok(salary)
}

const PER_DIEMS: &str = "SELECT d.*, trim(e.name || ' ' || e.first_name) AS person,
    (SELECT coalesce(sum(n.amount), 0) FROM per_diem_payment p JOIN entry n ON n.id = p.entry
     WHERE p.per_diem = d.id AND n.debit = d.account) AS paid
    FROM per_diem d JOIN employee e ON e.id = d.employee";

fn per_diem_from_row(r: &Row<'_>) -> rusqlite::Result<PerDiem> {
    let departure: String = r.get("departure")?;
    let arrival: String = r.get("arrival")?;
    let hours = match (moment(&departure), moment(&arrival)) {
        (Ok(from), Ok(to)) => (to - from).num_hours(),
        _ => 0,
    };
    Ok(PerDiem {
        id: r.get("id")?,
        employee: r.get("employee")?,
        name: r.get("person")?,
        country: r.get("country")?,
        currency: r.get("currency")?,
        departure,
        arrival,
        rate: r.get("rate")?,
        amounts: PerDiemAmounts {
            hours,
            half_days: r.get("half_days")?,
            legal: r.get("legal")?,
            granted: r.get("granted")?,
            total: r.get("total")?,
            exempt: r.get("exempt")?,
            taxable: r.get("taxable")?,
        },
        account: r.get("account")?,
        paid_on: r.get("paid_on")?,
        paid: r.get("paid")?,
        purpose: r.get("purpose")?,
        destination: r.get("destination")?,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn halves(from: &str, to: &str, home: bool) -> i64 {
        let months = days(moment(from).unwrap(), moment(to).unwrap(), home).unwrap();
        months.iter().map(|(_, h)| h).sum()
    }

    #[test]
    fn days_are_blocks_of_24_hours() {
        let start = "2026-03-02T08:00";
        assert_eq!(halves(start, "2026-03-02T19:59", true), 0);
        assert_eq!(halves(start, "2026-03-02T20:00", true), 2);
        assert_eq!(halves(start, "2026-03-04T08:00", true), 4);
        assert_eq!(halves(start, "2026-03-02T20:00", false), 1);
        assert_eq!(halves(start, "2026-03-02T20:01", false), 2);
        assert_eq!(halves(start, "2026-03-03T09:00", false), 3);
        let split = days(
            moment("2026-03-31T08:00").unwrap(),
            moment("2026-04-02T08:00").unwrap(),
            true,
        )
        .unwrap();
        assert_eq!(split.len(), 2);
    }

    #[test]
    fn legal_rates_follow_their_dates() {
        let rate =
            |country, date: &str| legal_rate(country, date.parse().unwrap()).map(|r| r.amount);
        assert_eq!(rate(HOME, "2023-03-31").unwrap().to_string(), "20.00");
        assert_eq!(rate(HOME, "2023-04-01").unwrap().to_string(), "23.00");
        assert_eq!(rate("Germania", "2026-01-01").unwrap().to_string(), "35.00");
        assert!(rate("Germania", "2024-01-01").is_err());
        assert_eq!(legal_rates().len(), 168);
    }
}
