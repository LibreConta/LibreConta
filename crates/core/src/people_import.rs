//! Import of employees and of fixed assets from a CSV or TXT file. The first line names
//! the columns. The separator is `;`, a tab or `,`, whichever the header uses most.

use chrono::NaiveDate;
use serde::Serialize;

use crate::asset::Asset;
use crate::employee::Employee;
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::{Error, Result};

/// More rows than this is not a list of employees or of fixed assets.
const ROW_LIMIT: usize = 5_000;

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Imported {
    pub added: usize,
    /// Rows that already are in the books.
    pub skipped: usize,
    /// What the user should know about records, named by their position in the file.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// Splits CSV text into rows of cells, with quoted cells as in RFC 4180.
fn rows(text: &str) -> Vec<Vec<String>> {
    let text = text.trim_start_matches('\u{feff}');
    let header = text.lines().next().unwrap_or_default();
    let separator = [';', '\t', ',']
        .into_iter()
        .max_by_key(|&s| header.matches(s).count())
        .unwrap_or(';');
    let mut result = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' if quoted => quoted = false,
            '"' if cell.is_empty() => quoted = true,
            c if c == separator && !quoted => row.push(std::mem::take(&mut cell)),
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                result.push(std::mem::take(&mut row));
            }
            '\r' if !quoted => {}
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        result.push(row);
    }
    result.retain(|r| r.iter().any(|c| !c.trim().is_empty()));
    result
}

/// An XML file with one element for each record and one child for each column, in the
/// layout of the export (`<Salariati><Linie><Nume>..`). The names of the children are the
/// columns.
fn xml_rows(text: &str) -> Result<Vec<Vec<String>>> {
    let root = crate::xml::parse(text.trim().as_bytes())?;
    if root.children.len() > ROW_LIMIT {
        return Err(Error::Refused("Fișierul are peste 5000 de rânduri"));
    }
    let mut names: Vec<String> = Vec::new();
    for record in &root.children {
        for field in &record.children {
            let name = field.name.to_lowercase();
            if !names.contains(&name) {
                if names.len() == 100 {
                    return Err(Error::Refused("Fișierul are prea multe coloane"));
                }
                names.push(name);
            }
        }
    }
    let records = root.children.iter().map(|record| {
        let value = |name: &String| {
            record
                .children
                .iter()
                .find(|f| f.name.to_lowercase() == *name)
                .map_or_else(String::new, |f| f.text.trim().to_owned())
        };
        names.iter().map(value).collect()
    });
    let records: Vec<Vec<String>> = records.collect();
    Ok(std::iter::once(names).chain(records).collect())
}

struct Table {
    names: Vec<String>,
    rows: Vec<Vec<String>>,
}

impl Table {
    fn read(text: &str, needed: &[&str]) -> Result<Self> {
        let mut all = if text
            .trim_start_matches('\u{feff}')
            .trim_start()
            .starts_with('<')
        {
            xml_rows(text)?
        } else {
            rows(text)
        };
        if all.len() < 2 {
            return Err(Error::Refused("Fișierul nu are rânduri de importat"));
        }
        if all.len() > ROW_LIMIT + 1 {
            return Err(Error::Refused("Fișierul are peste 5000 de rânduri"));
        }
        let names: Vec<String> = all
            .remove(0)
            .iter()
            .map(|n| n.trim().to_lowercase())
            .collect();
        let missing: Vec<&str> = needed
            .iter()
            .copied()
            .filter(|n| !names.iter().any(|h| h == n))
            .collect();
        if !missing.is_empty() {
            return Err(Error::Report(vec![format!(
                "Lipsesc coloanele: {}",
                missing.join(", ")
            )]));
        }
        Ok(Table { names, rows: all })
    }

    fn cell<'a>(&self, row: &'a [String], name: &str) -> &'a str {
        self.names
            .iter()
            .position(|n| n == name)
            .and_then(|at| row.get(at))
            .map_or("", |c| c.trim())
    }
}

