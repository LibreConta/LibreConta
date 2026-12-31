//! Employees with their dependants, permanent bonuses, leave and retentions.

use chrono::NaiveDate;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use rusqlite::{Row, Transaction, named_params, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::bonus::bonus_types;
use crate::company::has_valid_control_digit;
use crate::decimal::Percent;
use crate::ledger::{Actor, Ledger, check_day, log};
use crate::master::{List, delete_record, required, taken};
use crate::money::Money;
use crate::payroll_setup::hour_wage;
use crate::period::Month;
use crate::{Error, Result};

/// Larger amounts are typing mistakes.
pub(crate) const PAY_LIMIT: Money = Money::from_bani(100_000_000_000);

/// An enum kept in the database as a short text.
macro_rules! text_enum {
    ($name:ident { $($variant:ident = $code:literal),+ }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
        pub enum $name {
            #[default]
            $(#[serde(rename = $code)] $variant),+
        }

        impl ToSql for $name {
            fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                Ok(match self { $($name::$variant => $code),+ }.into())
            }
        }

        impl FromSql for $name {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                match value.as_str()? {
                    $($code => Ok($name::$variant),)+
                    _ => Err(FromSqlError::InvalidType),
                }
            }
        }
    };
}

pub(crate) use text_enum;

text_enum!(Contract {
    Permanent = "permanent",
    Collaborator = "collaborator",
    Administrator = "administrator",
    Assimilated = "assimilated",
    DayLabourer = "day_labourer",
    Copyright = "copyright",
    Lease = "lease",
    Sports = "sports",
    Association = "association"
});

impl Contract {
    /// Paid on the payroll. The others have their own monthly statement.
    pub fn is_salary(self) -> bool {
        matches!(self, Contract::Permanent) || self.is_assimilated()
    }

