//! State salarii: the payroll of a month, its entries, its payments, the amounts of
//! declaration 112 and the reports of the employees.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use rusqlite::{OptionalExtension, Row, Transaction, named_params, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::award::Awarded;
use crate::bonus::{BonusBook, Worked};
use crate::catalog::GroupCategory;
use crate::decimal::Percent;
use crate::employee::{
    Conditions, Contract, Employee, Leave, LeaveKind, Retention, RetentionBase, RetentionSource,
    SalaryKind, whole_lei,
};
use crate::employee_setup::split;
use crate::ledger::{Actor, Entry, Header, Ledger, NewEntry, Side, insert_entry, log};
use crate::money::Money;
use crate::numbering::NumberKind;
use crate::payroll_extra::{
    HourKind, REDIRECT_LIMIT, Redirect, TicketKind, education_over, require_offered, ticket_sum,
};
use crate::payroll_setup::{ItemRule, PayrollSettings, Representative};
use crate::period::Month;
use crate::salary::{self, Income, age, birth_date, share};
use crate::sick::{SickLeave, SickPay};
use crate::treasury::kind_of;
use crate::{Error, Result};

const RULES: &str = include_str!("../data/payroll-rules.tsv");

/// The tax-free part of the minimum wage in a month and the highest gross income with it.
pub(crate) fn tax_free_rule(month: Month) -> Result<(Money, Money)> {
    let mut found = (Money::ZERO, Money::ZERO);
    for line in RULES.lines() {
        if let ["tax_free", since, amount, ceiling] = line.split('\t').collect::<Vec<_>>()[..]
            && since.parse::<Month>()? <= month
        {
            found = (amount.parse()?, ceiling.parse()?);
        }
    }
    Ok(found)
}

/// The deduction table and the contributions of this module hold from this month.
pub(crate) const FIRST_MONTH: &str = "2025-01";
const MONTH_HOURS: u32 = 744;

#[derive(Debug, Clone, Serialize)]
pub struct Payroll {
    pub id: i64,
    pub number: u32,
    pub month: Month,
    pub payment_date: NaiveDate,
    /// Working hours of the month for a full day.
    pub hours: u32,
    pub minimum_wage: Money,
    pub validated: bool,
    pub gross: Money,
    pub advance: Money,
    pub tax: Money,
    pub cas: Money,
    pub cass: Money,
    pub cam: Money,
    /// The part of CAM for the persons assimilated to employees.
    pub cam_other: Money,
    pub cas_difference: Money,
    pub cass_difference: Money,
    /// The employer's CAS for work in hard and in special conditions.
    pub cas_hard: Money,
    pub cas_special: Money,
    /// Medical leave paid by the employer and by the health fund.
    pub sick_employer: Money,
    pub sick_fund: Money,
    /// Benefits in kind: part of the gross pay, not paid in money.
    pub benefit: Money,
    /// The head of the payroll as the reference program shows it.
    pub head: Head,
}

/// What the list of payrolls shows: the pay without the benefit in kind, together with
/// the statement of the other persons of the month. Booking, payment and D112 use the
/// sums of the employees.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Head {
    pub gross: Money,
    pub cas: Money,
    pub cass: Money,
    pub tax: Money,
}

impl Payroll {
    /// The head without the other persons of the month, for who may not see their statement.
    pub fn of_employees(mut self) -> Self {
        self.head = Head {
            gross: self.gross - self.benefit,
            cas: self.cas,
            cass: self.cass,
            tax: self.tax,
        };
        self
    }
}

/// What the accountant types on a line, for this month only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LineInput {
    /// Replaces the salary of the employee.
    pub salary: Option<Money>,
    pub advance: Option<Money>,
    pub absence_hours: u32,
    pub overtime_1: u32,
    pub overtime_2: u32,
    pub night_hours: u32,
    /// The percentage of each type of hours on this line. Empty is that of the settings.
    pub overtime_1_percent: Option<Percent>,
    pub overtime_2_percent: Option<Percent>,
    pub night_percent: Option<Percent>,
    /// The amounts of `PAY_ITEMS`.
    pub items: [Money; 7],
    /// Meal vouchers. Only CASS and tax are due on them.
    pub vouchers: Money,
    /// Takes off `Venituri fără contribuții`, which the program adds by itself to a line
    /// that meets the conditions of the tax-free part of the minimum wage and whose salary
    /// was not typed.
    pub no_tax_free: bool,
    /// `Concediu fără plată` in hours, beside the periods of leave.
    pub unpaid_hours: u32,
    /// Replaces the percentage of technical unemployment of the settings.
    pub technical_percent: Option<Percent>,
    /// `Salarii compensatorii`: severance, due like salary (art. 139, 157, 220^4).
    pub severance: Money,
    /// How much of the plan was done, for the salary type `plan`. Empty is all of it.
    pub plan: Option<Percent>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Figures {
    pub norm: u32,
    /// Salariu de încadrare.
    pub salary: Money,
    /// Sporuri permanente.
    pub permanent: Money,
    /// Worked hours.
    pub hours: u32,
    pub salary_worked: Money,
    /// Overtime, night hours and the other pay items.
    pub extras: Money,
    pub leave_hours: u32,
    pub leave_pay: Money,
    /// The gross pay in money.
    pub gross: Money,
    pub cas: Money,
    pub cass: Money,
    pub net_income: Money,
    pub deduction: Money,
    pub base: Money,
    pub tax: Money,
    pub net: Money,
    pub advance: Money,
    /// Retentions that lower the taxable base.
    pub retained_base: Money,
    /// Retentions taken from the pay.
    pub retained: Money,
    /// Retentions taken off the gross pay before the contributions.
    pub retained_gross: Money,
    pub rest: Money,
    pub cam_base: Money,
    pub cas_difference: Money,
    pub cass_difference: Money,
    pub technical_pay: Money,
    pub sick_hours: u32,
    pub sick_employer: Money,
    pub sick_fund: Money,
    /// The part of the minimum wage left out of contributions and tax.
    pub tax_free: Money,
    pub severance: Money,
    pub benefit: Money,
    /// The vouchers of the line come from the window of tickets.
    pub from_window: bool,
    /// The working conditions, and the base of the employer's CAS when they are not normal.
    pub conditions: Conditions,
    pub employer_base: Money,
    #[serde(skip)]
    pub insured: Money,
    #[serde(skip)]
    pub insured_days: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct PayrollLine {
    pub employee: i64,
    pub code: String,
    pub name: String,
    pub first_name: String,
    pub input: LineInput,
    #[serde(flatten)]
    pub figures: Figures,
    /// `Venit brut realizat`: the pay with the fund's medical leave and the tickets.
    pub earned: Money,
    /// `Salariu net` as the reference program shows it, `Venit net` less the tax: with the tickets and
    /// the benefit in kind, which `Rest de plată` leaves out.
    pub salary_net: Money,
    /// What overtime 1, overtime 2 and the night hours pay.
    pub hour_pay: [Money; 3],
}

/// A retention as computed on one line.
struct Kept {
    name: String,
    account: Symbol,
    from_pay: Money,
    from_base: Money,
    from_gross: Money,
}

/// What all the lines of a month are computed from.
struct PayMonth {
    month: Month,
    days: Vec<NaiveDate>,
    minimum: Money,
    settings: PayrollSettings,
    bonuses: BonusBook,
    leaves: Vec<Leave>,
    retentions: Vec<Retention>,
    sick: Vec<SickLeave>,
    awards: Vec<Awarded>,
    hour_kinds: Vec<HourKind>,
    redirects: Vec<Redirect>,
    average_wage: Money,
    /// `Salariu de încadrare` of the lines that the payroll already has.
    salaries: BTreeMap<i64, Money>,
}

/// A part of a line, for the statements.
#[derive(Default)]
struct NewPart {
    kind: &'static str,
    name: String,
    percent: Option<Percent>,
    amount: Money,
    /// Of a permanent bonus: which one, and what its percentage was taken of.
    bonus: Option<i64>,
    base: Option<Money>,
}

/// What one line comes to.
struct Computed {
    figures: Figures,
    hour_pay: [Money; 3],
    kept: Vec<Kept>,
    sick: Vec<SickPay>,
    parts: Vec<NewPart>,
    declared: Declared,
}

/// The columns of `payroll_declared` that are known when a line is computed.
#[derive(Default)]
struct Declared {
    exemption: String,
    exempt_base: Money,
    exempt_tax: Money,
    redirect_code: String,
    cas_floor: Money,
    cass_floor: Money,
    presents_free: Money,
    /// What of the line counts towards the minimum base, and the days of the active contract.
    held: Money,
    days: i64,
}

/// What one line pays, as far as the bases of CAS, CASS and tax need it. The payroll and
/// declaration 112 compute them here, so they cannot differ.
pub(crate) struct Pay<'a> {
    pub rules: &'a [ItemRule],
    pub items: [Money; 7],
    /// The bonuses of the month, of all employees.
    pub awards: &'a [Awarded],
    pub gross: Money,
    pub tax_free: Money,
    pub vouchers: Money,
    /// Of the vouchers: gift tickets owe CAS too, crèche and cultural ones only the tax
    /// (art. 139 (1) and 157 (2) Cod fiscal).
    pub gifts: Money,
    pub tax_only: Money,
    pub sick_fund: Money,
    /// The indemnities of medical leave that owe no CASS.
    pub sick_no_cass: Money,
    /// Those of Law 346/2002 owe no CAS (Cod fiscal art. 141 a) and norms 4^1 (1)).
    pub accident: Money,
}

impl Pay<'_> {
    /// The pay items and bonuses of the employee on which `due` says that nothing is owed.
    pub(crate) fn not_due(&self, employee: i64, due: fn(&ItemRule) -> bool) -> Money {
        let items = self.rules.iter().zip(self.items);
        let items = items.filter(|(r, _)| !due(r)).map(|(_, amount)| amount);
        let awards = self.awards.iter();
        let awards = awards.filter(|a| a.employee == employee && !due(&a.rule));
        items.chain(awards.map(|a| a.amount)).sum()
    }

    /// The bases of CAS and CASS.
    pub(crate) fn bases(&self, employee: &Employee) -> (Money, Money) {
        let cas = if employee.cas_due {
            self.gross - self.not_due(employee.id, |r| r.cas) - self.tax_free + self.sick_fund
                - self.accident
                + self.gifts
        } else {
            Money::ZERO
        };
        let cass = if employee.no_health {
            Money::ZERO
        } else {
            self.gross - self.not_due(employee.id, |r| r.cass) - self.tax_free + self.vouchers
                - self.tax_only
                + self.sick_fund
                - self.sick_no_cass
        };
        (cas, cass)
    }
}

/// An amount owed because of a payroll.
#[derive(Debug, Clone, Serialize)]
pub struct Due {
    pub account: Symbol,
    pub text: String,
    /// The credit balance of the account at the date.
    pub balance: Money,
    pub total: Money,
    pub paid: Money,
}

