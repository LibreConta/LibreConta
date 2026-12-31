//! Medical leave and several contracts: sections B and D of an insured person, and the
//! totals of the indemnities of the employer (C2).

use std::collections::HashMap;

use chrono::NaiveDate;

use super::{Floors, Job, Person, date, text};
use crate::Result;
use crate::employee::Conditions;
use crate::ledger::Ledger;
use crate::money::Money;
use crate::period::Month;
use crate::sick::{SickLeave, SickLine};
use crate::xml::Writer;

/// A medical certificate as the payroll of the month paid it.
pub(super) struct Certificate {
    pay: SickLine,
    leave: SickLeave,
    /// Series, number and first day of the certificate that started the incapacity.
    initial: Option<(String, String, Option<NaiveDate>)>,
    /// The days of the certificate inside the month.
    from: NaiveDate,
    to: NaiveDate,
}

impl Certificate {
    /// CASS is due only on the indemnities of these codes (art. 155 alin. (1) lit. i)).
    pub(super) fn owes_cass(&self) -> bool {
        matches!(self.pay.code.as_str(), "01" | "07" | "10")
    }

    fn employer(&self) -> Money {
        self.pay.employer + self.pay.difference_employer
    }

    fn fund(&self) -> Money {
        self.pay.fund + self.pay.difference_fund
    }

    /// Paid from the fund of work accidents, so not an indemnity of OUG 158.
    pub(super) fn accident(&self) -> bool {
        self.leave.payer == crate::sick::FAAMBP
    }

    pub(super) fn total(&self) -> Money {
        self.employer() + self.fund()
    }

    /// Code 10 is given on the opinion of the expert doctor, whose number is declared.
    pub(super) fn lacks_expert_note(&self) -> bool {
        self.pay.code == "10" && self.leave.expert_note.trim().is_empty()
    }

    /// The working days with an indemnity.
    pub(super) fn paid_days(&self) -> u32 {
        self.pay.days_employer + self.pay.days_fund
    }

    /// The working days paid by the employer and by the health fund.
    fn days(&self) -> (u32, u32) {
        (self.pay.days_employer, self.pay.days_fund)
    }

    /// The first day of the incapacity is not paid from February 2026.
    fn cut(&self) -> u32 {
        self.pay
            .days
            .saturating_sub(self.pay.days_employer + self.pay.days_fund)
    }
}

fn whole(amount: Money) -> i64 {
    (amount.bani() + amount.bani().signum() * 50) / 100
}

impl Ledger {
    /// The certificates of a payroll, by employee.
    pub(super) fn certificates(
        &self,
        payroll: i64,
        month: Month,
    ) -> Result<HashMap<i64, Vec<Certificate>>> {
        let all = self.sick_leaves()?;
        let by_id: HashMap<i64, &SickLeave> = all.iter().map(|l| (l.id, l)).collect();
        let first_of = |leave: &SickLeave| {
            let mut root = leave.initial.and_then(|id| by_id.get(&id));
            // A certificate cannot continue itself, so the walk ends.
            for _ in 0..by_id.len() {
                match root.and_then(|r| r.initial).and_then(|id| by_id.get(&id)) {
                    Some(earlier) => root = Some(earlier),
                    None => break,
                }
            }
            let root = root.copied().unwrap_or(leave);
            // The first certificate of these books may continue one of another employer.
            if !root.initial_number.is_empty() {
                Some((
                    root.initial_series.clone(),
                    root.initial_number.clone(),
                    root.initial_from,
                ))
            } else if root.id != leave.id {
                Some((root.series.clone(), root.number.clone(), root.from))
            } else {
                None
            }
        };
        let mut found: HashMap<i64, Vec<Certificate>> = HashMap::new();
        for pay in self.payroll_sick(payroll)? {
            let key = (
                pay.employee,
                pay.series.clone(),
                pay.number.clone(),
                pay.from,
            );
            let Some(leave) = all.iter().find(|l| {
                (l.employee, &l.series, &l.number, l.from) == (key.0, &key.1, &key.2, Some(key.3))
            }) else {
                continue;
            };
            found.entry(pay.employee).or_default().push(Certificate {
                initial: first_of(leave),
                from: pay.from.max(month.first_day()),
                to: pay.to.min(month.last_day()),
                pay,
                leave: leave.clone(),
            });
        }
        Ok(found)
    }
}

/// The working days and the amounts of the indemnities of one person, of the health fund
/// and of the fund of work accidents.
struct Indemnities {
    days: u32,
    employer: i64,
    fund: i64,
    accident_days: u32,
    accident_employer: i64,
    accident_fund: i64,
}

