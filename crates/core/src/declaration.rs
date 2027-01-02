//! What the tax declarations share: the typed fields of a period, due dates, payment
//! reference numbers and the header data of the company.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use rusqlite::params;
use serde::Serialize;

use crate::company::Company;
use crate::fiscal::{Declarant, digits};
use crate::ledger::{Actor, Ledger, log};
use crate::period::Month;
use crate::{Error, Result};

/// Typed fields of one declaration and period, by name.
pub type Fields = BTreeMap<String, String>;

/// A generated file.
#[derive(Debug, Clone, Serialize)]
pub struct XmlFile {
    pub name: String,
    pub xml: String,
}

/// The company and the signer, as every ANAF header needs them.
pub(crate) struct Payer {
    pub cui: String,
    pub name: String,
    pub address: String,
    pub declarant: Declarant,
}

impl Ledger {
    pub fn declaration_fields(&self, form: &str, period: &str) -> Result<Fields> {
        let mut statement = self.conn.prepare_cached(
            "SELECT field, value FROM declaration_field WHERE form = ?1 AND period = ?2",
        )?;
        let rows = statement.query_map([form, period], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Changes the named fields. An empty value removes a field.
    pub fn save_declaration_fields(
        &mut self,
        actor: &Actor,
        form: &str,
        period: &str,
        fields: &Fields,
    ) -> Result<()> {
        let tx = self.write()?;
        if fields.len() > 2_000 {
            return Err(Error::TooLarge);
        }
        for (field, value) in fields {
            if field.is_empty() || field.len() > 80 || value.chars().count() > 500 {
                return Err(Error::OutOfRange("Câmp"));
            }
            if value.trim().is_empty() {
                tx.execute(
                    "DELETE FROM declaration_field
                     WHERE form = ?1 AND period = ?2 AND field = ?3",
                    [form, period, field],
                )?;
            } else {
                tx.execute(
                    "INSERT INTO declaration_field VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (form, period, field) DO UPDATE SET value = excluded.value",
                    params![form, period, field, value.trim()],
                )?;
            }
        }
        log(&tx, actor, "date declarație", &format!("{form} {period}"))?;
        tx.commit()?;
        Ok(())
    }

    /// The payer of a header. What is missing is added to `problems`.
    pub(crate) fn payer(&self, company: &Company, problems: &mut Vec<String>) -> Result<Payer> {
        let declarant = self.declarant()?;
        if declarant.last_name.is_empty()
            || declarant.first_name.is_empty()
            || declarant.function.is_empty()
        {
            problems.push("Completați numele, prenumele și funcția declarantului".to_owned());
        }
        let cui = digits(&company.tax_code);
        if !(2..=10).contains(&cui.len()) || cui.starts_with('0') {
            problems.push("Codul fiscal al societății nu este un CUI".to_owned());
        }
        let parts = [&company.address, &company.city, &company.county];
        let address: Vec<&str> = parts
            .iter()
            .map(|p| p.trim())
            .filter(|p| !p.is_empty())
            .collect();
        if address.is_empty() {
            problems.push("Completați adresa societății".to_owned());
        }
        Ok(Payer {
            cui,
            name: company.name.trim().chars().take(200).collect(),
            address: address.join(", ").chars().take(1000).collect(),
            declarant,
        })
    }
}

/// The address of a header that takes it in one line: what is filled of the street, the city
/// and the county.
pub(crate) fn full_address(company: &Company) -> String {
    [&company.address, &company.city, &company.county]
        .into_iter()
        .filter(|p| !p.trim().is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(", ")
}

/// The CAEN code of a header. ANAF takes the codes of both editions: `caen_old` asks for the
/// one of Rev.2, which is typed in `caen_rev2`.
pub(crate) fn header_caen(
    company: &Company,
    fields: &Fields,
    problems: &mut Vec<String>,
) -> String {
    let field = |name: &str| fields.get(name).map_or("", |v| v.trim());
    let old = field("caen_old") == "1";
    let code = if old {
        field("caen_rev2")
    } else {
        company.caen.trim()
    };
    if code.len() != 4 || !code.bytes().all(|b| b.is_ascii_digit()) {
        problems.push(
            if old {
                "Completați codul CAEN Rev.2 (4 cifre) lângă „CAEN vechi”"
            } else {
                "Completați codul CAEN (4 cifre) al societății"
            }
            .to_owned(),
        );
    }
    code.to_owned()
}

/// The 25th of the month after the period. ANAF's validators want this day in the payment
/// reference also when it is not a working day.
pub(crate) fn due_date(last: Month) -> Result<NaiveDate> {
    last.next()
        .first_day()
        .with_day(25)
        .ok_or(Error::InvalidPeriod)
}

/// The 23-digit payment reference of a return: `10`, the obligation, `01`, the period as
/// month and year, the due date, four zeros and the last two digits of the digit sum.
pub(crate) fn payment_reference(obligation: &str, period: Month, due: NaiveDate) -> String {
    let body = format!(
        "10{obligation}01{}{}0000",
        period.first_day().format("%m%y"),
        due.format("%d%m%y")
    );
    let sum: u32 = body.chars().filter_map(|c| c.to_digit(10)).sum();
    format!("{body}{:02}", sum % 100)
}

/// A declaration as far as the books give it, and what is still missing or wrong in it. Its
/// official XML waits until nothing is; the editable form of ANAF takes it as it is, because
/// there the rest can be typed.
pub(crate) struct Draft {
    pub file: XmlFile,
    pub problems: Vec<String>,
}

impl Draft {
    /// The official XML, or all that stands in its way.
    pub fn finished(self) -> Result<XmlFile> {
        refuse_if(self.problems)?;
        Ok(self.file)
    }
}

/// Throws the problems found, if any.
pub(crate) fn refuse_if(problems: Vec<String>) -> Result<()> {
    if problems.is_empty() {
        Ok(())
    } else {
        Err(Error::Checks(problems))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The example of the D300 structure document.
    #[test]
    fn the_payment_reference_has_its_check_digits() {
        let due = NaiveDate::from_ymd_opt(2011, 2, 25).unwrap();
        let period = Month::new(2011, 1).unwrap();
        assert_eq!(
            payment_reference("301", period, due),
            "10301010111250211000020"
        );
    }
}
