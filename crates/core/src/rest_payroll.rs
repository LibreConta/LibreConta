//! What the payroll screens have beyond the payroll itself: the yellow cells of a line,
//! the mobility clause of the list, the activities of each
//! employee, the drafts of all payslips, one card file for one bank and the declaration of
//! parental days.

use std::collections::BTreeSet;
use std::io::{Cursor, Write};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;

use crate::bonus::BonusRule;
use crate::company::Company;
use crate::credit_transfer::Transfer;
use crate::employee::{Bonus, LeaveKind, whole_lei};
use crate::hr::{CardAmount, Template};
use crate::leave_docs::Mail;
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::{Error, Result};

/// The values written over a payroll line. Empty ones are computed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LineOverride {
    /// `Norma ore/zi`; 0 takes the hours of the month from the contract.
    pub norm: Option<u32>,
    /// `Timp lucrat`.
    pub hours: Option<u32>,
    /// `Sporuri`.
    pub extras: Option<Money>,
    /// `Ore con. odihnă`.
    pub leave_hours: Option<u32>,
    /// `Concediu odihnă`.
    pub leave_pay: Option<Money>,
    /// `Rețineri` that lower the taxable base.
    pub held_base: Option<Money>,
    /// `Rețineri` kept from the pay.
    pub held: Option<Money>,
}

/// The activities of one employee, for the list of employees.
#[derive(Debug, Clone, Serialize)]
pub struct EmployeeActivity {
    pub employee: i64,
    pub activities: String,
}

/// The name of the clause in the list of permanent bonuses.
const MOBILITY: &str = "Clauză de mobilitate";

impl Ledger {
    pub fn line_override(&self, payroll: i64, employee: i64) -> Result<LineOverride> {
        Ok(self
            .conn
            .query_row(
                "SELECT norm, hours, extras, leave_hours, leave_pay, held_base, held
                 FROM rest_line_override WHERE payroll = ?1 AND employee = ?2",
                [payroll, employee],
                |r| {
                    Ok(LineOverride {
                        norm: r.get(0)?,
                        hours: r.get(1)?,
                        extras: r.get(2)?,
                        leave_hours: r.get(3)?,
                        leave_pay: r.get(4)?,
                        held_base: r.get(5)?,
                        held: r.get(6)?,
                    })
                },
            )
            .optional()?
            .unwrap_or_default())
    }

