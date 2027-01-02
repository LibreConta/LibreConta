//! Declaration 112 as XML from a validated payroll: the payer with its obligations and
//! each insured person. Section A holds one contract without medical leave in normal working
//! conditions, section B the others: several contracts, hard or special conditions, medical
//! leave (with section D). Section C holds the copyright, lease
//! and sports contracts of the statement of other income. Day labourers are in section A.
//!
//! Schema v7 of July 2026 (d112_0726, "structura D112 0726/070926" of ANAF). The validator
//! of ANAF takes it also for earlier months from 2025.

mod leave;
mod other;
mod tax;

use chrono::{Datelike, NaiveDate};

use crate::Result;
use crate::company::{Company, has_valid_control_digit};
use crate::declaration::{Draft, Fields, XmlFile};
use crate::employee::{Conditions, Contract, Employee};
use crate::fiscal::{county, digits};
use crate::ledger::Ledger;
use crate::money::Money;
use crate::payroll::{Pay, PayrollLine, deduction_facts, tax_free_rule};
use crate::payroll_extra::{Part, Ticket, TicketKind, education_over, ticket_sum};
use crate::period::Month;
use crate::salary::{self, Income, share};
use crate::vat::lei;
use crate::xml::Writer;

use leave::Certificate;
use other::Other;
use tax::Extra;

/// The insured types of nomenclature 5 that the program can declare for an employee.
pub const INSURED_TYPES: [(u8, &str); 22] = [
    (1, "Salariat"),
    (4, "Cenzor, comitet de audit, consiliu (contract de mandat)"),
    (
        5,
        "Disponibilizat cu plăți compensatorii din fondul de salarii",
    ),
    (6, "Administrator la SC/CN/SN/RA, membru CA/CS"),
    (8, "Personal român trimis în misiune în străinătate"),
    (9, "Funcție de demnitate publică"),
    (10, "Consilier local sau județean"),
    (11, "Persoană aleasă într-o entitate fără scop patrimonial"),
    (12, "Director cu contract de mandat, manager"),
    (13, "Administrator sau manager plătit din profit"),
    (14, "Salariat cu sume pentru participarea la profit"),
    (15, "Indemnizație lunară de neconcurență"),
    (
        18,
        "Venituri de salariat după încetarea raportului de muncă",
    ),
    (
        19,
        "Raport de muncă suspendat, indemnizație plătită de angajator",
    ),
    (20, "Reprezentant în organisme tripartite"),
    (21, "Activitate dependentă după reîncadrare"),
    (22, "Activitate dependentă, CAS în sistem propriu"),
    (27, "Membru cooperator salariat"),
    (28, "Internship (Legea 176/2018)"),
    (29, "Avantaje sau venituri primite de la terți"),
    (30, "Nerezident care nu datorează contribuții în România"),
    (46, "Salariat, CAS în sistem propriu"),
];
/// The types of nomenclature 5 that owe no CAS, no CAM and no CASS: the line of the
/// payroll must be computed so.
const NO_CAS: [u8; 4] = [15, 22, 30, 46];
const NO_CAM: [u8; 3] = [15, 20, 30];
const NO_CASS: [u8; 1] = [30];
/// The types that can work in hard or special conditions (B2_6 and B2_7).
const IN_CONDITIONS: [u8; 2] = [1, TAX_FREE];
/// Nomenclature 7, in force from September 2024: the letter of the pension law (L360/2023)
/// that names the hard or special conditions. The other hard conditions have no code.
pub const CONDITION_CODES: [(u8, &str); 16] = [
    (11, "Deosebite, art. 27 alin. (3): activitate de transplant"),
    (19, "Deosebite, art. 27 alin. (4)"),
    (1, "Speciale, art. 28 alin. (1) lit. a): unități miniere"),
    (2, "Speciale, lit. b): radiații, zona I"),
    (3, "Speciale, lit. b): radiații, zona II"),
    (5, "Speciale, lit. c): aviație"),
    (6, "Speciale, lit. d): anexele 2 și 3 ale legii"),
    (7, "Speciale, lit. e): artiști"),
    (8, "Speciale, lit. f): armament"),
    (9, "Speciale, lit. g): construcții de nave"),
    (12, "Speciale, lit. h): producția de energie electrică"),
    (14, "Speciale, lit. i): construcții de mașini"),
    (15, "Speciale, lit. j): extracția minereurilor"),
    (17, "Speciale, lit. k): exploatări forestiere"),
    (18, "Speciale, lit. l): circulația feroviară"),
    (0, "Fără indicativ"),
];
const HARD_CODES: [u8; 3] = [0, 11, 19];
/// The types that the program chooses by itself: the day labourer, and the employee at
/// the minimum wage who keeps a part of it free of contributions and tax.
const DAY_LABOURER: u8 = 3;
const TAX_FREE: u8 = 51;
/// The same for one whose CAS goes to a system of their own.
const TAX_FREE_OWN_PENSION: u8 = 52;

/// The types of nomenclature 5 that are insured for unemployment. The law insures every
/// employment contract, also a part-time one, and leaves out pensioners only (Legea 76/2002
/// art. 19 and 34 (1^2)).
fn unemployment_insured(kind: u8) -> bool {
    matches!(
        kind,
        1 | 6 | 9..=14 | 19 | 21 | 22 | 27 | 46 | TAX_FREE | TAX_FREE_OWN_PENSION
    )
}