impl Indemnities {
    fn health(&self) -> i64 {
        self.employer + self.fund
    }

    fn accident(&self) -> i64 {
        self.accident_employer + self.accident_fund
    }
}

fn indemnities(person: &Person) -> Indemnities {
    let of = |accident: bool| {
        person
            .jobs
            .iter()
            .flat_map(|j| &j.certificates)
            .filter(move |c| c.accident() == accident)
    };
    let days = |accident| of(accident).map(|c| c.days().0 + c.days().1).sum();
    Indemnities {
        days: days(false),
        employer: of(false).map(|c| whole(c.employer())).sum(),
        fund: of(false).map(|c| whole(c.fund())).sum(),
        accident_days: days(true),
        accident_employer: of(true).map(|c| whole(c.employer())).sum(),
        accident_fund: of(true).map(|c| whole(c.fund())).sum(),
    }
}

/// The three working conditions, in the order of the columns of the form.
const CONDITIONS: [Conditions; 3] = [Conditions::Normal, Conditions::Hard, Conditions::Special];

/// The conditions in which the person worked, when they are the same at every contract.
fn only_conditions(person: &Person) -> Option<Conditions> {
    let first = person.jobs.first()?.conditions;
    let same = person.jobs.iter().all(|j| j.conditions == first);
    same.then_some(first)
}

/// The form has one base of the indemnities, with the rate of one kind of conditions, one
/// minimum base and one code.
pub(super) fn check(person: &Person, problems: &mut Vec<String>) {
    if person.jobs.is_empty() || only_conditions(person).is_some() {
        return;
    }
    let who = format!("{} {}", person.employee.name, person.employee.first_name);
    if person.jobs.iter().any(|j| !j.certificates.is_empty()) {
        problems.push(format!(
            "{who}: concediul medical al unei persoane cu contracte în condiții de muncă diferite \
             nu poate fi declarat de program"
        ));
    }
    let codes: Vec<u8> = person
        .jobs
        .iter()
        .map(|j| j.condition_code)
        .filter(|&c| c != 0)
        .collect();
    if codes.windows(2).any(|pair| pair[0] != pair[1]) {
        problems.push(format!(
            "{who}: contractele au indicative diferite ale condițiilor de muncă, iar D112 are unul \
             singur"
        ));
    }
}

/// The days of the person in each kind of conditions. Contracts at the same time share the
/// days of the month, so each kind that has pay keeps at least one of them.
fn days_by_conditions(person: &Person, days: i64) -> [i64; 3] {
    if let Some(only) = only_conditions(person) {
        return CONDITIONS.map(|c| if c == only { days } else { 0 });
    }
    let most = |c: Conditions| person.jobs_in(c).map(|j| j.days).max().unwrap_or(0);
    let needs = |c: Conditions| i64::from(person.cas_base_in(c) > 0 && most(c) > 0);
    let [normal, hard, special] = CONDITIONS;
    let in_special = most(special).min(days - needs(hard) - needs(normal)).max(0);
    let in_hard = most(hard).min(days - in_special - needs(normal)).max(0);
    [days - in_special - in_hard, in_hard, in_special]
}

