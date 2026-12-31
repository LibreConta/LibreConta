//! Day labourers, copyright, lease and sports contracts, from the statement of other income.

use super::{DAY_LABOURER, Extra, Job, Person};
use crate::Result;
use crate::employee::{Conditions, Contract, Employee};
use crate::ledger::Ledger;
use crate::money::Money;
use crate::other_income::IncomeLine;
use crate::period::Month;
use crate::tax::Regime;
use crate::vat::lei;
use crate::xml::Writer;

/// The income of one contract of section C, in whole lei.
pub(super) struct Other {
    /// The type of nomenclature 6: 17 copyright, 26 lease, 30 sports, 22 and 27 association.
    kind: u8,
    gross: i64,
    cas_base: i64,
    cass_base: i64,
    cas: i64,
    cass: i64,
    base: i64,
    tax: i64,
    net: i64,
}

impl Other {
    /// The gross income of a lease or an association is not reported in section C.
    fn shows_income(&self) -> bool {
        !matches!(self.kind, 22 | 26 | 27)
    }

    pub(super) fn tax(&self) -> i64 {
        self.tax
    }

    /// The codes of the obligations of the payer.
    pub(super) fn obligations(&self) -> impl Iterator<Item = (&'static str, i64)> {
        let [tax, cas, cass] = match self.kind {
            17 => ["611", "451", "461"],
            26 => ["619", "", "469"],
            22 => ["623", "", "464"],
            27 => ["622", "", "471"],
            _ => ["625", "473", "474"],
        };
        [(tax, self.tax), (cas, self.cas), (cass, self.cass)]
            .into_iter()
            .filter(|(code, amount)| !code.is_empty() && *amount != 0)
    }
}

fn kind_of(contract: Contract, regime: Regime) -> u8 {
    match contract {
        Contract::Copyright => 17,
        Contract::Lease => 26,
        Contract::Association if regime == Regime::Profit => 27,
        Contract::Association => 22,
        _ => 30,
    }
}

fn sum(lines: &[&IncomeLine], pick: fn(&IncomeLine) -> Money) -> Result<i64> {
    lei(lines.iter().map(|l| pick(l)).sum())
}