/// One contract of a person as an employee or day labourer, in whole lei.
struct Job {
    kind: u8,
    main_job: bool,
    /// `N`, or `P` with the hours of a part-time contract.
    time: String,
    /// The hours of a day of the full norm at this place of work.
    full_norm: u32,
    /// `asigExc` and, when excepted, `motivExc`.
    floor_exception: Option<(u8, Option<u8>)>,
    salary: i64,
    income: i64,
    cam_base: Money,
    hours: u32,
    suspended: u32,
    days: i64,
    /// The days worked and those of absence without a suspended contract.
    active_days: i64,
    unemployment_base: i64,
    cass_base: i64,
    cass: i64,
    cas_base: i64,
    cas: i64,
    tax_free: i64,
    /// The base and the contribution of the minimum wage, and what the employer adds.
    cas_floor: (i64, i64, i64),
    cass_floor: (i64, i64, i64),
    /// The minimum wage less its tax-free part, which a part-time contract is held to,
    /// and whether the contract is excepted from it.
    lowest: Money,
    exempt: Option<u8>,
    tax: i64,
    contributions: i64,
    taxable: i64,
    net: i64,
    /// Personal deduction: basic, under 26, per child at school.
    deduction: (i64, i64, i64),
    dependants: u32,
    other_deductions: i64,
    /// The tickets inside the CASS base.
    vouchers: i64,
    /// The rows of 8.3 (tickets and benefits), of 8.5 (not taxed, art. 76 (4^1)) and of 8.4
    /// (not taxed, art. 76 (4)): per diem, presents and aid. What has no row of its own stands
    /// only in the total, under an empty name.
    given: Vec<(&'static str, i64)>,
    free: Vec<(&'static str, i64)>,
    untaxed: Vec<(&'static str, i64)>,
    /// The indemnities of OUG 158 inside the bases. Those of Law 346 are in none.
    sick: i64,
    certificates: Vec<Certificate>,
    extra: Extra,
    /// The working conditions, their code (`B2_1`) and the base of the employer's CAS.
    conditions: Conditions,
    condition_code: u8,
    employer_base: Money,
}

impl Job {
    fn free_total(&self) -> i64 {
        self.free.iter().map(|f| f.1).sum()
    }

    fn untaxed_total(&self) -> i64 {
        self.untaxed.iter().map(|e| e.1).sum()
    }

    /// Row 8 of section E3 and the gross of the summaries E1 and E2: `A_sal2` + `E3_69`.
    fn gross(&self) -> i64 {
        self.income + self.untaxed_total()
    }
}

/// One insured person, with all that the company paid them in the month.
struct Person {
    employee: Employee,
    jobs: Vec<Job>,
    others: Vec<Other>,
    co_insured: Vec<CoInsured>,
}

/// A husband, wife or parent insured through the person, as `coAsigurati` names them.
struct CoInsured {
    /// `S` or `P`.
    kind: String,
    cnp: String,
    name: String,
    first_name: String,
}

/// The co-insured persons typed for an employee: `S;CNP;nume;prenume`, at most three,
/// separated by `|`. They are not the dependants of the tax deduction.
fn co_insured(typed: &str, who: &str, problems: &mut Vec<String>) -> Vec<CoInsured> {
    let mut found = Vec::new();
    for part in typed.split('|').filter(|p| !p.trim().is_empty()) {
        let fields: Vec<&str> = part.split(';').map(str::trim).collect();
        match fields[..] {
            [kind @ ("S" | "P"), cnp, name, first_name]
                if cnp.len() == 13
                    && has_valid_control_digit(cnp)
                    && !name.is_empty()
                    && !first_name.is_empty() =>
            {
                found.push(CoInsured {
                    kind: kind.to_owned(),
                    cnp: cnp.to_owned(),
                    name: name.to_owned(),
                    first_name: first_name.to_owned(),
                });
            }
            _ => problems.push(format!("{who}: coasigurat incomplet sau cu CNP greșit")),
        }
    }
    if found.len() > 3 {
        problems.push(format!("{who}: cel mult trei coasigurați"));
    }
    found
}

/// The base of the minimum wage, its contribution and what the employer adds, for CAS
/// and CASS.
#[derive(Default)]
struct Floors {
    cas: (i64, i64, i64),
    cass: (i64, i64, i64),
}

impl Person {
    /// Section B: several contracts, medical leave, or work that is not in normal conditions.
    fn in_section_b(&self) -> bool {
        self.jobs.len() > 1
            || self
                .jobs
                .iter()
                .any(|j| !j.certificates.is_empty() || j.conditions != Conditions::Normal)
    }

    /// The jobs in these working conditions.
    fn jobs_in(&self, conditions: Conditions) -> impl Iterator<Item = &Job> {
        self.jobs.iter().filter(move |j| j.conditions == conditions)
    }

    fn sum(&self, pick: fn(&Job) -> i64) -> i64 {
        self.jobs.iter().map(pick).sum()
    }

    /// `asigExc` with `motivExc`, and the amounts that go with it.
    fn floor_exception(&self, month_days: i64) -> (Option<(u8, Option<u8>)>, Floors) {
        if !self.in_section_b() {
            let job = self.jobs.first();
            return (
                job.and_then(|j| j.floor_exception),
                job.map_or_else(Floors::default, |j| Floors {
                    cas: j.cas_floor,
                    cass: j.cass_floor,
                }),
            );
        }
        if let [job] = self.jobs.as_slice() {
            let floors = Floors {
                cas: job.cas_floor,
                cass: job.cass_floor,
            };
            let exception = match job.exempt {
                Some(motive) => Some((1, Some(motive))),
                None => (floors.cas.0 > 0 || floors.cass.0 > 0).then_some((2, None)),
            };
            return (exception, floors);
        }
        // A full norm of 8 hours needs no exception; a shorter one by law says so.
        if let Some(job) = self.jobs.iter().find(|j| j.time == "N") {
            return (job.floor_exception, Floors::default());
        }
        let lowest = self.jobs.iter().map(|j| j.lowest).max().unwrap_or_default();
        let base = Money::from_bani(self.salary_cas_base() * 100);
        // Art. 146 alin. (5^7) lit. e): the contracts together reach the minimum wage.
        if base >= lowest {
            return (Some((1, Some(5))), Floors::default());
        }
        if let Some(motive) = self.jobs.iter().find_map(|j| j.exempt) {
            return (Some((1, Some(motive))), Floors::default());
        }
        let days = self.jobs.iter().map(|j| j.active_days).max().unwrap_or(0);
        let floor = share(lowest, days, month_days).unwrap_or_default();
        if base.is_zero() || base >= floor {
            return (None, Floors::default());
        }
        let amounts = |percent: i64, paid: i64| {
            let whole = share(floor, percent, 100).and_then(lei).unwrap_or(0);
            (lei(floor).unwrap_or(0), whole, (whole - paid).max(0))
        };
        (
            Some((2, None)),
            Floors {
                cas: amounts(25, self.sum(|j| j.cas)),
                cass: amounts(10, self.sum(|j| j.cass)),
            },
        )
    }

    /// The CAS base without the indemnities of medical leave.
    fn salary_cas_base(&self) -> i64 {
        (self.sum(|j| j.cas_base) - self.sum(|j| j.sick)).max(0)
    }

    /// The same for the work in these conditions.
    fn cas_base_in(&self, conditions: Conditions) -> i64 {
        self.jobs_in(conditions)
            .map(|j| j.cas_base - j.sick)
            .sum::<i64>()
            .max(0)
    }
}

fn date(day: NaiveDate) -> String {
    day.format("%d.%m.%Y").to_string()
}

fn text(limit: usize, text: &str) -> String {
    text.chars().take(limit).collect()
}

impl Ledger {
    /// What one line of the payroll declares. What cannot be declared is added to
    /// `problems`.
    #[allow(clippy::too_many_arguments)]
    fn job(
        &self,
        employee: &Employee,
        line: &PayrollLine,
        tickets: &[Ticket],
        month: Month,
        minimum: Money,
        fields: &Fields,
        certificates: Vec<Certificate>,
        payroll: i64,
        parts: &[Part],
        problems: &mut Vec<String>,
    ) -> Result<Job> {
        let who = format!("{} {}", employee.name, employee.first_name);
        let f = &line.figures;
        let input = &line.input;
        let settings = self.payroll_settings()?;
        let chosen = match fields.get(&format!("type:{}", employee.id)) {
            Some(typed) => typed.parse().unwrap_or(0),
            None => match employee.contract {
                Contract::Permanent => 1,
                Contract::Collaborator => 4,
                Contract::Administrator => 6,
                Contract::Assimilated => 12,
                _ => 0,
            },
        };
        if !INSURED_TYPES.iter().any(|t| t.0 == chosen) {
            problems.push(format!("{who}: alegeți tipul de asigurat pentru D112"));
        }
        for (kinds, owed, what) in [
            (&NO_CAS[..], employee.cas_due, "CAS"),
            (&NO_CAM[..], !employee.no_cam, "CAM"),
            (&NO_CASS[..], !employee.no_health, "CASS"),
        ] {
            if kinds.contains(&chosen) && owed {
                problems.push(format!(
                    "{who}: tipul de asigurat {chosen} nu datorează {what}. Scoateți {what} în \
                     Salariați, apoi devalidați și actualizați statul"
                ));
            }
        }
        let kind = match chosen {
            1 if !f.tax_free.is_zero() => TAX_FREE,
            46 if !f.tax_free.is_zero() => TAX_FREE_OWN_PENSION,
            chosen => chosen,
        };
        if !(1..=8).contains(&employee.daily_hours) {
            problems.push(format!("{who}: completați norma de ore pe zi"));
        }
        let condition_code = fields
            .get(&format!("conditions:{}", employee.id))
            .and_then(|typed| typed.parse().ok())
            .unwrap_or(0);
        let fits = match f.conditions {
            Conditions::Normal => true,
            Conditions::Hard => HARD_CODES.contains(&condition_code),
            Conditions::Special => {
                !HARD_CODES.contains(&condition_code)
                    && CONDITION_CODES.iter().any(|c| c.0 == condition_code)
            }
        };
        if !fits {
            problems.push(format!(
                "{who}: alegeți indicativul condițiilor de muncă (Date pentru fișierul XML)"
            ));
        }
        if f.conditions != Conditions::Normal && !IN_CONDITIONS.contains(&kind) {
            problems.push(format!(
                "{who}: condițiile deosebite sau speciale se declară numai pentru salariați (tip \
                 asigurat 1)"
            ));
        }

        // The bases, computed like the payroll; they must give the stored amounts.
        let sick = f.sick_employer + f.sick_fund;
        let accident: Money = certificates
            .iter()
            .filter(|c| c.accident())
            .map(Certificate::total)
            .sum();
        let of_window = |wanted: fn(TicketKind) -> bool| match f.from_window {
            true => ticket_sum(tickets, wanted),
            false => Money::ZERO,
        };
        let gifts = of_window(|k| k == TicketKind::Gift);
        let tax_only = of_window(|k| matches!(k, TicketKind::Nursery | TicketKind::Cultural));
        let awards = self.awards_of(month)?;
        let (cas_base, cass_base) = Pay {
            rules: &settings.items,
            items: input.items,
            awards: &awards,
            gross: f.gross,
            tax_free: f.tax_free,
            vouchers: input.vouchers,
            gifts,
            tax_only,
            sick_fund: f.sick_fund,
            sick_no_cass: certificates
                .iter()
                .filter(|c| !c.owes_cass())
                .map(Certificate::total)
                .sum(),
            accident,
        }
        .bases(employee);
        if share(cas_base, 25, 100)? != f.cas || share(cass_base, 10, 100)? != f.cass {
            problems.push(format!(
                "{who}: regulile sporurilor s-au schimbat după stat. Devalidați și actualizați"
            ));
        }

        let (dependants, _, under_26) = deduction_facts(employee, month);
        let basic = salary::deduction(&Income {
            gross: f.gross + input.vouchers + f.sick_fund,
            minimum,
            main_job: employee.main_job,
            dependants,
            ..Income::default()
        })?
        .min(f.deduction);
        let extra = f.deduction - basic;
        // Under 26 comes first, then 100 lei for each child at school.
        let young = if under_26 && employee.main_job {
            share(minimum, 15, 100)?.min(extra)
        } else {
            Money::ZERO
        };
        let days = self.working_days(month)?;
        let month_days = i64::try_from(days.len()).unwrap_or(1).max(1);
        let daily = i64::from(employee.daily_hours.max(1));
        let indemnified: u32 = certificates.iter().map(Certificate::paid_days).sum();
        let worked_days = salary::declared_days(
            f.hours + f.leave_hours,
            employee.daily_hours,
            month_days,
            indemnified,
        );
        if certificates.iter().any(Certificate::lacks_expert_note) {
            problems.push(format!(
                "{who}: completați avizul medicului expert la certificatul cu codul 10"
            ));
        }
        let norm_hours = daily * month_days;
        let suspended = (norm_hours - i64::from(f.hours + f.leave_hours))
            .clamp(0, (norm_hours - i64::from(f.hours)).max(0));
        // Art. 146 alin. (5^6) and 168 alin. (6^1): a part-time contract owes the
        // contributions of the minimum wage, less the tax-free amount, for its days.
        let setup = self.employee_setup(employee.id)?;
        let part_time = !setup.full_time(employee);
        let full_norm = match setup.full_norm {
            norm if norm != 0 && employee.daily_hours <= norm => norm,
            _ => 8,
        };
        let lowest = minimum - tax_free_rule(month)?.0;
        // Art. 146 alin. (5^7) lit. c): a law lets some people work a shorter full norm.
        let short_norm = !part_time && full_norm < 8;
        let below = (part_time || short_norm) && cass_base.max(cas_base) < lowest;
        // Art. 146 (5^7) d) exempts old-age pensioners only, which the second flag says.
        let exempt = below && (short_norm || employee.base_is_salary);
        let motive = match fields.get(&format!("motive:{}", employee.id)) {
            Some(typed) => typed.parse::<u8>().unwrap_or(0),
            None if employee.pensioner && employee.base_is_salary => 4,
            None if short_norm => 3,
            None => 0,
        };
        if exempt && !(1..=5).contains(&motive) {
            problems.push(format!(
                "{who}: alegeți motivul exceptării de la baza minimă (art. 146 alin. (5^7))"
            ));
        }
        let extra_tax = self.tax_extra(payroll, employee, line, parts, problems)?;
        // The payroll computed the top-up; the declaration only writes it down.
        let floor = |base: Money, added: Money, percent: i64| -> Result<(i64, i64, i64)> {
            if base.is_zero() {
                return Ok((0, 0, 0));
            }
            Ok((lei(base)?, lei(share(base, percent, 100)?)?, lei(added)?))
        };
        let (cas_base_due, cass_base_due) = extra_tax.floors;
        let cas_floor = floor(cas_base_due, f.cas_difference, salary::CAS_PERCENT)?;
        let cass_floor = floor(cass_base_due, f.cass_difference, salary::CASS_PERCENT)?;
        let topped_up = !cas_base_due.is_zero() || !cass_base_due.is_zero();

        // Art. 76 (4) h): the free part of the per diem is declared with the month in which
        // it was paid, apart from the payroll.
        let per_diem: Money = self.conn.query_row(
            "SELECT coalesce(sum(exempt), 0) FROM per_diem
             WHERE employee = ?1 AND substr(paid_on, 1, 7) = ?2",
            rusqlite::params![employee.id, month.to_string()],
            |r| r.get(0),
        )?;
        let detached = fields
            .get(&format!("detached:{}", employee.id))
            .is_some_and(|v| v == "1");
        let unemployment = !employee.pensioner && unemployment_insured(kind);
        let cam_due = !employee.no_cam && kind != 4;
        let meals = if f.from_window {
            ticket_sum(tickets, |k| k == TicketKind::Meal)
        } else {
            input.vouchers
        };
        let in_kind = of_window(|k| k == TicketKind::Other) + f.benefit;
        let mut given = Vec::new();
        for (row, amount) in [
            ("E3_10", meals),
            ("E3_72", of_window(|k| k == TicketKind::Nursery)),
            ("E3_73", gifts),
            ("E3_74", of_window(|k| k == TicketKind::Cultural)),
            ("E3_75", of_window(|k| k == TicketKind::Holiday)),
            ("E3_44", in_kind),
        ] {
            if !amount.is_zero() {
                given.push((row, lei(amount)?));
            }
        }
        // The mobility clause is not on the payroll, but it is income of the person. Then
        // what the payroll did not tax of the supplements, in the order of the window.
        let over = education_over(tickets, month)?;
        let presents = ticket_sum(tickets, |k| k == TicketKind::Present);
        let taxed_whole = over + (presents - extra_tax.presents_free);
        let mut left = (ticket_sum(tickets, |k| k == TicketKind::Benefit || k.within_limit())
            - over
            - (f.benefit - extra_tax.taxed_mobility - taxed_whole))
            .max(Money::ZERO);
        let mut free = Vec::new();
        for (row, kind) in [
            ("E3_91", TicketKind::Mobility),
            ("E3_79", TicketKind::Sport),
            ("E3_68", TicketKind::Tourism),
            ("E3_77", TicketKind::Food),
            ("E3_78", TicketKind::Lodging),
            ("", TicketKind::Others),
            ("E3_94", TicketKind::Education),
        ] {
            let mut amount = ticket_sum(tickets, |k| k == kind);
            if kind == TicketKind::Education {
                amount -= over;
            }
            amount = amount.min(left);
            left -= amount;
            if kind == TicketKind::Mobility {
                amount += extra_tax.mobility;
            }
            if !amount.is_zero() {
                free.push((row, lei(amount)?));
            }
        }
        let mut untaxed = Vec::new();
        for (row, amount) in [
            (if detached { "E3_63" } else { "E3_62" }, per_diem),
            ("E3_86", extra_tax.presents_free),
            ("E3_87", ticket_sum(tickets, |k| k == TicketKind::Aid)),
            ("", ticket_sum(tickets, |k| k == TicketKind::Transport)),
        ] {
            if !amount.is_zero() {
                untaxed.push((row, lei(amount)?));
            }
        }
        let income = lei(f.gross + input.vouchers)? + free.iter().map(|f| f.1).sum::<i64>();
        Ok(Job {
            full_norm,
            kind,
            main_job: employee.main_job,
            time: if part_time {
                format!("P{}", employee.daily_hours)
            } else {
                "N".to_owned()
            },
            floor_exception: if exempt {
                Some((1, Some(motive)))
            } else {
                (below || topped_up).then_some((2, None))
            },
            salary: lei(f.salary)?,
            income,
            cam_base: if cam_due { f.cam_base } else { Money::ZERO },
            hours: f.hours,
            suspended: u32::try_from(suspended).unwrap_or(0),
            days: worked_days,
            active_days: salary::declared_days(
                f.hours + f.leave_hours + input.absence_hours,
                employee.daily_hours,
                month_days,
                indemnified,
            ),
            // Legea 76/2002 art. 39 (2^1) with HG 174/2002 art. 19^1 (1): the income that CAM is
            // computed on. The order of form 112 leaves the tax-free part of the minimum wage
            // out. The sick pay of the employer stays out too: ANAF refuses a base in a month
            // without hours worked.
            unemployment_base: match (unemployment, cam_due) {
                (false, _) => 0,
                (true, true) if settings.cam_on_sick => lei(f.cam_base - f.sick_employer)?,
                (true, true) => lei(f.cam_base)?,
                (true, false) => lei(f.gross - f.sick_employer - f.tax_free)?,
            },
            cass_base: lei(cass_base)?,
            cass: lei(f.cass)?,
            cas_base: lei(cas_base)?,
            cas: lei(f.cas)?,
            tax_free: lei(f.tax_free)?,
            cas_floor,
            cass_floor,
            lowest,
            exempt: exempt.then_some(motive),
            sick: lei(sick - accident)?,
            tax: lei(f.tax)?,
            contributions: lei(f.cas + f.cass)?,
            taxable: lei(f.base)?,
            net: lei(f.net)?,
            deduction: (lei(basic)?, lei(young)?, lei(extra - young)?),
            dependants,
            other_deductions: lei(f.retained_base)?,
            vouchers: lei(input.vouchers - tax_only)?,
            given,
            free,
            untaxed,
            certificates: if sick.is_zero() {
                Vec::new()
            } else {
                certificates
            },
            extra: extra_tax,
            conditions: f.conditions,
            condition_code: if f.conditions == Conditions::Normal {
                0
            } else {
                condition_code
            },
            employer_base: f.employer_base,
        })
    }

    /// Every insured person of the month: the lines of the payroll and of the statement
    /// of other income, by personal code.
    fn insured_persons(
        &self,
        payroll: i64,
        month: Month,
        minimum: Money,
        fields: &Fields,
        problems: &mut Vec<String>,
    ) -> Result<Vec<Person>> {
        let mut people: Vec<Person> = Vec::new();
        let at = |people: &mut Vec<Person>, employee: Employee| {
            let found = people.iter().position(|p| {
                !employee.cnp.is_empty() && digits(&p.employee.cnp) == digits(&employee.cnp)
            });
            found.unwrap_or_else(|| {
                people.push(Person {
                    employee,
                    jobs: Vec::new(),
                    others: Vec::new(),
                    co_insured: Vec::new(),
                });
                people.len() - 1
            })
        };
        let mut certificates = self.certificates(payroll, month)?;
        let parts = self.payroll_parts(payroll)?;
        for line in self.payroll_lines(payroll)? {
            let employee = self.employee(line.employee)?;
            let mine = certificates.remove(&employee.id).unwrap_or_default();
            let tickets = self.tickets(payroll, employee.id)?;
            let job = self.job(
                &employee, &line, &tickets, month, minimum, fields, mine, payroll, &parts, problems,
            )?;
            let at = at(&mut people, employee);
            people[at].jobs.push(job);
        }
        self.other_income(month, &mut people, problems, at)?;
        for person in &mut people {
            tax::check(person, problems);
            leave::check(person, problems);
            let e = &person.employee;
            let who = format!("{} {}", e.name, e.first_name);
            if let Some(typed) = fields.get(&format!("coinsured:{}", e.id)) {
                person.co_insured = co_insured(typed, &who, problems);
            }
            if e.cnp.len() != 13 || !has_valid_control_digit(&e.cnp) {
                problems.push(format!("{who}: CNP lipsă sau greșit"));
            }
            if e.first_name.trim().is_empty() {
                problems.push(format!("{who}: completați prenumele"));
            }
        }
        Ok(people)
    }

    pub fn declaration_112_xml(&self, company: &Company, payroll: i64) -> Result<XmlFile> {
        let (draft, _) = self.declaration_112_draft(company, payroll)?;
        draft.finished()
    }

    /// The declaration as it stands, with what keeps it from being filed; and of that, what
    /// means that there is no declaration at all.
    pub(crate) fn declaration_112_draft(
        &self,
        company: &Company,
        payroll: i64,
    ) -> Result<(Draft, Vec<String>)> {
        let payroll = self.payroll(payroll)?;
        let month = payroll.month;
        let mut none = Vec::new();
        if !payroll.validated {
            none.push("Validați întâi statul de salarii".to_owned());
        }
        if !(Month::new(2025, 1)?..=Month::new(2026, 12)?).contains(&month) {
            none.push(
                "D112 se generează pentru lunile ianuarie 2025 – decembrie 2026: schema altor \
                 luni nu este construită"
                    .to_owned(),
            );
        }
        let mut problems = none.clone();
        let payer = self.payer(company, &mut problems)?;
        let caen = company.caen.trim();
        if caen.len() != 4 || !caen.bytes().all(|b| b.is_ascii_digit()) {
            problems.push("Completați codul CAEN (4 cifre) al societății".to_owned());
        }
        let house = county(&company.county);
        if house.is_none() {
            problems.push("Completați județul societății".to_owned());
        }
        let fields = self.declaration_fields("112", "")?;
        let people = self.insured_persons(
            payroll.id,
            month,
            payroll.minimum_wage,
            &fields,
            &mut problems,
        )?;
        if people.is_empty() {
            none.push("Statul nu are salariați".to_owned());
            problems.extend(none.last().cloned());
        }
        let month_days = i64::try_from(self.working_days(month)?.len())
            .unwrap_or(1)
            .max(1);
        let floors: Vec<_> = people
            .iter()
            .map(|p| p.floor_exception(month_days))
            .collect();
        // Several contracts are held to the minimum together, so the sum can differ from
        // what the payroll added contract by contract.
        for (person, (_, declared)) in people.iter().zip(&floors) {
            let booked = (
                person.sum(|j| j.cas_floor.2),
                person.sum(|j| j.cass_floor.2),
            );
            if booked != (declared.cas.2, declared.cass.2) {
                problems.push(format!(
                    "{} {}: cu mai multe contracte, diferența CAS/CASS din stat ({} și {}) nu \
                     este cea datorată ({} și {}). Bifați „Baza contribuții egală cu salariul” \
                     la contractele fără diferență datorată și actualizați statul",
                    person.employee.name,
                    person.employee.first_name,
                    booked.0,
                    booked.1,
                    declared.cas.2,
                    declared.cass.2
                ));
            }
        }
        let house = house.map_or("", |c| c.code);

        // Art. 220^3: CAM is rounded once, on the sum of the bases.
        let cam_base: Money = people
            .iter()
            .flat_map(|p| &p.jobs)
            .map(|j| j.cam_base)
            .sum();
        let cam = lei(salary::cam(cam_base)?)?;
        let base_in = |conditions: Conditions| -> Money {
            let mine = people.iter().flat_map(|p| p.jobs_in(conditions));
            mine.map(|j| j.employer_base).sum()
        };
        let (cas_hard, cas_special) =
            salary::employer_cas(base_in(Conditions::Hard), base_in(Conditions::Special))?;
        let (cas_hard, cas_special) = (lei(cas_hard)?, lei(cas_special)?);
        let jobs = |pick: fn(&Job) -> i64| -> i64 { people.iter().map(|p| p.sum(pick)).sum() };
        // Obligation 602 is due whole; what is redirected or exempt is taken off it.
        let redirected = jobs(|j| j.extra.redirected());
        let exempted = jobs(|j| j.extra.exempt_tax);
        let tax_due = jobs(|j| j.tax) + exempted;
        let mut obligations: Vec<(&str, i64)> = vec![
            ("602", tax_due),
            ("412", jobs(|j| j.cas)),
            ("432", jobs(|j| j.cass)),
            ("480", cam),
            ("481", cas_hard),
            ("482", cas_special),
            ("458", floors.iter().map(|f| f.1.cas.2).sum()),
            ("459", floors.iter().map(|f| f.1.cass.2).sum()),
        ];
        for other in people.iter().flat_map(|p| &p.others) {
            for (code, amount) in other.obligations() {
                match obligations.iter_mut().find(|o| o.0 == code) {
                    Some(found) => found.1 += amount,
                    None => obligations.push((code, amount)),
                }
            }
        }
        let total: i64 = obligations.iter().map(|o| o.1).sum::<i64>() - redirected - exempted;

        let rectifying = fields.get("rectifying").is_some_and(|v| v == "1");
        let mut w = Writer::new();
        w.open(
            "declaratieUnica",
            &[
                (
                    "xmlns",
                    "mfp:anaf:dgti:declaratie_unica:declaratie:v7".to_owned(),
                ),
                ("luna_r", month.first_day().month().to_string()),
                ("an_r", month.year().to_string()),
                ("d_rec", u8::from(rectifying).to_string()),
                ("nume_declar", text(75, &payer.declarant.last_name)),
                ("prenume_declar", text(75, &payer.declarant.first_name)),
                ("functie_declar", text(50, &payer.declarant.function)),
            ],
        );
        let mut employer = vec![
            ("cif", payer.cui.clone()),
            ("caen", caen.to_owned()),
            ("den", payer.name.clone()),
            ("adrSoc", payer.address.clone()),
            ("casaAng", house.to_owned()),
            ("datCAM", u8::from(cam != 0).to_string()),
            ("totalPlata_A", total.to_string()),
        ];
        let register = company.trade_register.trim();
        if !register.is_empty() {
            employer.push(("rgCom", text(14, register)));
        }
        w.open("angajator", &employer);
        for (code, amount) in obligations {
            if amount == 0 {
                continue;
            }
            let budget = if code == "480" {
                "20470300XX"
            } else {
                "5503XXXXXX"
            };
            let (deducted, exempt) = if code == "602" {
                (redirected, exempted)
            } else {
                (0, 0)
            };
            let [due, deducted, exempt, paid] =
                [amount, deducted, exempt, amount - deducted - exempt].map(|v| v.to_string());
            w.empty(
                "angajatorA",
                &[
                    ("A_codOblig", code),
                    ("A_codBugetar", budget),
                    ("A_datorat", &due),
                    ("A_deductibil", &deducted),
                    ("A_scutit", &exempt),
                    ("A_plata", &paid),
                ],
            );
        }
        employer_summary(&mut w, &people);
        leave::employer_totals(&mut w, &people, month, cas_hard + cas_special);
        if cam != 0 {
            w.empty(
                "angajatorC4",
                &[
                    ("C4_baza", lei(cam_base)?.to_string()),
                    ("C4_ct", cam.to_string()),
                ],
            );
        }
        other::employer_counts(&mut w, &people);
        tax::section_f(&mut w, &payer.cui, &people, [tax_due, redirected, exempted]);
        w.close();

        let working_days = self.working_days(month)?.len();
        for (index, person) in people.iter().enumerate() {
            let employee = &person.employee;
            let own = county(&employee.health_house).map_or(house, |c| c.code);
            // Day labourers are not insured for health, nor for medical leave.
            let labourer =
                !person.jobs.is_empty() && person.jobs.iter().all(|j| j.kind == DAY_LABOURER);
            let salaried = person.jobs.iter().any(|j| j.kind != DAY_LABOURER);
            let unemployment =
                !employee.pensioner && person.jobs.iter().any(|j| unemployment_insured(j.kind));
            let mut attributes = vec![
                ("cnpAsig", digits(&employee.cnp)),
                ("idAsig", (index + 1).to_string()),
                ("numeAsig", text(75, &employee.name)),
                ("prenAsig", text(75, &employee.first_name)),
                ("dataAng", date(employee.hired.unwrap_or(month.first_day()))),
                ("casaSn", if labourer { "_N" } else { own }.to_owned()),
                ("asigCI", if salaried { "1" } else { "2" }.to_owned()),
                ("asigSO", if unemployment { "1" } else { "2" }.to_owned()),
                (
                    "Timp_E3",
                    (person.sum(|j| j.tax) + person.others.iter().map(Other::tax).sum::<i64>())
                        .to_string(),
                ),
            ];
            if let Some(last) = employee.last_day.filter(|d| *d <= month.last_day()) {
                attributes.push(("dataSf", date(last)));
            }
            attributes.extend(tax::totals(person));
            if let Some((exception, motive)) = floors[index].0 {
                attributes.push(("asigExc", exception.to_string()));
                if let Some(motive) = motive {
                    attributes.push(("motivExc", motive.to_string()));
                }
            }
            w.open("asigurat", &attributes);
            for c in &person.co_insured {
                w.empty(
                    "coAsigurati",
                    &[
                        ("tip", c.kind.clone()),
                        ("cnp", c.cnp.clone()),
                        ("nume", text(75, &c.name)),
                        ("prenume", text(75, &c.first_name)),
                    ],
                );
            }
            if person.in_section_b() {
                leave::section_b(&mut w, person, &floors[index].1, working_days);
            } else if let Some(job) = person.jobs.first() {
                section_a(&mut w, job, employee.pensioner);
            }
            other::section_c(&mut w, person);
            leave::section_d(&mut w, person, month);
            income_tax(&mut w, person);
            tax::section_e4(&mut w, person);
            w.close();
        }
        let file = XmlFile {
            name: format!("D112_{}_{month}.xml", payer.cui),
            xml: w.finish(),
        };
        Ok((Draft { file, problems }, none))
    }
}

/// `angajatorB`: the numbers of insured persons and the fund of gross salaries.
fn employer_summary(w: &mut Writer, people: &[Person]) {
    let count = |holds: fn(&Person) -> bool| people.iter().filter(|p| holds(p)).count().to_string();
    // The CASS bases, without the vouchers of section A.
    let gross: i64 = people
        .iter()
        .map(|p| {
            let base: i64 = p
                .jobs
                .iter()
                .filter(|j| !matches!(j.kind, 4 | DAY_LABOURER))
                .map(|j| {
                    let vouchers = if p.in_section_b() { 0 } else { j.vouchers };
                    j.cass_base - vouchers
                })
                .sum();
            base
        })
        .sum();
    w.empty(
        "angajatorB",
        &[
            (
                "B_cnp",
                count(|p| {
                    !p.employee.pensioner && p.jobs.iter().any(|j| unemployment_insured(j.kind))
                }),
            ),
            (
                "B_sanatate",
                count(|p| {
                    p.jobs
                        .iter()
                        .any(|j| !matches!(j.kind, DAY_LABOURER..=5 | 13 | 15 | 18 | 20 | 30))
                }),
            ),
            ("B_pensie", count(|p| p.sum(|j| j.cas) > 0)),
            (
                "B_sal",
                count(|p| {
                    p.jobs.iter().any(|j| {
                        matches!(
                            j.kind,
                            1 | 8 | 10 | 27 | 28 | 46 | TAX_FREE | TAX_FREE_OWN_PENSION
                        )
                    })
                }),
            ),
            ("B_brutSalarii", gross.to_string()),
        ],
    );
}

fn section_a(w: &mut Writer, job: &Job, pensioner: bool) {
    let mut a = vec![
        ("A_1", i64::from(job.kind)),
        ("A_sal1", job.salary),
        ("A_sal2", job.income),
        ("A_2", i64::from(pensioner)),
        ("A_4", i64::from(job.full_norm)),
        ("A_5", lei(job.cam_base).unwrap_or(0)),
        ("A_6", i64::from(job.hours)),
        ("A_7", i64::from(job.suspended)),
        ("A_8", job.days),
        ("A_9", job.unemployment_base),
        ("A_11", job.cass_base),
        ("A_12", job.cass),
        ("A_13", job.cas_base),
        ("A_14", job.cas),
        ("A_13P", job.cas_floor.0),
        ("A_14P", job.cas_floor.1),
        ("A_11P", job.cass_floor.0),
        ("A_12P", job.cass_floor.1),
        ("A_14D", job.cas_floor.2),
        ("A_12D", job.cass_floor.2),
        ("A_13S", job.tax_free),
        (
            "A_13C",
            if job.tax_free > 0 {
                job.cas_base + job.tax_free
            } else {
                0
            },
        ),
    ]
    .into_iter()
    .map(|(k, v)| (k, v.to_string()))
    .collect::<Vec<_>>();
    a.push(("A_3", job.time.clone()));
    w.empty("asiguratA", &a);
}

/// The yearly summaries of the income (E1 at the main job, E2 besides it) and the detail of
/// each contract (E3).
fn income_tax(w: &mut Writer, person: &Person) {
    let main: Vec<&Job> = person.jobs.iter().filter(|j| j.main_job).collect();
    let side: Vec<&Job> = person.jobs.iter().filter(|j| !j.main_job).collect();
    let of = |jobs: &[&Job], pick: fn(&Job) -> i64| -> i64 { jobs.iter().map(|j| pick(j)).sum() };
    if !main.is_empty() {
        let dependants = main.iter().map(|j| j.dependants).max().unwrap_or(0);
        let basic = of(&main, |j| j.deduction.0);
        let young = of(&main, |j| j.deduction.1);
        let pupils = of(&main, |j| j.deduction.2);
        w.empty(
            "asiguratE1",
            &[
                ("E1_1", of(&main, Job::gross)),
                ("E1_2", of(&main, |j| j.contributions)),
                ("E1_3", i64::from(dependants)),
                ("E1_4", basic + young + pupils),
                ("E1_41", basic),
                ("E1_42", young + pupils),
                ("E1_421", young),
                ("E1_422", pupils),
                ("E1_5", of(&main, |j| j.other_deductions)),
                ("E1_6", of(&main, |j| j.taxable)),
                ("E1_7", of(&main, |j| j.tax)),
            ]
            .map(|(k, v)| (k, v.to_string())),
        );
    }
    if !side.is_empty() {
        w.empty(
            "asiguratE2",
            &[
                ("E2_1", of(&side, Job::gross)),
                ("E2_2", of(&side, |j| j.contributions)),
                ("E2_3", of(&side, |j| j.taxable)),
                ("E2_4", of(&side, |j| j.tax)),
            ]
            .map(|(k, v)| (k, v.to_string())),
        );
    }
    let section = if person.in_section_b() { "B" } else { "A" };
    for job in &person.jobs {
        let (basic, young, pupils) = job.deduction;
        let kept = if job.main_job { job.dependants } else { 0 };
        let mut e3 = vec![
            ("E3_1", section.to_owned()),
            ("E3_2", job.kind.to_string()),
            ("E3_3", if job.main_job { "1" } else { "2" }.to_owned()),
            ("E3_4", "P".to_owned()),
            ("E3_8", job.gross().to_string()),
            ("E3_9", job.contributions.to_string()),
            ("E3_11", kept.to_string()),
            ("E3_12", (basic + young + pupils).to_string()),
            ("E3_121", basic.to_string()),
            ("E3_122", (young + pupils).to_string()),
            ("E3_1221", young.to_string()),
            ("E3_1222", pupils.to_string()),
            ("E3_13", job.other_deductions.to_string()),
            ("E3_14", job.taxable.to_string()),
            ("E3_15", job.tax.to_string()),
            ("E3_16", job.net.to_string()),
            ("E3_19", "0".to_owned()),
        ];
        let named = |rows: &[(&'static str, i64)]| -> Vec<(&'static str, String)> {
            let rows = rows.iter().filter(|r| !r.0.is_empty());
            rows.map(|(row, v)| (*row, v.to_string())).collect()
        };
        if !job.untaxed.is_empty() {
            e3.push(("E3_69", job.untaxed_total().to_string()));
            e3.extend(named(&job.untaxed));
        }
        if !job.given.is_empty() {
            let total: i64 = job.given.iter().map(|g| g.1).sum();
            e3.push(("E3_60", total.to_string()));
            e3.extend(job.given.iter().map(|(row, v)| (*row, v.to_string())));
        }
        if !job.free.is_empty() {
            e3.push(("E3_90", job.free_total().to_string()));
            e3.extend(named(&job.free));
        }
        tax::detail(job, &mut e3);
        w.empty("asiguratE3", &e3);
    }
    other::detail(w, person);
}