/// B1 for each contract, then the time worked (B2), the indemnities (B3) and the totals of
/// the person (B4).
pub(super) fn section_b(w: &mut Writer, person: &Person, floor: &Floors, working_days: usize) {
    let pensioner = u8::from(person.employee.pensioner).to_string();
    for job in &person.jobs {
        w.empty(
            "asiguratB1",
            &[
                ("B1_1", job.kind.to_string()),
                ("B1_sal1", job.salary.to_string()),
                ("B1_sal2", job.income.to_string()),
                ("B1_2", pensioner.clone()),
                ("B1_3", job.time.clone()),
                ("B1_4", job.full_norm.to_string()),
                ("B1_5", whole(job.cam_base).to_string()),
                ("B1_6", job.hours.to_string()),
                ("B1_7", job.suspended.to_string()),
                ("B1_8", "0".to_owned()),
                ("B1_9", "0".to_owned()),
                ("B1_10", job.unemployment_base.to_string()),
                ("B1_15", job.days.to_string()),
                ("B1_16", "0".to_owned()),
                ("B1_17", "0".to_owned()),
            ],
        );
    }
    let sick = indemnities(person);
    let limit = i64::try_from(working_days).unwrap_or(0);
    let days = person
        .jobs
        .iter()
        .map(|j| j.days)
        .max()
        .unwrap_or(0)
        .min(limit);
    // Where the contribution on the indemnities is due, it is not on the salary part.
    let cas_on_salary = person.salary_cas_base();
    let worked = days_by_conditions(person, days);
    let bases = CONDITIONS.map(|c| person.cas_base_in(c));
    let code = person.jobs.iter().map(|j| j.condition_code).max();
    let conditions = only_conditions(person).unwrap_or_default();
    let in_conditions = |c: Conditions, value: i64| if c == conditions { value } else { 0 };
    let mut b2 = vec![
        ("B2_1", code.unwrap_or(0).to_string()),
        ("B2_2", worked[0].to_string()),
        ("B2_3", worked[1].to_string()),
        ("B2_4", worked[2].to_string()),
        ("B2_5", bases[0].to_string()),
        ("B2_6", bases[1].to_string()),
        ("B2_7", bases[2].to_string()),
    ];
    let floors = CONDITIONS.map(|c| in_conditions(c, floor.cas.0));
    b2.push(("B2_5P", floors[0].to_string()));
    if conditions != Conditions::Normal {
        b2.push(("B2_6P", floors[1].to_string()));
        b2.push(("B2_7P", floors[2].to_string()));
    }
    // The part of the minimum wage free of contributions, and the pay with it.
    let free = CONDITIONS.map(|c| person.jobs_in(c).map(|j| j.tax_free).sum::<i64>());
    let names = [("B2_5S", "B2_5C"), ("B2_6S", "B2_6C"), ("B2_7S", "B2_7C")];
    for ((amount, whole), (free, base)) in names.into_iter().zip(free.into_iter().zip(bases)) {
        if free > 0 {
            b2.push((amount, free.to_string()));
            b2.push((whole, (base + free).to_string()));
        }
    }
    let free: i64 = free.iter().sum();
    w.empty("asiguratB2", &b2);
    let sick_days = CONDITIONS.map(|c| in_conditions(c, i64::from(sick.days + sick.accident_days)));
    if sick.days + sick.accident_days > 0 {
        let mut b3 = vec![
            ("B3_1", sick_days[0].to_string()),
            ("B3_2", sick_days[1].to_string()),
            ("B3_3", sick_days[2].to_string()),
            ("B3_4", sick.accident_days.to_string()),
            ("B3_5", "0".to_owned()),
            ("B3_6", sick.days.to_string()),
            ("B3_7", sick.health().to_string()),
            ("B3_8", sick.accident_days.to_string()),
            ("B3_9", sick.accident_fund.to_string()),
            ("B3_10", sick.accident_employer.to_string()),
            ("B3_11", sick.accident().to_string()),
            ("B3_12", sick.employer.to_string()),
            ("B3_13", sick.fund.to_string()),
        ];
        if free > 0 {
            b3.push(("B3_7C", sick.health().to_string()));
        }
        w.empty("asiguratB3", &b3);
    }
    let cas_base = cas_on_salary + sick.health();
    let mut b4 = vec![
        ("B4_1", days.to_string()),
        ("B4_2", "0".to_owned()),
        ("B4_3", person.sum(|j| j.unemployment_base).to_string()),
        ("B4_5", person.sum(|j| j.cass_base).to_string()),
        ("B4_6", person.sum(|j| j.cass).to_string()),
        ("B4_7", cas_base.to_string()),
        ("B4_8", person.sum(|j| j.cas).to_string()),
        ("B4_14", person.sum(|j| whole(j.cam_base)).to_string()),
        ("B4_7P", floor.cas.0.to_string()),
        ("B4_8P", floor.cas.1.to_string()),
        ("B4_5P", floor.cass.0.to_string()),
        ("B4_6P", floor.cass.1.to_string()),
        ("B4_8D", floor.cas.2.to_string()),
        ("B4_6D", floor.cass.2.to_string()),
    ];
    if free > 0 {
        b4.push(("B4_7S", free.to_string()));
        b4.push(("B4_7C", (cas_base + free).to_string()));
    }
    w.empty("asiguratB4", &b4);
}

