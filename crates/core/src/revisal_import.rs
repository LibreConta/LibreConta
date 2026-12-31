//! Employees from the XML of the old register, Revisal: `XmlReport` with
//! `Salariati/Salariat/Contracte/Contract`, as the schemas and the technical specification
//! of Inspecția Muncii describe it (version 6.0.9, <http://www.inspectiamuncii.ro/reges>,
//! read 28.12.2026). One employee has one contract here: the one in force, or else the
//! last one that ended.
//!
//! The file holds personal codes, so a record is named by its position and nothing else.

use std::collections::{BTreeMap, HashSet};

use chrono::NaiveDate;

use crate::company::has_valid_control_digit;
use crate::employee::{Employee, whole_lei};
use crate::fiscal::{county, plain};
use crate::import_file::{FILE_LIMIT, cut};
use crate::ledger::{Actor, Ledger, check_day, log};
use crate::localities::{locality_of, nationalities};
use crate::money::Money;
use crate::people_import::Imported;
use crate::reges::{CHOICES, RegesData, RegesRecord};
use crate::xml::Node;
use crate::{Error, Result};

const MOST: usize = 5_000;

pub(crate) fn is_revisal(text: &str) -> bool {
    let start = text.trim_start_matches('\u{feff}').trim_start();
    start.starts_with('<') && cut(start, 600).contains("XmlReport")
}

/// The archive that Revisal sends (`.rvs`) is not text, and its inside is not published.
pub(crate) fn is_archive(text: &str) -> bool {
    text.starts_with("PK\u{3}\u{4}") || text.contains('\0')
}

/// What one `Salariat` gives, and what the user should check in it.
struct Found {
    employee: Employee,
    register: RegesData,
    checks: Vec<&'static str>,
    /// Contracts of the person that are not taken.
    other_contracts: usize,
}

/// The `i:type` of an element, without its prefix.
fn type_of(node: &Node) -> &str {
    node.attributes
        .iter()
        .find(|(name, _)| name == "type" || name.ends_with(":type"))
        .map_or("", |(_, value)| {
            value.rsplit(':').next().unwrap_or_default()
        })
}

/// The day of `2015-01-03T00:00:00`.
fn day(text: &str) -> Option<NaiveDate> {
    let day = NaiveDate::parse_from_str(text.get(..10)?, "%Y-%m-%d").ok()?;
    check_day(day).ok().map(|()| day)
}

/// The end of a contract that is over: the day it ends, or the day it moved away.
fn end_of(contract: &Node) -> Option<&str> {
    let state = contract.child("StareCurenta")?;
    match type_of(state) {
        "ContractStareIncetare" => Some(state.value("DataIncetare")),
        "ContractStareMutare" => Some(state.value("DataMutare")),
        "" => Some(state.value("DataIncetare")).filter(|d| !d.is_empty()),
        _ => None,
    }
}

/// Hours a day, or else hours a month, from `TimpMunca`.
fn norm(
    time: &Node,
    checks: &mut Vec<&'static str>,
) -> std::result::Result<(u32, u32), &'static str> {
    const BAD: &str = "norma nu dă un număr întreg de ore";
    let written = time.value("Durata");
    // A whole number, which the schema writes as a fraction.
    let hours: Option<u32> = written.strip_suffix(".0").unwrap_or(written).parse().ok();
    let daily = |hours: Option<u32>| hours.filter(|h| (1..=8).contains(h));
    Ok(match time.value("Norma") {
        "NormaIntreaga840" => (8, 0),
        "NormaIntreaga630" => (6, 0),
        "NormaIntreagaLegiSpeciale" => match daily(hours) {
            Some(hours) => (hours, 0),
            None => {
                checks.push("normă întreagă după legi speciale, luată ca 8 ore: verificați");
                (8, 0)
            }
        },
        "TimpOUG132" => {
            checks.push("normă redusă după OUG 132/2020, luată ca 8 ore: verificați");
            (8, 0)
        }
        "TimpPartial" => match time.value("IntervalTimp") {
            "OrePeLuna" => (0, hours.filter(|h| (1..=744).contains(h)).ok_or(BAD)?),
            "OrePeSaptamana" => {
                let week = hours.filter(|h| h % 5 == 0).ok_or(BAD)?;
                (daily(Some(week / 5)).ok_or(BAD)?, 0)
            }
            interval => {
                if interval.is_empty() {
                    checks.push("timp parțial fără interval, luat ca ore pe zi: verificați");
                }
                (daily(hours).ok_or(BAD)?, 0)
            }
        },
        _ => return Err("norma lipsește sau nu este cunoscută"),
    })
}