    /// Writes the yellow cells of a line of an open payroll and computes the line again.
    pub fn save_line_override(
        &mut self,
        actor: &Actor,
        payroll: i64,
        employee: i64,
        over: &LineOverride,
    ) -> Result<()> {
        if over.norm.is_some_and(|n| n > 8)
            || [over.hours, over.leave_hours]
                .into_iter()
                .flatten()
                .any(|h| h > 744)
        {
            return Err(Error::OutOfRange("Ore"));
        }
        for amount in [over.extras, over.leave_pay, over.held_base, over.held] {
            whole_lei(amount.unwrap_or_default(), "Suma")?;
        }
        let tx = self.write()?;
        let header = self.open_payroll(actor, payroll)?;
        if !self
            .payroll_lines(payroll)?
            .iter()
            .any(|l| l.employee == employee)
        {
            return Err(Error::UnknownRecord("Linia"));
        }
        tx.execute(
            "DELETE FROM rest_line_override WHERE payroll = ?1 AND employee = ?2",
            [payroll, employee],
        )?;
        if *over != LineOverride::default() {
            tx.execute(
                "INSERT INTO rest_line_override VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    payroll,
                    employee,
                    over.norm,
                    over.hours,
                    over.extras,
                    over.leave_hours,
                    over.leave_pay,
                    over.held_base,
                    over.held
                ],
            )?;
        }
        let who = self.employee(employee)?;
        self.recompute_line(&tx, payroll, header.month, &who)?;
        log(&tx, actor, "modificare în stat", &who.code)?;
        tx.commit()?;
        Ok(())
    }

    /// Adds `Clauză de mobilitate` to the permanent bonuses, as the reference program keeps it at the end
    /// of its list. An existing one is left as it is.
    pub fn add_mobility_clause(&mut self, actor: &Actor) -> Result<i64> {
        if let Some(rule) = self.bonus_rules()?.iter().find(|r| r.mobility) {
            return Ok(rule.bonus);
        }
        let bonus = Bonus {
            name: MOBILITY.to_owned(),
            ..Bonus::default()
        };
        let bonus = self.save_bonus(actor, None, &bonus)?.id;
        self.save_bonus_rule(
            actor,
            &BonusRule {
                bonus,
                amount: Money::ZERO,
                on_worked: true,
                on_salary: false,
                bases: Vec::new(),
                in_leave: false,
                mobility: true,
            },
        )?;
        Ok(bonus)
    }

    pub fn employee_activities(&self) -> Result<Vec<EmployeeActivity>> {
        let mut statement = self.conn.prepare(
            "SELECT a.employee, group_concat(g.name, ', ' ORDER BY g.code)
             FROM employee_activity a JOIN grp g ON g.id = a.activity GROUP BY a.employee",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(EmployeeActivity {
                employee: r.get(0)?,
                activities: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A draft with the payslip of every employee with an e-mail address, in one ZIP.
    pub fn payslip_mails(
        &mut self,
        actor: &Actor,
        company: &Company,
        payroll: i64,
    ) -> Result<Mail> {
        let lines = self.payroll_lines(payroll)?;
        let employees = self.employees()?;
        let with_email: Vec<i64> = lines
            .iter()
            .filter(|l| {
                employees
                    .iter()
                    .any(|e| e.id == l.employee && !e.email.trim().is_empty())
            })
            .map(|l| l.employee)
            .collect();
        if with_email.is_empty() {
            return Err(Error::Refused(
                "Niciun salariat din stat nu are adresă de e-mail",
            ));
        }
        let failed = |_| Error::Refused("Arhiva cu mesaje nu a putut fi scrisă");
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for employee in with_email {
            let mail = self.payslip_mail(actor, company, payroll, employee)?;
            archive
                .start_file(mail.name, SimpleFileOptions::default())
                .map_err(failed)?;
            archive.write_all(&mail.content)?;
        }
        Ok(Mail {
            name: "fluturasi.zip".to_owned(),
            content: archive.finish().map_err(failed)?.into_inner(),
        })
    }

    /// The transfers of the employees whose salary goes to one bank (`Tip plată`), or all.
    pub fn salary_transfers_of(
        &self,
        payroll: i64,
        what: CardAmount,
        bank: &str,
    ) -> Result<Vec<Transfer>> {
        let mut transfers = self.salary_transfers(payroll, what)?;
        if bank.is_empty() {
            return Ok(transfers);
        }
        let mut accounts = BTreeSet::new();
        for employee in self.employees()? {
            if employee.payment_method == bank {
                accounts.insert(self.employee_detail(employee.id)?.iban);
            }
        }
        transfers.retain(|t| accounts.contains(&t.iban));
        Ok(transfers)
    }

    /// The declaration on their own responsibility that goes with a request for parental
    /// days (L. 19/2020 art. 3 (3)): the other parent does not take them too.
    pub fn parental_declaration(
        &self,
        company: &Company,
        leave: i64,
        on: NaiveDate,
    ) -> Result<Template> {
        let found = self
            .leaves()?
            .into_iter()
            .find(|l| l.id == leave)
            .ok_or(Error::UnknownRecord("Concediul"))?;
        if found.kind != LeaveKind::Parental {
            return Err(Error::Refused(
                "Declarația se dă pentru zilele libere pentru părinți",
            ));
        }
        let period = format!(
            "{} - {}",
            found.from.format("%d.%m.%Y"),
            found.to.format("%d.%m.%Y")
        );
        let values = [("perioada", period)].into_iter().collect();
        self.contract_document(company, found.employee, "parental_declaration", on, values)
    }

    /// Records an export of the card file of one bank.
    pub fn log_card_file(&mut self, actor: &Actor, payroll: i64, bank: &str) -> Result<()> {
        let tx = self.write()?;
        log(&tx, actor, "fișier card", &format!("stat {payroll} {bank}"))?;
        tx.commit()?;
        Ok(())
    }
}