pub(super) fn section_d(w: &mut Writer, person: &Person, month: Month) {
    let added =
        |from: u32| month.first_day() >= NaiveDate::from_ymd_opt(2026, from, 1).unwrap_or_default();
    // A work accident that the pension house confirmed is not declared here.
    let health = person
        .jobs
        .iter()
        .flat_map(|j| &j.certificates)
        .filter(|c| !c.accident());
    for c in health {
        let (days_employer, days_fund) = c.days();
        // The unpaid first day counts for who pays the days after it.
        let fund_only = matches!(
            c.pay.code.as_str(),
            "07" | "08" | "09" | "15" | "17" | "91" | "92"
        );
        let (cut_employer, cut_fund) = if fund_only {
            (0, c.cut())
        } else {
            (c.cut(), 0)
        };
        let base_days = c.pay.base_days.max(1);
        let mut d = vec![
            ("D_1", text(10, &c.pay.series)),
            ("D_2", text(10, &c.pay.number)),
        ];
        if let Some((series, number, from)) = &c.initial {
            d.push(("D_3", text(10, series)));
            d.push(("D_4", text(10, number)));
            if let Some(from) = from {
                d.push(("Data_CMI", date(*from)));
            }
        }
        d.extend([
            ("D_5", date(c.leave.granted.unwrap_or(c.from))),
            ("D_6", date(c.from)),
            ("D_7", date(c.to)),
        ]);
        let child = c.leave.child_cnp.trim();
        if !child.is_empty() {
            let name = if c.pay.code == "17" { "D_8a" } else { "D_8" };
            d.push((name, child.to_owned()));
        }
        d.push(("D_9", c.pay.code.clone()));
        // Added to the form in April 2026.
        if c.leave.national_programme && added(4) {
            d.push(("D_9a", "1".to_owned()));
        }
        if c.cut() > 0 && added(4) {
            d.push(("D_9b", "1".to_owned()));
        }
        d.push(("D_10", c.leave.place.to_string()));
        for (name, value) in [
            ("D_11", &c.leave.emergency_code),
            ("D_12", &c.leave.contagious_code),
            ("D_13", &c.leave.expert_note),
        ] {
            if !value.trim().is_empty() {
                d.push((name, text(10, value.trim())));
            }
        }
        // The daily average of the base, with two decimals.
        let average = Money::from_bani(c.pay.daily.bani());
        // The form of July 2026 also counts the days that are not paid.
        if added(7) {
            d.extend([
                ("D_14a", (days_employer + cut_employer).to_string()),
                ("D_15a", (days_fund + cut_fund).to_string()),
                ("D_16a", c.pay.days.to_string()),
            ]);
        }
        d.extend([
            ("D_14", days_employer.to_string()),
            ("D_15", days_fund.to_string()),
            ("D_16", (days_employer + days_fund).to_string()),
            ("D_17", whole(c.pay.base_income).to_string()),
            ("D_18", base_days.to_string()),
            ("D_19", average.to_string()),
            ("D_20", whole(c.employer()).to_string()),
            ("D_21", whole(c.fund()).to_string()),
        ]);
        if c.initial.is_some() && c.pay.code == "01" && added(7) {
            d.push(("D_20a", whole(c.pay.difference_employer).to_string()));
            d.push(("D_21a", whole(c.pay.difference_fund).to_string()));
        }
        d.push(("D_23", text(3, &c.pay.diagnosis)));
        if c.pay.code == "01" {
            d.push(("D_28", c.pay.percent.to_string()));
        }
        w.empty("asiguratD", &d);
    }
}