/// `31.12.2026` or `2026-12-31`.
fn date(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text, "%d.%m.%Y")
        .or_else(|_| NaiveDate::parse_from_str(text, "%Y-%m-%d"))
        .ok()
}

/// The row is named by its line in the file, never by what it holds.
fn bad(line: usize, what: &str) -> Error {
    Error::Report(vec![format!("Rândul {line}: {what}")])
}

fn amount(text: &str, line: usize, column: &str) -> Result<Money> {
    if text.is_empty() {
        return Ok(Money::ZERO);
    }
    text.parse().map_err(|_| {
        bad(
            line,
            &format!("valoarea din coloana {column} nu este validă"),
        )
    })
}

fn number(text: &str, line: usize, column: &str) -> Result<Option<u32>> {
    if text.is_empty() {
        return Ok(None);
    }
    text.parse()
        .map(Some)
        .map_err(|_| bad(line, &format!("numărul din coloana {column} nu este valid")))
}

pub const EMPLOYEE_COLUMNS: [&str; 4] = ["nume", "prenume", "data_angajarii", "nr_contract"];
pub const ASSET_COLUMNS: [&str; 4] = ["denumire", "cod_clasa", "data", "valoare"];

impl Ledger {
    /// Adds the employees whose contract number is new, all or none. The XML of Revisal is
    /// recognised, and its employees are told apart by CNP.
    pub fn import_employees(
        &mut self,
        actor: &Actor,
        county: &str,
        text: &str,
    ) -> Result<Imported> {
        if crate::revisal_import::is_archive(text) {
            return Err(Error::Refused(
                "Fișierul nu este text. Un fișier .rvs nu poate fi citit: exportați registrul \
                 din Revisal în format XML",
            ));
        }
        if crate::revisal_import::is_revisal(text) {
            return self.import_revisal(actor, county, text);
        }
        let table = Table::read(text, &EMPLOYEE_COLUMNS)?;
        let known: Vec<String> = self
            .employees()?
            .into_iter()
            .map(|e| e.contract_number)
            .collect();
        let mut new = Vec::new();
        let mut result = Imported::default();
        for (line, row) in (2..).zip(&table.rows) {
            let cell = |name: &str| table.cell(row, name).to_owned();
            let contract_number = cell("nr_contract");
            if known.contains(&contract_number)
                || new
                    .iter()
                    .any(|e: &Employee| e.contract_number == contract_number)
            {
                result.skipped += 1;
                continue;
            }
            if cell("nume").is_empty() || cell("prenume").is_empty() || contract_number.is_empty() {
                return Err(bad(
                    line,
                    "numele, prenumele sau numărul contractului lipsește",
                ));
            }
            let hired = date(&cell("data_angajarii"))
                .ok_or_else(|| bad(line, "data angajării nu este validă"))?;
            let contract_date = match cell("data_contract").as_str() {
                "" => None,
                text => {
                    Some(date(text).ok_or_else(|| bad(line, "data contractului nu este validă"))?)
                }
            };
            let daily = number(&cell("norma"), line, "norma")?.unwrap_or(8);
            if !(1..=8).contains(&daily) {
                return Err(bad(line, "norma este între 1 și 8 ore"));
            }
            let salary = amount(&cell("salariu"), line, "salariu")?;
            if salary.is_negative() || salary.bani() % 100 != 0 {
                return Err(bad(line, "salariul este în lei întregi"));
            }
            new.push(Employee {
                name: cell("nume"),
                first_name: cell("prenume"),
                contract_number,
                contract_date,
                hired: Some(hired),
                daily_hours: daily,
                salary,
                cnp: cell("cnp"),
                job: cell("functie"),
                cor_code: cell("cod_cor"),
                county: cell("judet"),
                city: cell("localitate"),
                street: cell("adresa"),
                ..Employee::default()
            });
        }
        // The personal codes of the file were typed elsewhere: a wrong one is asked about
        // once, not for each row.
        let confirmed = Actor {
            confirmed: true,
            ..actor.clone()
        };
        let wrong = new
            .iter()
            .filter(|e| !e.cnp.is_empty() && !crate::company::has_valid_control_digit(&e.cnp))
            .count();
        if wrong > 0 {
            actor.confirm(format!(
                "{wrong} salariați au CNP-ul greșit. Importați totuși?"
            ))?;
        }
        let tx = self.write()?;
        for employee in &new {
            self.put_employee(&tx, &confirmed, county, None, employee)?;
            result.added += 1;
        }
        log(&tx, actor, "import salariați", &result.added.to_string())?;
        tx.commit()?;
        Ok(result)
    }

