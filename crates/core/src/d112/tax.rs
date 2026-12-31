//! The income tax part of declaration 112 beyond the amounts of a contract: the
//! exemptions of art. 60, the redirected tax of art. 123^1 (section E4 and A_deductibil),
//! the split by secondary office (section F) and the mobility clause of art. 76 (4^1) a).

use std::collections::BTreeMap;

use super::{Job, Person, text};
use crate::Result;
use crate::employee::Employee;
use crate::ledger::Ledger;
use crate::money::Money;
use crate::payroll::PayrollLine;
use crate::payroll_extra::Part;
use crate::salary::share;
use crate::vat::lei;
use crate::xml::Writer;

/// Art. 76 (4^1): at most 33% of the base salary stays free of tax.
const MOBILITY_LIMIT: i64 = 33;

/// The share of the tax that goes to an entity.
pub(super) struct Redirected {
    name: String,
    code: String,
    /// In hundredths of a percent.
    share: i64,
    amount: i64,
}

#[derive(Default)]
pub(super) struct Extra {
    /// `asigScu`: 1 disability, 3 research, 0 taxed.
    pub(super) exemption: u8,
    pub(super) exempt_income: i64,
    pub(super) exempt_tax: i64,
    redirected: Option<Redirected>,
    /// The tax code of the secondary office, empty for the head office.
    office: String,
    /// The minimum bases that CAS and CASS are topped up to.
    pub(super) floors: (Money, Money),
    /// The mobility clause: the part free of tax and the part in the gross pay.
    pub(super) mobility: Money,
    pub(super) taxed_mobility: Money,
    /// The untaxed part of the presents, as the payroll computed it.
    pub(super) presents_free: Money,
}

impl Extra {
    pub(super) fn redirected(&self) -> i64 {
        self.redirected.as_ref().map_or(0, |r| r.amount)
    }
}

impl Ledger {
    pub(super) fn tax_extra(
        &self,
        payroll: i64,
        employee: &Employee,
        line: &PayrollLine,
        parts: &[Part],
        problems: &mut Vec<String>,
    ) -> Result<Extra> {
        let who = format!("{} {}", employee.name, employee.first_name);
        type Kept = (String, Money, String, String, Money, Money, Money);
        let (exemption, exempt_tax, code, office, cas_floor, cass_floor, presents_free): Kept =
            self.conn.query_row(
                "SELECT exemption, exempt_tax, redirect_code, office_code, cas_floor, cass_floor,
                     presents_free FROM payroll_declared WHERE payroll = ?1 AND employee = ?2",
                [payroll, employee.id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )?;
        let exemption = match exemption.as_str() {
            "disability" => 1,
            "research" => 3,
            _ => 0,
        };
        if exemption == 0 && !employee.taxed {
            problems.push(format!(
                "{who}: alegeți motivul scutirii de impozit în Salariați - Detalii, apoi \
                 devalidați și actualizați statul"
            ));
        }
        let mine = |kind: &'static str| {
            parts
                .iter()
                .filter(move |p| p.employee == employee.id && p.kind == kind)
        };
        let mobility: Money = mine("mobility").map(|p| p.amount).sum();
        let limit = share(line.figures.salary, MOBILITY_LIMIT, 100)?;
        let taxed_mobility = (mobility - limit).max(Money::ZERO);
        let tax = lei(line.figures.tax)?;
        let redirected = match mine("redirect").next() {
            Some(part) if tax > 0 => {
                let amount = lei(part.amount)?;
                // Rounded up, so the amount is inside the share.
                let exact = (amount * 10_000 + tax - 1) / tax;
                // The chosen percentage, when the amount is what it gives.
                let chosen = part.percent.map_or(0, |p| p.units());
                let share = if exact <= chosen && (chosen - exact) * tax < 10_000 {
                    chosen
                } else {
                    exact
                };
                Some(Redirected {
                    name: part.name.clone(),
                    code,
                    share,
                    amount,
                })
            }
            _ => None,
        };
        Ok(Extra {
            exemption,
            exempt_income: if exemption == 0 {
                0
            } else {
                lei(line.figures.gross + line.input.vouchers)?
            },
            exempt_tax: lei(exempt_tax)?,
            redirected,
            office: super::digits(&office),
            floors: (cas_floor, cass_floor),
            mobility: mobility - taxed_mobility,
            taxed_mobility,
            presents_free,
        })
    }
}