impl Ledger {
    /// Adds what the validated statement of other income of the month paid.
    pub(super) fn other_income(
        &self,
        month: Month,
        people: &mut Vec<Person>,
        problems: &mut Vec<String>,
        at: impl Fn(&mut Vec<Person>, Employee) -> usize,
    ) -> Result<()> {
        let Some(statement) = self
            .income_payrolls()?
            .into_iter()
            .find(|p| p.month == month)
        else {
            return Ok(());
        };
        if !statement.validated {
            problems.push("Validați întâi borderoul de alte venituri al lunii".to_owned());
            return Ok(());
        }
        let lines = self.income_lines(statement.id)?;
        let regime = self.regime_of(month)?;
        let mut contracts: Vec<(i64, Contract)> =
            lines.iter().map(|l| (l.employee, l.kind)).collect();
        contracts.dedup();
        for (id, contract) in contracts {
            let mine: Vec<&IncomeLine> = lines
                .iter()
                .filter(|l| l.employee == id && l.kind == contract)
                .collect();
            let employee = self.employee(id)?;
            let main_job = employee.main_job;
            let pensioner = employee.pensioner;
            let at = at(people, employee);
            if contract == Contract::DayLabourer {
                if pensioner != people[at].employee.pensioner {
                    problems.push(
                        "Contractele aceleiași persoane nu au aceeași stare de pensionar"
                            .to_owned(),
                    );
                }
                let cas = sum(&mine, |l| l.cas)?;
                let gross = sum(&mine, |l| l.gross)?;
                let days = i64::try_from(mine.len()).unwrap_or(0).min(25);
                people[at].jobs.push(Job {
                    kind: DAY_LABOURER,
                    main_job,
                    time: "N".to_owned(),
                    full_norm: 8,
                    extra: Extra::default(),
                    floor_exception: None,
                    lowest: Money::ZERO,
                    exempt: None,
                    sick: 0,
                    salary: 0,
                    income: gross,
                    cam_base: Money::ZERO,
                    hours: mine.iter().map(|l| l.hours).sum(),
                    suspended: 0,
                    days,
                    active_days: days,
                    unemployment_base: 0,
                    cass_base: 0,
                    cass: 0,
                    cas_base: sum(&mine, |l| l.cas_base)?,
                    cas,
                    tax_free: 0,
                    cas_floor: (0, 0, 0),
                    cass_floor: (0, 0, 0),
                    tax: sum(&mine, |l| l.tax)?,
                    contributions: cas,
                    taxable: sum(&mine, |l| l.base)?,
                    net: sum(&mine, |l| l.net)?,
                    deduction: (0, 0, 0),
                    dependants: 0,
                    other_deductions: 0,
                    vouchers: 0,
                    given: Vec::new(),
                    free: Vec::new(),
                    untaxed: Vec::new(),
                    certificates: Vec::new(),
                    conditions: Conditions::Normal,
                    condition_code: 0,
                    employer_base: Money::ZERO,
                });
                continue;
            }
            people[at].others.push(Other {
                kind: kind_of(contract, regime),
                gross: sum(&mine, |l| l.gross)?,
                cas_base: sum(&mine, |l| l.cas_base)?,
                cass_base: sum(&mine, |l| l.cass_base)?,
                cas: sum(&mine, |l| l.cas)?,
                cass: sum(&mine, |l| l.cass)?,
                base: sum(&mine, |l| l.base)?,
                tax: sum(&mine, |l| l.tax)?,
                net: sum(&mine, |l| l.net)?,
            });
        }
        Ok(())
    }
}

pub(super) fn section_c(w: &mut Writer, person: &Person) {
    for o in &person.others {
        let mut c = vec![("C_1", i64::from(o.kind)), ("C_2", 0)];
        if o.shows_income() {
            c.push(("C_19", o.gross));
            if o.cas_base > 0 {
                c.extend([("C_10", o.cas_base), ("C_11", o.cas)]);
            }
        }
        c.extend([("C_8", o.cass_base), ("C_9", o.cass)]);
        let c: Vec<(&str, String)> = c.into_iter().map(|(k, v)| (k, v.to_string())).collect();
        w.empty("asiguratC", &c);
    }
}

/// E3 of the contracts of section C.
pub(super) fn detail(w: &mut Writer, person: &Person) {
    for o in &person.others {
        let e3 = [
            ("E3_1", "C".to_owned()),
            ("E3_2", o.kind.to_string()),
            ("E3_3", "3".to_owned()),
            ("E3_4", "P".to_owned()),
            ("E3_8", o.gross.to_string()),
            ("E3_9", (o.cas + o.cass).to_string()),
            ("E3_14", o.base.to_string()),
            ("E3_15", o.tax.to_string()),
            ("E3_16", o.net.to_string()),
        ];
        w.empty("asiguratE3", &e3);
    }
}

/// `angajatorD`: the insured of section C who are not also in section A or B.
pub(super) fn employer_counts(w: &mut Writer, people: &[Person]) {
    let insured = people
        .iter()
        .filter(|p| p.jobs.is_empty() && p.others.iter().any(|o| o.shows_income() && o.cas > 0))
        .count();
    if people.iter().any(|p| !p.others.is_empty()) {
        w.empty(
            "angajatorD",
            &[("D2", "0".to_owned()), ("D3", insured.to_string())],
        );
    }
    let income: i64 = people
        .iter()
        .flat_map(|p| &p.others)
        .filter(|o| o.shows_income())
        .map(|o| o.gross)
        .sum();
    if income > 0 {
        w.empty("angajatorE1", &[("E1_venit", income.to_string())]);
    }
}