    /// `Alte categorii asimilate salariilor`: on the payroll, but booked on accounts of
    /// their own, because they have no employment contract.
    pub fn is_assimilated(self) -> bool {
        matches!(
            self,
            Contract::Collaborator | Contract::Administrator | Contract::Assimilated
        )
    }
}
text_enum!(SalaryKind {
    Monthly = "monthly",
    Hourly = "hourly",
    Plan = "plan"
});
// The working conditions of the pension law: `condiții deosebite` and `condiții speciale`.
text_enum!(Conditions {
    Normal = "normal",
    Hard = "hard",
    Special = "special"
});
text_enum!(LeaveKind {
    Annual = "annual",
    Unpaid = "unpaid",
    Suspension = "suspension",
    Technical = "technical",
    ChildCare = "child_care",
    Parental = "parental",
    Reduced50 = "reduced_50",
    Reduced80 = "reduced_80",
    TechnicalOug30 = "technical_oug30"
});
text_enum!(RetentionBase {
    Salary = "salary",
    SalaryAndBonuses = "bonuses",
    Worked = "worked",
    Gross = "gross",
    Net = "net"
});
// `Reținut din`. `Worked` and `Gross` lower the pay before the contributions; `None` keeps
// the retention in the list without effect. The reference program proposes `Taxable`; here `Net` is proposed,
// because a garnishment or an instalment is not deducted from the tax base.
text_enum!(RetentionSource {
    Net = "net",
    Taxable = "taxable",
    BaseOnly = "base_only",
    Worked = "worked",
    Gross = "gross",
    None = "none"
});

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dependant {
    pub name: String,
    pub first_name: String,
    pub cnp: String,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// Goes to school (`Școlar`).
    pub pupil: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Employee {
    pub id: i64,
    /// Six digits, the next free one when empty. It stays fixed once the employee exists.
    pub code: String,
    pub name: String,
    pub first_name: String,
    pub work_point: String,
    pub cor_code: String,
    pub job: String,
    pub hired: Option<NaiveDate>,
    pub contract: Contract,
    pub main_job: bool,
    /// Hours a day. Zero means a number of hours a month.
    pub daily_hours: u32,
    pub monthly_hours: u32,
    pub cas_due: bool,
    /// In hard or special conditions the employer owes CAS too, when CAS is due.
    pub conditions: Conditions,
    pub leave_days: u32,
    pub salary_kind: SalaryKind,
    pub advance: Money,
    pub salary: Money,
    pub hourly: Money,
    pub cnp: String,
    pub county: String,
    pub city: String,
    pub street: String,
    pub street_number: String,
    pub postal_code: String,
    pub block: String,
    pub staircase: String,
    pub floor: String,
    pub apartment: String,
    pub sector: String,
    pub phone: String,
    pub country: String,
    pub nationality: String,
    pub contract_number: String,
    pub contract_date: Option<NaiveDate>,
    pub health_house: String,
    pub taxed: bool,
    pub pensioner: bool,
    pub no_cam: bool,
    pub no_health: bool,
    /// Contributions on the salary only, also below the minimum wage.
    pub base_is_salary: bool,
    pub payment_method: String,
    /// `CI serie+nr., eliberată de, la data`.
    pub id_card: String,
    pub id_card_by: String,
    pub id_card_date: Option<NaiveDate>,
    pub email: String,
    pub start_hour: String,
    pub end_hour: String,
    /// Keeps an analytic of 542 for the employee.
    pub account_542: bool,
    pub last_day: Option<NaiveDate>,
    pub dependants: Vec<Dependant>,
    /// Permanent bonuses of the employee.
    pub bonuses: Vec<i64>,
}

impl Default for Employee {
    fn default() -> Self {
        let text = String::new;
        Employee {
            id: 0,
            code: text(),
            name: text(),
            first_name: text(),
            work_point: text(),
            cor_code: text(),
            job: text(),
            hired: None,
            contract: Contract::Permanent,
            main_job: true,
            daily_hours: 8,
            monthly_hours: 0,
            cas_due: true,
            conditions: Conditions::Normal,
            leave_days: 20,
            salary_kind: SalaryKind::Monthly,
            advance: Money::ZERO,
            salary: Money::ZERO,
            hourly: Money::ZERO,
            cnp: text(),
            county: text(),
            city: text(),
            street: text(),
            street_number: text(),
            postal_code: text(),
            block: text(),
            staircase: text(),
            floor: text(),
            apartment: text(),
            sector: text(),
            phone: text(),
            country: "RO".to_owned(),
            nationality: "Română".to_owned(),
            contract_number: text(),
            contract_date: None,
            health_house: text(),
            taxed: true,
            pensioner: false,
            no_cam: false,
            no_health: false,
            base_is_salary: false,
            payment_method: text(),
            id_card: text(),
            id_card_by: text(),
            id_card_date: None,
            email: text(),
            start_hour: text(),
            end_hour: text(),
            account_542: false,
            last_day: None,
            dependants: Vec::new(),
            bonuses: Vec::new(),
        }
    }
}

/// A permanent bonus: a percentage of the salary for the worked time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bonus {
    pub id: i64,
    pub name: String,
    pub percent: Percent,
    /// `Tip spor`: the identifier of the predefined REGES type, empty for a bonus of the
    /// employer.
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Leave {
    #[serde(default)]
    pub id: i64,
    pub employee: i64,
    pub kind: LeaveKind,
    pub from: NaiveDate,
    pub to: NaiveDate,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retention {
    #[serde(default)]
    pub id: i64,
    pub employee: i64,
    pub name: String,
    pub from: NaiveDate,
    #[serde(default)]
    pub to: Option<NaiveDate>,
    /// Used when the fixed amount is zero.
    #[serde(default)]
    pub percent: Percent,
    #[serde(default)]
    pub applied: RetentionBase,
    #[serde(default)]
    pub amount: Money,
    #[serde(default)]
    pub source: RetentionSource,
    /// The account of the settings when empty.
    #[serde(default)]
    pub account: Option<Symbol>,
    /// A fixed amount stops when the months reach this total. Zero means no total.
    #[serde(default)]
    pub total: Money,
}

/// Salaries are whole lei and not negative.
pub(crate) fn whole_lei(amount: Money, field: &'static str) -> Result<()> {
    if amount.is_negative() || amount > PAY_LIMIT || amount.bani() % 100 != 0 {
        Err(Error::OutOfRange(field))
    } else {
        Ok(())
    }
}

impl Ledger {
    pub fn employees(&self) -> Result<Vec<Employee>> {
        let mut statement = self.conn.prepare("SELECT * FROM employee ORDER BY code")?;
        let mut employees: Vec<Employee> = statement
            .query_map([], employee_from_row)?
            .collect::<rusqlite::Result<_>>()?;
        for employee in &mut employees {
            self.fill_employee(employee)?;
        }
        Ok(employees)
    }

    pub fn employee(&self, id: i64) -> Result<Employee> {
        self.employees()?
            .into_iter()
            .find(|e| e.id == id)
            .ok_or(Error::UnknownRecord("Salariatul"))
    }

    fn fill_employee(&self, employee: &mut Employee) -> Result<()> {
        let mut dependants = self.conn.prepare_cached(
            "SELECT name, first_name, cnp, start, stop, pupil FROM dependant
             WHERE employee = ?1 ORDER BY position",
        )?;
        let rows = dependants.query_map([employee.id], |r| {
            Ok(Dependant {
                name: r.get(0)?,
                first_name: r.get(1)?,
                cnp: r.get(2)?,
                from: r.get(3)?,
                to: r.get(4)?,
                pupil: r.get(5)?,
            })
        })?;
        employee.dependants = rows.collect::<rusqlite::Result<_>>()?;
        let mut bonuses = self.conn.prepare_cached(
            "SELECT bonus FROM employee_bonus WHERE employee = ?1 ORDER BY bonus",
        )?;
        let rows = bonuses.query_map([employee.id], |r| r.get(0))?;
        employee.bonuses = rows.collect::<rusqlite::Result<_>>()?;
        Ok(())
    }

    /// Adds an employee when `id` is empty, or else changes that one. `county` is the
    /// county of the company, which also gives the health insurance house.
    pub fn save_employee(
        &mut self,
        actor: &Actor,
        county: &str,
        id: Option<i64>,
        employee: &Employee,
    ) -> Result<Employee> {
        let tx = self.write()?;
        let saved = self.put_employee(&tx, actor, county, id, employee)?;
        tx.commit()?;
        Ok(saved)
    }

    /// What the reference program checks before a typed employee is saved. Imported ones are not checked.
    pub fn confirm_employee(
        &self,
        actor: &Actor,
        id: Option<i64>,
        employee: &Employee,
    ) -> Result<()> {
        let cnp = employee.cnp.trim();
        if cnp.len() != 13 || !has_valid_control_digit(cnp) {
            return Err(Error::Refused("CNP-ul nu este corect"));
        }
        let today = chrono::Local::now().date_naive();
        let active = |e: &&Employee| {
            Some(e.id) != id && e.cnp == cnp && e.last_day.is_none_or(|last| last >= today)
        };
        if let Some(other) = self.employees()?.iter().find(active) {
            actor.confirm(format!(
                "Există un contract activ cu același CNP la codul {}. Continuați?",
                other.code
            ))?;
        }
        Ok(())
    }

    /// `save_employee` inside a transaction of the caller.
    pub(crate) fn put_employee(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        county: &str,
        id: Option<i64>,
        employee: &Employee,
    ) -> Result<Employee> {
        let code = match id {
            Some(id) => self.employee_name(id)?.0,
            None if county.trim().is_empty() => {
                return Err(Error::Refused(
                    "Completați județul societății în Configurare societăți",
                ));
            }
            None => self.new_code(List::Employees, &employee.code)?,
        };
        let mut saved = Employee {
            code,
            name: required(&employee.name, "Nume")?,
            first_name: required(&employee.first_name, "Prenume")?,
            contract_number: required(&employee.contract_number, "Nr. contract")?,
            cnp: employee.cnp.trim().to_owned(),
            ..employee.clone()
        };
        if saved.health_house.trim().is_empty() {
            saved.health_house = county.trim().to_owned();
        }
        let Some(hired) = saved.hired else {
            return Err(Error::MissingField("Data angajării"));
        };
        // Files bring dates too, so the check of the requests is not the only one.
        for day in [Some(hired), saved.contract_date, saved.last_day]
            .into_iter()
            .flatten()
        {
            check_day(day)?;
        }
        if saved.last_day.is_some_and(|last| last < hired) {
            return Err(Error::OutOfRange("Ultima zi de lucru"));
        }
        if saved.daily_hours > 8 {
            return Err(Error::OutOfRange("Norma pe zi"));
        }
        if saved.daily_hours == 0 && !(1..=744).contains(&saved.monthly_hours) {
            return Err(Error::MissingField("Ore pe lună"));
        }
        if saved.leave_days > 366 {
            return Err(Error::OutOfRange("Zile CO/an"));
        }
        whole_lei(saved.salary, "Salariu brut")?;
        whole_lei(saved.advance, "Avans")?;
        if saved.hourly.is_negative() || saved.hourly > PAY_LIMIT {
            return Err(Error::OutOfRange("Salariu orar"));
        }
        if saved.salary_kind == SalaryKind::Hourly && saved.hourly.is_zero() {
            return Err(Error::MissingField("Salariu orar"));
        }
        // The minimum wage of the month that is worked on, which can be long before today.
        let month = match self.current_month() {
            Ok(month) => month,
            Err(_) => Month::of(chrono::Local::now().date_naive()),
        }
        .max(Month::of(hired));
        if saved.salary_kind == SalaryKind::Hourly {
            let lowest = hour_wage(month)?;
            if saved.hourly < lowest {
                actor.confirm(format!(
                    "Salariul orar este sub salariul minim brut orar de {lowest} lei \
                     (Codul muncii art. 164 (2)). Continuați?"
                ))?;
            }
        }
        if saved.salary_kind == SalaryKind::Monthly
            && saved.contract == Contract::Permanent
            && saved.daily_hours > 0
        {
            let whole = self.minimum_wage(month)?.bani();
            // Whole lei, never under the part of the minimum wage.
            let lowest = Money::from_bani((whole * i64::from(saved.daily_hours) + 799) / 800 * 100);
            if saved.salary < lowest {
                actor.confirm(format!(
                    "Salariul este sub {lowest} lei, salariul minim pentru {} ore pe zi \
                     (Codul muncii art. 164 (2)). Continuați?",
                    saved.daily_hours
                ))?;
            }
        }
        // Art. 138 b) and c) Cod fiscal: an additional rate of employees, for work on which
        // CAS is due.
        if !saved.cas_due || !saved.contract.is_salary() {
            saved.conditions = Conditions::Normal;
        }
        // As the reference program does, those paid outside the payroll are not saved without both.
        if !saved.contract.is_salary() {
            if saved.salary.is_zero() {
                return Err(Error::MissingField("Salariu brut"));
            }
            if saved.cnp.len() != 13 || !has_valid_control_digit(&saved.cnp) {
                return Err(Error::Refused("CNP-ul nu este corect"));
            }
        }
        if !saved.cnp.is_empty() && (saved.cnp.len() != 13 || !has_valid_control_digit(&saved.cnp))
        {
            actor.confirm("CNP-ul nu este corect. Continuați?".to_owned())?;
        }
        // A number that a taken company has twice does not stop a change of the person.
        let same_contract = "SELECT 1 FROM employee WHERE contract_number = ?1 AND id IS NOT ?2
                 AND NOT EXISTS (SELECT 1 FROM employee WHERE id = ?2 AND contract_number = ?1)";
        if tx
            .prepare(same_contract)?
            .exists(params![saved.contract_number, id])?
        {
            return Err(Error::Refused("Numărul de contract există deja"));
        }
        for dependant in &saved.dependants {
            required(&dependant.name, "Numele persoanei în întreținere")?;
        }

        tx.execute(
            "INSERT INTO employee VALUES (:id, :code, :name, :first_name, :work_point, :cor_code,
                 :job, :hired, :contract, :main_job, :daily_hours, :monthly_hours, :cas_due,
                 :leave_days, :salary_kind, :advance, :salary, :hourly, :cnp, :county, :city,
                 :street, :street_number, :postal_code, :block, :staircase, :floor, :apartment,
                 :sector, :phone, :country, :nationality, :contract_number, :contract_date,
                 :health_house, :taxed, :pensioner, :no_cam, :no_health, :base_is_salary,
                 :payment_method, :id_card, :email, :start_hour, :end_hour, :account_542,
                 :last_day, :conditions, :id_card_by, :id_card_date)
             ON CONFLICT (id) DO UPDATE SET (name, first_name, work_point, cor_code, job, hired,
                 contract, main_job, daily_hours, monthly_hours, cas_due, leave_days, salary_kind,
                 advance, salary, hourly, cnp, county, city, street, street_number, postal_code,
                 block, staircase, floor, apartment, sector, phone, country, nationality,
                 contract_number, contract_date, health_house, taxed, pensioner, no_cam,
                 no_health, base_is_salary, payment_method, id_card, email, start_hour, end_hour,
                 account_542, last_day, conditions, id_card_by, id_card_date)
             = (:name, :first_name, :work_point, :cor_code, :job, :hired, :contract, :main_job,
                 :daily_hours, :monthly_hours, :cas_due, :leave_days, :salary_kind, :advance,
                 :salary, :hourly, :cnp, :county, :city, :street, :street_number, :postal_code,
                 :block, :staircase, :floor, :apartment, :sector, :phone, :country, :nationality,
                 :contract_number, :contract_date, :health_house, :taxed, :pensioner, :no_cam,
                 :no_health, :base_is_salary, :payment_method, :id_card, :email, :start_hour,
                 :end_hour, :account_542, :last_day, :conditions, :id_card_by, :id_card_date)",
            named_params! {
                ":id": id,
                ":code": saved.code,
                ":name": saved.name,
                ":first_name": saved.first_name,
                ":work_point": saved.work_point,
                ":cor_code": saved.cor_code,
                ":job": saved.job,
                ":hired": saved.hired,
                ":contract": saved.contract,
                ":main_job": saved.main_job,
                ":daily_hours": saved.daily_hours,
                ":monthly_hours": saved.monthly_hours,
                ":cas_due": saved.cas_due,
                ":leave_days": saved.leave_days,
                ":salary_kind": saved.salary_kind,
                ":advance": saved.advance,
                ":salary": saved.salary,
                ":hourly": saved.hourly,
                ":cnp": saved.cnp,
                ":county": saved.county,
                ":city": saved.city,
                ":street": saved.street,
                ":street_number": saved.street_number,
                ":postal_code": saved.postal_code,
                ":block": saved.block,
                ":staircase": saved.staircase,
                ":floor": saved.floor,
                ":apartment": saved.apartment,
                ":sector": saved.sector,
                ":phone": saved.phone,
                ":country": saved.country,
                ":nationality": saved.nationality,
                ":contract_number": saved.contract_number,
                ":contract_date": saved.contract_date,
                ":health_house": saved.health_house,
                ":taxed": saved.taxed,
                ":pensioner": saved.pensioner,
                ":no_cam": saved.no_cam,
                ":no_health": saved.no_health,
                ":base_is_salary": saved.base_is_salary,
                ":payment_method": saved.payment_method,
                ":id_card": saved.id_card,
                ":email": saved.email,
                ":start_hour": saved.start_hour,
                ":end_hour": saved.end_hour,
                ":account_542": saved.account_542,
                ":last_day": saved.last_day,
                ":conditions": saved.conditions,
                ":id_card_by": saved.id_card_by.trim(),
                ":id_card_date": saved.id_card_date,
            },
        )
        .map_err(taken(&saved.code))?;
        saved.id = id.unwrap_or_else(|| tx.last_insert_rowid());
        self.save_employee_lists(tx, &saved)?;
        if saved.account_542 {
            let symbol = format!("542.{}", saved.code).parse()?;
            let name = format!("{} {}", saved.name, saved.first_name);
            self.ensure_account(tx, actor, &symbol, &name)?;
        }
        self.record_change(tx, &saved, None, "")?;
        let action = if id.is_none() {
            "adăugare salariat"
        } else {
            "modificare salariat"
        };
        log(tx, actor, action, &saved.code)?;
        Ok(saved)
    }

    fn save_employee_lists(&self, tx: &Transaction<'_>, employee: &Employee) -> Result<()> {
        tx.execute("DELETE FROM dependant WHERE employee = ?1", [employee.id])?;
        for (position, d) in employee.dependants.iter().enumerate() {
            tx.execute(
                "INSERT INTO dependant VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    employee.id,
                    i64::try_from(position).map_err(|_| Error::TooLarge)?,
                    d.name.trim(),
                    d.first_name.trim(),
                    d.cnp.trim(),
                    d.from,
                    d.to,
                    d.pupil
                ],
            )?;
        }
        tx.execute(
            "DELETE FROM employee_bonus WHERE employee = ?1",
            [employee.id],
        )?;
        for &bonus in &employee.bonuses {
            self.bonus_name(bonus)?;
            tx.execute(
                "INSERT OR IGNORE INTO employee_bonus VALUES (?1, ?2)",
                [employee.id, bonus],
            )?;
        }
        Ok(())
    }

    pub fn delete_employee(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let (code, name) = self.employee_name(id)?;
        delete_record(
            &tx,
            actor,
            "DELETE FROM employee WHERE id = ?1",
            id,
            "ștergere salariat",
            format!("salariatul {code} {name}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    fn employee_name(&self, id: i64) -> Result<(String, String)> {
        let sql = "SELECT code, name || ' ' || first_name FROM employee WHERE id = ?1";
        self.find(sql, [id], "Salariatul")
    }

    pub fn bonuses(&self) -> Result<Vec<Bonus>> {
        let mut statement = self
            .conn
            .prepare("SELECT id, name, percent, kind FROM bonus ORDER BY id")?;
        let rows = statement.query_map([], |r| {
            Ok(Bonus {
                id: r.get(0)?,
                name: r.get(1)?,
                percent: r.get(2)?,
                kind: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_bonus(&mut self, actor: &Actor, id: Option<i64>, bonus: &Bonus) -> Result<Bonus> {
        let tx = self.write()?;
        if let Some(id) = id {
            self.bonus_name(id)?;
        }
        if !(0..=100_000).contains(&bonus.percent.units()) {
            return Err(Error::OutOfRange("Procent"));
        }
        if !bonus.kind.is_empty() && !bonus_types().iter().any(|t| t.0 == bonus.kind) {
            return Err(Error::OutOfRange("Tip spor"));
        }
        let mut saved = Bonus {
            name: required(&bonus.name, "Denumire spor")?,
            ..bonus.clone()
        };
        tx.execute(
            "INSERT INTO bonus (id, name, percent, kind) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET name = ?2, percent = ?3, kind = ?4",
            params![id, saved.name, saved.percent, saved.kind],
        )
        .map_err(taken(&saved.name))?;
        saved.id = id.unwrap_or_else(|| tx.last_insert_rowid());
        // As the reference program, a new bonus stands on the salary of the contract. Without a rule, as
        // bonuses added before have it, a bonus stands on the salary for the worked time.
        if id.is_none() {
            tx.execute(
                "INSERT INTO bonus_rule (bonus, amount, on_worked, on_salary, in_leave, mobility)
                 VALUES (?1, 0, 0, 1, 1, 0)",
                [saved.id],
            )?;
        }
        log(&tx, actor, "salvare spor permanent", &saved.name)?;
        tx.commit()?;
        Ok(saved)
    }

    pub fn delete_bonus(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let (name, _) = self.bonus_name(id)?;
        // A payroll that was computed names its bonuses; older ones only by their name.
        let used = "SELECT 1 FROM payroll_part
                    WHERE kind IN ('bonus', 'mobility') AND (bonus = ?1 OR name = ?2)";
        if tx.prepare(used)?.exists(params![id, name])? {
            return Err(Error::InUse(format!("sporul {name}")));
        }
        delete_record(
            &tx,
            actor,
            "DELETE FROM bonus WHERE id = ?1",
            id,
            "ștergere spor permanent",
            format!("sporul {name}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    fn bonus_name(&self, id: i64) -> Result<(String, String)> {
        let sql = "SELECT name, name FROM bonus WHERE id = ?1";
        self.find(sql, [id], "Sporul")
    }

    pub fn leaves(&self) -> Result<Vec<Leave>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id, employee, kind, start, stop, note FROM leave ORDER BY employee, start",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(Leave {
                id: r.get(0)?,
                employee: r.get(1)?,
                kind: r.get(2)?,
                from: r.get(3)?,
                to: r.get(4)?,
                note: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_leave(&mut self, actor: &Actor, id: Option<i64>, leave: &Leave) -> Result<Leave> {
        let tx = self.write()?;
        let (code, _) = self.employee_name(leave.employee)?;
        if let Some(id) = id {
            self.find(
                "SELECT note, note FROM leave WHERE id = ?1",
                [id],
                "Concediul",
            )?;
        }
        check_day(leave.from)?;
        check_day(leave.to)?;
        if leave.to < leave.from {
            return Err(Error::InvalidPeriod);
        }
        if (leave.to - leave.from).num_days() > 3_653 {
            return Err(Error::OutOfRange("Perioada concediului (cel mult 10 ani)"));
        }
        let overlap = "SELECT 1 FROM leave WHERE employee = ?1 AND id IS NOT ?2
                           AND start <= ?4 AND stop >= ?3
                       UNION ALL SELECT 1 FROM sick_leave WHERE employee = ?1
                           AND start <= ?4 AND stop >= ?3";
        if tx
            .prepare(overlap)?
            .exists(params![leave.employee, id, leave.from, leave.to])?
        {
            return Err(Error::Refused("Perioada se suprapune cu alt concediu"));
        }
        tx.execute(
            "INSERT INTO leave VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (id) DO UPDATE SET employee = ?2, kind = ?3, start = ?4, stop = ?5,
                 note = ?6",
            params![
                id,
                leave.employee,
                leave.kind,
                leave.from,
                leave.to,
                leave.note
            ],
        )?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        let detail = format!("{code} {} {}", leave.from, leave.to);
        log(&tx, actor, "salvare concediu", &detail)?;
        tx.commit()?;
        Ok(Leave {
            id,
            ..leave.clone()
        })
    }

    pub fn delete_leave(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        if tx.execute("DELETE FROM leave WHERE id = ?1", [id])? == 0 {
            return Err(Error::UnknownRecord("Concediul"));
        }
        log(&tx, actor, "ștergere concediu", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }

    pub fn retentions(&self) -> Result<Vec<Retention>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id, employee, name, start, stop, percent, applied, amount, source, account,
                 total FROM retention ORDER BY employee, id",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(Retention {
                id: r.get(0)?,
                employee: r.get(1)?,
                name: r.get(2)?,
                from: r.get(3)?,
                to: r.get(4)?,
                percent: r.get(5)?,
                applied: r.get(6)?,
                amount: r.get(7)?,
                source: r.get(8)?,
                account: r.get(9)?,
                total: r.get(10)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_retention(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        retention: &Retention,
    ) -> Result<Retention> {
        let tx = self.write()?;
        let (code, _) = self.employee_name(retention.employee)?;
        if let Some(id) = id {
            self.find(
                "SELECT name, name FROM retention WHERE id = ?1",
                [id],
                "Reținerea",
            )?;
        }
        let saved = Retention {
            name: required(&retention.name, "Denumire reținere")?,
            ..retention.clone()
        };
        if saved.to.is_some_and(|to| to < saved.from) {
            return Err(Error::InvalidPeriod);
        }
        whole_lei(saved.amount, "Suma fixă")?;
        whole_lei(saved.total, "Suma totală")?;
        if !(0..=10_000).contains(&saved.percent.units()) {
            return Err(Error::OutOfRange("Procent"));
        }
        if saved.amount.is_zero() && saved.percent == Percent::ZERO {
            return Err(Error::MissingField("Procent sau sumă fixă"));
        }
        if let Some(account) = &saved.account {
            self.account(account)?;
        }
        if matches!(
            saved.source,
            RetentionSource::Worked | RetentionSource::Gross
        ) {
            actor.confirm(
                "O reținere din brut micșorează și CAS, CASS și impozitul, iar suma nu se \
                 înregistrează ca datorie. Popririle, imputațiile și ratele se rețin din \
                 salariul net (Codul muncii art. 169). Brutul scade numai pentru timp nelucrat \
                 sau printr-o sancțiune de reducere a salariului (art. 248). Rețineți din brut?"
                    .to_owned(),
            )?;
        }
        tx.execute(
            "INSERT INTO retention VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT (id) DO UPDATE SET employee = ?2, name = ?3, start = ?4, stop = ?5,
                 percent = ?6, applied = ?7, amount = ?8, source = ?9, account = ?10, total = ?11",
            params![
                id,
                saved.employee,
                saved.name,
                saved.from,
                saved.to,
                saved.percent,
                saved.applied,
                saved.amount,
                saved.source,
                saved.account,
                saved.total
            ],
        )?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        log(&tx, actor, "salvare reținere", &code)?;
        tx.commit()?;
        Ok(Retention { id, ..saved })
    }

    pub fn delete_retention(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        if tx.execute("DELETE FROM retention WHERE id = ?1", [id])? == 0 {
            return Err(Error::UnknownRecord("Reținerea"));
        }
        log(&tx, actor, "ștergere reținere", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }
}

fn employee_from_row(row: &Row<'_>) -> rusqlite::Result<Employee> {
    Ok(Employee {
        id: row.get("id")?,
        code: row.get("code")?,
        name: row.get("name")?,
        first_name: row.get("first_name")?,
        work_point: row.get("work_point")?,
        cor_code: row.get("cor_code")?,
        job: row.get("job")?,
        hired: row.get("hired")?,
        contract: row.get("contract")?,
        main_job: row.get("main_job")?,
        daily_hours: row.get("daily_hours")?,
        monthly_hours: row.get("monthly_hours")?,
        cas_due: row.get("cas_due")?,
        leave_days: row.get("leave_days")?,
        salary_kind: row.get("salary_kind")?,
        advance: row.get("advance")?,
        salary: row.get("salary")?,
        hourly: row.get("hourly")?,
        cnp: row.get("cnp")?,
        county: row.get("county")?,
        city: row.get("city")?,
        street: row.get("street")?,
        street_number: row.get("street_number")?,
        postal_code: row.get("postal_code")?,
        block: row.get("block")?,
        staircase: row.get("staircase")?,
        floor: row.get("floor")?,
        apartment: row.get("apartment")?,
        sector: row.get("sector")?,
        phone: row.get("phone")?,
        country: row.get("country")?,
        nationality: row.get("nationality")?,
        contract_number: row.get("contract_number")?,
        contract_date: row.get("contract_date")?,
        health_house: row.get("health_house")?,
        taxed: row.get("taxed")?,
        pensioner: row.get("pensioner")?,
        no_cam: row.get("no_cam")?,
        no_health: row.get("no_health")?,
        base_is_salary: row.get("base_is_salary")?,
        payment_method: row.get("payment_method")?,
        id_card: row.get("id_card")?,
        id_card_by: row.get("id_card_by")?,
        id_card_date: row.get("id_card_date")?,
        email: row.get("email")?,
        start_hour: row.get("start_hour")?,
        end_hour: row.get("end_hour")?,
        account_542: row.get("account_542")?,
        last_day: row.get("last_day")?,
        conditions: row.get("conditions")?,
        dependants: Vec::new(),
        bonuses: Vec::new(),
    })
}
