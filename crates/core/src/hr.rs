//! The employee file beside the payroll: work points, occupation codes, salary history,
//! seniority, collective raises, certificates and decisions, and the card files.

use std::collections::BTreeMap;

use chrono::{Datelike, Days, Months, NaiveDate};
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::company::Company;
use crate::credit_transfer::{Transfer, iban};
use crate::decimal::Percent;
use crate::employee::{Contract, Employee, LeaveKind, PAY_LIMIT, SalaryKind, whole_lei};
use crate::ledger::{Actor, Ledger, check_day, log};
use crate::master::{delete_record, required, taken};
use crate::money::Money;
use crate::payroll::FIRST_MONTH;
use crate::period::Month;
use crate::salary::share;
use crate::{Error, Result};

/// Who the collective raise is for.
fn raisable(who: &Employee) -> bool {
    who.contract == Contract::Permanent && who.salary_kind == SalaryKind::Monthly
}

const OCCUPATIONS: &str = include_str!("../data/cor.tsv");
const TEMPLATES: &str = include_str!("../data/document-templates.txt");
const SEARCH_LIMIT: usize = 50;
const TEMPLATE_LIMIT: usize = 20_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkPoint {
    pub id: i64,
    pub name: String,
    /// The tax code of a secondary office with its own, for the split of the income tax.
    pub tax_code: String,
    pub county: String,
    pub city: String,
    pub address: String,
    /// The SIRUTA code of the locality, for the register.
    pub siruta: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EmployeeDetail {
    pub employee: i64,
    pub iban: String,
    /// Seniority before this contract.
    pub previous_years: u32,
    pub previous_months: u32,
    pub previous_days: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SalaryChange {
    pub id: i64,
    pub employee: i64,
    pub since: NaiveDate,
    pub salary: Money,
    pub hourly: Money,
    pub daily_hours: u32,
    pub job: String,
    pub cor_code: String,
    /// The act that made the change.
    pub document: String,
}

/// Years, months and days.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Span {
    pub years: u32,
    pub months: u32,
    pub days: u32,
}

impl Span {
    /// Thirty days make a month and twelve months a year.
    fn add(self, other: Span) -> Span {
        let days = self.days + other.days;
        let months = self.months + other.months + days / 30;
        Span {
            years: self.years + other.years + months / 12,
            months: months % 12,
            days: days % 30,
        }
    }

    /// The time from a first day to a last day, both counted.
    fn between(first: NaiveDate, last: NaiveDate) -> Span {
        let Some(end) = last.checked_add_days(Days::new(1)) else {
            return Span::default();
        };
        if end <= first {
            return Span::default();
        }
        let mut months = (end.year() - first.year()) * 12 + end.month() as i32
            - i32::try_from(first.month()).unwrap_or(1);
        let after = |months: i32| {
            first.checked_add_months(chrono::Months::new(months.max(0).unsigned_abs()))
        };
        if after(months).is_some_and(|d| d > end) {
            months -= 1;
        }
        let days = after(months).map_or(0, |d| (end - d).num_days());
        let months = months.max(0).unsigned_abs();
        Span {
            years: months / 12,
            months: months % 12,
            days: u32::try_from(days).unwrap_or(0),
        }
    }

    pub fn text(self) -> String {
        format!(
            "{} ani, {} luni și {} zile",
            self.years, self.months, self.days
        )
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Seniority {
    pub employee: i64,
    pub code: String,
    pub name: String,
    pub previous: Span,
    pub here: Span,
    pub total: Span,
    /// Days of suspension and of unpaid leave in the contract. They are not taken off:
    /// what counts as seniority depends on the reason.
    pub suspended_days: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Occupation {
    pub code: &'static str,
    pub name: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RaiseBy {
    /// A percentage of the salary.
    Percent,
    /// An amount added to the salary.
    Amount,
    /// The new salary.
    Value,
    /// Up to the minimum wage of the day of the raise, for the norm of the employee.
    Minimum,
}

/// One employee in the window of the collective raise, with the salary that it proposes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RaiseLine {
    pub employee: i64,
    pub code: String,
    pub name: String,
    pub first_name: String,
    pub hired: Option<NaiveDate>,
    pub cnp: String,
    pub norm: u32,
    pub salary: Money,
    pub new_salary: Money,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewSalary {
    pub employee: i64,
    pub salary: Money,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Raise {
    pub lines: Vec<NewSalary>,
    pub since: NaiveDate,
    #[serde(default)]
    pub document: String,
}

/// What the user chooses for a certificate.
#[derive(Debug, Clone, Deserialize)]
pub struct DocumentOptions {
    pub date: NaiveDate,
    /// The months of the incomes: the twelve up to the month of the date when empty.
    #[serde(default)]
    pub from: Option<Month>,
    #[serde(default)]
    pub to: Option<Month>,
    /// `Servește la`.
    #[serde(default)]
    pub purpose: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Template {
    pub key: String,
    pub title: String,
    pub body: String,
    /// Changed by the user.
    pub changed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CardAmount {
    /// `Rest de plată`.
    Rest,
    Advance,
}

/// Diacritics and case do not matter in a search.
fn folded(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'ă' | 'â' => 'a',
            'î' => 'i',
            'ș' | 'ş' => 's',
            'ț' | 'ţ' => 't',
            c => c,
        })
        .collect()
}

fn occupations() -> impl Iterator<Item = Occupation> {
    OCCUPATIONS
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('\t'))
        .map(|(code, name)| Occupation { code, name })
}

/// The occupations whose code starts with, or whose name holds, the text.
pub fn search_occupations(text: &str) -> Vec<Occupation> {
    let wanted = folded(text.trim());
    if wanted.len() < 2 {
        return Vec::new();
    }
    occupations()
        .filter(|o| o.code.starts_with(&wanted) || folded(o.name).contains(&wanted))
        .take(SEARCH_LIMIT)
        .collect()
}

pub fn occupation(code: &str) -> Option<Occupation> {
    occupations().find(|o| o.code == code)
}

fn builtin_templates() -> Vec<Template> {
    let mut result: Vec<Template> = Vec::new();
    for line in TEMPLATES.lines() {
        if let Some(head) = line.strip_prefix("== ") {
            let (key, title) = head.split_once(" | ").unwrap_or((head, head));
            result.push(Template {
                key: key.to_owned(),
                title: title.to_owned(),
                body: String::new(),
                changed: false,
            });
        } else if let Some(last) = result.last_mut() {
            last.body.push_str(line);
            last.body.push('\n');
        }
    }
    result
}

/// Amounts by month in columns of one width, with their totals.
fn money_table(heads: &[&str], rows: &[(String, Vec<Money>)]) -> String {
    let line = |first: &str, cells: Vec<String>| {
        let cells: String = cells.iter().map(|cell| format!("{cell:>12}")).collect();
        format!("{first:<16}{cells}")
    };
    let mut totals = vec![Money::ZERO; heads.len()];
    let mut text = vec![line("Luna", heads.iter().map(|&h| h.to_owned()).collect())];
    for (month, amounts) in rows {
        for (total, amount) in totals.iter_mut().zip(amounts) {
            *total += *amount;
        }
        text.push(line(month, amounts.iter().map(Money::to_string).collect()));
    }
    text.push(line("TOTAL", totals.iter().map(Money::to_string).collect()));
    text.join("\n")
}

/// Puts the values into the `{{name}}` places. A place with no value becomes a line to
/// fill in by hand. Values are not searched again.
pub(crate) fn fill(body: &str, values: &BTreeMap<&str, String>) -> String {
    let mut out = String::new();
    let mut rest = body;
    while let Some((before, after)) = rest.split_once("{{") {
        out.push_str(before);
        let Some((name, tail)) = after.split_once("}}") else {
            out.push_str("{{");
            rest = after;
            continue;
        };
        match values.get(name) {
            Some(value) => out.push_str(value),
            None => out.push_str("______________"),
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

fn ro_date(date: NaiveDate) -> String {
    date.format("%d.%m.%Y").to_string()
}

fn detail_from_row(row: &Row<'_>) -> rusqlite::Result<EmployeeDetail> {
    Ok(EmployeeDetail {
        employee: row.get(0)?,
        iban: row.get(1)?,
        previous_years: row.get(2)?,
        previous_months: row.get(3)?,
        previous_days: row.get(4)?,
    })
}

impl Ledger {
    pub fn work_points(&self) -> Result<Vec<WorkPoint>> {
        let mut statement = self.conn.prepare(
            "SELECT id, name, tax_code, county, city, address, siruta FROM work_point
             ORDER BY name",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(WorkPoint {
                id: r.get(0)?,
                name: r.get(1)?,
                tax_code: r.get(2)?,
                county: r.get(3)?,
                city: r.get(4)?,
                address: r.get(5)?,
                siruta: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_work_point(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        point: &WorkPoint,
    ) -> Result<WorkPoint> {
        let tx = self.write()?;
        if let Some(id) = id {
            self.work_point_name(id)?;
        }
        let mut saved = WorkPoint {
            name: required(&point.name, "Denumire")?,
            tax_code: point.tax_code.trim().to_owned(),
            siruta: point.siruta.filter(|&s| s > 0),
            ..point.clone()
        };
        if !saved.tax_code.is_empty() && !crate::company::has_valid_control_digit(&saved.tax_code) {
            actor.confirm(format!(
                "Cifra de control a codului fiscal {} nu este corectă. Continuați?",
                saved.tax_code
            ))?;
        }
        tx.execute(
            "INSERT INTO work_point VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (id) DO UPDATE SET name = ?2, tax_code = ?3, county = ?4, city = ?5,
                 address = ?6, siruta = ?7",
            params![
                id,
                saved.name,
                saved.tax_code,
                saved.county,
                saved.city,
                saved.address,
                saved.siruta
            ],
        )
        .map_err(taken(&saved.name))?;
        saved.id = id.unwrap_or_else(|| tx.last_insert_rowid());
        log(&tx, actor, "salvare punct de lucru", &saved.name)?;
        tx.commit()?;
        Ok(saved)
    }

    pub fn delete_work_point(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let (name, _) = self.work_point_name(id)?;
        if tx
            .prepare("SELECT 1 FROM employee WHERE work_point = ?1")?
            .exists([&name])?
        {
            return Err(Error::InUse(format!("punctul de lucru {name}")));
        }
        delete_record(
            &tx,
            actor,
            "DELETE FROM work_point WHERE id = ?1",
            id,
            "ștergere punct de lucru",
            format!("punctul de lucru {name}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    fn work_point_name(&self, id: i64) -> Result<(String, String)> {
        let sql = "SELECT name, name FROM work_point WHERE id = ?1";
        self.find(sql, [id], "Punctul de lucru")
    }

    pub fn employee_detail(&self, employee: i64) -> Result<EmployeeDetail> {
        let found = self
            .conn
            .query_row(
                "SELECT * FROM employee_detail WHERE employee = ?1",
                [employee],
                detail_from_row,
            )
            .optional()?;
        Ok(found.unwrap_or(EmployeeDetail {
            employee,
            ..EmployeeDetail::default()
        }))
    }

    pub fn save_employee_detail(&mut self, actor: &Actor, detail: &EmployeeDetail) -> Result<()> {
        let tx = self.write()?;
        let who = self.employee(detail.employee)?;
        let account = match detail.iban.trim() {
            "" => String::new(),
            text => iban(text).ok_or(Error::Refused("Contul IBAN nu este corect"))?,
        };
        if detail.previous_years > 80 || detail.previous_months > 11 || detail.previous_days > 30 {
            return Err(Error::OutOfRange("Vechime anterioară"));
        }
        tx.execute(
            "INSERT OR REPLACE INTO employee_detail VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                detail.employee,
                account,
                detail.previous_years,
                detail.previous_months,
                detail.previous_days
            ],
        )?;
        log(&tx, actor, "date suplimentare salariat", &who.code)?;
        tx.commit()?;
        Ok(())
    }

    pub fn salary_history(&self, employee: i64) -> Result<Vec<SalaryChange>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id, employee, since, salary, hourly, daily_hours, job, cor_code, document
             FROM salary_history WHERE employee = ?1 ORDER BY since, id",
        )?;
        let rows = statement.query_map([employee], |r| {
            Ok(SalaryChange {
                id: r.get(0)?,
                employee: r.get(1)?,
                since: r.get(2)?,
                salary: r.get(3)?,
                hourly: r.get(4)?,
                daily_hours: r.get(5)?,
                job: r.get(6)?,
                cor_code: r.get(7)?,
                document: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn insert_change(&self, tx: &Transaction<'_>, change: &SalaryChange) -> Result<()> {
        tx.execute(
            "INSERT INTO salary_history (employee, since, salary, hourly, daily_hours, job,
                 cor_code, document) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                change.employee,
                change.since,
                change.salary,
                change.hourly,
                change.daily_hours,
                change.job,
                change.cor_code,
                change.document
            ],
        )?;
        Ok(())
    }

    /// Keeps a line of history when the pay, the norm or the job of an employee is new.
    /// The first line starts on the day of the hiring, the later ones today.
    pub(crate) fn record_change(
        &self,
        tx: &Transaction<'_>,
        employee: &Employee,
        since: Option<NaiveDate>,
        document: &str,
    ) -> Result<()> {
        let last = self.salary_history(employee.id)?.pop();
        let same = last.as_ref().is_some_and(|l| {
            (l.salary, l.hourly, l.daily_hours, &l.job, &l.cor_code)
                == (
                    employee.salary,
                    employee.hourly,
                    employee.daily_hours,
                    &employee.job,
                    &employee.cor_code,
                )
        });
        if same {
            return Ok(());
        }
        let since = since.or(match last {
            None => employee.hired,
            Some(_) => Some(chrono::Local::now().date_naive()),
        });
        self.insert_change(
            tx,
            &SalaryChange {
                id: 0,
                employee: employee.id,
                since: since.ok_or(Error::MissingField("Data angajării"))?,
                salary: employee.salary,
                hourly: employee.hourly,
                daily_hours: employee.daily_hours,
                job: employee.job.clone(),
                cor_code: employee.cor_code.clone(),
                document: document.to_owned(),
            },
        )
    }

    pub fn delete_salary_change(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        if tx.execute("DELETE FROM salary_history WHERE id = ?1", [id])? == 0 {
            return Err(Error::UnknownRecord("Poziția din istoric"));
        }
        log(&tx, actor, "ștergere istoric salariu", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// The permanent employees with a monthly salary who work on `since`, each with the
    /// salary that `by` gives. `value` is lei, or a percentage; `Minimum` needs none.
    pub fn raise_proposal(
        &self,
        by: RaiseBy,
        value: Money,
        since: NaiveDate,
    ) -> Result<Vec<RaiseLine>> {
        check_day(since)?;
        if value.is_negative() || value > PAY_LIMIT {
            return Err(Error::OutOfRange("Valoare"));
        }
        let percent = Percent::from_units(value.bani());
        if by == RaiseBy::Percent && percent.units() > 100_000 {
            return Err(Error::OutOfRange("Procent"));
        }
        let minimum = self.minimum_wage(Month::of(since))?;
        let mut lines = Vec::new();
        for who in self.employees()? {
            if !raisable(&who) || who.last_day.is_some_and(|last| last < since) {
                continue;
            }
            let new_salary = match by {
                RaiseBy::Percent => who.salary + share(who.salary, percent.units(), 10_000)?,
                RaiseBy::Amount => who.salary + value,
                RaiseBy::Value if value.is_zero() => who.salary,
                RaiseBy::Value => value,
                // Hours a month have no fixed share of the minimum wage.
                RaiseBy::Minimum if who.daily_hours == 0 => who.salary,
                RaiseBy::Minimum => {
                    let hours = match self.employee_setup(who.id)?.full_time(&who) {
                        true => 8,
                        false => i64::from(who.daily_hours),
                    };
                    // Whole lei, never under the minimum.
                    let lowest = (minimum.bani() * hours + 799) / 800;
                    who.salary.max(Money::from_bani(lowest * 100))
                }
            };
            lines.push(RaiseLine {
                employee: who.id,
                code: who.code,
                name: who.name,
                first_name: who.first_name,
                hired: who.hired,
                cnp: who.cnp,
                norm: who.daily_hours,
                salary: who.salary,
                new_salary,
            });
        }
        Ok(lines)
    }

    /// `Operare rapidă`: writes the new salaries of the chosen permanent employees.
    pub fn raise_salaries(&mut self, actor: &Actor, raise: &Raise) -> Result<usize> {
        let tx = self.write()?;
        if raise.lines.is_empty() {
            return Err(Error::Refused("Alegeți salariații"));
        }
        check_day(raise.since)?;
        // As the reference program: a payroll takes the salary of the day it is made, so the one before the
        // raise is made first.
        let before = raise.since.with_day(1).and_then(|d| d.pred_opt());
        let before = Month::of(before.ok_or(Error::InvalidPeriod)?);
        let has_payroll = tx
            .prepare("SELECT 1 FROM payroll WHERE month = ?1")?
            .exists([before.to_string()])?;
        let mut changed = 0;
        for line in &raise.lines {
            let who = self.employee(line.employee)?;
            if !raisable(&who) {
                return Err(Error::Report(vec![format!(
                    "{}: majorarea colectivă este pentru contracte permanente cu salariu lunar",
                    who.code
                )]));
            }
            if !has_payroll
                && before.to_string().as_str() >= FIRST_MONTH
                && who.hired.is_some_and(|h| h <= before.last_day())
                && who.last_day.is_none_or(|l| l >= before.first_day())
            {
                return Err(Error::Refused(
                    "Generați statul pe luna anterioară înainte de a majora salariile",
                ));
            }
            let salary = line.salary;
            whole_lei(salary, "Salariu brut")?;
            if salary.is_zero() {
                return Err(Error::MissingField("Salariu brut"));
            }
            tx.execute(
                "UPDATE employee SET salary = ?2 WHERE id = ?1",
                params![who.id, salary],
            )?;
            self.record_change(
                &tx,
                &Employee { salary, ..who },
                Some(raise.since),
                &raise.document,
            )?;
            changed += 1;
        }
        log(
            &tx,
            actor,
            "majorare colectivă de salarii",
            &changed.to_string(),
        )?;
        tx.commit()?;
        Ok(changed)
    }

    pub fn seniority(&self, on: NaiveDate) -> Result<Vec<Seniority>> {
        let leaves = self.leaves()?;
        let mut result = Vec::new();
        for who in self.employees()? {
            let Some(hired) = who.hired else { continue };
            if !who.contract.is_salary() || hired > on {
                continue;
            }
            let last = who.last_day.map_or(on, |l| l.min(on));
            let detail = self.employee_detail(who.id)?;
            let previous = Span {
                years: detail.previous_years,
                months: detail.previous_months,
                days: detail.previous_days,
            };
            let here = Span::between(hired, last);
            let suspended: i64 = leaves
                .iter()
                .filter(|l| {
                    l.employee == who.id
                        && matches!(l.kind, LeaveKind::Unpaid | LeaveKind::Suspension)
                })
                .map(|l| (l.to.min(last) - l.from.max(hired)).num_days() + 1)
                .filter(|&days| days > 0)
                .sum();
            result.push(Seniority {
                employee: who.id,
                code: who.code,
                name: format!("{} {}", who.name, who.first_name),
                previous,
                here,
                total: previous.add(here),
                suspended_days: u32::try_from(suspended).map_err(|_| Error::TooLarge)?,
            });
        }
        Ok(result)
    }

    pub fn templates(&self) -> Result<Vec<Template>> {
        let mut all = builtin_templates();
        let mut statement = self
            .conn
            .prepare("SELECT title, body FROM document_template WHERE key = ?1")?;
        for template in &mut all {
            let own: Option<(String, String)> = statement
                .query_row([&template.key], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            if let Some((title, body)) = own {
                *template = Template {
                    title,
                    body,
                    changed: true,
                    ..template.clone()
                };
            }
        }
        Ok(all)
    }

    /// Keeps the text of the user. An empty body goes back to the text of the program.
    pub fn save_template(&mut self, actor: &Actor, key: &str, body: &str) -> Result<()> {
        let tx = self.write()?;
        let template = builtin_templates()
            .into_iter()
            .find(|t| t.key == key)
            .ok_or(Error::UnknownRecord("Modelul"))?;
        if body.len() > TEMPLATE_LIMIT {
            return Err(Error::TooLarge);
        }
        if body.trim().is_empty() {
            tx.execute("DELETE FROM document_template WHERE key = ?1", [key])?;
        } else {
            tx.execute(
                "INSERT OR REPLACE INTO document_template VALUES (?1, ?2, ?3)",
                params![key, template.title, body],
            )?;
        }
        log(&tx, actor, "model de document", key)?;
        tx.commit()?;
        Ok(())
    }

    /// The text of a certificate or decision of one employee, ready to edit and print.
    /// Without `income`, the pay and the medical leave stay out.
    pub fn document_text(
        &self,
        company: &Company,
        employee: i64,
        key: &str,
        options: &DocumentOptions,
        income: bool,
    ) -> Result<Template> {
        let on = options.date;
        check_day(on)?;
        let template = self
            .templates()?
            .into_iter()
            .find(|t| t.key == key)
            .ok_or(Error::UnknownRecord("Modelul"))?;
        let who = self.employee(employee)?;
        let history = self.salary_history(who.id)?;
        let address = [
            who.street.as_str(),
            &who.street_number,
            &who.city,
            &who.county,
        ]
        .into_iter()
        .filter(|p| !p.trim().is_empty())
        .collect::<Vec<_>>()
        .join(", ");
        let company_address = [&company.address, &company.city, &company.county]
            .into_iter()
            .filter(|p| !p.trim().is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        let mut values: BTreeMap<&str, String> = BTreeMap::from([
            ("societate", company.name.clone()),
            ("cui", company.tax_code.clone()),
            ("adresa_societate", company_address),
            ("data", ro_date(on)),
            ("nume", who.name.clone()),
            ("prenume", who.first_name.clone()),
            ("adresa", address),
            ("functie", who.job.clone()),
            ("cor", who.cor_code.clone()),
            ("contract_nr", who.contract_number.clone()),
            ("salariu", who.salary.to_string()),
            ("norma", who.daily_hours.to_string()),
            ("zile_co", who.leave_days.to_string()),
        ]);
        if !who.cnp.is_empty() {
            values.insert("cnp", who.cnp.clone());
        }
        if !who.work_point.is_empty() {
            values.insert("loc_munca", who.work_point.clone());
        }
        if let Some(date) = who.contract_date {
            values.insert("contract_data", ro_date(date));
        }
        if let Some(date) = who.hired {
            values.insert("data_angajarii", ro_date(date));
        }
        values.insert(
            "ultima_zi_text",
            who.last_day
                .map_or_else(String::new, |d| format!(" până la data de {}", ro_date(d))),
        );
        if let Some(date) = who.last_day.and_then(|d| d.checked_add_days(Days::new(1))) {
            values.insert("data_incetare", ro_date(date));
        }
        if let Some(seniority) = self
            .seniority(on)?
            .into_iter()
            .find(|s| s.employee == who.id)
        {
            values.insert("vechime_totala", seniority.total.text());
            values.insert("vechime_societate", seniority.here.text());
        }
        let lines: Vec<String> = history
            .iter()
            .map(|c| {
                format!(
                    "de la {}: {}, salariu {} lei, {} ore pe zi{}",
                    ro_date(c.since),
                    c.job,
                    c.salary,
                    c.daily_hours,
                    if c.document.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", c.document)
                    }
                )
            })
            .collect();
        values.insert("evolutie", lines.join("\n"));
        if let Some(last) = history.last() {
            values.insert("data_modificare", ro_date(last.since));
            values.insert(
                "modificare",
                format!(
                    "funcția {}, cod COR {}, salariul de bază brut {} lei, {} ore pe zi.",
                    last.job, last.cor_code, last.salary, last.daily_hours
                ),
            );
        }
        let suspended: Vec<String> = self
            .leaves()?
            .iter()
            .filter(|l| {
                l.employee == who.id && matches!(l.kind, LeaveKind::Unpaid | LeaveKind::Suspension)
            })
            .map(|l| format!("{} - {}", ro_date(l.from), ro_date(l.to)))
            .collect();
        values.insert(
            "suspendari",
            if suspended.is_empty() {
                "nu există".to_owned()
            } else {
                suspended.join("\n")
            },
        );
        values.insert(
            "serveste",
            match options.purpose.trim() {
                "" => "nevoie".to_owned(),
                purpose => purpose.chars().take(200).collect(),
            },
        );
        if income {
            self.pay_values(&who, options, &mut values)?;
        }
        Ok(Template {
            body: fill(&template.body, &values),
            ..template
        })
    }

    /// The places of a certificate that come from the payrolls and the medical leave.
    fn pay_values(
        &self,
        who: &Employee,
        options: &DocumentOptions,
        values: &mut BTreeMap<&str, String>,
    ) -> Result<()> {
        let on = Month::of(options.date);
        let year_before = |month: Month| -> Result<Month> {
            let first = month.first_day().checked_sub_months(Months::new(11));
            Ok(Month::of(first.ok_or(Error::InvalidPeriod)?))
        };
        let to = options.to.unwrap_or(on);
        let from = match options.from {
            Some(from) => from,
            None => year_before(to)?,
        };
        if from > to {
            return Err(Error::InvalidPeriod);
        }
        let mut earned = Vec::new();
        let mut paid_back = Vec::new();
        for payroll in self.payrolls()? {
            if payroll.month < from || payroll.month > to {
                continue;
            }
            let month = payroll.month.title();
            if !payroll.sick_fund.is_zero() {
                paid_back.push((month.clone(), vec![payroll.sick_fund]));
            }
            let lines = self.payroll_lines(payroll.id)?;
            if let Some(line) = lines.iter().find(|l| l.employee == who.id) {
                let f = &line.figures;
                let amounts = [f.gross + f.sick_fund, f.cas, f.cass, f.deduction];
                let mut amounts = amounts.to_vec();
                amounts.extend([f.base, f.tax, f.net]);
                earned.push((month, amounts));
            }
        }
        if !earned.is_empty() {
            let heads = [
                "Venit brut",
                "CAS",
                "CASS",
                "Deducere",
                "Impozabil",
                "Impozit",
                "Venit net",
            ];
            values.insert("venituri", money_table(&heads, &earned));
        }
        if !paid_back.is_empty() {
            values.insert("cm_fnuass", money_table(&["Suma"], &paid_back));
        }
        // Medical leave of the last twelve months, and the months of the base of a new one.
        let since = year_before(on)?.first_day();
        let sick: i64 = self
            .sick_leaves()?
            .iter()
            .filter(|s| s.employee == who.id)
            .filter_map(|s| {
                let (from, to) = (s.from?.max(since), s.to?.min(options.date));
                Some((to - from).num_days() + 1)
            })
            .filter(|&days| days > 0)
            .sum();
        values.insert("zile_cm", sick.to_string());
        let base: Vec<String> = self
            .sick_base_preview(who.id, on.next().first_day())?
            .iter()
            .filter(|m| m.known)
            .map(|m| {
                format!(
                    "{:<18}{:>6}{:>14}",
                    m.month.title(),
                    m.days,
                    m.income.to_string()
                )
            })
            .collect();
        if !base.is_empty() {
            let head = format!("{:<18}{:>6}{:>14}", "Luna", "Zile", "Venit");
            values.insert("baza_cm", format!("{head}\n{}", base.join("\n")));
        }
        Ok(())
    }

    /// What a card file of a payroll pays: each employee with a sum and a bank account.
    pub fn salary_transfers(&self, payroll: i64, what: CardAmount) -> Result<Vec<Transfer>> {
        let header = self.payroll(payroll)?;
        if !header.validated {
            return Err(Error::NotValidated(format!("stat nr. {}", header.number)));
        }
        let month = header.month.first_day();
        let details = format!(
            "{} {:02}/{}",
            match what {
                CardAmount::Rest => "Salariu",
                CardAmount::Advance => "Avans salariu",
            },
            month.month(),
            month.year()
        );
        let cnp: BTreeMap<i64, String> = self
            .employees()?
            .into_iter()
            .map(|e| (e.id, e.cnp))
            .collect();
        let mut transfers = Vec::new();
        for line in self.payroll_lines(payroll)? {
            let amount = match what {
                CardAmount::Rest => line.figures.rest,
                CardAmount::Advance => line.figures.advance,
            };
            let account = self.employee_detail(line.employee)?.iban;
            if amount > Money::ZERO && !account.is_empty() {
                transfers.push(Transfer {
                    name: format!("{} {}", line.name, line.first_name),
                    iban: account,
                    amount,
                    details: details.clone(),
                    cnp: cnp.get(&line.employee).cloned().unwrap_or_default(),
                    evidence: String::new(),
                });
            }
        }
        Ok(transfers)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    #[test]
    fn seniority_counts_both_ends_and_carries() {
        let span = |a, b| {
            let s = Span::between(day(a), day(b));
            (s.years, s.months, s.days)
        };
        assert_eq!(span("2025-01-01", "2025-12-31"), (1, 0, 0));
        assert_eq!(span("2025-01-31", "2025-02-28"), (0, 1, 1));
        assert_eq!(span("2026-03-10", "2026-03-10"), (0, 0, 1));
        assert_eq!(span("2026-03-10", "2026-03-09"), (0, 0, 0));
        let previous = Span {
            years: 1,
            months: 11,
            days: 20,
        };
        let more = Span {
            years: 0,
            months: 1,
            days: 15,
        };
        assert_eq!(previous.add(more).text(), "2 ani, 1 luni și 5 zile");
    }

    #[test]
    fn occupations_are_found_without_diacritics() {
        let found = search_occupations("programator de sistem informatic");
        assert_eq!(found[0].code, "251204");
        assert_eq!(occupation("251204").unwrap().name, found[0].name);
        assert!(search_occupations("x").is_empty());
    }

    #[test]
    fn values_are_not_read_as_places() {
        let values = BTreeMap::from([("a", "{{b}}".to_owned()), ("b", "no".to_owned())]);
        assert_eq!(fill("{{a}} {{c}}", &values), "{{b}} ______________");
    }

    #[test]
    fn every_template_has_a_title_and_a_body() {
        let all = builtin_templates();
        assert_eq!(all.len(), 21);
        assert!(
            all.iter()
                .all(|t| !t.title.is_empty() && !t.body.is_empty())
        );
    }
}