    /// Adds the fixed assets of the file, all or none. An asset with the same name, date
    /// and value is taken as already there.
    pub fn import_assets(&mut self, actor: &Actor, text: &str) -> Result<Imported> {
        let table = Table::read(text, &ASSET_COLUMNS)?;
        let known: Vec<(String, Option<NaiveDate>, Money)> = self
            .assets()?
            .into_iter()
            .map(|a| (a.asset.name, a.asset.date, a.asset.value))
            .collect();
        let classes = self.asset_classes()?;
        let mut new = Vec::new();
        let mut result = Imported::default();
        for (line, row) in (2..).zip(&table.rows) {
            let cell = |name: &str| table.cell(row, name).to_owned();
            let name = cell("denumire");
            if name.is_empty() {
                return Err(bad(line, "denumirea lipsește"));
            }
            let entered =
                date(&cell("data")).ok_or_else(|| bad(line, "data intrării nu este validă"))?;
            let value = amount(&cell("valoare"), line, "valoare")?;
            if value <= Money::ZERO {
                return Err(bad(line, "valoarea de intrare trebuie să fie pozitivă"));
            }
            let class = cell("cod_clasa");
            if !classes.iter().any(|c| c.code == class && c.years.is_some()) {
                return Err(bad(line, "codul de clasă nu există sau nu are durată"));
            }
            if known.contains(&(name.clone(), Some(entered), value)) {
                result.skipped += 1;
                continue;
            }
            let remaining = match cell("val_ramasa").as_str() {
                "" => None,
                text => Some(amount(text, line, "val_ramasa")?),
            };
            let account = |name: &str| -> Result<Option<crate::account::Symbol>> {
                match cell(name).as_str() {
                    "" => Ok(None),
                    text => text.parse().map(Some).map_err(|_| {
                        bad(line, &format!("contul din coloana {name} nu este valid"))
                    }),
                }
            };
            new.push(Asset {
                number: cell("nr_inv"),
                name,
                class,
                date: Some(entered),
                value,
                document: cell("document"),
                months: number(&cell("durata_luni"), line, "durata_luni")?.unwrap_or(0),
                remaining,
                remaining_months: number(&cell("durata_ramasa"), line, "durata_ramasa")?,
                account: account("cont")?,
                depreciation_account: account("cont_amortizare")?,
                expense_account: account("cont_cheltuiala")?,
                ..Asset::default()
            });
        }
        let tx = self.write()?;
        for asset in &new {
            self.put_asset(&tx, actor, None, asset)?;
            result.added += 1;
        }
        log(&tx, actor, "import imobilizări", &result.added.to_string())?;
        tx.commit()?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_cells_and_the_separator_of_the_header() {
        let text = "\u{feff}a;b\r\n\"x;\"\"y\"\"\";2\n\n3;\"\n\"";
        assert_eq!(
            rows(text),
            [vec!["a", "b"], vec!["x;\"y\"", "2"], vec!["3", "\n"],]
        );
        assert_eq!(rows("a,b\n1,2")[1], ["1", "2"]);
    }
}