/// A value of the file when the register knows it.
fn listed(field: &str, value: &str) -> String {
    let known = CHOICES
        .iter()
        .any(|(name, values)| *name == field && values.contains(&value));
    if known {
        value.to_owned()
    } else {
        String::new()
    }
}

fn read(person: &Node) -> std::result::Result<Found, &'static str> {
    let text = |path: &str| person.value(path).to_owned();
    let (name, first_name) = (text("Nume"), text("Prenume"));
    if name.is_empty() || first_name.is_empty() {
        return Err("numele sau prenumele lipsește");
    }
    let contracts: Vec<&Node> = person
        .child("Contracte")
        .into_iter()
        .flat_map(|c| c.all("Contract"))
        // A struck contract was written by mistake.
        .filter(|c| c.value("Radiat") != "true")
        .collect();
    let contract = contracts
        .iter()
        .max_by_key(|c| {
            (
                end_of(c).is_none(),
                day(c.value("DataInceputContract")),
                day(c.value("DataContract")),
            )
        })
        .ok_or("nu are niciun contract neradiat")?;
    let number = contract.value("NumarContract").to_owned();
    if number.is_empty() {
        return Err("numărul contractului lipsește");
    }
    let hired = day(contract.value("DataInceputContract"))
        .ok_or("data de început a contractului lipsește sau nu este validă")?;
    let contract_date = match contract.value("DataContract") {
        "" => None,
        written => Some(day(written).ok_or("data contractului nu este validă")?),
    };
    // A contract ends on the day after the last day of work, as in the messages of REGES.
    let last_day = match end_of(contract) {
        None => None,
        Some(written) => Some(
            day(written)
                .and_then(|d| d.pred_opt())
                .ok_or("contractul este încetat, dar data încetării lipsește")?
                .max(hired),
        ),
    };
    let salary: Money = contract
        .value("Salariu")
        .parse()
        .ok()
        .filter(|s| whole_lei(*s, "Salariu brut").is_ok())
        .ok_or("salariul nu este un număr de lei întregi")?;
    let mut checks = Vec::new();
    let time = contract
        .child("TimpMunca")
        .ok_or("norma lipsește sau nu este cunoscută")?;
    let (daily_hours, monthly_hours) = norm(time, &mut checks)?;
    // What the program does not take over, and the payroll needs.
    match contract.child("StareCurenta").map(type_of) {
        Some("ContractStareSuspendare") => {
            checks.push("contract suspendat în Revisal: introduceți suspendarea în program");
        }
        Some("ContractStareDetasare") => {
            checks.push("contract detașat în Revisal: verificați salarizarea");
        }
        _ => {}
    }
    if contract.at("SporuriSalariu/Spor").is_some() {
        checks.push("sporurile din Revisal nu sunt preluate: introduceți-le în program");
    }

    let place = person
        .value("Localitate/CodSiruta")
        .parse()
        .ok()
        .and_then(locality_of);
    let (home_county, city) = match place {
        Some((code, city)) => (
            county(code).map_or(code, |c| c.name).to_owned(),
            city.to_owned(),
        ),
        None => (String::new(), String::new()),
    };
    let mut employee = Employee {
        name,
        first_name,
        cnp: text("Cnp"),
        street: text("Adresa"),
        county: home_county,
        city,
        contract_number: number,
        contract_date,
        hired: Some(hired),
        last_day,
        salary,
        daily_hours,
        monthly_hours,
        cor_code: contract.value("Cor/Cod").to_owned(),
        ..Employee::default()
    };
    let duration = listed("duration", contract.value("TipDurata"));
    let mut register = RegesData {
        contract_type: listed("contract_type", contract.value("TipContract")),
        end_date: day(contract.value("DataSfarsitContract")).filter(|_| duration == "Determinata"),
        end_exception: listed("end_exception", contract.value("ExceptieDataSfarsit")),
        norm: listed("norm", time.value("Norma")),
        work_time: listed("work_time", time.value("Repartizare")),
        interval: listed("interval", time.value("IntervalTimp")),
        duration,
        ..RegesData::default()
    };
    let nationality = person.value("Nationalitate/Nume");
    if !nationality.is_empty() && plain(nationality) != "romania" {
        nationality.clone_into(&mut employee.nationality);
        if let Some(known) = nationalities()
            .into_iter()
            .find(|n| plain(n) == plain(nationality))
        {
            known.clone_into(&mut register.nationality);
        }
    }
    Ok(Found {
        employee,
        register,
        checks,
        other_contracts: contracts.len() - 1,
    })
}