/// C1 of the payer with the bases of work and the employer's CAS on them, and C2 with the
/// certificates by kind.
pub(super) fn employer_totals(w: &mut Writer, people: &[Person], month: Month, employer_cas: i64) {
    let mut work = [0; 3];
    let mut indemnity_base = [0; 3];
    for person in people {
        for (at, conditions) in CONDITIONS.into_iter().enumerate() {
            let free: i64 = person.jobs_in(conditions).map(|j: &Job| j.tax_free).sum();
            work[at] += free
                + if person.in_section_b() {
                    person.cas_base_in(conditions)
                } else {
                    person.jobs_in(conditions).map(|j| j.cas_base).sum()
                };
        }
        if person.in_section_b() {
            let conditions = only_conditions(person).unwrap_or_default();
            if let Some(at) = CONDITIONS.iter().position(|c| *c == conditions) {
                indemnity_base[at] += indemnities(person).health();
            }
        }
    }
    let mut c1 = vec![("C1_11", work[0].to_string())];
    for (name, amount) in [
        ("C1_12", indemnity_base[0]),
        ("C1_21", work[1]),
        ("C1_22", indemnity_base[1]),
        ("C1_31", work[2]),
        ("C1_32", indemnity_base[2]),
        ("C1_T2", indemnity_base.iter().sum()),
        ("C1_T3", employer_cas),
    ] {
        if amount > 0 {
            c1.push((name, amount.to_string()));
        }
    }
    c1.push(("C1_T1", work.iter().sum::<i64>().to_string()));
    w.empty("angajatorC1", &c1);

    let (accidents, certificates): (Vec<&Certificate>, Vec<&Certificate>) = people
        .iter()
        .flat_map(|p| &p.jobs)
        .flat_map(|j| &j.certificates)
        .partition(|c| c.accident());
    if certificates.is_empty() {
        accident_totals(w, &accidents);
        return;
    }
    // Columns: cases, days, days of the employer, days of the fund, amounts of each.
    let row = |holds: &dyn Fn(&Certificate) -> bool| -> [i64; 6] {
        let mut total = [0; 6];
        for c in certificates.iter().filter(|c| holds(c)) {
            let (employer, fund) = c.days();
            for (sum, value) in total.iter_mut().zip([
                1,
                i64::from(employer + fund),
                i64::from(employer),
                i64::from(fund),
                whole(c.employer()),
                whole(c.fund()),
            ]) {
                *sum += value;
            }
        }
        total
    };
    let code = |c: &Certificate, codes: &[&str]| codes.contains(&c.pay.code.as_str());
    let incapacity = [
        "01", "02", "03", "04", "05", "51", "06", "12", "13", "14", "16",
    ];
    let ordinary = |c: &Certificate, percent: u32| c.pay.code == "01" && c.pay.percent == percent;
    let mut c2: Vec<(String, String)> = Vec::new();
    // `columns` names the last digit of each field and which total it takes.
    let mut add = |prefix: &str, columns: &[(u8, usize)], values: [i64; 6]| {
        for &(digit, index) in columns {
            c2.push((format!("{prefix}{digit}"), values[index].to_string()));
        }
    };
    let six: [(u8, usize); 6] = [(1, 0), (2, 1), (3, 2), (4, 3), (5, 4), (6, 5)];
    add("C2_1", &six, row(&|c| code(c, &incapacity)));
    add("C2_11", &six, row(&|c| c.pay.code == "51"));
    add("C2_12", &six, row(&|c| ordinary(c, 55)));
    add("C2_13", &six, row(&|c| ordinary(c, 65)));
    add("C2_14", &six, row(&|c| ordinary(c, 75)));
    add("C2_2", &six, row(&|c| code(c, &["07", "10"])));
    add("C2_21", &six, row(&|c| c.pay.code == "07"));
    let fund_columns: [(u8, usize); 4] = [(1, 0), (2, 1), (4, 3), (6, 5)];
    add("C2_3", &fund_columns, row(&|c| c.pay.code == "08"));
    add(
        "C2_4",
        &fund_columns,
        row(&|c| code(c, &["09", "91", "92"])),
    );
    add("C2_5", &fund_columns, row(&|c| c.pay.code == "15"));
    let oncology = row(&|c| c.pay.code == "17");
    for (name, index) in [("C2_41a", 0), ("C2_42a", 1), ("C2_44a", 3), ("C2_46a", 5)] {
        c2.push((name.to_owned(), oncology[index].to_string()));
    }
    if month.first_day() >= NaiveDate::from_ymd_opt(2026, 7, 1).unwrap_or_default() {
        let differences = |pick: fn(&Certificate) -> Money| -> String {
            let sum: i64 = certificates.iter().map(|c| whole(pick(c))).sum();
            sum.to_string()
        };
        c2.push((
            "C2_155".to_owned(),
            differences(|c| c.pay.difference_employer),
        ));
        c2.push(("C2_156".to_owned(), differences(|c| c.pay.difference_fund)));
    }
    let fund: i64 = certificates.iter().map(|c| whole(c.fund())).sum();
    for name in ["C2_T6", "C2_10", "C2_140"] {
        c2.push((name.to_owned(), fund.to_string()));
    }
    w.empty("angajatorC2", &c2);
    accident_totals(w, &accidents);
}

/// C3: the indemnities of work accidents, and what their fund owes of them.
fn accident_totals(w: &mut Writer, accidents: &[&Certificate]) {
    if accidents.is_empty() {
        return;
    }
    let days: u32 = accidents.iter().map(|c| c.days().0 + c.days().1).sum();
    let total: i64 = accidents.iter().map(|c| whole(c.total())).sum();
    let fund: i64 = accidents.iter().map(|c| whole(c.fund())).sum();
    w.empty(
        "angajatorC3",
        &[
            ("C3_11", accidents.len().to_string()),
            ("C3_12", days.to_string()),
            ("C3_13", total.to_string()),
            ("C3_14", fund.to_string()),
            ("C3_total", total.to_string()),
            ("C3_suma", fund.to_string()),
        ],
    );
}
