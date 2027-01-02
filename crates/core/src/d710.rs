//! Declarația 710, the correction of declaration 100: for each obligation the amounts
//! declared before and the right ones. Schema `mfp:anaf:dgti:d710:declaratie:v2`.

use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::company::Company;
use crate::d100::{Kind, due_of, kind_of};
use crate::d205::declarant;
use crate::declaration::{full_address, payment_reference};
use crate::money::Money;
use crate::payroll_setup::Representative;
use crate::period::Month;
use crate::xml::Writer;
use crate::{Error, Result};

/// The amounts of one obligation, as declared and as they should be, in whole lei.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Correction {
    pub code: u32,
    pub due_initial: Money,
    pub due: Money,
    pub deductible_initial: Money,
    pub deductible: Money,
    /// The day of payment; the usual one when empty.
    pub due_day: Option<NaiveDate>,
    /// The percentage of the micro tax, 1 or 3.
    pub rate: u32,
}

pub fn declaration_710_xml(
    company: &Company,
    signer: &Representative,
    month: Month,
    rows: &[Correction],
) -> Result<Vec<u8>> {
    declarant(company, signer)?;
    Ok(declaration_710_draft(company, signer, month, rows)?.into_bytes())
}

/// The correction also without an address and the names of who signs: they can be typed in
/// ANAF's form.
pub(crate) fn declaration_710_draft(
    company: &Company,
    signer: &Representative,
    month: Month,
    rows: &[Correction],
) -> Result<String> {
    if rows.is_empty() {
        return Err(Error::Refused("Nu este completată nicio corecție"));
    }
    let lei = |m: Money| (m.bani() / 100).to_string();
    let mut total = 0;
    let mut lines: Vec<(Kind, NaiveDate, u32, [String; 8])> = Vec::new();
    for row in rows {
        let kind = kind_of(row.code, month)?;
        let due_day = match row.due_day {
            Some(day) => day,
            None => due_of(&kind, month)?,
        };
        kind.check_day(month, due_day)?;
        let twice = |(k, day, ..): &(Kind, NaiveDate, u32, _)| {
            k.code == row.code && (!kind.repeats() || *day == due_day)
        };
        if lines.iter().any(twice) {
            return Err(Error::Refused("O obligație apare de două ori"));
        }
        if row.due == row.due_initial && row.deductible == row.deductible_initial {
            return Err(Error::Refused("Sumele corectate sunt cele declarate deja"));
        }
        let (pay_initial, back_initial) =
            kind.settle(month, row.due_initial, row.deductible_initial, Money::ZERO)?;
        let (pay, back) = kind.settle(month, row.due, row.deductible, Money::ZERO)?;
        let sums = [
            row.due_initial,
            row.due,
            row.deductible_initial,
            row.deductible,
            pay_initial,
            pay,
            back_initial,
            back,
        ];
        total += sums.iter().map(|m| m.bani() / 100).sum::<i64>();
        lines.push((kind, due_day, row.rate, sums.map(lei)));
    }
    let (year, number) = (
        month.year().to_string(),
        month.first_day().month().to_string(),
    );
    let total = total.to_string();
    let mut xml = Writer::new();
    xml.open(
        "declaratie710",
        &[
            ("xmlns", "mfp:anaf:dgti:d710:declaratie:v2"),
            ("luna", &number),
            ("an", &year),
            ("d_anulare", "0"),
            ("nume_declar", &signer.name),
            ("prenume_declar", &signer.first_name),
            ("functie_declar", &signer.function),
            ("cui", &company.tax_code),
            ("den", &company.name),
            ("adresa", &full_address(company)),
            ("totalPlata_A", &total),
        ],
    );
    for (kind, due_day, rate, sums) in &lines {
        let names = [
            "suma_dat_I",
            "suma_dat_C",
            "suma_ded_I",
            "suma_ded_C",
            "suma_plata_I",
            "suma_plata_C",
            "suma_rest_I",
            "suma_rest_C",
        ];
        let mut attributes = vec![
            ("cod_oblig", kind.code.to_string()),
            ("cod_bugetar", kind.budget.clone()),
            ("scadenta", due_day.format("%d.%m.%Y").to_string()),
            (
                "nr_evid",
                payment_reference(&kind.code.to_string(), month, *due_day),
            ),
        ];
        attributes.extend(names.into_iter().zip(sums.iter().cloned()));
        if let Some(rate) = kind.rate(month, *rate) {
            attributes.push(("cota", rate));
        }
        xml.empty("obligatie", &attributes);
    }
    Ok(xml.finish())
}
