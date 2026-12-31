//! Zilieri, drepturi de autor, arendă and sports contracts: the register of days and
//! income, the statement of a month, its entries and payments. The rates by date are in
//! `data/income-rules.tsv`.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, Days, NaiveDate};
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::decimal::{Percent, Quantity};
use crate::employee::{Contract, Employee, whole_lei};
use crate::ledger::{Actor, Entry, Header, Ledger, NewEntry, Side, insert_entry, log, put_setting};
use crate::money::Money;
use crate::payroll::{Due, PaymentProposal, PayrollPayment};
use crate::period::Month;
use crate::salary::{age, birth_date, share};
use crate::tax::Regime;
use crate::treasury::kind_of;
use crate::{Error, Result};

const RULES: &str = include_str!("../data/income-rules.tsv");
const FIRST_MONTH: &str = "2025-01";

/// A day of the register of day labourers, or the date on which other income was earned.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IncomeRecord {
    pub id: i64,
    pub employee: i64,
    pub date: Option<NaiveDate>,
    /// Only for a day labourer.
    pub hours: u32,
    /// `Brut/oră` of a day labourer. With it and the hours the gross amount can be left out.
    pub hourly: Option<Money>,
    pub gross: Money,
    /// The income on which the payer withholds CAS, where the contract says so.
    pub cas_base: Money,
    /// The same for CASS, for copyright and lease.
    pub cass_base: Money,
    pub note: String,
    /// `Locul desfășurării activității` of a day labourer.
    pub place: String,
}

/// An entry of the register with what the person gets of it.
#[derive(Debug, Clone, Serialize)]
pub struct RegisterRow {
    #[serde(flatten)]
    pub record: IncomeRecord,
    /// Empty for a month whose rules the program does not have.
    pub net: Option<Money>,
}

#[derive(Debug, Clone, Serialize)]
pub struct IncomePayroll {
    pub id: i64,
    pub month: Month,
    pub payment_date: NaiveDate,
    pub validated: bool,
    pub gross: Money,
    pub cas: Money,
    pub cass: Money,
    pub tax: Money,
    pub net: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct IncomeLine {
    pub employee: i64,
    pub code: String,
    pub name: String,
    pub first_name: String,
    pub kind: Contract,
    pub date: NaiveDate,
    pub hours: u32,
    pub gross: Money,
    /// The flat expenses taken off before the tax.
    pub expense: Money,
    pub cas_base: Money,
    pub cass_base: Money,
    pub cas: Money,
    pub cass: Money,
    /// The base of the tax.
    pub base: Money,
    pub tax: Money,
    pub net: Money,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IncomeAccounts {
    pub expense: Symbol,
    pub payable: Symbol,
    pub tax: Symbol,
    pub cas: Symbol,
    pub cass: Symbol,
}

/// What is declared on declaration 112 for these contracts.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct IncomeObligation {
    pub code: &'static str,
    pub name: &'static str,
    pub amount: Money,
}

struct Rule {
    expense: Percent,
    tax: Percent,
    cas: Percent,
    cass: Percent,
}

pub const OTHER_KINDS: [Contract; 5] = [
    Contract::DayLabourer,
    Contract::Copyright,
    Contract::Lease,
    Contract::Sports,
    Contract::Association,
];

fn key(kind: Contract) -> &'static str {
    match kind {
        Contract::DayLabourer => "day_labourer",
        Contract::Copyright => "copyright",
        Contract::Lease => "lease",
        Contract::Association => "association",
        _ => "sports",
    }
}

/// The codes of the obligations of declaration 112: tax, CAS and CASS.
fn obligation_codes(kind: Contract, regime: Regime) -> [(&'static str, &'static str); 3] {
    match kind {
        Contract::Association if regime == Regime::Profit => [
            ("622", "Impozit pe venitul din asocieri (titlul II)"),
            ("", ""),
            ("471", "CASS din asocieri (titlul II)"),
        ],
        Contract::Association => [
            ("623", "Impozit pe venitul din asocieri (titlul III)"),
            ("", ""),
            ("464", "CASS din asocieri (titlul III)"),
        ],
        Contract::DayLabourer => [
            ("602", "Impozit pe salarii și asimilate (zilieri)"),
            ("412", "CAS datorată de asigurați (zilieri)"),
            ("", ""),
        ],
        Contract::Copyright => [
            ("611", "Impozit pe drepturi de proprietate intelectuală"),
            ("451", "CAS din drepturi de proprietate intelectuală"),
            ("461", "CASS din drepturi de proprietate intelectuală"),
        ],
        Contract::Lease => [
            ("619", "Impozit pe arendarea bunurilor agricole"),
            ("", ""),
            ("469", "CASS din arendarea bunurilor agricole"),
        ],
        _ => [
            ("625", "Impozit pe contracte de activitate sportivă"),
            ("473", "CAS din contracte de activitate sportivă"),
            ("474", "CASS din contracte de activitate sportivă"),
        ],
    }
}

fn lines(tag: &str) -> impl Iterator<Item = Vec<&'static str>> + '_ {
    RULES
        .lines()
        .filter(move |l| l.split('\t').next() == Some(tag))
        .map(|l| l.split('\t').skip(1).collect())
}

fn rule(kind: Contract, month: Month) -> Result<Rule> {
    let mut found = None;
    for fields in lines("rule") {
        if let [known, since, expense, tax, cas, cass] = fields[..]
            && known == key(kind)
            && since.parse::<Month>()? <= month
        {
            found = Some(Rule {
                expense: expense.parse()?,
                tax: tax.parse()?,
                cas: cas.parse()?,
                cass: cass.parse()?,
            });
        }
    }
    found.ok_or(Error::Refused(
        "Programul are regulile acestor venituri de la 1 ianuarie 2025",
    ))
}

