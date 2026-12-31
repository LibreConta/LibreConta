//! Concedii medicale: the certificates, the base of the last six months and what the
//! employer and the health fund pay. The rules by date are in `data/sick-leave.tsv`.

use chrono::{Months, NaiveDate};
use rusqlite::{OptionalExtension, Row, named_params, params};
use serde::{Deserialize, Serialize};

use crate::decimal::divide;
use crate::employee::{Employee, whole_lei};
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::period::Month;
use crate::salary::share;
use crate::{Error, Result};

const RULES: &str = include_str!("../data/sick-leave.tsv");
const BASE_MONTHS: usize = 6;
/// The monthly base is at most this many minimum wages.
const CAP_WAGES: i64 = 12;
/// From this month a higher percentage of an episode is paid as a difference in the
/// current month. Before it, the earlier month is computed again.
const DIFFERENCE_FROM: &str = "2026-07";
/// The fund of work accidents, on a certificate that the pension house confirmed.
pub(crate) const FAAMBP: &str = "FAAMBP";

/// A medical certificate.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SickLeave {
    pub id: i64,
    pub employee: i64,
    pub series: String,
    pub number: String,
    /// The certificate that this one continues, when it is in these books.
    pub initial: Option<i64>,
    /// `Serie inițial`, `Număr inițial` and its first day. They are typed, and name either a
    /// certificate of these books or one that another employer paid.
    pub initial_series: String,
    pub initial_number: String,
    pub initial_from: Option<NaiveDate>,
    /// `Data acordării`.
    pub granted: Option<NaiveDate>,
    pub code: String,
    pub diagnosis: String,
    pub emergency_code: String,
    pub contagious_code: String,
    /// 1 family doctor, 2 hospital, 3 ambulatory, 4 CAS, 5 CEX.
    pub place: u32,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// Replaces the percentage of the code.
    pub percent: Option<u32>,
    /// Both typed when the payrolls do not give the six months.
    pub base_days: Option<u32>,
    pub base_income: Option<Money>,
    pub expert_note: String,
    pub child_cnp: String,
    pub doctor: String,
    /// A patient of a national health programme.
    pub national_programme: bool,
    /// `Suportat din`: FS, CCI or FAAMBP. Empty leaves the split to the rules of the code.
    pub payer: String,
    /// Codes 10 and 11: the monthly pay at the reduced time or at the other place of work.
    pub new_salary: Option<Money>,
}

/// What one certificate gives in the payroll of its month.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SickPay {
    pub sick: i64,
    pub code: String,
    pub series: String,
    pub number: String,
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub percent: u32,
    /// Working days of the certificate, and those of them that are paid.
    pub days: u32,
    pub days_employer: u32,
    pub days_fund: u32,
    pub employer: Money,
    pub fund: Money,
    /// Added because a continuation raised the percentage of the episode.
    pub difference_employer: Money,
    pub difference_fund: Money,
    pub base_days: u32,
    pub base_income: Money,
    /// The daily average of the base.
    pub daily: Money,
    pub taxed: bool,
    pub cass: bool,
    /// The employee still works: codes 10 and 11.
    pub works: bool,
    /// The salary not earned because of it.
    pub lost: Money,
}

impl SickPay {
    pub fn employer_total(&self) -> Money {
        self.employer + self.difference_employer
    }

    pub fn total(&self) -> Money {
        self.employer_total() + self.fund + self.difference_fund
    }
}

/// The figures of a certificate in the window `Concedii medicale`.
#[derive(Debug, Clone, Serialize)]
pub struct SickFigures {
    pub percent: u32,
    pub days_employer: u32,
    pub days_fund: u32,
    pub employer: Money,
    pub fund: Money,
    pub difference_employer: Money,
    pub difference_fund: Money,
    pub base_days: u32,
    pub base_income: Money,
    pub daily: Money,
}

impl From<&SickPay> for SickFigures {
    fn from(pay: &SickPay) -> Self {
        Self {
            percent: pay.percent,
            days_employer: pay.days_employer,
            days_fund: pay.days_fund,
            employer: pay.employer,
            fund: pay.fund,
            difference_employer: pay.difference_employer,
            difference_fund: pay.difference_fund,
            base_days: pay.base_days,
            base_income: pay.base_income,
            daily: pay.daily,
        }
    }
}

/// A row of the window `Concedii medicale`.
#[derive(Debug, Clone, Serialize)]
pub struct SickRow {
    pub leave: SickLeave,
    /// `Nr. zile CM`: the working days of the certificate.
    pub days: u32,
    /// Not known while the base is missing.
    pub figures: Option<SickFigures>,
    /// It was paid by a validated payroll.
    pub locked: bool,
}

/// One of the six months of the base of a certificate (`Calcul bază`).
#[derive(Debug, Clone, Serialize)]
pub struct BaseMonth {
    pub month: Month,
    /// `Zile lucrătoare`: the working days of the calendar.
    pub working: u32,
    /// `Zile lucrate`, with the days of annual leave.
    pub worked: u32,
    /// `Zile CM`.
    pub sick_days: u32,
    /// Both of them, not more than the working days.
    pub days: u32,
    /// `Total salariu`, without the medical leave.
    pub salary: Money,
    /// `Indemnizații CM`, of the employer and of the funds.
    pub sick_pay: Money,
    /// `Venit brut`: both of them.
    pub income: Money,
    /// The income up to twelve minimum wages.
    pub counted: Money,
    /// The figures come from a validated payroll. Without one the month is not known.
    pub known: bool,
}

/// A percentage of the user for a code from a date (`sick_percent`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SickPercent {
    pub code: String,
    pub since: NaiveDate,
    pub percent: u32,
}

