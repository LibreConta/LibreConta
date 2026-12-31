//! `Salariați - Detalii` beyond the columns of the employee: the tax exemption, the full
//! norm, the insured type of declaration 112 and the activities that share the salary.

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::catalog::GroupCategory;
use crate::d112::INSURED_TYPES;
use crate::decimal::Percent;
use crate::employee::Employee;
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::salary::share;
use crate::{Error, Result};

/// The reasons for no income tax that are still in force (art. 60 pct. 1 and 3 Cod fiscal).
/// The programmers', construction, agriculture and food industry ones were abrogated.
pub const EXEMPTIONS: [(&str, &str); 3] = [
    ("", "Impozitat"),
    (
        "disability",
        "Neimpozitat - handicap grav sau accentuat (art. 60 pct. 1)",
    ),
    (
        "research",
        "Neimpozitat - cercetare-dezvoltare (art. 60 pct. 3)",
    ),
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActivityShare {
    pub activity: i64,
    pub percent: Percent,
    /// Typed instead of the percentage: a part of the salary in lei.
    pub value: Option<Money>,
}

/// What the printed documents of a payroll need beside the figures of a line.
#[derive(Debug, Clone, Serialize)]
pub struct PayrollPerson {
    pub employee: i64,
    pub work_point: String,
    /// What the statement of pay says about the person.
    pub cnp: String,
    pub job: String,
    pub contract_number: String,
    pub contract_date: Option<NaiveDate>,
    pub activities: Vec<String>,
    pub has_email: bool,
    /// A bank account for the card file.
    pub has_card: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EmployeeSetup {
    pub employee: i64,
    pub exemption: String,
    /// 6 or 7 when that many hours a day are the full norm, else 0.
    pub full_norm: u32,
    /// `Salariat`: the insured type of D112. Empty: a permanent contract is an employee.
    pub insured_type: Option<u8>,
    pub activities: Vec<ActivityShare>,
}

impl EmployeeSetup {
    /// Whether the contract of the employee is a full-time one.
    pub fn full_time(&self, employee: &Employee) -> bool {
        employee.daily_hours == 8 || (self.full_norm != 0 && employee.daily_hours == self.full_norm)
    }
}

/// The amount shared out by the percentages; what rounding leaves goes to the last share.
pub(crate) fn split(amount: Money, shares: &[i64]) -> Result<Vec<Money>> {
    let mut left = amount;
    let mut result = Vec::with_capacity(shares.len());
    for (at, &part) in shares.iter().enumerate() {
        let value = if at + 1 == shares.len() {
            left
        } else {
            share(amount, part, 10_000)?
        };
        left -= value;
        result.push(value);
    }
    Ok(result)
}

impl Ledger {
    pub fn employee_setup(&self, employee: i64) -> Result<EmployeeSetup> {
        let (exemption, full_norm) = self
            .conn
            .query_row(
                "SELECT exemption, full_norm FROM employee_setup WHERE employee = ?1",
                [employee],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .unwrap_or_default();
        let insured_type = self
            .declaration_fields("112", "")?
            .get(&format!("type:{employee}"))
            .and_then(|t| t.parse().ok());
        let mut statement = self.conn.prepare_cached(
            "SELECT activity, share FROM employee_activity WHERE employee = ?1 ORDER BY activity",
        )?;
        let rows = statement.query_map([employee], |r| {
            Ok(ActivityShare {
                activity: r.get(0)?,
                percent: r.get(1)?,
                value: None,
            })
        })?;
        Ok(EmployeeSetup {
            employee,
            exemption,
            full_norm,
            insured_type,
            activities: rows.collect::<rusqlite::Result<_>>()?,
        })
    }

    /// The work point, activities and ways to reach each person of a payroll.
    pub fn payroll_people(&self, payroll: i64) -> Result<Vec<PayrollPerson>> {
        let groups = self.groups(GroupCategory::Activities)?;
        self.payroll_lines(payroll)?
            .into_iter()
            .map(|line| {
                let who = self.employee(line.employee)?;
                let activities = self
                    .employee_setup(who.id)?
                    .activities
                    .iter()
                    .filter_map(|a| groups.iter().find(|g| g.id == a.activity))
                    .map(|g| g.name.clone())
                    .collect();
                let account = self.employee_detail(who.id)?.iban;
                Ok(PayrollPerson {
                    employee: who.id,
                    has_email: !who.email.trim().is_empty(),
                    has_card: !account.is_empty() && who.payment_method != "Numerar",
                    work_point: who.work_point,
                    cnp: who.cnp,
                    job: who.job,
                    contract_number: who.contract_number,
                    contract_date: who.contract_date,
                    activities,
                })
            })
            .collect()
    }

    pub fn save_employee_setup(&mut self, actor: &Actor, setup: &EmployeeSetup) -> Result<()> {
        let tx = self.write()?;
        let who = self.employee(setup.employee)?;
        if !EXEMPTIONS.iter().any(|e| e.0 == setup.exemption) {
            return Err(Error::OutOfRange("Impozitat"));
        }
        if !matches!(setup.full_norm, 0 | 6 | 7) {
            return Err(Error::OutOfRange("Norma întreagă"));
        }
        if setup
            .insured_type
            .is_some_and(|t| !INSURED_TYPES.iter().any(|known| known.0 == t))
        {
            return Err(Error::OutOfRange("Tip asigurat"));
        }
        tx.execute(
            "INSERT OR REPLACE INTO employee_setup VALUES (?1, ?2, ?3)",
            params![who.id, setup.exemption, setup.full_norm],
        )?;
        // The column says whether tax is due; the setup says why not.
        tx.execute(
            "UPDATE employee SET taxed = ?2 WHERE id = ?1",
            params![who.id, setup.exemption.is_empty()],
        )?;
        let field = format!("type:{}", who.id);
        tx.execute(
            "DELETE FROM declaration_field WHERE form = '112' AND period = '' AND field = ?1",
            [&field],
        )?;
        if let Some(kind) = setup.insured_type {
            tx.execute(
                "INSERT INTO declaration_field VALUES ('112', '', ?1, ?2)",
                params![field, kind.to_string()],
            )?;
        }

        tx.execute(
            "DELETE FROM employee_activity WHERE employee = ?1",
            [who.id],
        )?;
        let known = self.groups(GroupCategory::Activities)?;
        let mut total = 0;
        let count = setup.activities.len();
        for (at, part) in setup.activities.iter().enumerate() {
            if !known.iter().any(|g| g.id == part.activity) {
                return Err(Error::UnknownRecord("Activitatea"));
            }
            let units = match part.value {
                Some(value) => {
                    if who.salary.is_zero() || value.is_negative() || value > who.salary {
                        return Err(Error::OutOfRange("Valoare repartizată"));
                    }
                    let exact = i128::from(value.bani()) * 10_000;
                    let units =
                        (exact + i128::from(who.salary.bani()) / 2) / i128::from(who.salary.bani());
                    i64::try_from(units).map_err(|_| Error::TooLarge)?
                }
                None => part.percent.units(),
            };
            // Values that add up to the salary may miss 100% by the rounding.
            let units = if at + 1 == count && (10_000 - total - units).abs() <= 2 {
                10_000 - total
            } else {
                units
            };
            total += units;
            if units <= 0 {
                return Err(Error::OutOfRange("Procent"));
            }
            tx.execute(
                "INSERT INTO employee_activity VALUES (?1, ?2, ?3)",
                params![who.id, part.activity, Percent::from_units(units)],
            )?;
        }
        if count > 0 && total != 10_000 {
            return Err(Error::Refused(
                "Procentele pe activități trebuie să însumeze 100%",
            ));
        }
        log(&tx, actor, "detalii salariat", &who.code)?;
        tx.commit()?;
        Ok(())
    }
}
