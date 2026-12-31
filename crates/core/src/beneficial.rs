//! The data of the declaration of beneficial owners (Law 129/2019 art. 56) in the fields of
//! the forms of ONRC: "Formular nr. 3" for the counter (the former 6) and "nr. 3a" with a
//! private signature, to send online (the former 6A).
//!
//! The owners are the natural persons with more than 25% of "Acționari" (art. 4 alin. (2)
//! lit. a) pct. 1; the reference program takes 25% too) and those marked for another way of control. When
//! there is none, the administrators are declared under pct. 2.

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::company::Company;
use crate::ledger::{Actor, Ledger, log};
use crate::shareholder::Shareholder;
use crate::{Error, Result};

/// The ways of control that the forms offer, art. 4 alin. (2).
pub const CONTROL: [&str; 6] = ["a1", "a2", "d1", "d2", "d3", "d4"];

/// What the form asks of a beneficial owner besides the data of the shareholder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OwnerDetails {
    pub shareholder: i64,
    pub birth_date: Option<NaiveDate>,
    pub birth_city: String,
    /// County, sector or country of birth.
    pub birth_region: String,
    pub control: Vec<String>,
    pub description: String,
}

/// What the form asks once, kept for the next year.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FormData {
    /// "de pe lângă Tribunalul ...".
    pub court: String,
    pub euid: String,
    pub contact_name: String,
    pub contact_email: String,
    pub contact_phone: String,
    /// Empty when the legal representative files himself.
    pub proxy_name: String,
    pub proxy_first_name: String,
    pub proxy_id: String,
    pub proxy_cnp: String,
    pub proxy_document: String,
    /// The shareholders who control the company in another way than by their share, as
    /// numbers of their records.
    pub others: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Owner {
    pub person: Shareholder,
    pub details: OwnerDetails,
}

#[derive(Debug, Clone, Serialize)]
pub struct Declaration {
    pub company: Company,
    pub form: FormData,
    pub owners: Vec<Owner>,
    /// The natural persons that could be marked as owners for another way of control.
    pub candidates: Vec<Shareholder>,
    /// The first administrator, who declares.
    pub representative: Option<Shareholder>,
    /// What the form needs and the data do not say yet.
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeclarationInput {
    pub form: FormData,
    pub owners: Vec<OwnerDetails>,
}

/// The day of birth that a CNP holds. Residents and foreigners do not give their century.
fn birth_of(cnp: &str) -> Option<NaiveDate> {
    if cnp.len() != 13 || !cnp.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let century = match &cnp[..1] {
        "1" | "2" => 1900,
        "3" | "4" => 1800,
        "5" | "6" => 2000,
        _ => return None,
    };
    let number = |at: usize| cnp[at..at + 2].parse::<u32>().ok();
    let year = century + i32::try_from(number(1)?).ok()?;
    NaiveDate::from_ymd_opt(year, number(3)?, number(5)?)
}

impl Ledger {
    fn owner_details(&self, person: &Shareholder) -> Result<OwnerDetails> {
        let stored = self
            .conn
            .query_row(
                "SELECT birth_date, birth_city, birth_region, control, description
                 FROM beneficial_owner WHERE shareholder = ?1",
                [person.id],
                |r| {
                    Ok(OwnerDetails {
                        shareholder: person.id,
                        birth_date: r.get(0)?,
                        birth_city: r.get(1)?,
                        birth_region: r.get(2)?,
                        control: r
                            .get::<_, String>(3)?
                            .split_whitespace()
                            .map(str::to_owned)
                            .collect(),
                        description: r.get(4)?,
                    })
                },
            )
            .optional()?;
        let mut details = stored.unwrap_or(OwnerDetails {
            shareholder: person.id,
            ..OwnerDetails::default()
        });
        details.birth_date = details.birth_date.or_else(|| birth_of(&person.tax_code));
        Ok(details)
    }

    pub fn beneficial_declaration(&self, company: &Company) -> Result<Declaration> {
        let all = self.shareholders()?;
        let representative = all
            .iter()
            .find(|s| s.administrator && !s.legal_person)
            .cloned();
        let (persons, by_position) = self.declared_owners()?;
        let candidates = all
            .into_iter()
            .filter(|s| !s.legal_person && (by_position || persons.iter().all(|p| p.id != s.id)))
            .collect();
        let mut missing = Vec::new();
        let mut owners = Vec::new();
        for person in persons {
            let mut details = self.owner_details(&person)?;
            if details.control.is_empty() {
                details
                    .control
                    .push(if by_position { "a2" } else { "a1" }.to_owned());
            }
            let name = format!("{} {}", person.name, person.first_name);
            for (empty, what) in [
                (details.birth_date.is_none(), "data nașterii"),
                (details.birth_city.is_empty(), "locul nașterii"),
                (person.tax_code.is_empty(), "CNP"),
                (person.id_series.is_empty(), "actul de identitate"),
                (person.citizenship.is_empty(), "cetățenia"),
                (person.city.is_empty(), "localitatea de domiciliu"),
            ] {
                if empty {
                    missing.push(format!("{}: completați {what}", name.trim()));
                }
            }
            owners.push(Owner { person, details });
        }
        let form: FormData = self.stored("beneficial.")?;
        if owners.is_empty() {
            missing.push("Nu există asociați cu peste 25% și niciun administrator".to_owned());
        }
        for (empty, what) in [
            (representative.is_none(), "administratorul din Acționari"),
            (
                company.trade_register.is_empty(),
                "numărul de ordine din registrul comerțului al societății",
            ),
            (form.euid.is_empty(), "EUID"),
            (form.court.is_empty(), "tribunalul"),
        ] {
            if empty {
                missing.push(format!("Completați {what}"));
            }
        }
        Ok(Declaration {
            company: company.clone(),
            form,
            owners,
            candidates,
            representative,
            missing,
        })
    }

    pub fn save_beneficial_declaration(
        &mut self,
        actor: &Actor,
        input: &DeclarationInput,
    ) -> Result<()> {
        let known: Vec<i64> = self.shareholders()?.iter().map(|s| s.id).collect();
        for owner in &input.owners {
            if !known.contains(&owner.shareholder) {
                return Err(Error::UnknownRecord("Asociatul"));
            }
            if owner.control.iter().any(|c| !CONTROL.contains(&c.as_str())) {
                return Err(Error::OutOfRange("Modalitatea de control"));
            }
            let texts = [&owner.birth_city, &owner.birth_region, &owner.description];
            if texts.iter().any(|t| t.chars().count() > 500) {
                return Err(Error::OutOfRange("Date despre beneficiar"));
            }
            if let Some(day) = owner.birth_date {
                crate::ledger::check_day(day)?;
            }
        }
        let tx = self.write()?;
        for owner in &input.owners {
            tx.execute(
                "INSERT OR REPLACE INTO beneficial_owner VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    owner.shareholder,
                    owner.birth_date,
                    owner.birth_city.trim(),
                    owner.birth_region.trim(),
                    owner.control.join(" "),
                    owner.description.trim()
                ],
            )?;
        }
        log(&tx, actor, "date beneficiari reali", "")?;
        tx.commit()?;
        self.store(
            actor,
            "beneficial.",
            &input.form,
            "declarație beneficiari reali",
            &[],
        )
    }
}