/// The minimum wage of one hour.
fn hourly_minimum(month: Month) -> Result<Quantity> {
    let mut found = None;
    for fields in lines("hourly") {
        if let [since, value] = fields[..]
            && since.parse::<Month>()? <= month
        {
            found = Some(value.parse()?);
        }
    }
    found.ok_or(Error::Refused(
        "Nu există salariul minim pe oră pentru luna aleasă",
    ))
}

fn limit(name: &str) -> Result<u32> {
    lines("limit")
        .find(|f| f.first() == Some(&name))
        .and_then(|f| f.get(1)?.parse().ok())
        .ok_or(Error::InvalidPeriod)
}

fn percent(amount: Money, percent: Percent) -> Result<Money> {
    share(amount, percent.units(), 10_000)
}

fn record_from_row(row: &Row<'_>) -> rusqlite::Result<IncomeRecord> {
    Ok(IncomeRecord {
        id: row.get("id")?,
        employee: row.get("employee")?,
        date: row.get("date")?,
        hours: row.get("hours")?,
        gross: row.get("gross")?,
        cas_base: row.get("cas_base")?,
        cass_base: row.get("cass_base")?,
        note: row.get("note")?,
        hourly: row.get("hourly")?,
        place: row.get("place")?,
    })
}

impl Ledger {
    pub fn income_records(&self) -> Result<Vec<IncomeRecord>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT * FROM income_record ORDER BY employee, date, id")?;
        let rows = statement.query_map([], record_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A record of a validated statement stays as it is.
    fn require_open_record(&self, actor: &Actor, employee: i64, date: NaiveDate) -> Result<()> {
        self.check_date(actor, date)?;
        let booked = "SELECT 1 FROM income_line l JOIN income_payroll p ON p.id = l.payroll
                      WHERE l.employee = ?1 AND p.month = ?2 AND p.validated";
        if self
            .conn
            .prepare(booked)?
            .exists(params![employee, Month::of(date).to_string()])?
        {
            return Err(Error::Refused(
                "Luna este într-un borderou validat. Devalidați-l mai întâi",
            ));
        }
        Ok(())
    }

    fn check_day(&self, actor: &Actor, who: &Employee, record: &IncomeRecord) -> Result<()> {
        let date = record.date.ok_or(Error::MissingField("Data"))?;
        if !(1..=12).contains(&record.hours) {
            return Err(Error::Refused(
                "Un zilier lucrează între 1 și 12 ore pe zi (L52/2011 art. 4)",
            ));
        }
        if !record.cas_base.is_zero() || !record.cass_base.is_zero() {
            return Err(Error::OutOfRange("Baza CAS sau CASS"));
        }
        if let Some(born) = birth_date(&who.cnp, date) {
            let years = age(born, date);
            if years < 15 {
                return Err(Error::Refused("Zilierul trebuie să aibă cel puțin 15 ani"));
            }
            if years < 18 && record.hours > 6 {
                return Err(Error::Refused(
                    "Un zilier minor lucrează cel mult 6 ore pe zi",
                ));
            }
        }
        let minimum = hourly_minimum(Month::of(date))?.units();
        if record.hourly.is_some_and(|h| h.bani() * 10 < minimum) {
            let shown = Money::from_bani((minimum + 9) / 10);
            return Err(Error::Rule(format!(
                "Remunerația brută pe oră nu poate fi mai mică de {shown} lei"
            )));
        }
        // Not under 8 hours of pay, at the minimum wage of an hour.
        let paid_hours = i64::from(record.hours.max(8));
        let lowest = minimum * paid_hours;
        if record.gross.bani().saturating_mul(10) < lowest {
            return Err(Error::Refused(
                "Remunerația este sub salariul minim pe oră pentru cel puțin 8 ore",
            ));
        }
        let mut days: Vec<NaiveDate> = self
            .income_records()?
            .into_iter()
            .filter(|r| r.employee == who.id && r.id != record.id)
            .filter_map(|r| r.date)
            .collect();
        if days.contains(&date) {
            return Err(Error::Refused("Ziua este deja în registru"));
        }
        days.push(date);
        days.sort_unstable();
        let in_year = u32::try_from(days.iter().filter(|d| d.year() == date.year()).count())
            .map_err(|_| Error::TooLarge)?;
        if in_year > limit("year_days_agriculture")? {
            return Err(Error::Refused(
                "Zilierul depășește 180 de zile într-un an la același beneficiar",
            ));
        }
        let mut run = 1;
        let mut longest = 1;
        for pair in days.windows(2) {
            run = if pair[0].checked_add_days(Days::new(1)) == Some(pair[1]) {
                run + 1
            } else {
                1
            };
            longest = longest.max(run);
        }
        if longest > limit("consecutive_days")? {
            return Err(Error::Refused(
                "Un zilier nu poate lucra mai mult de 25 de zile calendaristice la rând",
            ));
        }
        if in_year > limit("year_days")? {
            actor.confirm(
                "Zilierul depășește 90 de zile în an. Este permis numai în agricultură și \
                 domeniile asimilate (L52/2011 art. 4 (4)). Continuați?"
                    .to_owned(),
            )?;
        }
        Ok(())
    }

    pub fn save_income_record(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        record: &IncomeRecord,
    ) -> Result<IncomeRecord> {
        let tx = self.write()?;
        let who = self.employee(record.employee)?;
        if who.contract.is_salary() {
            return Err(Error::Refused(
                "Înregistrările sunt pentru zilieri, drepturi de autor, arendă și sportivi",
            ));
        }
        let date = record.date.ok_or(Error::MissingField("Data"))?;
        let mut saved = IncomeRecord {
            id: id.unwrap_or_default(),
            place: record.place.trim().to_owned(),
            ..record.clone()
        };
        if let Some(hourly) = saved.hourly {
            if who.contract != Contract::DayLabourer || hourly <= Money::ZERO {
                return Err(Error::OutOfRange("Brut/oră"));
            }
            // The amounts of the register are whole lei.
            let gross = share(hourly, saved.hours.into(), 1)?;
            if saved.gross.is_zero() {
                saved.gross = gross;
            } else if saved.gross != gross {
                return Err(Error::Rule(format!(
                    "{} ore a câte {hourly} lei înseamnă {gross} lei, nu {}",
                    saved.hours, saved.gross
                )));
            }
        }
        if !saved.place.is_empty() && who.contract != Contract::DayLabourer {
            return Err(Error::OutOfRange("Locul desfășurării activității"));
        }
        let saved = saved;
        for (amount, field) in [
            (saved.gross, "Suma brută"),
            (saved.cas_base, "Baza CAS"),
            (saved.cass_base, "Baza CASS"),
        ] {
            whole_lei(amount, field)?;
        }
        if saved.gross.is_zero() {
            return Err(Error::MissingField("Suma brută"));
        }
        if who.hired.is_none_or(|h| date < h) || who.last_day.is_some_and(|l| date > l) {
            return Err(Error::Refused("Data este în afara contractului"));
        }
        if who.contract == Contract::DayLabourer {
            self.check_day(actor, &who, &saved)?;
        } else {
            if saved.hours != 0 {
                return Err(Error::OutOfRange("Ore"));
            }
            let rule = rule(who.contract, Month::of(date))?;
            let net = saved.gross - percent(saved.gross, rule.expense)?;
            let too_high = |base: Money| base > net;
            if too_high(saved.cas_base) || too_high(saved.cass_base) {
                return Err(Error::Refused(
                    "Baza CAS sau CASS este mai mare decât venitul",
                ));
            }
            if who.contract == Contract::Lease && !saved.cas_base.is_zero() {
                return Err(Error::Refused("Pentru arendă nu se datorează CAS"));
            }
            if who.contract == Contract::Sports && !saved.cass_base.is_zero() {
                return Err(Error::Refused(
                    "La contractele sportive CASS se calculează de program",
                ));
            }
        }
        if let Some(id) = id {
            let old = self
                .income_records()?
                .into_iter()
                .find(|r| r.id == id)
                .ok_or(Error::UnknownRecord("Înregistrarea"))?;
            self.require_open_record(actor, old.employee, old.date.ok_or(Error::InvalidPeriod)?)?;
        }
        self.require_open_record(actor, saved.employee, date)?;
        tx.execute(
            "INSERT INTO income_record VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT (id) DO UPDATE SET employee = ?2, date = ?3, hours = ?4, gross = ?5,
                 cas_base = ?6, cass_base = ?7, note = ?8, hourly = ?9, place = ?10",
            params![
                id,
                saved.employee,
                date,
                saved.hours,
                saved.gross,
                saved.cas_base,
                saved.cass_base,
                saved.note,
                saved.hourly,
                saved.place
            ],
        )?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        log(
            &tx,
            actor,
            "salvare venit alt contract",
            &format!("{} {date}", who.code),
        )?;
        tx.commit()?;
        Ok(IncomeRecord { id, ..saved })
    }

    pub fn delete_income_record(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let old = self
            .income_records()?
            .into_iter()
            .find(|r| r.id == id)
            .ok_or(Error::UnknownRecord("Înregistrarea"))?;
        self.require_open_record(actor, old.employee, old.date.ok_or(Error::InvalidPeriod)?)?;
        tx.execute("DELETE FROM income_record WHERE id = ?1", [id])?;
        log(&tx, actor, "ștergere venit alt contract", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }

    pub fn income_accounts(&self, kind: Contract) -> Result<IncomeAccounts> {
        let saved = self.setting(&format!("income.accounts.{}", key(kind)))?;
        let common = self.payroll_settings()?.accounts;
        // Without accounts of its own a kind takes those of `Configurare salarii`.
        let default = [
            &common.other_expense,
            &common.other_payable,
            &common.other_tax,
            &common.cas,
            &common.cass,
        ]
        .map(Symbol::as_str)
        .join(" ");
        let text = saved.as_deref().unwrap_or(&default);
        let all: Vec<Symbol> = text
            .split_whitespace()
            .map(str::parse)
            .collect::<Result<_>>()?;
        let Ok([expense, payable, tax, cas, cass]) = <[Symbol; 5]>::try_from(all) else {
            return Err(Error::Refused("Conturile nu sunt complete"));
        };
        Ok(IncomeAccounts {
            expense,
            payable,
            tax,
            cas,
            cass,
        })
    }

    pub fn save_income_accounts(
        &mut self,
        actor: &Actor,
        kind: Contract,
        accounts: &IncomeAccounts,
    ) -> Result<()> {
        if kind.is_salary() {
            return Err(Error::OutOfRange("Tip contract"));
        }
        let all = [
            &accounts.expense,
            &accounts.payable,
            &accounts.tax,
            &accounts.cas,
            &accounts.cass,
        ];
        for account in all {
            self.account(account)?;
        }
        let text = all.map(Symbol::as_str).join(" ");
        let tx = self.write()?;
        put_setting(&tx, &format!("income.accounts.{}", key(kind)), &text)?;
        log(&tx, actor, "conturi alte venituri", key(kind))?;
        tx.commit()?;
        Ok(())
    }

    pub fn income_payrolls(&self) -> Result<Vec<IncomePayroll>> {
        let mut statement = self
            .conn
            .prepare("SELECT id FROM income_payroll ORDER BY month")?;
        let ids: Vec<i64> = statement
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        ids.into_iter().map(|id| self.income_payroll(id)).collect()
    }

    pub fn income_payroll(&self, id: i64) -> Result<IncomePayroll> {
        let (month, payment_date, validated): (String, NaiveDate, bool) = self
            .conn
            .query_row(
                "SELECT month, payment_date, validated FROM income_payroll WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Borderoul"))?;
        let lines = self.income_lines(id)?;
        let sum = |pick: fn(&IncomeLine) -> Money| lines.iter().map(pick).sum();
        Ok(IncomePayroll {
            id,
            month: month.parse()?,
            payment_date,
            validated,
            gross: sum(|l| l.gross),
            cas: sum(|l| l.cas),
            cass: sum(|l| l.cass),
            tax: sum(|l| l.tax),
            net: sum(|l| l.net),
        })
    }

    pub fn income_lines(&self, payroll: i64) -> Result<Vec<IncomeLine>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT l.*, e.code, e.name, e.first_name FROM income_line l
             JOIN employee e ON e.id = l.employee WHERE l.payroll = ?1
             ORDER BY l.kind, e.code, l.date",
        )?;
        let rows = statement.query_map([payroll], |r| {
            Ok(IncomeLine {
                employee: r.get("employee")?,
                code: r.get("code")?,
                name: r.get("name")?,
                first_name: r.get("first_name")?,
                kind: r.get("kind")?,
                date: r.get("date")?,
                hours: r.get("hours")?,
                gross: r.get("gross")?,
                expense: r.get("expense")?,
                cas_base: r.get("cas_base")?,
                cass_base: r.get("cass_base")?,
                cas: r.get("cas")?,
                cass: r.get("cass")?,
                base: r.get("base")?,
                tax: r.get("tax")?,
                net: r.get("net")?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The register of one person, or of all, with the net amount of each entry. The net is
    /// the one of the statement of the month, computed in the same place.
    pub fn income_register(&self, employee: Option<i64>) -> Result<Vec<RegisterRow>> {
        let mut records = self.income_records()?;
        records.retain(|r| employee.is_none_or(|id| r.employee == id));
        let first: Month = FIRST_MONTH.parse()?;
        let months = records.iter().filter_map(|r| r.date.map(Month::of));
        let months: BTreeSet<Month> = months.filter(|m| *m >= first).collect();
        let mut net = BTreeMap::new();
        for month in months {
            for (record, line) in self.compute_records(month, employee)? {
                net.insert(record, line.net);
            }
        }
        Ok(records
            .into_iter()
            .map(|record| RegisterRow {
                net: net.get(&record.id).copied(),
                record,
            })
            .collect())
    }

    /// The lines of a month, computed from the register.
    fn compute_income(&self, month: Month) -> Result<Vec<IncomeLine>> {
        let lines = self.compute_records(month, None)?.into_iter();
        Ok(lines.map(|(_, line)| line).collect())
    }

    /// The lines of a month for one person or all, each with the entry it comes from; zero for
    /// the salary of who has none.
    fn compute_records(&self, month: Month, only: Option<i64>) -> Result<Vec<(i64, IncomeLine)>> {
        let records = self.income_records()?;
        let (first, last) = (month.first_day(), month.last_day());
        let mut result = Vec::new();
        for who in self.employees()? {
            if who.contract.is_salary() || only.is_some_and(|id| id != who.id) {
                continue;
            }
            let mut mine: Vec<(NaiveDate, IncomeRecord)> = records
                .iter()
                .filter(|r| r.employee == who.id)
                .filter_map(|r| Some((r.date?, r.clone())))
                .filter(|(date, _)| (first..=last).contains(date))
                .collect();
            let works =
                who.hired.is_some_and(|h| h <= last) && who.last_day.is_none_or(|l| l >= first);
            // Without entries in the register the month is paid as `Salariu brut` says.
            if mine.is_empty() && works && !who.salary.is_zero() {
                let date = who.last_day.map_or(last, |l| l.min(last));
                let from = who.hired.map_or(first, |h| h.max(first));
                let worked = self.working_days(month)?;
                let days = worked.iter().filter(|d| (from..=date).contains(d)).count();
                mine.push((
                    date,
                    IncomeRecord {
                        hours: match who.contract {
                            Contract::DayLabourer => u32::try_from(days * 8).unwrap_or(0),
                            _ => 0,
                        },
                        gross: who.salary,
                        ..IncomeRecord::default()
                    },
                ));
            }
            if mine.is_empty() {
                continue;
            }
            let mut rule = rule(who.contract, month)?;
            if who.contract == Contract::Association && self.regime_of(month)? == Regime::Micro {
                rule.tax = Percent::from_units(i64::from(self.tax_settings()?.micro_rate) * 100);
            }
            // CASS of sports contracts stops at a yearly base.
            let mut sports_left = if who.contract == Contract::Sports {
                let wages = i64::from(limit("sports_cass_wages")?);
                let cap = Money::from_bani(self.minimum_wage(month)?.bani() * wages);
                let used: Money = self.conn.query_row(
                    "SELECT coalesce(sum(l.cass_base), 0) FROM income_line l
                     JOIN income_payroll p ON p.id = l.payroll
                     WHERE l.employee = ?1 AND p.month < ?2 AND p.month >= ?3",
                    params![who.id, month.to_string(), format!("{:04}-01", month.year())],
                    |r| r.get(0),
                )?;
                (cap - used).max(Money::ZERO)
            } else {
                Money::ZERO
            };
            for (date, record) in mine {
                let gross = record.gross;
                let expense = percent(gross, rule.expense)?;
                let (cas_base, cass_base) = match who.contract {
                    Contract::DayLabourer => (gross, Money::ZERO),
                    Contract::Sports => {
                        let base = gross.min(sports_left);
                        sports_left -= base;
                        (record.cas_base, base)
                    }
                    _ => (record.cas_base, record.cass_base),
                };
                let cas_base = if who.cas_due { cas_base } else { Money::ZERO };
                let cass_base = if who.no_health {
                    Money::ZERO
                } else {
                    cass_base
                };
                let cas = percent(cas_base, rule.cas)?;
                let cass = percent(cass_base, rule.cass)?;
                // Art. 72 (4) and 84 (8) tax the net income; art. 68^1 (3) takes off CASS,
                // and a day labourer is taxed like a salary.
                let base = match who.contract {
                    Contract::DayLabourer => gross - cas,
                    Contract::Sports => gross - cass,
                    _ => gross - expense,
                };
                let base = if who.taxed {
                    base.max(Money::ZERO)
                } else {
                    Money::ZERO
                };
                let tax = percent(base, rule.tax)?;
                let line = IncomeLine {
                    employee: who.id,
                    code: who.code.clone(),
                    name: who.name.clone(),
                    first_name: who.first_name.clone(),
                    kind: who.contract,
                    date,
                    hours: record.hours,
                    gross,
                    expense,
                    cas_base,
                    cass_base,
                    cas,
                    cass,
                    base,
                    tax,
                    net: gross - cas - cass - tax,
                };
                result.push((record.id, line));
            }
        }
        Ok(result)
    }

    fn load_income(&self, tx: &Transaction<'_>, id: i64, month: Month) -> Result<()> {
        tx.execute("DELETE FROM income_line WHERE payroll = ?1", [id])?;
        let lines = self.compute_income(month)?;
        for (position, l) in (0_i64..).zip(&lines) {
            tx.execute(
                "INSERT INTO income_line VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11,
                     ?12, ?13, ?14, ?15)",
                params![
                    id,
                    position,
                    l.employee,
                    l.kind,
                    l.date,
                    l.hours,
                    l.gross,
                    l.expense,
                    l.cas_base,
                    l.cass_base,
                    l.cas,
                    l.cass,
                    l.base,
                    l.tax,
                    l.net
                ],
            )?;
        }
        Ok(())
    }

    /// The statement of a month. It is paid on the last day unless a date is given.
    pub fn create_income_payroll(
        &mut self,
        actor: &Actor,
        month: Month,
        payment_date: Option<NaiveDate>,
    ) -> Result<IncomePayroll> {
        let tx = self.write()?;
        if month < FIRST_MONTH.parse()? {
            return Err(Error::Refused(
                "Borderourile se calculează de la 1 ianuarie 2025",
            ));
        }
        self.check_date(actor, month.last_day())?;
        if tx
            .prepare("SELECT 1 FROM income_payroll WHERE month = ?1")?
            .exists([month.to_string()])?
        {
            return Err(Error::Refused(
                "Există deja un borderou pentru această lună",
            ));
        }
        let payment_date = payment_date.unwrap_or(month.last_day());
        if payment_date < month.first_day() {
            return Err(Error::OutOfRange("Data plății"));
        }
        tx.execute(
            "INSERT INTO income_payroll (month, payment_date) VALUES (?1, ?2)",
            params![month.to_string(), payment_date],
        )?;
        let id = tx.last_insert_rowid();
        self.load_income(&tx, id, month)?;
        log(
            &tx,
            actor,
            "adăugare borderou alte venituri",
            &month.to_string(),
        )?;
        tx.commit()?;
        self.income_payroll(id)
    }

    fn open_income(&self, actor: &Actor, id: i64) -> Result<IncomePayroll> {
        let payroll = self.income_payroll(id)?;
        if payroll.validated {
            return Err(Error::Validated(format!("borderou {}", payroll.month)));
        }
        self.check_date(actor, payroll.month.last_day())?;
        Ok(payroll)
    }

    pub fn refresh_income_payroll(&mut self, actor: &Actor, id: i64) -> Result<IncomePayroll> {
        let tx = self.write()?;
        let payroll = self.open_income(actor, id)?;
        self.load_income(&tx, id, payroll.month)?;
        log(
            &tx,
            actor,
            "actualizare borderou alte venituri",
            &payroll.month.to_string(),
        )?;
        tx.commit()?;
        self.income_payroll(id)
    }

    pub fn delete_income_payroll(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let payroll = self.open_income(actor, id)?;
        tx.execute("DELETE FROM income_payroll WHERE id = ?1", [id])?;
        log(
            &tx,
            actor,
            "ștergere borderou alte venituri",
            &payroll.month.to_string(),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The number of the payroll of the month, as the reference program books these incomes with it.
    fn income_document(&self, month: Month) -> Result<String> {
        let number: Option<i64> = self
            .conn
            .query_row(
                "SELECT number FROM payroll WHERE month = ?1",
                [month.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(match number {
            Some(number) => number.to_string(),
            None => format!("BV{month}"),
        })
    }

    /// Whether the payroll of employees of a month is validated. `None` without one.
    fn salary_payroll(&self, month: Month) -> Result<Option<bool>> {
        Ok(self
            .conn
            .query_row(
                "SELECT validated FROM payroll p WHERE month = ?1
                 AND EXISTS (SELECT 1 FROM payroll_line WHERE payroll = p.id)",
                [month.to_string()],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Whether the month has income of other persons and no statement for it yet.
    pub(crate) fn income_without_statement(&self, month: Month) -> Result<bool> {
        Ok(self.income_of_month(month)?.is_none() && !self.compute_income(month)?.is_empty())
    }

    /// The statement of a month and whether it is validated.
    pub fn income_of_month(&self, month: Month) -> Result<Option<(i64, bool)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, validated FROM income_payroll WHERE month = ?1",
                [month.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// Whether the statement is booked in the note of a payroll.
    fn income_is_joint(&self, id: i64) -> Result<bool> {
        Ok(self
            .conn
            .prepare("SELECT 1 FROM payroll_income WHERE statement = ?1")?
            .exists([id])?)
    }

    fn income_is_paid(&self, id: i64) -> Result<bool> {
        Ok(self
            .conn
            .prepare("SELECT 1 FROM income_payment WHERE payroll = ?1")?
            .exists([id])?)
    }

    /// Books the statement on its own. A month with a payroll of employees books both in
    /// one note, so there the statement is validated with the payroll.
    pub fn validate_income_payroll(&mut self, actor: &Actor, id: i64) -> Result<Vec<Entry>> {
        let tx = self.write()?;
        let payroll = self.open_income(actor, id)?;
        if self.salary_payroll(payroll.month)?.is_some() {
            return Err(Error::Refused(
                "Luna are stat de salarii: borderoul se validează odată cu statul (State \
                 salarii, Validez). Dacă statul este validat, devalidați-l întâi",
            ));
        }
        // The figures are computed again first, so none is stale.
        self.load_income(&tx, id, payroll.month)?;
        if self.income_lines(id)?.is_empty() {
            return Err(Error::Refused("Borderoul nu are linii"));
        }
        self.book_income(&tx, actor, id, payroll.month)?;
        tx.commit()?;
        self.income_entries(id)
    }

    /// The part of the other persons in the note of a payroll of employees, inside its
    /// transaction. A statement that was booked on its own before moves into the note,
    /// unless it is already paid.
    pub(crate) fn income_into_payroll(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        payroll: i64,
        month: Month,
    ) -> Result<()> {
        let Some((id, validated)) = self.income_of_month(month)? else {
            return Ok(());
        };
        if validated {
            if self.income_is_paid(id)? {
                return Ok(());
            }
            tx.execute(
                "DELETE FROM entry WHERE id IN (SELECT entry FROM income_entry WHERE payroll = ?1)",
                [id],
            )?;
        } else {
            self.load_income(tx, id, month)?;
            if self.income_lines(id)?.is_empty() {
                return Ok(());
            }
        }
        self.book_income(tx, actor, id, month)?;
        tx.execute("INSERT INTO payroll_income VALUES (?1, ?2)", [payroll, id])?;
        Ok(())
    }

    /// Undoes the statement of a month together with the payroll of employees.
    pub(crate) fn income_out_of_payroll(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        month: Month,
    ) -> Result<()> {
        let Some((id, true)) = self.income_of_month(month)? else {
            return Ok(());
        };
        if !self.income_is_joint(id)? {
            return Ok(());
        }
        if self.income_is_paid(id)? {
            return Err(Error::Refused(
                "Borderoul de alte venituri al lunii are plăți înregistrate. Ștergeți-le din \
                 casă sau din bancă",
            ));
        }
        self.unbook_income(tx, actor, id, month)?;
        tx.execute("DELETE FROM payroll_income WHERE statement = ?1", [id])?;
        Ok(())
    }

    /// Cod fiscal art. 174^1 (3) and 170 (3): from six minimum wages of net income in a year, by
    /// copyright, lease or an association, the payer withholds CASS on 6, 12 or 24 of them. The
    /// contract says how it is spread over the payments, so only its absence is asked about, and
    /// in December what is missing.
    fn confirm_health(&self, actor: &Actor, id: i64, month: Month) -> Result<()> {
        let wage = self.minimum_wage(Month::new(month.year(), 1)?)?;
        let rows = self
            .conn
            .prepare(
                "SELECT l.employee, sum(l.gross - l.expense), sum(l.cass_base)
                 FROM income_line l JOIN income_payroll p ON p.id = l.payroll
                 WHERE p.month BETWEEN ?1 AND ?2 AND l.kind IN ('copyright', 'lease', 'association')
                     AND l.employee IN (SELECT employee FROM income_line WHERE payroll = ?3)
                 GROUP BY l.employee ORDER BY l.employee",
            )?
            .query_map(
                params![format!("{:04}-01", month.year()), month.to_string(), id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?
            .collect::<rusqlite::Result<Vec<(i64, Money, Money)>>>()?;
        let mut missing = Vec::new();
        for (employee, net, held) in rows {
            let who = self.employee(employee)?;
            let Some(wages) = [24, 12, 6]
                .into_iter()
                .find(|n| net.bani() >= wage.bani() * n)
            else {
                continue;
            };
            let due = Money::from_bani(wage.bani() * wages);
            let last = month.first_day().month() == 12;
            if !who.no_health && (held.is_zero() || last && held < due) {
                missing.push(format!(
                    "{} {}: venit net {net} lei în {}, bază CASS {wages} salarii minime, {due} \
                     lei, reținută până acum la {held} lei",
                    who.name,
                    who.first_name,
                    month.year()
                ));
            }
        }
        if !missing.is_empty() {
            actor.confirm(format!(
                "Venitul net al anului a trecut de 6 salarii minime, deci plătitorul reține CASS \
                 și o declară în D112, dacă în contract nu este ales alt plătitor (Cod fiscal \
                 art. 174^1 alin. (3) și (4)). {}. Completați „Baza CASS” în registru. Validați \
                 fără ea?",
                missing.join("; ")
            ))?;
        }
        Ok(())
    }

    /// The entries of the computed lines: the gross amounts as expense, then what is withheld.
    fn book_income(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        id: i64,
        month: Month,
    ) -> Result<()> {
        self.confirm_health(actor, id, month)?;
        let lines = self.income_lines(id)?;
        let document = self.income_document(month)?;
        let entry = |debit: &Symbol, credit: &Symbol, amount, text: &str| NewEntry {
            date: month.last_day(),
            document: document.clone(),
            debit: debit.clone(),
            credit: credit.clone(),
            amount,
            explanation: text.to_owned(),
            kind: "Salarii".to_owned(),
        };
        let book = |new: NewEntry, header: Option<Header<'_>>| -> Result<i64> {
            self.check_pair(&new.debit, &new.credit)?;
            let entry = insert_entry(tx, &new, header)?;
            tx.execute("INSERT INTO income_entry VALUES (?1, ?2)", [id, entry])?;
            Ok(entry)
        };
        // All kinds are booked together, one entry for each pair of accounts.
        let mut expenses: Vec<(Symbol, Symbol, Money)> = Vec::new();
        let mut withheld: [Vec<(Symbol, Symbol, Money)>; 3] = Default::default();
        let add = |list: &mut Vec<(Symbol, Symbol, Money)>, debit: &Symbol, credit: &Symbol, m| {
            match list.iter_mut().find(|p| p.0 == *debit && p.1 == *credit) {
                Some(pair) => pair.2 += m,
                None => list.push((debit.clone(), credit.clone(), m)),
            }
        };
        for kind in OTHER_KINDS {
            let of = |pick: fn(&IncomeLine) -> Money| -> Money {
                lines.iter().filter(|l| l.kind == kind).map(pick).sum()
            };
            let gross = of(|l| l.gross);
            if gross.is_zero() {
                continue;
            }
            let a = self.income_accounts(kind)?;
            add(&mut expenses, &a.expense, &a.payable, gross);
            for (list, account, amount) in [
                (0, &a.cas, of(|l| l.cas)),
                (1, &a.cass, of(|l| l.cass)),
                (2, &a.tax, of(|l| l.tax)),
            ] {
                if !amount.is_zero() {
                    add(&mut withheld[list], &a.payable, account, amount);
                }
            }
        }
        for (debit, credit, amount) in &expenses {
            let text = "Ch. - dr. de autor/arendă/zilieri";
            book(entry(debit, credit, *amount, text), None)?;
        }
        let texts = [
            "CAS - dr. de autor/colaboratori",
            "CASS - dr. de autor/colaboratori",
            "Impozit - dr. de autor/arendă/zilieri",
        ];
        // One compound entry for each account of the persons.
        let mut debits: Vec<&Symbol> = Vec::new();
        for (debit, _, _) in withheld.iter().flatten() {
            if !debits.contains(&debit) {
                debits.push(debit);
            }
        }
        for debtor in debits {
            let mut compound = None;
            for (list, text) in withheld.iter().zip(texts) {
                for (debit, credit, amount) in list.iter().filter(|p| p.0 == *debtor) {
                    let header = Header {
                        compound,
                        side: Side::Debit,
                        explanation: "Rețineri - dr. de autor/arendă/zilieri",
                    };
                    let made = book(entry(debit, credit, *amount, text), Some(header))?;
                    compound.get_or_insert(made);
                }
            }
        }
        tx.execute(
            "UPDATE income_payroll SET validated = 1 WHERE id = ?1",
            [id],
        )?;
        log(
            tx,
            actor,
            "validare borderou alte venituri",
            &month.to_string(),
        )
    }

    pub fn devalidate_income_payroll(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let payroll = self.income_payroll(id)?;
        if !payroll.validated {
            return Err(Error::NotValidated(format!("borderou {}", payroll.month)));
        }
        self.check_date(actor, payroll.month.last_day())?;
        if self.income_is_joint(id)? {
            return Err(Error::Refused(
                "Borderoul se devalidează odată cu statul de salarii (State salarii, Devalidez)",
            ));
        }
        if self.income_is_paid(id)? {
            return Err(Error::Refused(
                "Borderoul are plăți înregistrate. Ștergeți-le din casă sau din bancă",
            ));
        }
        self.unbook_income(&tx, actor, id, payroll.month)?;
        tx.commit()?;
        Ok(())
    }

    fn unbook_income(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        id: i64,
        month: Month,
    ) -> Result<()> {
        tx.execute(
            "DELETE FROM entry WHERE id IN (SELECT entry FROM income_entry WHERE payroll = ?1)",
            [id],
        )?;
        tx.execute(
            "UPDATE income_payroll SET validated = 0 WHERE id = ?1",
            [id],
        )?;
        log(
            tx,
            actor,
            "devalidare borderou alte venituri",
            &month.to_string(),
        )
    }

    pub fn income_entries(&self, id: i64) -> Result<Vec<Entry>> {
        let mut statement = self.conn.prepare(
            "SELECT e.* FROM entry e JOIN income_entry i ON i.entry = e.id
             WHERE i.payroll = ?1 ORDER BY e.id",
        )?;
        let rows = statement.query_map([id], Entry::from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What a validated statement owes: the net amounts and each liability.
    pub fn income_due(&self, id: i64, date: Option<NaiveDate>) -> Result<PaymentProposal> {
        let payroll = self.income_payroll(id)?;
        if !payroll.validated {
            return Err(Error::NotValidated(format!("borderou {}", payroll.month)));
        }
        let date = date.unwrap_or(payroll.payment_date);
        let entries = self.income_entries(id)?;
        let payable: Vec<Symbol> = OTHER_KINDS
            .iter()
            .map(|&k| Ok(self.income_accounts(k)?.payable))
            .collect::<Result<_>>()?;
        let mut due: Vec<Due> = Vec::new();
        for entry in &entries {
            let row = match due.iter().position(|d| d.account == entry.credit) {
                Some(at) => &mut due[at],
                None => {
                    due.push(Due {
                        account: entry.credit.clone(),
                        text: format!("Plată - {}", entry.explanation),
                        balance: Money::ZERO,
                        total: Money::ZERO,
                        paid: Money::ZERO,
                    });
                    let last = due.len() - 1;
                    &mut due[last]
                }
            };
            row.total += entry.amount;
        }
        for row in &mut due {
            // What was withheld comes off the net amount of the persons.
            if payable.contains(&row.account) {
                row.total -= entries
                    .iter()
                    .filter(|e| e.debit == row.account)
                    .map(|e| e.amount)
                    .sum::<Money>();
            }
            let account = row.account.as_str();
            row.balance = -self
                .leaf_balances(date, |s| s.belongs_to(account))?
                .into_iter()
                .map(|(_, net)| net)
                .sum::<Money>();
            row.paid = self.conn.query_row(
                "SELECT coalesce(sum(e.amount), 0) FROM income_payment p
                 JOIN entry e ON e.id = p.entry WHERE p.payroll = ?1 AND e.debit = ?2",
                params![id, row.account],
                |r| r.get(0),
            )?;
        }
        due.retain(|d| !d.total.is_zero());
        Ok(PaymentProposal {
            date,
            document: self.income_document(payroll.month)?,
            lines: due,
        })
    }

    pub fn pay_income(&mut self, actor: &Actor, id: i64, new: &PayrollPayment) -> Result<()> {
        let tx = self.write()?;
        self.check_date(actor, new.date)?;
        let due = self.income_due(id, Some(new.date))?;
        for (at, line) in new.lines.iter().enumerate() {
            if new.lines[..at].iter().any(|l| l.account == line.account) {
                return Err(Error::Refused("O obligație apare de două ori"));
            }
            let row = due
                .lines
                .iter()
                .find(|d| d.account == line.account)
                .ok_or(Error::UnknownRecord("Obligația"))?;
            let left = row.total - row.paid;
            if line.amount <= Money::ZERO || line.amount > left {
                return Err(Error::PaymentAmount(left));
            }
            self.require_treasury(&line.treasury)?;
            self.check_pair(&line.account, &line.treasury)?;
            let entry = insert_entry(
                &tx,
                &NewEntry {
                    date: new.date,
                    document: due.document.clone(),
                    debit: line.account.clone(),
                    credit: line.treasury.clone(),
                    amount: line.amount,
                    explanation: row.text.clone(),
                    kind: kind_of(&line.treasury).to_owned(),
                },
                None,
            )?;
            tx.execute("INSERT INTO income_payment VALUES (?1, ?2)", [id, entry])?;
        }
        log(&tx, actor, "plată alte venituri", &due.document)?;
        tx.commit()?;
        Ok(())
    }

    /// The obligations that these contracts add to declaration 112 of a month, from the
    /// validated statement. The builder of the file of form 112 adds them to the payroll.
    pub fn income_obligations(&self, month: Month) -> Result<Vec<IncomeObligation>> {
        let id: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM income_payroll WHERE month = ?1 AND validated",
                [month.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        let Some(id) = id else {
            return Ok(Vec::new());
        };
        let lines = self.income_lines(id)?;
        let regime = self.regime_of(month)?;
        let mut result = Vec::new();
        for kind in OTHER_KINDS {
            let picks: [fn(&IncomeLine) -> Money; 3] = [|l| l.tax, |l| l.cas, |l| l.cass];
            for ((code, name), pick) in obligation_codes(kind, regime).into_iter().zip(picks) {
                let amount: Money = lines.iter().filter(|l| l.kind == kind).map(pick).sum();
                if !code.is_empty() && !amount.is_zero() {
                    result.push(IncomeObligation { code, name, amount });
                }
            }
        }
        Ok(result)
    }

    pub(crate) fn require_no_income(&self, entry: i64) -> Result<()> {
        let booked = "SELECT 1 FROM income_entry WHERE entry = ?1";
        if self.conn.prepare(booked)?.exists([entry])? {
            return Err(Error::Refused(
                "Înregistrarea aparține borderoului de alte venituri. Devalidați-l",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn every_line_of_the_data_file_is_read() {
        for kind in OTHER_KINDS {
            rule(kind, "2026-12".parse().unwrap()).unwrap();
        }
        assert!(rule(Contract::Lease, "2024-12".parse().unwrap()).is_err());
        assert_eq!(
            hourly_minimum("2026-06".parse().unwrap()).unwrap().units(),
            24_496
        );
        assert_eq!(
            hourly_minimum("2026-07".parse().unwrap()).unwrap().units(),
            25_949
        );
        assert_eq!(limit("consecutive_days").unwrap(), 25);
    }
}