/// What the payment window starts with.
#[derive(Debug, Clone, Serialize)]
pub struct PaymentProposal {
    pub date: NaiveDate,
    pub document: String,
    pub lines: Vec<Due>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DuePayment {
    /// The account that is owed.
    pub account: Symbol,
    pub treasury: Symbol,
    pub amount: Money,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PayrollPayment {
    pub date: NaiveDate,
    pub lines: Vec<DuePayment>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeclarationRow {
    /// The position in the list of liabilities of the form.
    pub position: u32,
    pub code: &'static str,
    pub name: &'static str,
    pub amount: Money,
}

/// The amounts of declaration 112. The XML file is not made.
#[derive(Debug, Clone, Serialize)]
pub struct Declaration112 {
    pub month: Month,
    pub due: NaiveDate,
    pub validated: bool,
    pub rows: Vec<DeclarationRow>,
    pub representative: Representative,
}

#[derive(Debug, Clone, Serialize)]
pub struct EmployeeMonth {
    pub month: Month,
    #[serde(flatten)]
    pub figures: Figures,
    pub salary_net: Money,
    pub overtime_hours: u32,
    pub night_hours: u32,
    pub absence_hours: u32,
    /// `Concediu fără plată`: the periods of leave and what is typed on the line.
    pub unpaid_hours: u32,
    pub meal_vouchers: Money,
    pub gift_tickets: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct LeaveStatus {
    pub employee: i64,
    pub code: String,
    pub name: String,
    /// `Nr. zile predefinite pe an`, and the days for the part of the year with a contract.
    pub yearly: u32,
    pub entitled: u32,
    /// The working days of the year, and those of the contract without suspensions.
    pub year_days: u32,
    pub worked: u32,
    /// Working days of each month with a contract, and those of annual leave among them.
    pub worked_months: [u32; 12],
    pub months: [u32; 12],
    pub taken: u32,
    pub remaining: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Simulation {
    pub month: Month,
    /// Gives the deduction facts. Without it the calculator is free: the two fields below
    /// give the deduction, and nothing of the minimum wage is tax-free.
    #[serde(default)]
    pub employee: Option<i64>,
    /// `Cu deducere personală`.
    #[serde(default)]
    pub deduction: bool,
    /// `Nr. persoane întreținute`, 4 standing for 4 or more. Without it no deduction is
    /// given, also when it is asked for.
    #[serde(default)]
    pub persons: Option<u32>,
    #[serde(default)]
    pub gross: Option<Money>,
    #[serde(default)]
    pub net: Option<Money>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Simulated {
    pub gross: Money,
    pub cas: Money,
    pub cass: Money,
    pub net_income: Money,
    pub deduction: Money,
    pub base: Money,
    pub tax: Money,
    pub net: Money,
    pub cam: Money,
    /// The employer's CAS for hard or special working conditions.
    pub cas_employer: Money,
    /// CAS, CASS and tax.
    pub employee_total: Money,
    /// What the employer owes on top of the gross pay: CAM and that CAS.
    pub company_total: Money,
    /// The gross pay and what the employer owes on it.
    pub total: Money,
}

fn count(days: usize) -> u32 {
    u32::try_from(days).unwrap_or(u32::MAX)
}

/// The dependants of a month, the children at school and whether the employee is under 26.
pub(crate) fn deduction_facts(employee: &Employee, month: Month) -> (u32, u32, bool) {
    let (first, last) = (month.first_day(), month.last_day());
    let born = |cnp: &str| birth_date(cnp, last);
    let kept: Vec<_> = employee
        .dependants
        .iter()
        .filter(|d| d.from.is_none_or(|from| from <= last) && d.to.is_none_or(|to| to >= first))
        .collect();
    let pupils = kept
        .iter()
        .filter(|d| d.pupil && born(&d.cnp).is_none_or(|b| age(b, first) < 18))
        .count();
    let under_26 = born(&employee.cnp).is_some_and(|b| age(b, first) < 26);
    (count(kept.len()), count(pupils), under_26)
}

fn works_in(employee: &Employee, month: Month) -> bool {
    employee.hired.is_some_and(|h| h <= month.last_day())
        && employee.last_day.is_none_or(|l| l >= month.first_day())
}

fn check_input(input: &LineInput) -> Result<()> {
    let hours = [
        input.absence_hours,
        input.overtime_1,
        input.overtime_2,
        input.night_hours,
    ];
    if hours.into_iter().any(|h| h > MONTH_HOURS) || input.unpaid_hours > MONTH_HOURS {
        return Err(Error::OutOfRange("Ore"));
    }
    let percents = [
        input.overtime_1_percent,
        input.overtime_2_percent,
        input.night_percent,
    ];
    if percents
        .into_iter()
        .flatten()
        .any(|p| !(0..=100_000).contains(&p.units()))
    {
        return Err(Error::OutOfRange("Procent"));
    }
    // Art. 53 Codul muncii: not under 75%.
    if input
        .technical_percent
        .is_some_and(|p| !(7_500..=10_000).contains(&p.units()))
    {
        return Err(Error::OutOfRange("Procent șomaj tehnic"));
    }
    if input
        .plan
        .is_some_and(|p| !(0..=100_000).contains(&p.units()))
    {
        return Err(Error::OutOfRange("Realizare plan"));
    }
    whole_lei(input.severance, "Salarii compensatorii")?;
    for amount in input.items.into_iter().chain([input.vouchers]) {
        whole_lei(amount, "Suma")?;
    }
    whole_lei(input.salary.unwrap_or_default(), "Salariu de încadrare")?;
    whole_lei(input.advance.unwrap_or_default(), "Avans")
}

impl Ledger {
    pub fn payrolls(&self) -> Result<Vec<Payroll>> {
        let mut statement = self
            .conn
            .prepare("SELECT id FROM payroll ORDER BY month, number")?;
        let ids: Vec<i64> = statement
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        ids.into_iter().map(|id| self.payroll(id)).collect()
    }

    pub fn payroll(&self, id: i64) -> Result<Payroll> {
        let header = self
            .conn
            .query_row(
                "SELECT number, month, payment_date, hours, minimum_wage, validated
                 FROM payroll WHERE id = ?1",
                [id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get::<_, String>(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .optional()?
            .ok_or(Error::UnknownRecord("Statul de salarii"))?;
        let (number, month, payment_date, hours, minimum_wage, validated) = header;
        let lines = self.payroll_lines(id)?;
        let sum = |pick: fn(&Figures) -> Money| lines.iter().map(|l| pick(&l.figures)).sum();
        let month: Month = month.parse()?;
        let others: [Money; 4] = self.conn.query_row(
            "SELECT coalesce(sum(l.gross), 0), coalesce(sum(l.cas), 0),
                 coalesce(sum(l.cass), 0), coalesce(sum(l.tax), 0)
             FROM income_line l JOIN income_payroll s ON s.id = l.payroll WHERE s.month = ?1",
            [month.to_string()],
            |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?]),
        )?;
        let assimilated: Money = self.conn.query_row(
            "SELECT coalesce(sum(l.cam_base), 0) FROM payroll_line l
             JOIN employee e ON e.id = l.employee WHERE l.payroll = ?1
             AND e.contract IN ('collaborator', 'administrator', 'assimilated')",
            [id],
            |r| r.get(0),
        )?;
        let cam = salary::cam(sum(|f| f.cam_base))?;
        let base_in = |conditions: Conditions| -> Money {
            let mine = lines.iter().filter(|l| l.figures.conditions == conditions);
            mine.map(|l| l.figures.employer_base).sum()
        };
        let (cas_hard, cas_special) =
            salary::employer_cas(base_in(Conditions::Hard), base_in(Conditions::Special))?;
        let [gross, benefit, cas, cass, tax]: [Money; 5] = [
            sum(|f| f.gross),
            sum(|f| f.benefit),
            sum(|f| f.cas),
            sum(|f| f.cass),
            sum(|f| f.tax),
        ];
        Ok(Payroll {
            id,
            number,
            month,
            payment_date,
            hours,
            minimum_wage,
            validated,
            gross,
            advance: sum(|f| f.advance),
            tax,
            cas,
            cass,
            cam,
            cam_other: salary::cam(assimilated)?.min(cam),
            cas_difference: sum(|f| f.cas_difference),
            cass_difference: sum(|f| f.cass_difference),
            cas_hard,
            cas_special,
            sick_employer: sum(|f| f.sick_employer),
            sick_fund: sum(|f| f.sick_fund),
            benefit,
            head: Head {
                gross: gross - benefit + others[0],
                cas: cas + others[1],
                cass: cass + others[2],
                tax: tax + others[3],
            },
        })
    }

    pub fn payroll_lines(&self, payroll: i64) -> Result<Vec<PayrollLine>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT l.*, e.code, e.name, e.first_name, x.unpaid_hours, x.technical_percent,
                 x.severance, x.plan, x.from_window, x.benefit, o.percent_1, o.percent_2,
                 o.percent_night, o.pay_1, o.pay_2, o.pay_night, c.conditions,
                 c.base AS employer_base,
                 (SELECT coalesce(sum(r.from_gross), 0) FROM payroll_retention r
                  WHERE r.payroll = l.payroll AND r.employee = l.employee) AS retained_gross
             FROM payroll_line l JOIN employee e ON e.id = l.employee
             LEFT JOIN payroll_extra x ON x.payroll = l.payroll AND x.employee = l.employee
             LEFT JOIN payroll_overtime o ON o.payroll = l.payroll AND o.employee = l.employee
             LEFT JOIN payroll_conditions c ON c.payroll = l.payroll AND c.employee = l.employee
             WHERE l.payroll = ?1 ORDER BY e.code",
        )?;
        let mut items = self.conn.prepare_cached(
            "SELECT item, amount FROM payroll_item WHERE payroll = ?1 AND employee = ?2",
        )?;
        let rows = statement.query_map([payroll], line_from_row)?;
        let mut lines = Vec::new();
        for line in rows {
            let mut line = line?;
            let mut stored = items.query([payroll, line.employee])?;
            while let Some(row) = stored.next()? {
                let at: u32 = row.get(0)?;
                if let Some(item) = line.input.items.get_mut(at as usize) {
                    *item = row.get(1)?;
                }
            }
            lines.push(line);
        }
        Ok(lines)
    }

    /// A new payroll with the employees of the month. It is paid on the first day of
    /// the next month unless a date is given.
    pub fn create_payroll(
        &mut self,
        actor: &Actor,
        month: Month,
        payment_date: Option<NaiveDate>,
    ) -> Result<Payroll> {
        let tx = self.write()?;
        if month < FIRST_MONTH.parse()? {
            return Err(Error::Refused(
                "Statele de salarii se calculează de la 1 ianuarie 2025",
            ));
        }
        self.check_date(actor, month.last_day())?;
        if tx
            .prepare("SELECT 1 FROM payroll WHERE month = ?1")?
            .exists([month.to_string()])?
        {
            return Err(Error::Refused("Există deja un stat pentru această lună"));
        }
        let payment_date = payment_date.unwrap_or(month.next().first_day());
        if payment_date < month.first_day() {
            return Err(Error::OutOfRange("Data plății"));
        }
        let year = month.first_day().year();
        let number: u32 = match self.range_number(actor, NumberKind::Payroll, year)? {
            Some(number) => number.parse().map_err(|_| Error::InvalidNumber(number))?,
            None => tx.query_row(
                "SELECT coalesce(max(number), 0) + 1 FROM payroll",
                [],
                |r| r.get(0),
            )?,
        };
        tx.execute(
            "INSERT INTO payroll (number, month, payment_date, hours, minimum_wage)
             VALUES (?1, ?2, ?3, 0, 0)",
            params![number, month.to_string(), payment_date],
        )?;
        let id = tx.last_insert_rowid();
        self.load_payroll(&tx, id, month)?;
        log(&tx, actor, "adăugare stat de salarii", &month.to_string())?;
        tx.commit()?;
        self.payroll(id)
    }

    /// `Actualizare date`: computes every line again and keeps what was typed.
    pub fn refresh_payroll(&mut self, actor: &Actor, id: i64) -> Result<Payroll> {
        let tx = self.write()?;
        let payroll = self.open_payroll(actor, id)?;
        self.load_payroll(&tx, id, payroll.month)?;
        log(
            &tx,
            actor,
            "actualizare stat de salarii",
            &payroll.month.to_string(),
        )?;
        tx.commit()?;
        self.payroll(id)
    }

    pub(crate) fn load_payroll(&self, tx: &Transaction<'_>, id: i64, month: Month) -> Result<()> {
        let mut typed: Vec<(i64, LineInput)> = self
            .payroll_lines(id)?
            .into_iter()
            .map(|l| (l.employee, typed_input(&l)))
            .collect();
        self.add_taxable_per_diem(month, &mut typed)?;
        self.fill_payroll(tx, id, month, &typed, |e| {
            e.contract.is_salary() && works_in(e, month)
        })
    }

    /// Computes the lines of the employees that belong to a payroll, with what was typed.
    pub(crate) fn fill_payroll(
        &self,
        tx: &Transaction<'_>,
        id: i64,
        month: Month,
        typed: &[(i64, LineInput)],
        belongs: impl Fn(&Employee) -> bool,
    ) -> Result<()> {
        let data = self.pay_month(id, month)?;
        tx.execute("DELETE FROM payroll_line WHERE payroll = ?1", [id])?;
        tx.execute(
            "UPDATE payroll SET hours = ?2, minimum_wage = ?3 WHERE id = ?1",
            params![id, count(data.days.len()) * 8, data.minimum],
        )?;
        for employee in self.employees()?.iter().filter(|e| belongs(e)) {
            let input = typed
                .iter()
                .find(|(e, _)| *e == employee.id)
                .map_or_else(LineInput::default, |(_, input)| *input);
            self.put_line(tx, id, &data, employee, &input)?;
        }
        // Contracts of one person depend on each other; now all their lines are there.
        for line in self.payroll_lines(id)? {
            let employee = self.employee(line.employee)?;
            if !self.other_contracts(&employee, month)?.is_empty() {
                self.put_again(tx, id, &data, &employee)?;
            }
        }
        Ok(())
    }

    /// What the lines of `payroll` are computed from. Call it before its lines are removed.
    fn pay_month(&self, payroll: i64, month: Month) -> Result<PayMonth> {
        // A salary typed on the line is not the one of the employee.
        let mut statement = self.conn.prepare_cached(
            "SELECT employee, salary FROM payroll_line
             WHERE payroll = ?1 AND set_salary IS NULL AND salary > 0",
        )?;
        let salaries = statement
            .query_map([payroll], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(PayMonth {
            salaries,
            month,
            days: self.working_days(month)?,
            minimum: self.minimum_wage(month)?,
            settings: self.payroll_settings()?,
            bonuses: self.bonus_book()?,
            leaves: self.leaves()?,
            retentions: self.retentions()?,
            sick: self.sick_leaves()?,
            awards: self.awards_of(month)?,
            hour_kinds: self.hour_kinds()?,
            redirects: self.tax_redirects()?,
            average_wage: self.average_wage(month)?,
        })
    }

    pub fn save_payroll_line(
        &mut self,
        actor: &Actor,
        id: i64,
        employee: i64,
        input: &LineInput,
    ) -> Result<()> {
        let tx = self.write()?;
        let payroll = self.open_payroll(actor, id)?;
        check_input(input)?;
        let who = self.employee(employee)?;
        let line = self.line_of(id, employee)?;
        self.require_open_kinds(&line.input, input)?;
        // Asked when the severance is typed, not at every later change of the line.
        if input.severance != line.input.severance
            && !input.severance.is_zero()
            && who.last_day.is_none()
        {
            actor.confirm(
                "Sunt salarii compensatorii, dar ultima zi de lucru nu este completată în \
                 Salariați. Continuați?"
                    .to_owned(),
            )?;
        }
        let mut input = *input;
        // An amount left as the window gave it stays with the window.
        if line.figures.from_window && input.vouchers == line.input.vouchers {
            input.vouchers = Money::ZERO;
        }
        self.replace_line(&tx, id, payroll.month, &who, &input)?;
        log(&tx, actor, "modificare stat de salarii", &who.code)?;
        tx.commit()?;
        Ok(())
    }

    /// A predefined type that is locked in the settings stays on the lines that have it.
    fn require_open_kinds(&self, before: &LineInput, after: &LineInput) -> Result<()> {
        let Some(kinds) = self.payroll_settings()?.kinds else {
            return Ok(());
        };
        let hours = |i: &LineInput| [i.overtime_1, i.overtime_2, i.night_hours];
        for ((kind, old), new) in kinds.hours.iter().zip(hours(before)).zip(hours(after)) {
            if old == 0 && new > 0 {
                require_offered(&kind.name, kind.blocked)?;
            }
        }
        for ((kind, old), new) in kinds.items.iter().zip(before.items).zip(after.items) {
            if old.is_zero() && !new.is_zero() {
                require_offered(&kind.name, kind.blocked)?;
            }
        }
        Ok(())
    }

    fn line_of(&self, payroll: i64, employee: i64) -> Result<PayrollLine> {
        self.payroll_lines(payroll)?
            .into_iter()
            .find(|l| l.employee == employee)
            .ok_or(Error::UnknownRecord("Linia"))
    }

    fn replace_line(
        &self,
        tx: &Transaction<'_>,
        id: i64,
        month: Month,
        employee: &Employee,
        input: &LineInput,
    ) -> Result<()> {
        let data = self.pay_month(id, month)?;
        tx.execute(
            "DELETE FROM payroll_line WHERE payroll = ?1 AND employee = ?2",
            [id, employee.id],
        )?;
        self.put_line(tx, id, &data, employee, input)?;
        for other in self.other_contracts(employee, month)? {
            self.put_again(tx, id, &data, &other)?;
        }
        Ok(())
    }

    /// Computes an existing line again with what was typed on it, and nothing else.
    fn put_again(
        &self,
        tx: &Transaction<'_>,
        id: i64,
        data: &PayMonth,
        employee: &Employee,
    ) -> Result<()> {
        let lines = self.payroll_lines(id)?;
        let Some(line) = lines.iter().find(|l| l.employee == employee.id) else {
            return Ok(());
        };
        let input = typed_input(line);
        tx.execute(
            "DELETE FROM payroll_line WHERE payroll = ?1 AND employee = ?2",
            [id, employee.id],
        )?;
        self.put_line(tx, id, data, employee, &input)
    }

    /// Computes one line again with what was typed on it.
    pub(crate) fn recompute_line(
        &self,
        tx: &Transaction<'_>,
        id: i64,
        month: Month,
        employee: &Employee,
    ) -> Result<()> {
        let input = typed_input(&self.line_of(id, employee.id)?);
        self.replace_line(tx, id, month, employee, &input)
    }

    pub fn set_payment_date(&mut self, actor: &Actor, id: i64, date: NaiveDate) -> Result<()> {
        let tx = self.write()?;
        let payroll = self.open_payroll(actor, id)?;
        if date < payroll.month.first_day() {
            return Err(Error::OutOfRange("Data plății"));
        }
        tx.execute(
            "UPDATE payroll SET payment_date = ?2 WHERE id = ?1",
            params![id, date],
        )?;
        log(&tx, actor, "data plății salariilor", &date.to_string())?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_payroll(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let payroll = self.open_payroll(actor, id)?;
        tx.execute("DELETE FROM payroll WHERE id = ?1", [id])?;
        log(
            &tx,
            actor,
            "ștergere stat de salarii",
            &payroll.month.to_string(),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// An unvalidated payroll whose month is open.
    pub(crate) fn open_payroll(&self, actor: &Actor, id: i64) -> Result<Payroll> {
        let payroll = self.payroll(id)?;
        if payroll.validated {
            return Err(Error::Validated(format!("stat nr. {}", payroll.number)));
        }
        self.check_date(actor, payroll.month.last_day())?;
        Ok(payroll)
    }

    fn put_line(
        &self,
        tx: &Transaction<'_>,
        payroll: i64,
        data: &PayMonth,
        employee: &Employee,
        input: &LineInput,
    ) -> Result<()> {
        let Computed {
            figures: f,
            hour_pay,
            kept,
            sick,
            parts,
            declared,
        } = self.line_figures(payroll, data, employee, input)?;
        tx.execute(
            "INSERT INTO payroll_line VALUES (:payroll, :employee, :set_salary, :set_advance,
                 :absence_hours, :overtime_1, :overtime_2, :night_hours, :vouchers, :norm,
                 :salary, :permanent, :hours, :salary_worked, :extras, :leave_hours, :leave_pay,
                 :gross, :cas, :cass, :net_income, :deduction, :base, :tax, :net, :advance,
                 :retained_base, :retained, :rest, :cam_base, :cas_difference,
                 :cass_difference, :technical_pay, :sick_hours, :sick_employer, :sick_fund,
                 :tax_free, :insured, :insured_days, :no_tax_free)",
            named_params! {
                ":payroll": payroll,
                ":employee": employee.id,
                ":set_salary": input.salary,
                ":set_advance": input.advance,
                ":absence_hours": input.absence_hours,
                ":overtime_1": input.overtime_1,
                ":overtime_2": input.overtime_2,
                ":night_hours": input.night_hours,
                ":vouchers": if f.from_window {
                    ticket_sum(&self.tickets(payroll, employee.id)?, TicketKind::is_voucher)
                } else {
                    input.vouchers
                },
                ":norm": f.norm,
                ":salary": f.salary,
                ":permanent": f.permanent,
                ":hours": f.hours,
                ":salary_worked": f.salary_worked,
                ":extras": f.extras,
                ":leave_hours": f.leave_hours,
                ":leave_pay": f.leave_pay,
                ":gross": f.gross,
                ":cas": f.cas,
                ":cass": f.cass,
                ":net_income": f.net_income,
                ":deduction": f.deduction,
                ":base": f.base,
                ":tax": f.tax,
                ":net": f.net,
                ":advance": f.advance,
                ":retained_base": f.retained_base,
                ":retained": f.retained,
                ":rest": f.rest,
                ":cam_base": f.cam_base,
                ":cas_difference": f.cas_difference,
                ":cass_difference": f.cass_difference,
                ":technical_pay": f.technical_pay,
                ":sick_hours": f.sick_hours,
                ":sick_employer": f.sick_employer,
                ":sick_fund": f.sick_fund,
                ":tax_free": f.tax_free,
                ":insured": f.insured,
                ":insured_days": f.insured_days,
                ":no_tax_free": input.no_tax_free,
            },
        )?;
        tx.execute(
            "INSERT INTO payroll_extra VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                payroll,
                employee.id,
                input.unpaid_hours,
                input.technical_percent,
                input.severance,
                input.plan,
                f.from_window,
                f.benefit
            ],
        )?;
        let percents = [
            input.overtime_1_percent,
            input.overtime_2_percent,
            input.night_percent,
        ];
        let hours = [input.overtime_1, input.overtime_2, input.night_hours];
        if percents.iter().any(Option::is_some) || hours.iter().any(|h| *h > 0) {
            tx.execute(
                "INSERT INTO payroll_overtime VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    payroll,
                    employee.id,
                    percents[0],
                    percents[1],
                    percents[2],
                    hour_pay[0],
                    hour_pay[1],
                    hour_pay[2]
                ],
            )?;
        }
        tx.execute(
            "INSERT INTO payroll_declared VALUES (?1, ?2, ?3, ?4, ?5, ?6, '', ?7, ?8, ?9)",
            params![
                payroll,
                employee.id,
                declared.exemption,
                declared.exempt_base,
                declared.exempt_tax,
                declared.redirect_code,
                declared.cas_floor,
                declared.cass_floor,
                declared.presents_free
            ],
        )?;
        if f.conditions != Conditions::Normal {
            tx.execute(
                "INSERT INTO payroll_conditions VALUES (?1, ?2, ?3, ?4)",
                params![payroll, employee.id, f.conditions, f.employer_base],
            )?;
        }
        for p in parts {
            tx.execute(
                "INSERT INTO payroll_part VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    payroll,
                    employee.id,
                    p.kind,
                    p.name,
                    p.percent,
                    p.amount,
                    p.bonus,
                    p.base
                ],
            )?;
        }
        for s in sick {
            tx.execute(
                "INSERT INTO payroll_sick VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11,
                     ?12, ?13, ?14)",
                params![
                    payroll,
                    employee.id,
                    s.sick,
                    s.percent,
                    s.days,
                    s.days_employer,
                    s.days_fund,
                    s.employer,
                    s.fund,
                    s.difference_employer,
                    s.difference_fund,
                    s.base_days,
                    s.base_income,
                    s.daily
                ],
            )?;
        }
        for (at, amount) in (0_u32..).zip(input.items) {
            if !amount.is_zero() {
                tx.execute(
                    "INSERT INTO payroll_item VALUES (?1, ?2, ?3, ?4)",
                    params![payroll, employee.id, at, amount],
                )?;
            }
        }
        for k in kept {
            tx.execute(
                "INSERT INTO payroll_retention VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    payroll,
                    employee.id,
                    k.name,
                    k.account,
                    k.from_pay,
                    k.from_base,
                    k.from_gross
                ],
            )?;
        }
        Ok(())
    }

    /// The other salary contracts of the same person that work in the month.
    fn other_contracts(&self, employee: &Employee, month: Month) -> Result<Vec<Employee>> {
        if employee.cnp.is_empty() {
            return Ok(Vec::new());
        }
        let mut statement = self
            .conn
            .prepare_cached("SELECT id FROM employee WHERE cnp = ?1 AND id <> ?2 ORDER BY id")?;
        let ids: Vec<i64> = statement
            .query_map(params![employee.cnp, employee.id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut others = Vec::new();
        for id in ids {
            let other = self.employee(id)?;
            if other.contract.is_salary() && works_in(&other, month) {
                others.push(other);
            }
        }
        Ok(others)
    }

    /// The figures of a line as it is booked: with what the other contracts of the person
    /// change in it.
    fn line_figures(
        &self,
        payroll: i64,
        data: &PayMonth,
        employee: &Employee,
        input: &LineInput,
    ) -> Result<Computed> {
        let mut own = self.figures(payroll, data, employee, input)?;
        let others = self.other_contracts(employee, data.month)?;
        if others.is_empty() {
            return Ok(own);
        }
        // Art. 146 alin. (5^7) lit. e): the contracts of one person are held to the
        // minimum base together. The first of them carries what is missing.
        own.figures.cas_difference = Money::ZERO;
        own.figures.cass_difference = Money::ZERO;
        own.declared.cas_floor = Money::ZERO;
        own.declared.cass_floor = Money::ZERO;
        let lines = self.payroll_lines(payroll)?;
        let (mut held, mut days) = (own.declared.held, own.declared.days);
        let (mut cas, mut cass) = (own.figures.cas, own.figures.cass);
        let mut excepted = false;
        for other in std::iter::once(employee).chain(&others) {
            excepted |= self.employee_setup(other.id)?.full_time(other) || other.base_is_salary;
        }
        for other in &others {
            let line = lines.iter().find(|l| l.employee == other.id);
            let typed = line.map_or_else(LineInput::default, typed_input);
            let theirs = self.figures(payroll, data, other, &typed)?;
            held += theirs.declared.held;
            days = days.max(theirs.declared.days);
            cas += theirs.figures.cas;
            cass += theirs.figures.cass;
        }
        let lowest = data.minimum - tax_free_rule(data.month)?.0;
        let first = others.iter().all(|o| o.id > employee.id);
        if first && !excepted && held < lowest {
            let month_days = i64::from(count(data.days.len()).max(1));
            let minimum_base = share(lowest, days, month_days)?;
            (own.declared.cas_floor, own.figures.cas_difference) =
                salary::top_up(minimum_base, held, cas, salary::CAS_PERCENT)?;
            (own.declared.cass_floor, own.figures.cass_difference) =
                salary::top_up(minimum_base, held, cass, salary::CASS_PERCENT)?;
        }
        Ok(own)
    }

    fn figures(
        &self,
        payroll: i64,
        data: &PayMonth,
        employee: &Employee,
        input: &LineInput,
    ) -> Result<Computed> {
        // A percentage of the net salary that changes the net salary itself is of the amount
        // before it: the line is first computed without such a retention.
        let circular = data.retentions.iter().any(|r| {
            r.employee == employee.id
                && r.amount.is_zero()
                && r.applied == RetentionBase::Net
                && r.source != RetentionSource::Net
        });
        let net_before = match circular {
            true => {
                let first = self.figures_with(payroll, data, employee, input, Money::ZERO)?;
                first.figures.net.max(Money::ZERO)
            }
            false => Money::ZERO,
        };
        self.figures_with(payroll, data, employee, input, net_before)
    }

    fn figures_with(
        &self,
        payroll: i64,
        data: &PayMonth,
        employee: &Employee,
        input: &LineInput,
        net_before: Money,
    ) -> Result<Computed> {
        let PayMonth {
            month,
            days,
            settings,
            ..
        } = data;
        let month = *month;
        let setup = self.employee_setup(employee.id)?;
        let full_time = setup.full_time(employee);
        let active: Vec<NaiveDate> = days
            .iter()
            .copied()
            .filter(|d| {
                employee.hired.is_some_and(|h| h <= *d) && employee.last_day.is_none_or(|l| *d <= l)
            })
            .collect();
        let on_leave = |kinds: &[LeaveKind]| {
            let away = |day: &&NaiveDate| {
                data.leaves.iter().any(|l| {
                    l.employee == employee.id
                        && kinds.contains(&l.kind)
                        && (l.from..=l.to).contains(*day)
                })
            };
            count(active.iter().filter(away).count())
        };
        let month_days = count(days.len()).max(1);
        // The yellow cells that the accountant wrote over for this month.
        let over = self.line_override(payroll, employee.id)?;
        let norm = over.norm.unwrap_or(employee.daily_hours);
        let hours_of = |days: u32| match norm {
            0 => (employee.monthly_hours * days + month_days / 2) / month_days,
            norm => norm * days,
        };
        let norm_hours = hours_of(month_days).max(1);
        // As the reference program, a payroll keeps the salary it was made with: a change in `Salariați`
        // goes into the payrolls made after it. A salary paid by the hour follows the hours
        // of the month.
        let kept = data.salaries.get(&employee.id).copied();
        let full = match employee.salary_kind {
            SalaryKind::Monthly | SalaryKind::Plan => {
                input.salary.unwrap_or(kept.unwrap_or(employee.salary))
            }
            SalaryKind::Hourly => share(employee.hourly, norm_hours.into(), 1)?,
        };
        let part = |amount: Money, hours: u32| share(amount, hours.into(), norm_hours.into());

        let sick = self.sick_pay(employee, month, &active, &data.sick, full, month_days)?;
        // At reduced time or at another place of work the employee still works.
        let sick_days: u32 = sick.iter().filter(|s| !s.works).map(|s| s.days).sum();
        let lost_pay: Money = sick.iter().map(|s| s.lost).sum();
        let shorter_hours: u32 = sick
            .iter()
            .filter(|s| s.code == "10")
            .map(|s| hours_of(s.days) / 4)
            .sum();
        // Days without pay: the contract does not owe contributions for them.
        let unpaid_days = on_leave(&[
            LeaveKind::Unpaid,
            LeaveKind::Suspension,
            LeaveKind::ChildCare,
        ]);
        let technical_days = on_leave(&[LeaveKind::Technical]);
        let oug30_days = on_leave(&[LeaveKind::TechnicalOug30]);
        let parental_days = on_leave(&[LeaveKind::Parental]);
        let leave_hours = over
            .leave_hours
            .unwrap_or_else(|| hours_of(on_leave(&[LeaveKind::Annual])));
        let sick_hours = hours_of(sick_days);
        // The time taken off a day at reduced time, a half or four fifths.
        let reduced_hours = hours_of(on_leave(&[LeaveKind::Reduced50])) / 2
            + hours_of(on_leave(&[LeaveKind::Reduced80])) * 4 / 5;
        let present = hours_of(count(active.len()))
            .saturating_sub(leave_hours)
            .saturating_sub(hours_of(unpaid_days))
            .saturating_sub(hours_of(technical_days))
            .saturating_sub(hours_of(oug30_days))
            .saturating_sub(hours_of(parental_days))
            .saturating_sub(reduced_hours)
            .saturating_sub(sick_hours);
        let paid_for = present
            .checked_sub(input.absence_hours + input.unpaid_hours)
            .ok_or(Error::OutOfRange("Absențe"))?;
        // Hours typed below what the calendar gives are not worked and not paid.
        let typed_short = paid_for.saturating_sub(over.hours.unwrap_or(paid_for));
        let paid_for = over.hours.unwrap_or(paid_for);
        let salary_worked = match employee.salary_kind {
            SalaryKind::Monthly => part(full, paid_for)?,
            SalaryKind::Plan => {
                let done = input.plan.map_or(10_000, Percent::units);
                share(part(full, paid_for)?, done, 10_000)?
            }
            SalaryKind::Hourly => share(employee.hourly, paid_for.into(), 1)?,
        };
        let salary_worked = (salary_worked - lost_pay).max(Money::ZERO);
        let worked = paid_for.saturating_sub(shorter_hours);

        // As the reference program, a bonus on the salary of the contract is on `Salariu brut` also for one
        // who is paid by the hour.
        let contract = match employee.salary_kind {
            SalaryKind::Hourly if !employee.salary.is_zero() => employee.salary,
            _ => full,
        };
        let bonuses = data.bonuses.of(
            employee.id,
            month,
            Worked {
                salary: contract,
                salary_worked,
                hours: worked,
                leave: (part(full, leave_hours)?, leave_hours),
                idle: hours_of(technical_days + oug30_days + parental_days),
                norm_hours,
            },
        )?;
        let whole_month = data.bonuses.of(
            employee.id,
            month,
            Worked {
                salary: contract,
                salary_worked: full,
                hours: norm_hours,
                leave: (Money::ZERO, 0),
                idle: 0,
                norm_hours,
            },
        )?;
        let paid = |all: &[crate::bonus::Granted]| -> Money {
            all.iter().filter(|b| !b.mobility).map(|b| b.amount).sum()
        };
        let permanent = paid(&bonuses);
        let with_permanent = full + paid(&whole_month);
        let paid_in_leave = whole_month
            .iter()
            .filter(|b| !b.mobility && b.in_leave)
            .map(|b| b.amount)
            .sum();
        let mut parts: Vec<NewPart> = bonuses
            .into_iter()
            .map(|b| NewPart {
                kind: if b.mobility { "mobility" } else { "bonus" },
                name: b.name,
                percent: b.percent,
                amount: b.amount,
                bonus: Some(b.bonus),
                base: b.base,
            })
            .collect();

        let base_of = |bonuses: bool| if bonuses { with_permanent } else { full };
        let bases = settings.bases.unwrap_or([settings.on_bonuses; 3]);
        let extra = |bonuses: bool, hours: u32, percent: i64| {
            share(
                base_of(bonuses),
                i64::from(hours) * percent,
                i64::from(norm_hours) * 10_000,
            )
        };
        let mut own_hours = Money::ZERO;
        for line in self.line_hours(payroll, employee.id)? {
            let kind = data
                .hour_kinds
                .iter()
                .find(|k| k.id == line.kind)
                .ok_or(Error::UnknownRecord("Tipul de ore"))?;
            // A type without a percentage takes only the typed sum.
            let percent = kind.percent.map(|own| line.percent.unwrap_or(own));
            let amount = match percent {
                Some(percent) => {
                    let on = kind.on_bonuses.unwrap_or(settings.on_bonuses);
                    extra(on, line.hours, percent.units())?
                }
                None => line.amount,
            };
            own_hours += amount;
            parts.push(NewPart {
                kind: "hour",
                name: format!("{} ({} ore)", kind.name, line.hours),
                percent,
                amount,
                ..NewPart::default()
            });
        }

        // L. 19/2020 art. 3 and OUG 30/2020 art. XI: 75% of the salary of the days, not
        // more than 75% of the average gross salary for them.
        let capped = |days: u32| -> Result<Money> {
            let own = share(
                full,
                i64::from(hours_of(days)) * 7_500,
                i64::from(norm_hours) * 10_000,
            )?;
            let top = share(
                data.average_wage,
                i64::from(days) * 7_500,
                i64::from(month_days) * 10_000,
            )?;
            Ok(own.min(top))
        };
        let parental = capped(parental_days)?;
        if !parental.is_zero() {
            parts.push(NewPart {
                kind: "parental",
                name: "Indemnizație zile libere pentru părinți".to_owned(),
                amount: parental,
                ..NewPart::default()
            });
        }

        let tickets = self.tickets(payroll, employee.id)?;
        let listed = ticket_sum(&tickets, TicketKind::is_voucher);
        // An amount typed on the line wins over the window of tickets.
        let from_window = input.vouchers.is_zero() && !listed.is_zero();
        let vouchers = if from_window { listed } else { input.vouchers };
        let of_window = |wanted: fn(TicketKind) -> bool| match from_window {
            true => ticket_sum(&tickets, wanted),
            false => Money::ZERO,
        };
        // Art. 139 (1) and 157 (2) Cod fiscal: gift tickets also owe CAS and CAM; crèche
        // and cultural tickets owe the tax only.
        let gifts = of_window(|k| k == TicketKind::Gift);
        let tax_only = of_window(|k| matches!(k, TicketKind::Nursery | TicketKind::Cultural));
        // What is over the limit of art. 76 (4^1) is a benefit like any other.
        let clause: Money = parts
            .iter()
            .filter(|p| p.kind == "mobility")
            .map(|p| p.amount)
            .sum();
        let education = education_over(&tickets, month)?;
        let supplements = ticket_sum(&tickets, TicketKind::within_limit) - education;
        let room = share(full, 33, 100)? - clause;
        let free_of_tax = supplements.min(room.max(Money::ZERO));
        // The clause is paid outside the payroll, so its taxed part is income without money.
        let taxed_clause = (-room).max(Money::ZERO);
        // Presents within the limit of their holiday, aid and the way to work are not taxed
        // and owe no contributions (art. 76 (4) a) and 142 b)).
        let presents_free = self.presents_free(employee.id, month, &tickets)?;
        let presents = ticket_sum(&tickets, |k| k == TicketKind::Present);
        let benefit = ticket_sum(&tickets, |k| k == TicketKind::Benefit)
            + (presents - presents_free)
            + education
            + (supplements - free_of_tax)
            + taxed_clause;

        // As the reference program, the percentage of an overtime hour is its whole pay. That of a night
        // hour comes on top of the pay for the time worked.
        let percent = |typed: Option<Percent>, set: Percent| typed.unwrap_or(set).units();
        let hour_pay = [
            extra(
                bases[0],
                input.overtime_1,
                percent(input.overtime_1_percent, settings.overtime_1),
            )?,
            extra(
                bases[1],
                input.overtime_2,
                percent(input.overtime_2_percent, settings.overtime_2),
            )?,
            extra(
                bases[2],
                input.night_hours,
                percent(input.night_percent, settings.night),
            )?,
        ];
        let extras = hour_pay.into_iter().sum::<Money>()
            + input.items.into_iter().sum()
            + own_hours
            + parental
            + input.severance
            + benefit;
        let awards = data.awards.iter().filter(|a| a.employee == employee.id);
        let extras = extras + awards.map(|a| a.amount).sum::<Money>();
        let extras = over.extras.unwrap_or(extras);

        // Art. 150 Codul muncii: the average of the last three months, but not less than
        // the salary and the permanent bonuses. The bonuses of the leave stand with the
        // others of the month.
        let leave_pay = if leave_hours == 0 {
            Money::ZERO
        } else {
            let now = part(full, leave_hours)?;
            let (paid, hours): (Money, i64) = self.conn.query_row(
                "SELECT coalesce(sum(salary_worked + permanent + leave_pay), 0),
                     coalesce(sum(hours + leave_hours), 0) FROM (
                     SELECT l.* FROM payroll_line l JOIN payroll p ON p.id = l.payroll
                     WHERE l.employee = ?1 AND p.month < ?2 AND p.validated
                     ORDER BY p.month DESC LIMIT 3)",
                params![employee.id, month.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            match hours {
                0 => now,
                hours => {
                    let bonuses = part(paid_in_leave, leave_hours)?;
                    now.max(share(paid, leave_hours.into(), hours)? - bonuses)
                }
            }
        };
        let leave_pay = over.leave_pay.unwrap_or(leave_pay);
        // Art. 53 Codul muncii: at least 75% of the salary for the days of inactivity.
        let technical_percent = input.technical_percent.unwrap_or(settings.technical);
        let oug30 = capped(oug30_days)?;
        let technical_pay = share(
            full,
            i64::from(hours_of(technical_days)) * technical_percent.units(),
            i64::from(norm_hours) * 10_000,
        )? + oug30;
        let sick_employer: Money = sick.iter().map(SickPay::employer_total).sum();
        let sick_total: Money = sick.iter().map(SickPay::total).sum();
        let sick_fund = sick_total - sick_employer;
        // What the employer pays for medical leave is part of the gross pay.
        let gross = salary_worked + permanent + extras + leave_pay + technical_pay + sick_employer;
        let mine: Vec<&Retention> = data
            .retentions
            .iter()
            .filter(|r| {
                r.employee == employee.id
                    && r.source != RetentionSource::None
                    && r.from <= month.last_day()
                    && r.to.is_none_or(|to| to >= month.first_day())
            })
            .collect();
        let amount_of = |r: &Retention, gross: Money, net: Money| -> Result<Money> {
            Ok(if r.amount.is_zero() {
                let base = match r.applied {
                    RetentionBase::Salary => full,
                    RetentionBase::SalaryAndBonuses => with_permanent,
                    RetentionBase::Worked => salary_worked,
                    RetentionBase::Gross => gross,
                    RetentionBase::Net if r.source == RetentionSource::Net => net.max(Money::ZERO),
                    RetentionBase::Net => net_before,
                };
                share(base, r.percent.units(), 10_000)?
            } else if r.total.is_zero() {
                r.amount
            } else {
                // The total counts the months since the start, whatever was withheld.
                let months = (month.year() - r.from.year()) * 12
                    + month.first_day().month0() as i32
                    - r.from.month0() as i32;
                let before = r.amount.bani().saturating_mul(months.max(0).into());
                r.amount
                    .min(Money::from_bani((r.total.bani() - before).max(0)))
            })
        };
        let kept_as = |r: &Retention, from_pay: Money, from_base: Money, from_gross: Money| Kept {
            name: r.name.clone(),
            account: r
                .account
                .clone()
                .unwrap_or_else(|| settings.accounts.retentions.clone()),
            from_pay,
            from_base,
            from_gross,
        };
        // As the reference program, a retention from the worked or the total salary lowers the gross pay, so
        // the contributions and the tax follow it. A percentage of the gross pay is of the
        // amount before the retention.
        let before = gross;
        let mut gross = gross;
        let mut off_gross = Vec::new();
        for r in &mine {
            let most = match r.source {
                RetentionSource::Worked => salary_worked,
                RetentionSource::Gross => before,
                _ => continue,
            };
            let amount = amount_of(r, before, Money::ZERO)?.min(most).min(gross);
            gross -= amount;
            off_gross.push(kept_as(r, Money::ZERO, Money::ZERO, amount));
        }
        let accident: Money = sick
            .iter()
            .filter(|s| {
                data.sick
                    .iter()
                    .any(|leave| leave.id == s.sick && leave.payer == crate::sick::FAAMBP)
            })
            .map(SickPay::total)
            .sum();
        let sick_no_cass: Money = sick.iter().filter(|s| !s.cass).map(SickPay::total).sum();
        let sick_exempt: Money = sick.iter().filter(|s| !s.taxed).map(SickPay::total).sum();

        let (free_amount, free_ceiling) = tax_free_rule(month)?;
        // Full time, at the main job, a base salary equal to the minimum wage and a gross
        // income under the ceiling. As the reference program, not for a salary typed by hand on the line.
        let free = !input.no_tax_free
            && input.salary.is_none()
            && employee.contract == Contract::Permanent
            && employee.main_job
            && full_time
            && employee.salary_kind == SalaryKind::Monthly
            && full == data.minimum
            && gross <= free_ceiling;
        // OUG 156/2024 art. LXVI (4) and OUG 89/2025 art. III (4): the amount is reduced by
        // the part of the month without salary income. Paid leave, medical leave, technical
        // unemployment and paid days off keep it whole.
        let without_income = (norm_hours.saturating_sub(hours_of(count(active.len())))
            + hours_of(unpaid_days)
            + reduced_hours
            + input.unpaid_hours
            + input.absence_hours
            + typed_short)
            .min(norm_hours);
        let tax_free = if free {
            let due = (norm_hours - without_income).into();
            share(free_amount, due, norm_hours.into())?.min(gross)
        } else {
            Money::ZERO
        };

        let pay = Pay {
            rules: &settings.items,
            items: input.items,
            awards: &data.awards,
            gross,
            tax_free,
            vouchers,
            gifts,
            tax_only,
            sick_fund,
            sick_no_cass,
            accident,
        };
        let without = |due: fn(&ItemRule) -> bool| pay.not_due(employee.id, due);
        let (cas_base, cass_base) = pay.bases(employee);
        let (dependants, pupils, under_26) = deduction_facts(employee, month);
        let mut income = Income {
            gross: gross + vouchers + sick_fund,
            cas_base,
            cass_base,
            taxable: gross - without(|r| r.tax) + vouchers + sick_fund - sick_exempt,
            exempt_contributions: if employee.cas_due {
                salary::cas(sick_exempt)?
            } else {
                Money::ZERO
            },
            minimum: data.minimum,
            main_job: employee.main_job,
            // What an exempt employee would owe is computed too: D112 declares it.
            taxed: true,
            dependants,
            under_26,
            pupils,
            relief: Money::ZERO,
        };

        // Kept from the pay, lowering the taxable base, or both.
        let keep = |r: &Retention, net: Money| -> Result<Kept> {
            let amount = amount_of(r, gross, net)?;
            let (from_pay, from_base) = match r.source {
                RetentionSource::Net => (amount, Money::ZERO),
                RetentionSource::Taxable => (amount, amount),
                RetentionSource::BaseOnly => (Money::ZERO, amount),
                RetentionSource::Worked | RetentionSource::Gross | RetentionSource::None => {
                    (Money::ZERO, Money::ZERO)
                }
            };
            Ok(kept_as(r, from_pay, from_base, Money::ZERO))
        };
        let on_pay =
            |r: &&&Retention| !matches!(r.source, RetentionSource::Worked | RetentionSource::Gross);
        // A percentage of the net salary waits for the tax.
        let after_tax = |r: &&&Retention| {
            r.amount.is_zero()
                && r.applied == RetentionBase::Net
                && r.source == RetentionSource::Net
        };
        let mut kept = mine
            .iter()
            .filter(on_pay)
            .filter(|r| !after_tax(r))
            .map(|r| keep(r, Money::ZERO))
            .collect::<Result<Vec<_>>>()?;
        // The tax-free amount lowers the taxable base, not the net income that is shown.
        let lowered = kept.iter().map(|k| k.from_base).sum::<Money>();
        income.relief = over.held_base.unwrap_or(lowered) + tax_free;
        let mut taxes = salary::taxes(&income)?;
        // OUG 30/2020 art. XI: the allowance is taxed as pay outside the main job, so the
        // personal deduction is for the rest of the net income only.
        if !oug30.is_zero() {
            let own_net = oug30 - share(oug30, 25, 100)? - share(oug30, 10, 100)?;
            let rest = (taxes.net_income - own_net).max(Money::ZERO);
            if taxes.deduction > rest {
                taxes.deduction = rest;
                taxes.base = (taxes.net_income - rest - income.relief).max(Money::ZERO);
                taxes.tax = share(taxes.base, 10, 100)?;
            }
        }
        let mut declared = Declared {
            presents_free,
            ..Declared::default()
        };
        if !employee.taxed {
            declared.exemption = setup.exemption.clone();
            declared.exempt_base = std::mem::take(&mut taxes.base);
            declared.exempt_tax = std::mem::take(&mut taxes.tax);
            taxes.deduction = Money::ZERO;
        }
        // A benefit in kind is taxed, but it is not money to pay.
        let net = gross + sick_fund - taxes.cas - taxes.cass - taxes.tax - benefit;
        for r in mine.iter().filter(after_tax) {
            kept.push(keep(r, net)?);
        }

        if let Some(r) = data.redirects.iter().find(|r| {
            r.employee == employee.id && r.from <= month.last_day() && r.to >= month.first_day()
        }) {
            // Never above 3.5% of the tax, so the limit is rounded down.
            let limit = Money::from_bani(taxes.tax.bani() * REDIRECT_LIMIT / 1_000_000 * 100);
            let wanted = if r.amount.is_zero() {
                share(taxes.tax, r.percent.units(), 10_000)?
            } else {
                r.amount
            };
            if !wanted.min(limit).is_zero() {
                declared.redirect_code = r.tax_code.clone();
                parts.push(NewPart {
                    kind: "redirect",
                    name: r.name.clone(),
                    percent: Some(r.percent),
                    amount: wanted.min(limit),
                    ..NewPart::default()
                });
            }
        }

        // Typed totals replace the retentions of the month with one line.
        if over.held.is_some() || over.held_base.is_some() {
            let from_pay = over
                .held
                .unwrap_or_else(|| kept.iter().map(|k| k.from_pay).sum());
            let account = kept.first().map_or_else(
                || settings.accounts.retentions.clone(),
                |k| k.account.clone(),
            );
            kept = vec![Kept {
                name: "Rețineri modificate în stat".to_owned(),
                account,
                from_pay,
                from_base: over.held_base.unwrap_or(lowered),
                from_gross: Money::ZERO,
            }];
        }
        let retained_gross = off_gross.iter().map(|k| k.from_gross).sum();
        kept.extend(off_gross);
        let retained: Money = kept.iter().map(|k| k.from_pay).sum();
        let advance = input
            .advance
            .unwrap_or_else(|| employee.advance.min((net - retained).max(Money::ZERO)));
        let (mut cas_difference, mut cass_difference) = (Money::ZERO, Money::ZERO);
        // The indemnities do not count towards the minimum.
        declared.held = (income.cas_base - (sick_total - accident)).max(Money::ZERO);
        let indemnified = sick.iter().map(|s| s.days_employer + s.days_fund).sum();
        // The contract is active on a day of absence, unless it was suspended for it (art. 51 (2)
        // Codul muncii), which is a leave or unpaid hours here.
        declared.days = salary::declared_days(
            worked + leave_hours + input.absence_hours,
            norm,
            month_days.into(),
            indemnified,
        );
        // Art. 146 (5^7) d) exempts old-age pensioners only. As the reference program, `Pensionar` alone
        // changes nothing: `Baza contribuții egală cu salariul` lifts the minimum base.
        if employee.contract == Contract::Permanent
            && !employee.base_is_salary
            // The minimum base is owed by part-time contracts, not by a shorter full norm.
            && !(full_time && employee.daily_hours != 8)
        {
            // The minimum base of the days that declaration 112 counts, so the books and
            // the declaration are the same. While the tax-free part exists, it is the
            // minimum wage without it, whether or not anyone here receives it.
            let minimum_base = share(data.minimum - free_amount, declared.days, month_days.into())?;
            let (cas_held, cass_held) = if sick_total.is_zero() {
                (income.cas_base, income.cass_base)
            } else if employee.no_health {
                (declared.held, Money::ZERO)
            } else {
                (declared.held, declared.held)
            };
            (declared.cas_floor, cas_difference) =
                salary::top_up(minimum_base, cas_held, taxes.cas, salary::CAS_PERCENT)?;
            (declared.cass_floor, cass_difference) =
                salary::top_up(minimum_base, cass_held, taxes.cass, salary::CASS_PERCENT)?;
        }
        // CAM is not owed on what a state budget pays (art. 220^5).
        let cam_pay = gross - without(|r| r.cam) - tax_free - oug30 + gifts;
        // The base of a later medical leave adds the medical leave of the month by itself.
        let insured = cam_pay + oug30 - sick_employer;
        // For norm 0 the worked days are the worked hours by 8, rounded half up.
        let insured_days = match (input.absence_hours + input.unpaid_hours).checked_div(norm) {
            None => (worked + leave_hours + 4) / 8,
            Some(absent) => count(active.len())
                .saturating_sub(unpaid_days + sick_days)
                .saturating_sub(absent),
        };
        let conditions = if employee.cas_due {
            employee.conditions
        } else {
            Conditions::Normal
        };
        let figures = Figures {
            norm,
            salary: full,
            permanent,
            hours: worked,
            salary_worked,
            extras,
            leave_hours,
            leave_pay,
            gross,
            cas: taxes.cas,
            cass: taxes.cass,
            net_income: taxes.net_income,
            deduction: taxes.deduction,
            base: taxes.base,
            tax: taxes.tax,
            net,
            advance,
            retained_base: income.relief - tax_free,
            retained,
            retained_gross,
            rest: net - advance - retained,
            // Nor for censors and members of councils under mandate.
            cam_base: if employee.no_cam || employee.contract == Contract::Collaborator {
                Money::ZERO
            } else if settings.cam_on_sick {
                cam_pay
            } else {
                cam_pay - sick_employer
            },
            cas_difference,
            cass_difference,
            technical_pay,
            sick_hours,
            sick_employer,
            sick_fund,
            tax_free,
            severance: input.severance,
            benefit,
            from_window,
            conditions,
            // Art. 140 and 146 (7): the CAS base of the employee.
            employer_base: match conditions {
                Conditions::Normal => Money::ZERO,
                Conditions::Hard | Conditions::Special => income.cas_base,
            },
            insured,
            insured_days: if insured.is_zero() { 0 } else { insured_days },
        };
        Ok(Computed {
            figures,
            hour_pay,
            kept,
            sick,
            parts,
            declared,
        })
    }

    /// Books the payroll: the gross pay, what is held from it in one compound entry,
    /// and the employer's contributions.
    pub fn validate_payroll(&mut self, actor: &Actor, id: i64) -> Result<Vec<Entry>> {
        let tx = self.write()?;
        let payroll = self.open_payroll(actor, id)?;
        let lines = self.payroll_lines(id)?;
        if lines.is_empty() {
            return Err(Error::Refused("Statul nu are salariați"));
        }
        let short: Vec<String> = lines
            .iter()
            .filter(|l| l.figures.rest.is_negative())
            .map(|l| {
                format!(
                    "{} {} {}: restul de plată este negativ",
                    l.code, l.name, l.first_name
                )
            })
            .collect();
        if !short.is_empty() {
            return Err(Error::Report(short));
        }
        let mut pensioners = Vec::new();
        let mut withheld = Vec::new();
        for line in &lines {
            let f = &line.figures;
            if !f.retained.is_zero() && f.retained.bani() * 2 > f.net.bani() {
                withheld.push(format!("{} {}", line.name, line.first_name));
            }
            if f.cas_difference.is_zero() && f.cass_difference.is_zero() {
                continue;
            }
            let who = self.employee(line.employee)?;
            if who.pensioner && !who.base_is_salary {
                pensioners.push(format!("{} {}", who.name, who.first_name));
            }
        }
        if !withheld.is_empty() {
            actor.confirm(format!(
                "Reținerile trec de jumătate din salariul net pentru: {}. Cumulate, ele nu pot \
                 depăși jumătate din net (Codul muncii art. 169 alin. (4)). Validați statul?",
                withheld.join(", ")
            ))?;
        }
        if !pensioners.is_empty() {
            actor.confirm(format!(
                "Se datorează diferențe de CAS/CASS pentru pensionarii cu timp parțial: {}. \
                 Sunt exceptați numai pensionarii pentru limită de vârstă din sistemul public, \
                 fără pensie de serviciu și fără pensie dintr-un sistem neintegrat (art. 146 \
                 alin. (5^7) lit. d) Cod fiscal), pe baza unui document. Nu sunt exceptate prin \
                 ele însele pensia de invaliditate, cea anticipată și cea de urmaș. Pentru cei \
                 exceptați bifați „Baza contribuții egală cu salariul” în Salariați și \
                 actualizați statul. Validați statul așa cum este?",
                pensioners.join(", ")
            ))?;
        }
        if self.income_without_statement(payroll.month)? {
            actor.confirm(
                "Luna are venituri de zilieri, drepturi de autor, arendă sau sport fără \
                 borderou. După validarea statului, borderoul lor se mai poate înregistra \
                 numai devalidând statul. Validați statul fără ele?"
                    .to_owned(),
            )?;
        }
        let changed = self.changed_since_computed(id, payroll.month, &lines)?;
        if !changed.is_empty() {
            actor.confirm(format!(
                "Datele s-au schimbat după calculul statului. Cu „Actualizare date” s-ar \
                 modifica drepturile pentru: {}. Validați statul așa cum este?",
                changed.join(", ")
            ))?;
        }
        let accounts = self.payroll_settings()?.accounts;
        let costs = self.activity_costs(id, &lines, &payroll)?;
        let redirected: Vec<(String, Money)> = tx
            .prepare(
                "SELECT name, sum(amount) FROM payroll_part
                 WHERE payroll = ?1 AND kind = 'redirect' GROUP BY name ORDER BY name",
            )?
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let entry = |debit: &Symbol, credit: &Symbol, amount: Money, text: &str| NewEntry {
            date: payroll.month.last_day(),
            document: payroll.number.to_string(),
            debit: debit.clone(),
            credit: credit.clone(),
            amount,
            explanation: text.to_owned(),
            kind: "Salarii".to_owned(),
        };

        let named = |text: &str, cost: &ActivityCost| match &cost.name {
            Some(name) => format!("{text} - {name}"),
            None => text.to_owned(),
        };

        // Each entry says whether its credit account is then owed.
        let book = |new: NewEntry, header: Option<Header<'_>>, payable: bool| -> Result<i64> {
            self.check_pair(&new.debit, &new.credit)?;
            let entry = insert_entry(&tx, &new, header)?;
            tx.execute(
                "INSERT INTO payroll_entry VALUES (?1, ?2, ?3)",
                params![id, entry, payable],
            )?;
            Ok(entry)
        };
        let of_activity = |entry: i64, cost: &ActivityCost| -> Result<()> {
            if let Some(activity) = cost.activity {
                tx.execute(
                    "INSERT INTO payroll_activity VALUES (?1, ?2)",
                    [entry, activity],
                )?;
            }
            Ok(())
        };
        // The gross pay of one group and what is withheld from it.
        let book_pay = |assimilated: bool| -> Result<()> {
            let mut pay = Withheld::default();
            for line in &lines {
                if self.employee(line.employee)?.contract.is_assimilated() == assimilated {
                    pay.add(&line.figures);
                }
            }
            let held: Vec<(Symbol, Money)> = tx
                .prepare(
                    "SELECT r.account, sum(r.from_pay) FROM payroll_retention r
                     JOIN employee e ON e.id = r.employee
                     WHERE r.payroll = ?1
                         AND (e.contract IN ('collaborator', 'administrator', 'assimilated')) = ?2
                     GROUP BY r.account ORDER BY r.account",
                )?
                .query_map(params![id, assimilated], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let (expense, owed, tax, gross, texts) = if assimilated {
                (
                    &accounts.other_expense,
                    &accounts.other_payable,
                    &accounts.other_tax,
                    "Ch. - alte categorii asimilate salariilor",
                    [
                        "Rețineri - alte categorii asimilate salariilor",
                        "Impozit - alte categorii asim. salariilor",
                        "CAS individuală - alte categorii asim. salariilor",
                        "CASS individuală - alte categorii asim. salariilor",
                        "Avans - alte categorii asim. salariilor",
                    ],
                )
            } else {
                (
                    &accounts.expense,
                    &accounts.salaries,
                    &accounts.tax,
                    "Cheltuieli cu salariile",
                    [
                        "Rețineri - salariați",
                        "Impozit - salarii",
                        "CAS individuală - salariați",
                        "CASS individuală - salariați",
                        "Avans - salariați",
                    ],
                )
            };
            for cost in costs.iter().filter(|c| c.assimilated == assimilated) {
                if !cost.gross.is_zero() {
                    let new = entry(expense, owed, cost.gross, &named(gross, cost));
                    of_activity(book(new, None, true)?, cost)?;
                }
            }
            // The health fund's part of medical leave: a claim on the fund, moved to the
            // pay, from which it is withheld and paid. The employer's part is in the gross.
            if !pay.sick_fund.is_zero() {
                let (fund, sick) = (&accounts.sick_fund, &accounts.sick_payable);
                let text = "Concedii medicale suportate din FNUASS";
                book(entry(fund, sick, pay.sick_fund, text), None, false)?;
                let text = "Indemnizații de concediu medical";
                book(entry(sick, owed, pay.sick_fund, text), None, true)?;
            }
            let [header, tax_text, cas_text, cass_text, advance_text] = texts;
            let mut withheld = vec![
                (tax, pay.tax, tax_text, true),
                (&accounts.cas, pay.cas, cas_text, true),
                (&accounts.cass, pay.cass, cass_text, true),
                (&accounts.advances, pay.advance, advance_text, false),
            ];
            withheld.extend(held.iter().map(|(to, amount)| (to, *amount, header, true)));
            let mut compound = None;
            for (account, amount, text, payable) in withheld {
                if amount.is_zero() {
                    continue;
                }
                let made = book(
                    entry(owed, account, amount, text),
                    Some(Header {
                        compound,
                        side: Side::Debit,
                        explanation: header,
                    }),
                    payable,
                )?;
                compound.get_or_insert(made);
            }
            Ok(())
        };
        book_pay(false)?;
        for (name, amount) in redirected {
            let text = format!("Redirecționare impozit - {name}");
            let entry = entry(&accounts.tax, &accounts.redirected, amount, &text);
            book(entry, None, true)?;
        }
        for (expense, source, text, meals) in [
            (
                &accounts.voucher_expense,
                &accounts.vouchers,
                "Tichete de masă / Vacanță",
                true,
            ),
            (
                &accounts.benefit_expense,
                &accounts.benefit,
                "Alte tichete",
                false,
            ),
        ] {
            for cost in &costs {
                let amount = if meals { cost.meals } else { cost.benefits };
                if !amount.is_zero() {
                    let new = entry(expense, source, amount, &named(text, cost));
                    of_activity(book(new, None, false)?, cost)?;
                }
            }
        }
        // OMFP 1802/2014: a benefit in kind is pay that was given already.
        for cost in costs.iter().filter(|c| !c.in_kind.is_zero()) {
            let owed = if cost.assimilated {
                &accounts.other_payable
            } else {
                &accounts.salaries
            };
            let text = named("Avantaje în natură", cost);
            let new = entry(&accounts.benefit_expense, owed, cost.in_kind, &text);
            of_activity(book(new, None, true)?, cost)?;
            let text = named("Avantaje în natură acordate", cost);
            book(
                entry(owed, &accounts.in_kind, cost.in_kind, &text),
                None,
                false,
            )?;
        }
        book_pay(true)?;
        for cost in &costs {
            let differences = [
                (
                    &accounts.cas_difference,
                    &accounts.cas,
                    cost.cas_difference,
                    "Diferență CAS",
                ),
                (
                    &accounts.cass_difference,
                    &accounts.cass,
                    cost.cass_difference,
                    "Diferență CASS",
                ),
            ];
            for (expense, liability, amount, text) in differences {
                if !amount.is_zero() {
                    let new = entry(expense, liability, amount, &named(text, cost));
                    of_activity(book(new, None, true)?, cost)?;
                }
            }
        }
        // As the reference program: the other persons of the month are in the same note, and CAM closes it.
        self.income_into_payroll(&tx, actor, id, payroll.month)?;
        for cost in &costs {
            if !cost.cam.is_zero() {
                let (expense, owed, text) = if cost.assimilated {
                    (
                        &accounts.cam_other_expense,
                        &accounts.cam_other,
                        "CAM - alte categorii",
                    )
                } else {
                    (&accounts.cam_expense, &accounts.cam, "CAM")
                };
                let new = entry(expense, owed, cost.cam, &named(text, cost));
                of_activity(book(new, None, true)?, cost)?;
            }
        }
        for cost in costs.iter().filter(|c| !c.cas_employer.is_zero()) {
            let (expense, owed) = (&accounts.cas_employer_expense, &accounts.cas_employer);
            let text = named("CAS - angajator", cost);
            let new = entry(expense, owed, cost.cas_employer, &text);
            of_activity(book(new, None, true)?, cost)?;
        }
        // Master data may change later; D112 declares the office of this day.
        tx.execute(
            "UPDATE payroll_declared SET office_code = coalesce(
                 (SELECT b.tax_code FROM employee_branch e JOIN branch b ON b.id = e.branch
                  WHERE e.employee = payroll_declared.employee),
                 (SELECT w.tax_code FROM employee e JOIN work_point w ON w.name = e.work_point
                  WHERE e.id = payroll_declared.employee), '')
             WHERE payroll = ?1",
            [id],
        )?;
        tx.execute("UPDATE payroll SET validated = 1 WHERE id = ?1", [id])?;
        log(
            &tx,
            actor,
            "validare stat de salarii",
            &payroll.month.to_string(),
        )?;
        tx.commit()?;
        self.payroll_note(id)
    }

    /// What the window of a line books: meal tickets and holiday vouchers, the other
    /// tickets, and what is given in kind.
    fn window_costs(&self, payroll: i64, line: &PayrollLine) -> Result<(Money, Money, Money)> {
        let tickets = self.tickets(payroll, line.employee)?;
        let meal = |k| matches!(k, TicketKind::Meal | TicketKind::Holiday);
        let beside = ticket_sum(&tickets, |k| !k.is_voucher() && k.is_booked());
        Ok(match line.figures.from_window {
            true => (
                ticket_sum(&tickets, meal),
                ticket_sum(&tickets, |k| k.is_voucher() && !meal(k)),
                beside,
            ),
            false => (line.input.vouchers, Money::ZERO, beside),
        })
    }

    /// The employer's cost of each activity, of the employees and then of those assimilated
    /// to them. What no activity takes comes last.
    fn activity_costs(
        &self,
        payroll: i64,
        lines: &[PayrollLine],
        head: &Payroll,
    ) -> Result<Vec<ActivityCost>> {
        let activities = self.groups(GroupCategory::Activities)?;
        let mut costs: Vec<ActivityCost> = Vec::new();
        for line in lines {
            let f = &line.figures;
            let assimilated = self.employee(line.employee)?.contract.is_assimilated();
            let mut parts = self.employee_setup(line.employee)?.activities;
            parts.sort_by_key(|p| p.activity);
            let (ids, shares): (Vec<Option<i64>>, Vec<i64>) = if parts.is_empty() {
                (vec![None], vec![10_000])
            } else {
                parts
                    .iter()
                    .map(|p| (Some(p.activity), p.percent.units()))
                    .unzip()
            };
            let gross = split(f.gross - f.benefit, &shares)?;
            let (meals, benefits, in_kind) = self.window_costs(payroll, line)?;
            let meals = split(meals, &shares)?;
            let benefits = split(benefits, &shares)?;
            let in_kind = split(in_kind, &shares)?;
            let cas = split(f.cas_difference, &shares)?;
            let cass = split(f.cass_difference, &shares)?;
            let cam_base = split(f.cam_base, &shares)?;
            let employer_base = split(f.employer_base, &shares)?;
            // Special conditions owe twice as much of the same base.
            let weight = if f.conditions == Conditions::Special {
                2
            } else {
                1
            };
            for (at, &activity) in ids.iter().enumerate() {
                let same =
                    |c: &ActivityCost| (c.assimilated, c.activity) == (assimilated, activity);
                let found = match costs.iter().position(same) {
                    Some(found) => found,
                    None => {
                        let name = activity
                            .and_then(|a| activities.iter().find(|g| g.id == a))
                            .map(|g| g.name.clone());
                        costs.push(ActivityCost {
                            assimilated,
                            activity,
                            name,
                            ..ActivityCost::default()
                        });
                        costs.len() - 1
                    }
                };
                let cost = &mut costs[found];
                cost.gross += gross[at];
                cost.meals += meals[at];
                cost.benefits += benefits[at];
                cost.in_kind += in_kind[at];
                cost.cas_difference += cas[at];
                cost.cass_difference += cass[at];
                cost.cam_base += cam_base[at];
                cost.employer_weight += employer_base[at].bani() * weight;
            }
        }
        costs.sort_by_key(|c| (c.assimilated, c.activity.is_none(), c.activity));
        // CAM is rounded once on the whole base, as declaration 112 does it. The part of the
        // assimilated persons is rounded on theirs. Each part is shared by the base of the
        // activities.
        let first = costs.partition_point(|c| !c.assimilated);
        let (employees, others) = costs.split_at_mut(first);
        let groups = [
            (employees, head.cam - head.cam_other),
            (others, head.cam_other),
        ];
        for (group, cam) in groups {
            let base: Money = group.iter().map(|c| c.cam_base).sum();
            let mut left = cam;
            let count = group.len();
            for (at, cost) in group.iter_mut().enumerate() {
                cost.cam = if at + 1 == count || base.is_zero() {
                    left
                } else {
                    share(cam, cost.cam_base.bani(), base.bani())?
                };
                left -= cost.cam;
            }
        }
        let owed = head.cas_hard + head.cas_special;
        let weight: i64 = costs.iter().map(|c| c.employer_weight).sum();
        let last = costs.iter().rposition(|c| c.employer_weight != 0);
        let mut left = owed;
        for (at, cost) in costs.iter_mut().enumerate() {
            cost.cas_employer = if Some(at) == last {
                left
            } else if cost.employer_weight == 0 {
                Money::ZERO
            } else {
                share(owed, cost.employer_weight, weight)?
            };
            left -= cost.cas_employer;
        }
        Ok(costs)
    }

    /// The people whose pay a fresh computation would change, because of what was typed
    /// in `Salariați`, `Concedii` or elsewhere after the last `Actualizare date`.
    fn changed_since_computed(
        &self,
        id: i64,
        month: Month,
        lines: &[PayrollLine],
    ) -> Result<Vec<String>> {
        let data = self.pay_month(id, month)?;
        let mut names = Vec::new();
        let mut due = Vec::new();
        for employee in self.employees()? {
            if !employee.contract.is_salary() || !works_in(&employee, month) {
                continue;
            }
            due.push(employee.id);
            let line = lines.iter().find(|l| l.employee == employee.id);
            let input = line.map_or_else(LineInput::default, typed_input);
            let same = match self.line_figures(id, &data, &employee, &input) {
                Ok(fresh) => line.is_some_and(|l| l.figures == fresh.figures),
                // What can no longer be computed has changed too.
                Err(
                    Error::Report(_)
                    | Error::Refused(_)
                    | Error::Rule(_)
                    | Error::MissingField(_)
                    | Error::OutOfRange(_),
                ) => false,
                Err(other) => return Err(other),
            };
            if !same {
                names.push(format!("{} {}", employee.name, employee.first_name));
            }
        }
        // Lines of people who no longer belong to the month.
        let gone = lines.iter().filter(|l| !due.contains(&l.employee));
        names.extend(gone.map(|l| format!("{} {}", l.name, l.first_name)));
        Ok(names)
    }

    pub fn devalidate_payroll(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let payroll = self.payroll(id)?;
        if !payroll.validated {
            return Err(Error::NotValidated(format!("stat nr. {}", payroll.number)));
        }
        self.check_date(actor, payroll.month.last_day())?;
        if tx
            .prepare("SELECT 1 FROM payroll_payment WHERE payroll = ?1")?
            .exists([id])?
        {
            return Err(Error::Refused(
                "Statul are plăți înregistrate. Ștergeți-le din casă sau din bancă",
            ));
        }
        self.income_out_of_payroll(&tx, actor, payroll.month)?;
        tx.execute(
            "DELETE FROM entry WHERE id IN (SELECT entry FROM payroll_entry WHERE payroll = ?1)",
            [id],
        )?;
        tx.execute("UPDATE payroll SET validated = 0 WHERE id = ?1", [id])?;
        log(
            &tx,
            actor,
            "devalidare stat de salarii",
            &payroll.month.to_string(),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The journal note of a validated payroll: its entries and those of the other persons
    /// booked with its number.
    pub fn payroll_note(&self, id: i64) -> Result<Vec<Entry>> {
        let mut statement = self.conn.prepare(
            "SELECT * FROM entry WHERE id IN (SELECT entry FROM payroll_entry WHERE payroll = ?1)
             OR id IN (SELECT i.entry FROM payroll_income j
                 JOIN income_entry i ON i.payroll = j.statement WHERE j.payroll = ?1)
             ORDER BY id",
        )?;
        let rows = statement.query_map([id], Entry::from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The entries of the employees only, which the payroll pays and undoes.
    pub fn payroll_entries(&self, id: i64) -> Result<Vec<Entry>> {
        let mut statement = self.conn.prepare(
            "SELECT e.* FROM entry e JOIN payroll_entry p ON p.entry = e.id
             WHERE p.payroll = ?1 ORDER BY e.id",
        )?;
        let rows = statement.query_map([id], Entry::from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What the payroll owes: the net pay and each liability. The date is the payment
    /// date of the payroll unless another one is asked for.
    pub fn payroll_due(&self, id: i64, date: Option<NaiveDate>) -> Result<PaymentProposal> {
        let payroll = self.payroll(id)?;
        let date = date.unwrap_or(payroll.payment_date);
        if !payroll.validated {
            return Err(Error::NotValidated(format!("stat nr. {}", payroll.number)));
        }
        let entries = self.payroll_entries(id)?;
        let mut owed = self
            .conn
            .prepare("SELECT 1 FROM payroll_entry WHERE entry = ?1 AND payable")?;
        let mut due: Vec<Due> = Vec::new();
        for entry in &entries {
            if owed.exists([entry.id])? && !due.iter().any(|d| d.account == entry.credit) {
                due.push(Due {
                    account: entry.credit.clone(),
                    text: format!("Plată - {}", entry.explanation),
                    balance: Money::ZERO,
                    total: Money::ZERO,
                    paid: Money::ZERO,
                });
            }
        }
        let mut paid = self.conn.prepare(
            "SELECT coalesce(sum(e.amount), 0) FROM payroll_payment p
             JOIN entry e ON e.id = p.entry WHERE p.payroll = ?1 AND e.debit = ?2",
        )?;
        for row in &mut due {
            for entry in &entries {
                if entry.credit == row.account && owed.exists([entry.id])? {
                    row.total += entry.amount;
                }
                if entry.debit == row.account {
                    row.total -= entry.amount;
                }
            }
            let account = row.account.as_str();
            row.balance = -self
                .leaf_balances(date, |s| s.belongs_to(account))?
                .into_iter()
                .map(|(_, net)| net)
                .sum::<Money>();
            row.paid = paid.query_row(params![id, row.account], |r| r.get(0))?;
        }
        due.retain(|d| !d.total.is_zero());
        let month = payroll.month.first_day();
        Ok(PaymentProposal {
            date,
            document: format!("PS{} {}/{}", payroll.number, month.month(), month.year()),
            lines: due,
        })
    }

    pub fn pay_payroll(&mut self, actor: &Actor, id: i64, new: &PayrollPayment) -> Result<()> {
        let tx = self.write()?;
        self.check_date(actor, new.date)?;
        let due = self.payroll_due(id, Some(new.date))?;
        let number = due.document;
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
            let entry = NewEntry {
                date: new.date,
                document: number.clone(),
                debit: line.account.clone(),
                credit: line.treasury.clone(),
                amount: line.amount,
                explanation: row.text.clone(),
                kind: kind_of(&line.treasury).to_owned(),
            };
            let entry = insert_entry(&tx, &entry, None)?;
            tx.execute("INSERT INTO payroll_payment VALUES (?1, ?2)", [id, entry])?;
        }
        log(&tx, actor, "plată salarii", &number)?;
        tx.commit()?;
        Ok(())
    }

    /// Refuses to change the entries that a payroll made.
    pub(crate) fn require_no_payroll(&self, entry: i64) -> Result<()> {
        let number: Option<u32> = self
            .conn
            .query_row(
                "SELECT number FROM payroll WHERE id IN
                     (SELECT payroll FROM payroll_entry WHERE entry = ?1)",
                [entry],
                |r| r.get(0),
            )
            .optional()?;
        match number {
            Some(number) => Err(Error::PayrollEntry(number)),
            None => self.require_no_income(entry),
        }
    }

    pub fn declaration_112(&self, id: i64) -> Result<Declaration112> {
        let payroll = self.payroll(id)?;
        let row = |position, code, name, amount| DeclarationRow {
            position,
            code,
            name,
            amount,
        };
        let due = payroll
            .month
            .next()
            .first_day()
            .with_day(25)
            .ok_or(Error::InvalidPeriod)?;
        // Art. 123^1: the redirected part of the tax is paid to its beneficiary.
        let redirected: Money = self
            .payroll_parts(id)?
            .iter()
            .filter(|p| p.kind == "redirect")
            .map(|p| p.amount)
            .sum();
        let mut rows: Vec<DeclarationRow> = [
            row(
                1,
                "602",
                "Impozit pe veniturile din salarii",
                payroll.tax - redirected,
            ),
            row(2, "412", "Contribuția de asigurări sociale", payroll.cas),
            row(
                7,
                "432",
                "Contribuția de asigurări sociale de sănătate",
                payroll.cass,
            ),
            row(
                46,
                "480",
                "Contribuția asiguratorie pentru muncă",
                payroll.cam,
            ),
        ]
        .into_iter()
        // What the employer owes for the working conditions and adds up to the minimum base
        // are liabilities of their own.
        .chain(
            [
                row(
                    47,
                    "481",
                    "CAS datorată de angajator pentru condiții deosebite de muncă",
                    payroll.cas_hard,
                ),
                row(
                    48,
                    "482",
                    "CAS datorată de angajator pentru condiții speciale de muncă",
                    payroll.cas_special,
                ),
                row(
                    60,
                    "458",
                    "CAS suportat de angajator",
                    payroll.cas_difference,
                ),
                row(
                    61,
                    "459",
                    "CASS suportat de angajator",
                    payroll.cass_difference,
                ),
            ]
            .into_iter()
            .filter(|r| !r.amount.is_zero()),
        )
        .collect();
        // Day labourers, copyright, lease and sports contracts of the same month.
        for other in self.income_obligations(payroll.month)? {
            match rows.iter_mut().find(|r| r.code == other.code) {
                Some(found) => found.amount += other.amount,
                None => rows.push(row(
                    rows.len() as u32 + 60,
                    other.code,
                    other.name,
                    other.amount,
                )),
            }
        }
        Ok(Declaration112 {
            month: payroll.month,
            due,
            validated: payroll.validated,
            rows,
            representative: self.payroll_settings()?.representative,
        })
    }

    /// `Situație`: the payroll lines of one employee in a range of months.
    pub fn employee_months(
        &self,
        employee: i64,
        from: Month,
        to: Month,
    ) -> Result<Vec<EmployeeMonth>> {
        let leaves = self.leaves()?;
        let mut months = Vec::new();
        for payroll in self.payrolls()? {
            if payroll.month < from || payroll.month > to {
                continue;
            }
            let lines = self.payroll_lines(payroll.id)?;
            let Some(line) = lines.into_iter().find(|l| l.employee == employee) else {
                continue;
            };
            let unpaid_days = self
                .working_days(payroll.month)?
                .into_iter()
                .filter(|day| {
                    leaves.iter().any(|l| {
                        l.employee == employee
                            && l.kind == LeaveKind::Unpaid
                            && (l.from..=l.to).contains(day)
                    })
                })
                .count();
            let tickets = self.tickets(payroll.id, employee)?;
            // An amount typed on the line stands for the meal vouchers.
            let (meal_vouchers, gift_tickets) = match line.figures.from_window {
                true => (
                    ticket_sum(&tickets, |k| k == TicketKind::Meal),
                    ticket_sum(&tickets, |k| k == TicketKind::Gift),
                ),
                false => (line.input.vouchers, Money::ZERO),
            };
            let input = line.input;
            let kinds = self.hour_kinds()?;
            let own = |at_night: bool| -> Result<u32> {
                let hours = self.line_hours(payroll.id, employee)?.into_iter();
                Ok(hours
                    .filter(|h| {
                        kinds
                            .iter()
                            .any(|k| k.id == h.kind && k.at_night == at_night)
                    })
                    .map(|h| h.hours)
                    .sum())
            };
            months.push(EmployeeMonth {
                month: payroll.month,
                figures: line.figures,
                salary_net: line.salary_net,
                overtime_hours: input.overtime_1 + input.overtime_2 + own(false)?,
                night_hours: input.night_hours + own(true)?,
                absence_hours: input.absence_hours,
                unpaid_hours: input.unpaid_hours + count(unpaid_days) * line.figures.norm,
                meal_vouchers,
                gift_tickets,
            });
        }
        Ok(months)
    }

    /// `Situație C.O.`: annual leave of each employee in a year. The days of the year
    /// follow the calendar days with a contract that is not suspended.
    pub fn leave_status(&self, year: i32) -> Result<Vec<LeaveStatus>> {
        let months = (1..=12)
            .map(|m| self.working_days(Month::new(year, m)?))
            .collect::<Result<Vec<_>>>()?;
        let year_days = count(months.iter().map(Vec::len).sum());
        let leaves = self.leaves()?;
        let mut status = Vec::new();
        for employee in self.employees()? {
            let mine = |day: NaiveDate, kind: LeaveKind| {
                leaves.iter().any(|l| {
                    l.employee == employee.id && l.kind == kind && (l.from..=l.to).contains(&day)
                })
            };
            let employed = |day: NaiveDate| {
                employee.hired.is_some_and(|h| h <= day)
                    && employee.last_day.is_none_or(|l| day <= l)
            };
            let mut worked_months = [0; 12];
            let mut taken_by_month = [0; 12];
            for ((worked, taken), days) in worked_months
                .iter_mut()
                .zip(&mut taken_by_month)
                .zip(&months)
            {
                let held = days
                    .iter()
                    .filter(|&&d| employed(d) && !mine(d, LeaveKind::Suspension));
                *worked = count(held.count());
                *taken = count(
                    days.iter()
                        .filter(|&&d| employed(d) && mine(d, LeaveKind::Annual))
                        .count(),
                );
            }
            let worked: u32 = worked_months.iter().sum();
            if worked == 0 || !employee.contract.is_salary() {
                continue;
            }
            // As the reference program, by the working days of the year, half up. Medical leave counts as
            // work (Codul muncii art. 145 (4)).
            let whole = u64::from(year_days.max(1));
            let share = (u64::from(employee.leave_days) * u64::from(worked) + whole / 2) / whole;
            let entitled = u32::try_from(share).map_err(|_| Error::TooLarge)?;
            let taken: u32 = taken_by_month.iter().sum();
            status.push(LeaveStatus {
                employee: employee.id,
                code: employee.code,
                name: format!("{} {}", employee.name, employee.first_name),
                yearly: employee.leave_days,
                entitled,
                year_days,
                worked,
                worked_months,
                months: taken_by_month,
                taken,
                remaining: i64::from(entitled) - i64::from(taken),
            });
        }
        Ok(status)
    }

    /// The pay of a gross salary, or of the smallest gross salary that gives a net one.
    pub fn simulate_salary(&self, request: &Simulation) -> Result<Simulated> {
        let limit = Money::from_bani(100_000_000);
        if request.persons.is_some_and(|p| p > 4) {
            return Err(Error::OutOfRange("Nr. persoane întreținute"));
        }
        let employee = match request.employee {
            Some(id) => self.employee(id)?,
            None => Employee {
                main_job: request.deduction && request.persons.is_some(),
                ..Employee::default()
            },
        };
        let minimum = self.minimum_wage(request.month)?;
        let (dependants, pupils, under_26) = match request.employee {
            Some(_) => deduction_facts(&employee, request.month),
            None => (request.persons.unwrap_or(0), 0, false),
        };
        let (free_amount, _) = tax_free_rule(request.month)?;
        let full_time = self.employee_setup(employee.id)?.full_time(&employee);
        let free = request.employee.is_some() && employee.main_job && full_time;
        let at = |gross: Money| -> Result<Simulated> {
            let due = if free && gross == minimum {
                gross - free_amount
            } else {
                gross
            };
            let taxes = salary::taxes(&Income {
                gross,
                cas_base: if employee.cas_due { due } else { Money::ZERO },
                cass_base: if employee.no_health { Money::ZERO } else { due },
                taxable: gross,
                minimum,
                main_job: employee.main_job,
                taxed: employee.taxed,
                dependants,
                under_26,
                pupils,
                relief: gross - due,
                exempt_contributions: Money::ZERO,
            })?;
            let cam = salary::cam(if employee.no_cam { Money::ZERO } else { gross })?;
            let of = |conditions| match employee.cas_due && employee.conditions == conditions {
                true => due,
                false => Money::ZERO,
            };
            let (hard, special) =
                salary::employer_cas(of(Conditions::Hard), of(Conditions::Special))?;
            let cas_employer = hard + special;
            Ok(Simulated {
                gross,
                cas: taxes.cas,
                cass: taxes.cass,
                net_income: taxes.net_income,
                deduction: taxes.deduction,
                base: taxes.base,
                tax: taxes.tax,
                net: gross - taxes.cas - taxes.cass - taxes.tax,
                cam,
                cas_employer,
                employee_total: taxes.cas + taxes.cass + taxes.tax,
                company_total: cam + cas_employer,
                total: gross + cam + cas_employer,
            })
        };
        let wanted = request.gross.or(request.net).unwrap_or_default();
        whole_lei(wanted, "Salariu")?;
        if wanted > limit {
            return Err(Error::OutOfRange("Salariu"));
        }
        if request.gross.is_some() {
            return at(wanted);
        }
        // The net salary does not grow evenly, so the first gross that reaches it wins.
        let mut gross = wanted;
        loop {
            let pay = at(gross)?;
            if pay.net >= wanted {
                return Ok(pay);
            }
            gross += Money::from_bani(100);
        }
    }
}

/// What was typed on a line: vouchers of the window are not typed ones.
fn typed_input(line: &PayrollLine) -> LineInput {
    let mut input = line.input;
    if line.figures.from_window {
        input.vouchers = Money::ZERO;
    }
    input
}

/// What is held from the pay of a group, and what the health fund adds to it.
#[derive(Default)]
struct Withheld {
    tax: Money,
    cas: Money,
    cass: Money,
    advance: Money,
    sick_fund: Money,
}

impl Withheld {
    fn add(&mut self, f: &Figures) {
        self.tax += f.tax;
        self.cas += f.cas;
        self.cass += f.cass;
        self.advance += f.advance;
        self.sick_fund += f.sick_fund;
    }
}

#[derive(Default)]
struct ActivityCost {
    assimilated: bool,
    activity: Option<i64>,
    name: Option<String>,
    gross: Money,
    meals: Money,
    benefits: Money,
    in_kind: Money,
    cas_difference: Money,
    cass_difference: Money,
    cam_base: Money,
    cam: Money,
    /// The bases of the employer's CAS, by their rates.
    employer_weight: i64,
    cas_employer: Money,
}

fn line_from_row(row: &Row<'_>) -> rusqlite::Result<PayrollLine> {
    let money = |column: &str| row.get::<_, Money>(column);
    let vouchers = money("vouchers")?;
    let benefit = row.get::<_, Option<Money>>("benefit")?.unwrap_or_default();
    let optional = |column: &str| row.get::<_, Option<Money>>(column);
    Ok(PayrollLine {
        hour_pay: [
            optional("pay_1")?.unwrap_or_default(),
            optional("pay_2")?.unwrap_or_default(),
            optional("pay_night")?.unwrap_or_default(),
        ],
        earned: money("gross")? + money("sick_fund")? + vouchers,
        // Not `net_income - tax`, which would lose the untaxed indemnities and items.
        salary_net: money("net")? + vouchers + benefit,
        employee: row.get("employee")?,
        code: row.get("code")?,
        name: row.get("name")?,
        first_name: row.get("first_name")?,
        input: LineInput {
            salary: row.get("set_salary")?,
            advance: row.get("set_advance")?,
            absence_hours: row.get("absence_hours")?,
            overtime_1: row.get("overtime_1")?,
            overtime_2: row.get("overtime_2")?,
            night_hours: row.get("night_hours")?,
            overtime_1_percent: row.get("percent_1")?,
            overtime_2_percent: row.get("percent_2")?,
            night_percent: row.get("percent_night")?,
            items: Default::default(),
            vouchers,
            no_tax_free: row.get("no_tax_free")?,
            unpaid_hours: row.get::<_, Option<u32>>("unpaid_hours")?.unwrap_or(0),
            technical_percent: row.get("technical_percent")?,
            severance: row
                .get::<_, Option<Money>>("severance")?
                .unwrap_or_default(),
            plan: row.get("plan")?,
        },
        figures: Figures {
            norm: row.get("norm")?,
            salary: row.get("salary")?,
            permanent: row.get("permanent")?,
            hours: row.get("hours")?,
            salary_worked: row.get("salary_worked")?,
            extras: row.get("extras")?,
            leave_hours: row.get("leave_hours")?,
            leave_pay: row.get("leave_pay")?,
            gross: row.get("gross")?,
            cas: row.get("cas")?,
            cass: row.get("cass")?,
            net_income: row.get("net_income")?,
            deduction: row.get("deduction")?,
            base: row.get("base")?,
            tax: row.get("tax")?,
            net: row.get("net")?,
            advance: row.get("advance")?,
            retained_base: row.get("retained_base")?,
            retained: row.get("retained")?,
            retained_gross: row.get("retained_gross")?,
            rest: row.get("rest")?,
            cam_base: row.get("cam_base")?,
            cas_difference: row.get("cas_difference")?,
            cass_difference: row.get("cass_difference")?,
            technical_pay: row.get("technical_pay")?,
            sick_hours: row.get("sick_hours")?,
            sick_employer: row.get("sick_employer")?,
            sick_fund: row.get("sick_fund")?,
            tax_free: row.get("tax_free")?,
            severance: row
                .get::<_, Option<Money>>("severance")?
                .unwrap_or_default(),
            benefit,
            from_window: row
                .get::<_, Option<bool>>("from_window")?
                .unwrap_or_default(),
            conditions: row
                .get::<_, Option<Conditions>>("conditions")?
                .unwrap_or_default(),
            employer_base: optional("employer_base")?.unwrap_or_default(),
            insured: row.get("insured")?,
            insured_days: row.get("insured_days")?,
        },
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct ItemValue {
    pub value: Money,
    pub percent: Option<Percent>,
    pub net: Money,
}

/// A bonus or other entitlement given as a percentage of the salary or as a net value.
#[derive(Debug, Clone, Deserialize)]
pub struct ItemRequest {
    /// The position in `PAY_ITEMS`, or the own type of `Prime și alte drepturi`.
    #[serde(default)]
    pub item: usize,
    #[serde(default)]
    pub kind: Option<i64>,
    #[serde(default)]
    pub percent: Option<Percent>,
    #[serde(default)]
    pub net: Option<Money>,
}

impl Ledger {
    /// Brut, percentage and net of a pay item of one line from any one of them
    /// (`Tip drept`). The percentage is of `Salariu de încadrare`; the net value is what
    /// the item adds to the net pay.
    pub fn pay_item(
        &self,
        payroll: i64,
        employee: i64,
        request: &ItemRequest,
        gross: Option<Money>,
    ) -> Result<ItemValue> {
        let salary = self.line_of(payroll, employee)?.figures.salary_worked;
        let value = match gross {
            Some(gross) => {
                whole_lei(gross, "Valoare brută")?;
                gross
            }
            None => self.pay_item_value(payroll, employee, request)?,
        };
        let percent = if salary.is_zero() {
            None
        } else {
            let units = (i128::from(value.bani()) * 10_000 + i128::from(salary.bani()) / 2)
                / i128::from(salary.bani());
            i64::try_from(units).ok().map(Percent::from_units)
        };
        Ok(ItemValue {
            value,
            percent,
            net: self.net_of_item(payroll, employee, request, value)?,
        })
    }

    fn net_of_item(
        &self,
        payroll: i64,
        employee: i64,
        request: &ItemRequest,
        value: Money,
    ) -> Result<Money> {
        let mut net_with = self.net_with_item(payroll, employee, request)?;
        Ok(net_with(value)? - net_with(Money::ZERO)?)
    }

    /// Gives the net pay of a line for any value of one pay item or own right.
    fn net_with_item(
        &self,
        payroll: i64,
        employee: i64,
        request: &ItemRequest,
    ) -> Result<impl FnMut(Money) -> Result<Money>> {
        let line = self.line_of(payroll, employee)?;
        let who = self.employee(employee)?;
        let mut data = self.pay_month(payroll, self.payroll(payroll)?.month)?;
        let mut input = typed_input(&line);
        let item = request.item;
        let own = match request.kind {
            None if item >= input.items.len() => return Err(Error::OutOfRange("Tip drept")),
            None => None,
            Some(id) => {
                let kinds = self.award_kinds()?;
                let kind = kinds
                    .iter()
                    .find(|k| k.id == id)
                    .ok_or(Error::UnknownRecord("Tipul de drept"))?;
                data.awards
                    .retain(|a| (a.employee, a.kind) != (employee, id));
                data.awards.push(Awarded {
                    employee,
                    kind: id,
                    amount: Money::ZERO,
                    rule: ItemRule {
                        cas: kind.cas,
                        cass: kind.cass,
                        tax: kind.tax,
                        cam: kind.cam,
                    },
                });
                Some(data.awards.len() - 1)
            }
        };
        Ok(move |value: Money| {
            match own {
                Some(at) => data.awards[at].amount = value,
                None => input.items[item] = value,
            }
            Ok(self.figures(payroll, &data, &who, &input)?.figures.net)
        })
    }

    /// The gross value of a pay item of one line: as the reference program, a percentage of the salary for
    /// the time worked, or the smallest value that raises the net pay by the given amount.
    pub fn pay_item_value(
        &self,
        payroll: i64,
        employee: i64,
        request: &ItemRequest,
    ) -> Result<Money> {
        let line = self.line_of(payroll, employee)?;
        if let Some(percent) = request.percent {
            if !(0..=100_000).contains(&percent.units()) {
                return Err(Error::OutOfRange("Procent"));
            }
            return share(line.figures.salary_worked, percent.units(), 10_000);
        }
        let wanted = request.net.ok_or(Error::MissingField("Procent sau net"))?;
        whole_lei(wanted, "Valoare netă")?;
        if wanted > Money::from_bani(10_000_000) {
            return Err(Error::OutOfRange("Valoare netă"));
        }
        let mut net_with = self.net_with_item(payroll, employee, request)?;
        let base = net_with(Money::ZERO)?;
        let mut value = wanted;
        // Contributions and tax never give back more than the added value.
        let limit = wanted.bani() * 3 + 100_000;
        while value.bani() <= limit {
            if net_with(value)? - base >= wanted {
                return Ok(value);
            }
            value += Money::from_bani(100);
        }
        Err(Error::Refused("Valoarea brută nu se poate calcula"))
    }
}