/// The attributes of `asiguratE3` for an exemption.
pub(super) fn detail(job: &Job, e3: &mut Vec<(&'static str, String)>) {
    let extra = &job.extra;
    let names = match extra.exemption {
        1 => ["E3_23", "E3_24"],
        3 => ["E3_27", "E3_28"],
        _ => return,
    };
    e3.push((names[0], extra.exempt_income.to_string()));
    e3.push((names[1], extra.exempt_tax.to_string()));
}

/// The one beneficiary of a person, with what all their contracts give.
fn beneficiary(person: &Person) -> Option<(&Redirected, i64, i64)> {
    let all = || {
        person
            .jobs
            .iter()
            .filter_map(|j| j.extra.redirected.as_ref())
    };
    let first = all().next()?;
    Some((
        first,
        all().map(|r| r.share).sum(),
        all().map(|r| r.amount).sum(),
    ))
}

/// Section E4 has one beneficiary and at most 3.5% of the tax of a person.
pub(super) fn check(person: &Person, problems: &mut Vec<String>) {
    let Some((first, share, _)) = beneficiary(person) else {
        return;
    };
    let other = person
        .jobs
        .iter()
        .filter_map(|j| j.extra.redirected.as_ref())
        .any(|r| r.code != first.code);
    if other || share > 350 {
        problems.push(format!(
            "{} {}: redirecționarea cere un singur beneficiar și cel mult 3,5% din impozit",
            person.employee.name, person.employee.first_name
        ));
    }
}

fn percent(hundredths: i64) -> String {
    format!("{}.{:02}", hundredths / 100, hundredths % 100)
}

/// `Tcota_E4` and `Tsuma_E4` of `asigurat`.
pub(super) fn totals(person: &Person) -> Vec<(&'static str, String)> {
    let mut found = Vec::new();
    if let Some(scu) = person
        .jobs
        .iter()
        .map(|j| j.extra.exemption)
        .find(|&e| e != 0)
    {
        found.push(("asigScu", scu.to_string()));
    }
    if let Some((_, share, amount)) = beneficiary(person) {
        found.push(("Tcota_E4", percent(share)));
        found.push(("Tsuma_E4", amount.to_string()));
    }
    found
}

pub(super) fn section_e4(w: &mut Writer, person: &Person) {
    if let Some((to, share, amount)) = beneficiary(person) {
        w.empty(
            "asiguratE4",
            &[
                ("den", text(50, &to.name)),
                ("cui", super::digits(&to.code)),
                ("cota", percent(share)),
                ("suma", amount.to_string()),
            ],
        );
    }
}

/// `angajatorF1` and `angajatorF2`: the tax of obligation 602 by office. They are needed
/// when a part of it is redirected, exempt or of a secondary office.
pub(super) fn section_f(
    w: &mut Writer,
    head_code: &str,
    people: &[Person],
    [due, ded, exempt]: [i64; 3],
) {
    let mut offices: BTreeMap<&str, [i64; 3]> = BTreeMap::new();
    for job in people.iter().flat_map(|p| &p.jobs) {
        let extra = &job.extra;
        if extra.office.is_empty() {
            continue;
        }
        let sums = offices.entry(&extra.office).or_default();
        sums[0] += job.tax + extra.exempt_tax;
        sums[1] += extra.redirected();
        sums[2] += extra.exempt_tax;
    }
    // A work point with the code of the company is the head office.
    offices.retain(|code, sums| *code != head_code && sums[0] != 0);
    if offices.is_empty() && ded == 0 && exempt == 0 {
        return;
    }
    let mut head = [due, ded, exempt];
    for sums in offices.values() {
        for (left, part) in head.iter_mut().zip(sums) {
            *left -= part;
        }
    }
    let amounts = |[due, ded, exempt]: [i64; 3]| {
        [due, ded, exempt, due - ded - exempt].map(|v| v.to_string())
    };
    let named = |names: [&'static str; 4], values: [String; 4]| names.into_iter().zip(values);
    let first = ["F1_suma", "F1_suma_ded", "F1_suma_scut", "F1_deplata"];
    let head: Vec<_> = named(first, amounts(head)).collect();
    w.empty("angajatorF1", &head);
    let other = ["F2_suma", "F2_suma_ded", "F2_suma_scut", "F2_deplata"];
    for (number, (office, sums)) in (1_u32..).zip(offices) {
        let mut attributes = vec![("F2_cif", office.to_owned()), ("F2_id", number.to_string())];
        attributes.extend(named(other, amounts(sums)));
        w.empty("angajatorF2", &attributes);
    }
}