/// The base of one certificate as the screen shows it.
#[derive(Debug, Clone, Serialize)]
pub struct SickBase {
    pub months: Vec<BaseMonth>,
    /// Days and income typed on the certificate, not summed from the months.
    pub typed: bool,
    pub days: u32,
    pub income: Money,
    pub daily: Money,
    pub percent: Option<u32>,
    /// The base is typed, or all six months are known.
    pub complete: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SickCode {
    pub code: &'static str,
    pub name: &'static str,
    pub percent: &'static str,
}

struct Code {
    percent: &'static str,
    fund_only: bool,
    taxed: bool,
    cass: bool,
}

fn lines(kind: &str) -> impl Iterator<Item = Vec<&'static str>> + '_ {
    RULES
        .lines()
        .filter(move |l| l.split('\t').next() == Some(kind))
        .map(|l| l.split('\t').skip(1).collect())
}

fn date(text: &str) -> Result<NaiveDate> {
    text.parse().map_err(|_| Error::InvalidPeriod)
}

/// The value of a rule for certificates granted on a day.
fn rule(name: &str, granted: NaiveDate) -> Result<Option<&'static str>> {
    for fields in lines("rule") {
        if let [rule, from, to, value] = fields[..]
            && rule == name
            && (date(from)?..=date(to)?).contains(&granted)
        {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

fn code_rule(code: &str, on: NaiveDate) -> Result<Code> {
    let mut found = None;
    for fields in lines("code") {
        if let [known, since, percent, payer, taxed, cass, _] = fields[..]
            && known == code
            && date(since)? <= on
        {
            found = Some(Code {
                percent,
                fund_only: payer == "F",
                taxed: taxed == "1",
                cass: cass == "1",
            });
        }
    }
    found.ok_or(Error::Refused(
        "Codul de indemnizație nu este cunoscut sau indemnizația lui nu se calculează de program",
    ))
}

/// The codes the program computes, with the percentage in force on a day.
pub fn sick_codes(on: NaiveDate) -> Vec<SickCode> {
    let mut codes: Vec<SickCode> = Vec::new();
    for fields in lines("code") {
        if let [code, since, percent, _, _, _, name] = fields[..]
            && date(since).is_ok_and(|since| since <= on)
        {
            codes.retain(|c| c.code != code);
            codes.push(SickCode {
                code,
                name,
                percent,
            });
        }
    }
    codes.sort_by_key(|c| c.code);
    codes
}

/// `55/65/75` by the calendar days of the episode.
fn percent_of(rule: &str, episode_days: i64) -> Option<u32> {
    let tiers: Vec<u32> = rule.split('/').filter_map(|p| p.parse().ok()).collect();
    match tiers[..] {
        [one] => Some(one),
        [short, medium, long] => Some(match episode_days {
            ..=7 => short,
            8..=14 => medium,
            _ => long,
        }),
        _ => None,
    }
}

/// `daily * percent * days`, rounded to whole lei.
fn indemnity(daily: Money, percent: u32, days: u32) -> Result<Money> {
    let value = divide(
        i128::from(daily.bani()) * i128::from(percent) * i128::from(days),
        10_000,
    );
    i64::try_from(value * 100)
        .map(Money::from_bani)
        .map_err(|_| Error::TooLarge)
}

/// The first day of an episode: of its first certificate, which may be of another employer.
fn begun(root: &SickLeave) -> Option<NaiveDate> {
    root.initial_from.or(root.from)
}

/// The days of incapacity before the first certificate of these books.
fn days_before(root: &SickLeave) -> i64 {
    match (root.initial_from, root.from) {
        (Some(first), Some(from)) => (from - first).num_days().max(0),
        _ => 0,
    }
}

fn calendar_days(leave: &SickLeave) -> i64 {
    match (leave.from, leave.to) {
        (Some(from), Some(to)) => (to - from).num_days() + 1,
        _ => 0,
    }
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<SickLeave> {
    Ok(SickLeave {
        id: row.get("id")?,
        employee: row.get("employee")?,
        series: row.get("series")?,
        number: row.get("number")?,
        initial: row.get("initial")?,
        initial_series: row.get("initial_series")?,
        initial_number: row.get("initial_number")?,
        initial_from: row.get("initial_from")?,
        granted: row.get("granted")?,
        code: row.get("code")?,
        diagnosis: row.get("diagnosis")?,
        emergency_code: row.get("emergency_code")?,
        contagious_code: row.get("contagious_code")?,
        place: row.get("place")?,
        from: row.get("start")?,
        to: row.get("stop")?,
        percent: row.get("percent")?,
        base_days: row.get("base_days")?,
        base_income: row.get("base_income")?,
        expert_note: row.get("expert_note")?,
        child_cnp: row.get("child_cnp")?,
        doctor: row.get("doctor")?,
        national_programme: row.get("national_programme")?,
        payer: row.get("payer")?,
        new_salary: row.get("new_salary")?,
    })
}

impl Ledger {
    pub fn sick_leaves(&self) -> Result<Vec<SickLeave>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT s.*, coalesce(p.payer, '') AS payer, n.salary AS new_salary,
                 coalesce(r.series, i.series, '') AS initial_series,
                 coalesce(r.number, i.number, '') AS initial_number,
                 coalesce(r.start, i.start) AS initial_from
             FROM sick_leave s
                 LEFT JOIN sick_payer p ON p.sick = s.id
                 LEFT JOIN sick_new_pay n ON n.sick = s.id
                 LEFT JOIN sick_leave r ON r.id = s.initial
                 LEFT JOIN sick_initial i ON i.sick = s.id ORDER BY s.employee, s.start",
        )?;
        let rows = statement.query_map([], from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_sick_leave(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        leave: &SickLeave,
    ) -> Result<SickLeave> {
        let tx = self.write()?;
        let employee = self.employee(leave.employee)?;
        if !employee.contract.is_salary() {
            return Err(Error::Refused(
                "Concediile medicale se introduc numai pentru contractele de pe statul de salarii",
            ));
        }
        let (Some(from), Some(to), Some(granted)) = (leave.from, leave.to, leave.granted) else {
            return Err(Error::MissingField("Data acordării, De la, Până la"));
        };
        if to < from || Month::of(from) != Month::of(to) {
            return Err(Error::Refused(
                "Un certificat se introduce pentru zile din aceeași lună",
            ));
        }
        let mut saved = SickLeave {
            code: leave.code.trim().to_owned(),
            diagnosis: leave.diagnosis.trim().to_owned(),
            series: leave.series.trim().to_owned(),
            number: leave.number.trim().to_owned(),
            child_cnp: leave.child_cnp.trim().to_owned(),
            initial_series: leave.initial_series.trim().to_owned(),
            initial_number: leave.initial_number.trim().to_owned(),
            ..leave.clone()
        };
        self.find_initial(id, &mut saved)?;
        for (value, field) in [
            (&saved.series, "Serie"),
            (&saved.number, "Număr"),
            (&saved.diagnosis, "Cod diagnostic"),
        ] {
            if value.is_empty() {
                return Err(Error::MissingField(field));
            }
        }
        if !(1..=5).contains(&saved.place) {
            return Err(Error::MissingField("Locul de prescriere"));
        }
        let code = code_rule(&saved.code, from)?;
        // Law 346/2002 art. 39: the other place of work exists only for FAAMBP.
        if saved.code == "11" {
            if !matches!(saved.payer.as_str(), "" | FAAMBP) {
                return Err(Error::Refused("Codul 11 se suportă numai din FAAMBP"));
            }
            saved.payer = FAAMBP.to_owned();
            if saved.new_salary.is_none() {
                return Err(Error::MissingField("Venitul lunar la noul loc de muncă"));
            }
        }
        if matches!(saved.code.as_str(), "10" | "11") && saved.payer == "FS" {
            return Err(Error::Refused(
                "Indemnizația codurilor 10 și 11 nu se suportă de angajator",
            ));
        }
        if let Some(salary) = saved.new_salary {
            whole_lei(salary, "Venitul lunar")?;
        }
        // What the fund alone bears cannot be put on the employer.
        if code.fund_only && saved.payer == "FS" {
            return Err(Error::Refused(
                "Indemnizația acestui cod se suportă numai din FNUASS",
            ));
        }
        // As the reference program, a certificate of the family doctor over ten days is doubtful.
        if saved.code == "01" && saved.place == 1 && (to - from).num_days() >= 10 {
            actor.confirm(
                "Certificatul de la medicul de familie depășește 10 zile. Continuați?".to_owned(),
            )?;
        }
        if saved.percent.is_some_and(|p| !(1..=100).contains(&p)) {
            return Err(Error::OutOfRange("Procent acordat"));
        }
        if saved.base_days.is_some() != saved.base_income.is_some() {
            return Err(Error::MissingField("Zile bază și venituri bază"));
        }
        if saved.base_days.is_some_and(|d| d == 0 || d > 132)
            || saved.base_income.is_some_and(Money::is_negative)
        {
            return Err(Error::OutOfRange("Baza de calcul"));
        }
        match saved.payer.as_str() {
            "" | "FS" | "CCI" => {}
            // Law 346/2002: work accidents and occupational diseases.
            FAAMBP if matches!(saved.code.as_str(), "02" | "03" | "04" | "10" | "11") => {}
            FAAMBP => {
                return Err(Error::Refused(
                    "Din FAAMBP se suportă numai accidentele de muncă și bolile profesionale \
                     (codurile 02, 03, 04, 10, 11)",
                ));
            }
            _ => return Err(Error::OutOfRange("Suportat din")),
        }
        if saved.code == "06" && saved.emergency_code.trim().is_empty() {
            return Err(Error::MissingField("Cod urgență"));
        }
        if matches!(saved.code.as_str(), "05" | "51") && saved.contagious_code.trim().is_empty() {
            return Err(Error::MissingField("Cod boală contagioasă"));
        }
        if matches!(saved.code.as_str(), "09" | "91" | "92" | "17") && saved.child_cnp.is_empty() {
            return Err(Error::MissingField("CNP copil sau pacient"));
        }
        if let Some(initial) = saved.initial {
            let root = self
                .sick_leaves()?
                .into_iter()
                .find(|s| s.id == initial && s.employee == saved.employee)
                .ok_or(Error::UnknownRecord("Certificatul inițial"))?;
            if root.initial.is_some() || Some(initial) == id {
                return Err(Error::Refused("Alegeți certificatul inițial al episodului"));
            }
            if root.from.is_none_or(|start| start >= from) {
                return Err(Error::Refused(
                    "Certificatul în continuare începe după cel inițial",
                ));
            }
        }
        if let Some(id) = id {
            self.require_unpaid_sick(id)?;
        }
        if employee.hired.is_none_or(|h| from < h) || employee.last_day.is_some_and(|l| to > l) {
            return Err(Error::Refused("Concediul este în afara contractului"));
        }
        let overlap = "SELECT 1 FROM sick_leave WHERE employee = ?1 AND id IS NOT ?2
                           AND start <= ?4 AND stop >= ?3
                       UNION ALL SELECT 1 FROM leave WHERE employee = ?1
                           AND start <= ?4 AND stop >= ?3";
        if tx
            .prepare(overlap)?
            .exists(params![saved.employee, id, from, to])?
        {
            return Err(Error::Refused("Perioada se suprapune cu alt concediu"));
        }
        self.confirm_base(actor, &saved)?;
        tx.execute(
            "INSERT INTO sick_leave VALUES (:id, :employee, :series, :number, :initial, :granted,
                 :code, :diagnosis, :emergency_code, :contagious_code, :place, :start, :stop,
                 :percent, :base_days, :base_income, :expert_note, :child_cnp, :doctor,
                 :national_programme)
             ON CONFLICT (id) DO UPDATE SET (employee, series, number, initial, granted, code,
                 diagnosis, emergency_code, contagious_code, place, start, stop, percent,
                 base_days, base_income, expert_note, child_cnp, doctor, national_programme)
             = (:employee, :series, :number, :initial, :granted, :code, :diagnosis,
                 :emergency_code, :contagious_code, :place, :start, :stop, :percent, :base_days,
                 :base_income, :expert_note, :child_cnp, :doctor, :national_programme)",
            named_params! {
                ":id": id,
                ":employee": saved.employee,
                ":series": saved.series,
                ":number": saved.number,
                ":initial": saved.initial,
                ":granted": granted,
                ":code": saved.code,
                ":diagnosis": saved.diagnosis,
                ":emergency_code": saved.emergency_code,
                ":contagious_code": saved.contagious_code,
                ":place": saved.place,
                ":start": from,
                ":stop": to,
                ":percent": saved.percent,
                ":base_days": saved.base_days,
                ":base_income": saved.base_income,
                ":expert_note": saved.expert_note,
                ":child_cnp": saved.child_cnp,
                ":doctor": saved.doctor,
                ":national_programme": saved.national_programme,
            },
        )?;
        saved.id = id.unwrap_or_else(|| tx.last_insert_rowid());
        tx.execute("DELETE FROM sick_new_pay WHERE sick = ?1", [saved.id])?;
        if let Some(salary) = saved
            .new_salary
            .filter(|_| matches!(saved.code.as_str(), "10" | "11"))
        {
            tx.execute(
                "INSERT INTO sick_new_pay VALUES (?1, ?2)",
                params![saved.id, salary],
            )?;
        }
        tx.execute("DELETE FROM sick_initial WHERE sick = ?1", [saved.id])?;
        if saved.initial.is_none() && !saved.initial_number.is_empty() {
            tx.execute(
                "INSERT INTO sick_initial VALUES (?1, ?2, ?3, ?4)",
                params![
                    saved.id,
                    saved.initial_series,
                    saved.initial_number,
                    saved.initial_from
                ],
            )?;
        }
        tx.execute("DELETE FROM sick_payer WHERE sick = ?1", [saved.id])?;
        if !saved.payer.is_empty() {
            tx.execute(
                "INSERT INTO sick_payer VALUES (?1, ?2)",
                params![saved.id, saved.payer],
            )?;
        }
        log(&tx, actor, "salvare concediu medical", &employee.code)?;
        tx.commit()?;
        Ok(saved)
    }

    /// The typed series and number of the initial certificate: one of these books, or one of
    /// another employer, which needs its first day.
    fn find_initial(&self, id: Option<i64>, leave: &mut SickLeave) -> Result<()> {
        if leave.initial_series.is_empty() != leave.initial_number.is_empty() {
            return Err(Error::Refused(
                "Completați și seria, și numărul certificatului inițial",
            ));
        }
        if leave.initial.is_some() || leave.initial_number.is_empty() {
            if leave.initial.is_none() {
                leave.initial_from = None;
            }
            return Ok(());
        }
        let found = self.sick_leaves()?.into_iter().find(|s| {
            s.employee == leave.employee
                && Some(s.id) != id
                && s.number == leave.initial_number
                && s.series.eq_ignore_ascii_case(&leave.initial_series)
        });
        if let Some(found) = found {
            leave.initial = Some(found.initial.unwrap_or(found.id));
        } else if leave.number == leave.initial_number
            && leave.series.eq_ignore_ascii_case(&leave.initial_series)
        {
            return Err(Error::Refused("Un certificat nu se continuă pe el însuși"));
        } else if leave.initial_from.is_none() {
            return Err(Error::Refused(
                "Certificatul inițial nu este în program. Completați prima lui zi",
            ));
        } else if leave.initial_from >= leave.from {
            return Err(Error::Refused(
                "Certificatul în continuare începe după cel inițial",
            ));
        }
        Ok(())
    }

    /// As the reference program, a certificate without its base is asked about, here only when the validated
    /// payrolls do not give it.
    fn confirm_base(&self, actor: &Actor, leave: &SickLeave) -> Result<()> {
        let all = self.sick_leaves()?;
        let (root, _) = Self::episode(&all, leave);
        if leave.base_days.is_some() || root.base_days.is_some() {
            return Ok(());
        }
        let start = begun(root).ok_or(Error::InvalidPeriod)?;
        let months = self.base_months(leave.employee, Month::of(start))?;
        if Self::base_of(&months).is_none() {
            actor.confirm(
                "Nu ați completat zilele și veniturile luate în calcul pentru indemnizație, iar \
                 statele validate nu dau toate cele 6 luni. Statul de salarii nu se calculează \
                 fără ele. Continuați?"
                    .to_owned(),
            )?;
        }
        Ok(())
    }

    pub fn delete_sick_leave(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        self.require_unpaid_sick(id)?;
        if tx
            .prepare("SELECT 1 FROM sick_leave WHERE initial = ?1")?
            .exists([id])?
        {
            return Err(Error::Refused(
                "Ștergeți mai întâi certificatele în continuare",
            ));
        }
        tx.execute("DELETE FROM payroll_sick WHERE sick = ?1", [id])?;
        if tx.execute("DELETE FROM sick_leave WHERE id = ?1", [id])? == 0 {
            return Err(Error::UnknownRecord("Certificatul"));
        }
        log(&tx, actor, "ștergere concediu medical", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// A certificate paid by a validated payroll stays as it is.
    fn require_unpaid_sick(&self, id: i64) -> Result<()> {
        let paid = "SELECT 1 FROM payroll_sick s JOIN payroll p ON p.id = s.payroll
                    WHERE s.sick = ?1 AND p.validated";
        if self.conn.prepare(paid)?.exists([id])? {
            return Err(Error::Refused(
                "Certificatul este într-un stat validat. Devalidați statul",
            ));
        }
        Ok(())
    }

    /// The six months before a month, oldest first, from the validated payrolls.
    ///
    /// OUG 158/2005 art. 10 (1): the gross income of the last six months, up to twelve minimum
    /// wages in each. Art. 8 (2) a) and 10 (4) a): the days of an earlier medical leave count
    /// too, with the allowance that was paid for them. A month without income stays in as zero
    /// (Ordinul 15/2018 art. 62, example 3).
    fn base_months(&self, employee: i64, before: Month) -> Result<Vec<BaseMonth>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT p.minimum_wage, l.insured, l.insured_days, l.sick_employer + l.sick_fund,
                 CASE WHEN l.norm > 0 THEN l.sick_hours / l.norm ELSE
                     (SELECT coalesce(sum(s.days), 0) FROM payroll_sick s
                      JOIN sick_leave c ON c.id = s.sick
                      WHERE s.payroll = l.payroll AND s.employee = l.employee
                          AND c.code NOT IN ('10', '11')) END,
                 l.gross
             FROM payroll_line l JOIN payroll p ON p.id = l.payroll
             WHERE l.employee = ?1 AND p.month = ?2 AND p.validated",
        )?;
        let mut months = Vec::with_capacity(BASE_MONTHS);
        for back in (1..=BASE_MONTHS).rev() {
            let back = u32::try_from(back).map_err(|_| Error::InvalidPeriod)?;
            let month = Month::of(
                before
                    .first_day()
                    .checked_sub_months(Months::new(back))
                    .ok_or(Error::InvalidPeriod)?,
            );
            let working = u32::try_from(self.working_days(month)?.len()).unwrap_or(u32::MAX);
            let mut found = BaseMonth {
                month,
                working,
                worked: 0,
                sick_days: 0,
                days: 0,
                salary: Money::ZERO,
                sick_pay: Money::ZERO,
                income: Money::ZERO,
                counted: Money::ZERO,
                known: false,
            };
            let mut rows = statement.query(params![employee, month.to_string()])?;
            if let Some(row) = rows.next()? {
                let minimum: Money = row.get(0)?;
                let gross: Money = row.get(5)?;
                found.salary = row.get(1)?;
                found.worked = row.get(2)?;
                found.sick_pay = row.get(3)?;
                found.sick_days = row.get(4)?;
                found.days = found.worked.saturating_add(found.sick_days).min(working);
                found.income = found.salary + found.sick_pay;
                found.counted = found
                    .income
                    .min(Money::from_bani(minimum.bani() * CAP_WAGES));
                // A payroll taken over from years that are not computed has pay without days.
                found.known = found.days > 0 || gross.is_zero();
            }
            months.push(found);
        }
        Ok(months)
    }

    /// The days and the income of the base, once each of the six months is known.
    fn base_of(months: &[BaseMonth]) -> Option<(u32, Money)> {
        let days = months.iter().map(|m| m.days).sum();
        (days > 0 && months.iter().all(|m| m.known))
            .then(|| (days, months.iter().map(|m| m.counted).sum()))
    }

    /// The first certificate of the episode and all of them in date order.
    fn episode<'a>(
        all: &'a [SickLeave],
        leave: &'a SickLeave,
    ) -> (&'a SickLeave, Vec<&'a SickLeave>) {
        let root = leave
            .initial
            .and_then(|id| all.iter().find(|s| s.id == id))
            .unwrap_or(leave);
        let mut chain: Vec<&SickLeave> = all
            .iter()
            .filter(|s| s.id == root.id || s.initial == Some(root.id))
            .collect();
        chain.sort_by_key(|s| s.from);
        (root, chain)
    }

    /// `Calcul bază`: the months the base of a certificate comes from.
    pub fn sick_base(&self, id: i64) -> Result<Vec<BaseMonth>> {
        let all = self.sick_leaves()?;
        let leave = all
            .iter()
            .find(|s| s.id == id)
            .ok_or(Error::UnknownRecord("Certificatul"))?;
        let (root, _) = Self::episode(&all, leave);
        let start = begun(root).ok_or(Error::InvalidPeriod)?;
        self.base_months(leave.employee, Month::of(start))
    }

    fn daily_base(
        &self,
        employee: &Employee,
        root: &SickLeave,
        leave: &SickLeave,
    ) -> Result<(u32, Money, Money)> {
        let typed = [leave, root]
            .into_iter()
            .find_map(|s| s.base_days.zip(s.base_income));
        let (days, income) = if let Some(typed) = typed {
            typed
        } else {
            let start = begun(root).ok_or(Error::InvalidPeriod)?;
            let months = self.base_months(leave.employee, Month::of(start))?;
            Self::base_of(&months).ok_or_else(|| {
                Error::Report(vec![format!(
                    "{} {} {}: statele validate dau {} din cele {BASE_MONTHS} luni ale bazei \
                     concediului medical. Completați Zile bază și Venituri bază",
                    employee.code,
                    employee.name,
                    employee.first_name,
                    months.iter().filter(|m| m.known && m.days > 0).count()
                )])
            })?
        };
        let daily = divide(i128::from(income.bani()), i128::from(days.max(1)));
        let daily = i64::try_from(daily).map_err(|_| Error::TooLarge)?;
        Ok((days, income, Money::from_bani(daily)))
    }

    /// What the certificates of one employee give in a month. `working` are the working
    /// days of the month in which the contract was active.
    pub(crate) fn sick_pay(
        &self,
        employee: &Employee,
        month: Month,
        working: &[NaiveDate],
        all: &[SickLeave],
        salary: Money,
        month_days: u32,
    ) -> Result<Vec<SickPay>> {
        let mine = all
            .iter()
            .filter(|s| s.employee == employee.id && s.from.is_some_and(|d| Month::of(d) == month));
        let mut result: Vec<SickPay> = Vec::new();
        for leave in mine {
            result.extend(self.certificate_pay(employee, leave, working, all, salary, month_days)?);
        }
        if month >= "2026-07".parse()? {
            self.add_differences(&mut result, month, all)?;
        }
        Ok(result)
    }

    /// What one certificate gives, without the differences of earlier months.
    fn certificate_pay(
        &self,
        employee: &Employee,
        leave: &SickLeave,
        working: &[NaiveDate],
        all: &[SickLeave],
        salary: Money,
        month_days: u32,
    ) -> Result<Option<SickPay>> {
        let (Some(from), Some(to), Some(granted)) = (leave.from, leave.to, leave.granted) else {
            return Ok(None);
        };
        let code = code_rule(&leave.code, from)?;
        let (root, chain) = Self::episode(all, leave);
        if matches!(code.percent, "R" | "T") {
            let days: Vec<NaiveDate> = working
                .iter()
                .copied()
                .filter(|d| (from..=to).contains(d))
                .collect();
            let (base_days, base_income, daily) = self.daily_base(employee, root, leave)?;
            return Ok(Some(difference_pay(
                leave,
                &code,
                (from, to),
                u32::try_from(days.len()).unwrap_or(u32::MAX),
                (salary, month_days),
                (base_days, base_income, daily),
            )?));
        }
        let difference_from: Month = DIFFERENCE_FROM.parse()?;
        // Earlier months are paid as known then, so later certificates do not count.
        let episode_days: i64 = chain
            .iter()
            .filter(|s| {
                Month::of(from) < difference_from
                    || s.from.is_some_and(|d| d <= Month::of(from).last_day())
            })
            .map(|s| calendar_days(s))
            .sum::<i64>()
            + days_before(root);
        let percent = self
            .applied_percent(leave, &code, episode_days)?
            .ok_or(Error::MissingField("Procent acordat"))?;
        // The number of the incapacity day on which this certificate starts.
        let first_index: i64 = 1
            + chain
                .iter()
                .filter(|s| s.from < leave.from)
                .map(|s| calendar_days(s))
                .sum::<i64>()
            + days_before(root);
        let days: Vec<NaiveDate> = working
            .iter()
            .copied()
            .filter(|d| (from..=to).contains(d))
            .collect();

        // What OUG 91/2025 cuts are the indemnities of OUG 158/2005, not those of Law 346/2002.
        let accident = leave.payer == FAAMBP;
        let exempt = accident
            || leave.code == "51"
            || (rule("cut_exemptions", granted)?.is_some()
                && (matches!(leave.code.as_str(), "08" | "12" | "14" | "15" | "17")
                    || leave.national_programme
                    || leave.place == 2));
        let once = rule("cut_once_per_episode", granted)?.is_some();
        let continues = leave.initial.is_some() || !leave.initial_number.is_empty();
        let cut = rule("first_day_cut", granted)?.is_some() && !exempt && !(once && continues);
        let paid = &days[usize::from(cut && !days.is_empty())..];

        let last_employer_day = if code.fund_only {
            0
        } else {
            // An exempt certificate keeps the permanent window of the law.
            let window = if accident {
                rule("accident_employer_days", granted)?.unwrap_or("1-3")
            } else if exempt {
                "1-5"
            } else {
                rule("employer_days", granted)?.unwrap_or("1-5")
            };
            window
                .split_once('-')
                .and_then(|(_, last)| last.parse::<i64>().ok())
                .ok_or(Error::InvalidPeriod)?
        };
        let employer_days = match leave.payer.as_str() {
            "FS" => paid.len(),
            "CCI" => 0,
            _ => paid
                .iter()
                .filter(|d| first_index + (**d - from).num_days() <= last_employer_day)
                .count(),
        };
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let (base_days, base_income, daily) = self.daily_base(employee, root, leave)?;
        let total = indemnity(daily, percent, count(paid.len()))?;
        let employer = indemnity(daily, percent, count(employer_days))?;
        Ok(Some(SickPay {
            sick: leave.id,
            code: leave.code.clone(),
            series: leave.series.clone(),
            number: leave.number.clone(),
            from,
            to,
            percent,
            days: count(days.len()),
            days_employer: count(employer_days),
            days_fund: count(paid.len() - employer_days),
            employer,
            fund: total - employer,
            difference_employer: Money::ZERO,
            difference_fund: Money::ZERO,
            base_days,
            base_income,
            daily,
            taxed: code.taxed,
            cass: code.cass,
            works: false,
            lost: Money::ZERO,
        }))
    }

    /// The window `Concedii medicale` of one employee: each certificate with what it gives, as
    /// its payroll paid it or, before that, as it would be paid.
    pub fn sick_table(&self, employee: i64) -> Result<Vec<SickRow>> {
        let who = self.employee(employee)?;
        let all = self.sick_leaves()?;
        let mut paid = self.conn.prepare(
            "SELECT s.*, p.validated FROM payroll_sick s JOIN payroll p ON p.id = s.payroll
             WHERE s.sick = ?1 ORDER BY p.month DESC LIMIT 1",
        )?;
        let mut rows = Vec::new();
        for leave in all.iter().filter(|s| s.employee == employee) {
            let from = leave.from.ok_or(Error::InvalidPeriod)?;
            let month = self.working_days(Month::of(from))?;
            let days = month
                .iter()
                .filter(|d| **d >= from && leave.to.is_some_and(|to| **d <= to))
                .count();
            let days = u32::try_from(days).unwrap_or(u32::MAX);
            let kept = paid
                .query_row([leave.id], |r| {
                    let figures = SickFigures {
                        percent: r.get("percent")?,
                        days_employer: r.get("days_employer")?,
                        days_fund: r.get("days_fund")?,
                        employer: r.get("employer")?,
                        fund: r.get("fund")?,
                        difference_employer: r.get("difference_employer")?,
                        difference_fund: r.get("difference_fund")?,
                        base_days: r.get("base_days")?,
                        base_income: r.get("base_income")?,
                        daily: r.get("daily")?,
                    };
                    Ok((figures, r.get::<_, bool>("validated")?))
                })
                .optional()?;
            let (figures, locked) = match kept {
                Some((figures, locked)) => (Some(figures), locked),
                None => {
                    let working: Vec<NaiveDate> = month
                        .iter()
                        .copied()
                        .filter(|d| {
                            who.hired.is_some_and(|h| h <= *d)
                                && who.last_day.is_none_or(|l| *d <= l)
                        })
                        .collect();
                    let whole = u32::try_from(month.len()).unwrap_or(u32::MAX);
                    // Without its base a certificate gives nothing yet, and the window says so.
                    let pay = self
                        .certificate_pay(&who, leave, &working, &all, who.salary, whole)
                        .ok()
                        .flatten();
                    (pay.as_ref().map(SickFigures::from), false)
                }
            };
            rows.push(SickRow {
                leave: leave.clone(),
                days,
                figures,
                locked,
            });
        }
        Ok(rows)
    }

    /// The percentage of the certificate, else the one of the user, else that of the law
    /// for the days of the episode.
    fn applied_percent(
        &self,
        leave: &SickLeave,
        code: &Code,
        episode_days: i64,
    ) -> Result<Option<u32>> {
        if leave.percent.is_some() {
            return Ok(leave.percent);
        }
        let from = leave.from.ok_or(Error::InvalidPeriod)?;
        let own = self.sick_percent(&leave.code, from)?;
        let law = if leave.payer == FAAMBP && !matches!(code.percent, "R" | "T") {
            rule("accident_percent", from)?.unwrap_or(code.percent)
        } else {
            code.percent
        };
        Ok(own.or_else(|| percent_of(law, episode_days)))
    }

    /// What `Calcul bază` shows: the months, the base of the certificate (typed on it or
    /// summed from the months) and the percentage that applies to the daily average.
    pub fn sick_base_summary(&self, id: i64) -> Result<SickBase> {
        let months = self.sick_base(id)?;
        let all = self.sick_leaves()?;
        let leave = all
            .iter()
            .find(|s| s.id == id)
            .ok_or(Error::UnknownRecord("Certificatul"))?;
        let (root, chain) = Self::episode(&all, leave);
        let typed = [leave, root]
            .into_iter()
            .find_map(|s| s.base_days.zip(s.base_income));
        let complete = typed.is_some() || Self::base_of(&months).is_some();
        let (days, income) = typed.unwrap_or_else(|| {
            (
                months.iter().map(|m| m.days).sum(),
                months.iter().map(|m| m.counted).sum(),
            )
        });
        let daily = divide(i128::from(income.bani()), i128::from(days.max(1)));
        let episode_days = chain
            .iter()
            .filter(|s| s.from <= leave.from)
            .map(|s| calendar_days(s))
            .sum::<i64>()
            + days_before(root);
        let code = code_rule(&leave.code, leave.from.ok_or(Error::InvalidPeriod)?)?;
        Ok(SickBase {
            months,
            typed: typed.is_some(),
            complete,
            days,
            income,
            daily: Money::from_bani(i64::try_from(daily).map_err(|_| Error::TooLarge)?),
            percent: self.applied_percent(leave, &code, episode_days)?,
        })
    }

    fn sick_percent(&self, code: &str, on: NaiveDate) -> Result<Option<u32>> {
        Ok(self
            .conn
            .query_row(
                "SELECT percent FROM sick_percent WHERE code = ?1 AND since <= ?2
                 ORDER BY since DESC LIMIT 1",
                params![code, on.to_string()],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The percentages that the user set for a code, from a date each.
    pub fn sick_percents(&self) -> Result<Vec<SickPercent>> {
        let mut statement = self
            .conn
            .prepare("SELECT code, since, percent FROM sick_percent ORDER BY code, since")?;
        let rows = statement.query_map([], |r| {
            Ok(SickPercent {
                code: r.get(0)?,
                since: r.get(1)?,
                percent: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Adds or changes a percentage. Zero takes it away and the law applies again.
    pub fn save_sick_percent(&mut self, actor: &Actor, new: &SickPercent) -> Result<()> {
        let tx = self.write()?;
        let code = code_rule(&new.code, new.since)?;
        if matches!(code.percent, "R" | "T") {
            return Err(Error::Refused("Codurile 10 și 11 nu au procent"));
        }
        if new.percent > 100 {
            return Err(Error::OutOfRange("Procent"));
        }
        tx.execute(
            "DELETE FROM sick_percent WHERE code = ?1 AND since = ?2",
            params![new.code, new.since.to_string()],
        )?;
        if new.percent > 0 {
            tx.execute(
                "INSERT INTO sick_percent VALUES (?1, ?2, ?3)",
                params![new.code, new.since.to_string(), new.percent],
            )?;
        }
        log(&tx, actor, "procent concediu medical", &new.code)?;
        tx.commit()?;
        Ok(())
    }

    /// The daily base of a certificate that is being typed, from the validated payrolls.
    pub fn sick_base_preview(&self, employee: i64, from: NaiveDate) -> Result<Vec<BaseMonth>> {
        self.base_months(employee, Month::of(from))
    }

    /// Adds what earlier months of the same episodes are short of after a continuation
    /// raised the percentage.
    fn add_differences(&self, pays: &mut [SickPay], month: Month, all: &[SickLeave]) -> Result<()> {
        let mut statement = self.conn.prepare_cached(
            "SELECT s.days_employer, s.days_fund, s.daily, s.percent, s.employer, s.fund,
                 s.difference_employer, s.difference_fund
             FROM payroll_sick s JOIN payroll p ON p.id = s.payroll
             WHERE s.sick = ?1 AND p.month < ?2 AND p.validated",
        )?;
        let mut done: Vec<i64> = Vec::new();
        for pay in pays.iter_mut() {
            let Some(leave) = all.iter().find(|s| s.id == pay.sick) else {
                continue;
            };
            let (root, chain) = Self::episode(all, leave);
            if pay.works || leave.percent.is_some() || done.contains(&root.id) {
                continue;
            }
            done.push(root.id);
            let (mut target, mut paid) = ([Money::ZERO; 2], [Money::ZERO; 2]);
            for earlier in chain {
                let mut rows = statement.query(params![earlier.id, month.to_string()])?;
                while let Some(row) = rows.next()? {
                    let (days_employer, days_fund): (u32, u32) = (row.get(0)?, row.get(1)?);
                    let daily: Money = row.get(2)?;
                    let percent: u32 = row.get::<_, u32>(3)?.max(pay.percent);
                    let employer = indemnity(daily, percent, days_employer)?;
                    target[0] += employer;
                    target[1] += indemnity(daily, percent, days_employer + days_fund)? - employer;
                    paid[0] += row.get::<_, Money>(4)? + row.get::<_, Money>(6)?;
                    paid[1] += row.get::<_, Money>(5)? + row.get::<_, Money>(7)?;
                }
            }
            pay.difference_employer = (target[0] - paid[0]).max(Money::ZERO);
            pay.difference_fund = (target[1] - paid[1]).max(Money::ZERO);
        }
        Ok(())
    }

    /// The certificates of a payroll as they were paid.
    pub fn payroll_sick(&self, payroll: i64) -> Result<Vec<SickLine>> {
        let mut statement = self.conn.prepare(
            "SELECT s.*, c.series, c.number, c.code, c.start, c.stop, c.diagnosis, c.doctor,
                 e.code AS employee_code, e.name || ' ' || e.first_name AS full_name
             FROM payroll_sick s JOIN sick_leave c ON c.id = s.sick
             JOIN employee e ON e.id = s.employee
             WHERE s.payroll = ?1 ORDER BY e.code, c.start",
        )?;
        let rows = statement.query_map([payroll], |r| {
            Ok(SickLine {
                employee: r.get("employee")?,
                employee_code: r.get("employee_code")?,
                name: r.get("full_name")?,
                series: r.get("series")?,
                number: r.get("number")?,
                code: r.get("code")?,
                diagnosis: r.get("diagnosis")?,
                doctor: r.get("doctor")?,
                from: r.get("start")?,
                to: r.get("stop")?,
                percent: r.get("percent")?,
                days: r.get("days")?,
                days_employer: r.get("days_employer")?,
                days_fund: r.get("days_fund")?,
                employer: r.get("employer")?,
                fund: r.get("fund")?,
                difference_employer: r.get("difference_employer")?,
                difference_fund: r.get("difference_fund")?,
                base_days: r.get("base_days")?,
                base_income: r.get("base_income")?,
                daily: r.get("daily")?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

/// Codes 10 and 11 (OUG 158/2005 art. 19 (3), L. 346/2002 art. 39-40): the base of the
/// days less what was earned in them, not more than 25% of the base. Without a typed pay,
/// a time shorter by a quarter earns three quarters of the salary.
fn difference_pay(
    leave: &SickLeave,
    code: &Code,
    (from, to): (NaiveDate, NaiveDate),
    days: u32,
    (salary, month_days): (Money, u32),
    (base_days, base_income, daily): (u32, Money, Money),
) -> Result<SickPay> {
    let new = match leave.new_salary {
        Some(new) => new,
        None if leave.code == "10" => share(salary, 3, 4)?,
        None => return Err(Error::MissingField("Venitul lunar la noul loc de muncă")),
    };
    let base = daily.bani().saturating_mul(days.into());
    let earned = share(new, days.into(), month_days.max(1).into())?.bani();
    let difference = (base - earned).max(0).min(base / 4);
    let amount = Money::from_bani((difference + 50) / 100 * 100);
    let lost = share(
        (salary - new).max(Money::ZERO),
        days.into(),
        month_days.max(1).into(),
    )?;
    Ok(SickPay {
        sick: leave.id,
        code: leave.code.clone(),
        series: leave.series.clone(),
        number: leave.number.clone(),
        from,
        to,
        percent: 25,
        days,
        days_employer: 0,
        days_fund: days,
        employer: Money::ZERO,
        fund: amount,
        difference_employer: Money::ZERO,
        difference_fund: Money::ZERO,
        base_days,
        base_income,
        daily,
        taxed: code.taxed,
        cass: code.cass,
        works: true,
        lost,
    })
}

/// A row of the list of medical leaves of a payroll (`Lista CM`).
#[derive(Debug, Clone, Serialize)]
pub struct SickLine {
    pub employee: i64,
    pub employee_code: String,
    pub name: String,
    pub series: String,
    pub number: String,
    pub code: String,
    pub diagnosis: String,
    pub doctor: String,
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub percent: u32,
    pub days: u32,
    pub days_employer: u32,
    pub days_fund: u32,
    pub employer: Money,
    pub fund: Money,
    pub difference_employer: Money,
    pub difference_fund: Money,
    pub base_days: u32,
    pub base_income: Money,
    pub daily: Money,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_example_of_order_521_of_2026() {
        // 24 300 lei in 121 days, 19 paid days at 75%.
        let daily = Money::from_bani(20_083);
        assert_eq!(indemnity(daily, 75, 19).unwrap().to_string(), "2862.00");
    }

    #[test]
    fn percentage_follows_the_days_of_the_episode() {
        for (days, expected) in [(1, 55), (7, 55), (8, 65), (14, 65), (15, 75), (90, 75)] {
            assert_eq!(percent_of("55/65/75", days), Some(expected), "{days}");
        }
        let before = code_rule("01", "2025-07-31".parse().unwrap()).unwrap();
        assert_eq!(before.percent, "75");
        // OUG 158/2005 art. 19: code 10 has no percentage of its own.
        assert_eq!(
            code_rule("10", "2026-03-01".parse().unwrap())
                .unwrap()
                .percent,
            "R"
        );
        assert!(code_rule("99", "2026-03-01".parse().unwrap()).is_err());
    }

    #[test]
    fn every_line_of_the_data_file_is_read() {
        for fields in lines("rule") {
            assert_eq!(fields.len(), 4, "{fields:?}");
            date(fields[1]).unwrap();
            date(fields[2]).unwrap();
        }
        for fields in lines("code") {
            assert_eq!(fields.len(), 7, "{fields:?}");
            date(fields[1]).unwrap();
        }
    }
}