/// `…: pozițiile 2, 5, 9.`, with at most twenty of them.
fn positions(places: &[usize]) -> String {
    let shown: Vec<String> = places.iter().take(20).map(ToString::to_string).collect();
    let more = places.len().saturating_sub(shown.len());
    let and = if more == 0 {
        String::new()
    } else {
        format!(" și încă {more}")
    };
    format!("{}{and}", shown.join(", "))
}

impl Ledger {
    /// Adds the employees of a Revisal file whose CNP is new, all or none. A record that
    /// cannot be taken is named by its position in the notes.
    pub(crate) fn import_revisal(
        &mut self,
        actor: &Actor,
        county: &str,
        text: &str,
    ) -> Result<Imported> {
        if text.len() > FILE_LIMIT {
            return Err(Error::Refused("Fișierul depășește 5 MB"));
        }
        let root = crate::xml::parse(text.trim_start_matches('\u{feff}').trim().as_bytes())?;
        let people: Vec<&Node> = match root.child("Salariati") {
            Some(list) if root.name == "XmlReport" => list.all("Salariat").collect(),
            _ => Vec::new(),
        };
        if people.is_empty() {
            return Err(Error::Refused("Fișierul Revisal nu are salariați"));
        }
        if people.len() > MOST {
            return Err(Error::Refused("Fișierul are peste 5000 de salariați"));
        }
        let known = self.employees()?;
        let mut codes: HashSet<String> = known
            .iter()
            .map(|e| e.cnp.clone())
            .filter(|c| !c.is_empty())
            .collect();
        let mut numbers: HashSet<String> = known.into_iter().map(|e| e.contract_number).collect();
        let mut result = Imported::default();
        let mut new = Vec::new();
        // What to tell the user, with the positions it is about.
        let mut told: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        let mut older = 0;
        for (position, person) in (1..).zip(people) {
            let cnp = person.value("Cnp");
            if !cnp.is_empty() && codes.contains(cnp) {
                result.skipped += 1;
                continue;
            }
            let found = match read(person) {
                Ok(found) => found,
                Err(why) => {
                    told.entry(why).or_default().push(position);
                    continue;
                }
            };
            // The program keeps one employee for each number of a contract.
            if !numbers.insert(found.employee.contract_number.clone()) {
                told.entry("numărul contractului este deja al altui salariat")
                    .or_default()
                    .push(position);
                continue;
            }
            if !found.employee.cnp.is_empty() {
                codes.insert(found.employee.cnp.clone());
            }
            for check in &found.checks {
                told.entry(check).or_default().push(position);
            }
            older += found.other_contracts;
            new.push(found);
        }
        let wrong = new
            .iter()
            .map(|f| &f.employee.cnp)
            .filter(|c| !c.is_empty() && (c.len() != 13 || !has_valid_control_digit(c)))
            .count();
        if wrong > 0 {
            actor.confirm(format!(
                "{wrong} salariați au CNP-ul greșit. Importați totuși?"
            ))?;
        }
        let confirmed = Actor {
            confirmed: true,
            ..actor.clone()
        };
        let tx = self.write()?;
        for found in new {
            let saved = self.put_employee(&tx, &confirmed, county, None, &found.employee)?;
            self.put_reges_record(&RegesRecord {
                employee: saved.id,
                data: found.register,
                ..RegesRecord::default()
            })?;
            result.added += 1;
        }
        log(&tx, actor, "import Revisal", &result.added.to_string())?;
        tx.commit()?;
        result.notes = told
            .into_iter()
            .map(|(what, places)| format!("Poziția în fișier {}: {what}.", positions(&places)))
            .collect();
        if older > 0 {
            result.notes.push(format!(
                "Alte contracte ale acelorași salariați, nepreluate: {older}."
            ));
        }
        Ok(result)
    }
}
