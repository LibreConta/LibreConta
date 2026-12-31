//! What the tax files share: counties, identity codes and the person who signs.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::Result;
use crate::ledger::{Actor, Ledger, log, put_setting};

const COUNTIES: &str = include_str!("../data/counties.tsv");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct County {
    /// ISO 3166-2:RO without `RO-`.
    pub code: &'static str,
    /// The number in RO e-Transport.
    pub number: u32,
    pub name: &'static str,
}

pub(crate) fn counties() -> &'static [County] {
    static TABLE: OnceLock<Vec<County>> = OnceLock::new();
    TABLE.get_or_init(|| {
        COUNTIES
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|line| {
                let mut fields = line.split('\t');
                Some(County {
                    code: fields.next()?,
                    number: fields.next()?.parse().ok()?,
                    name: fields.next()?,
                })
            })
            .collect()
    })
}

/// Lower case without Romanian marks and punctuation, to compare typed names.
pub(crate) fn plain(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .filter_map(|c| match c {
            'ă' | 'â' => Some('a'),
            'î' => Some('i'),
            'ș' | 'ş' => Some('s'),
            'ț' | 'ţ' => Some('t'),
            c if c.is_alphanumeric() => Some(c),
            _ => None,
        })
        .collect()
}

/// The county of a typed code (`CJ`, `RO-CJ`) or name.
pub(crate) fn county(text: &str) -> Option<County> {
    let wanted = plain(text);
    let wanted = wanted.strip_prefix("judetul").unwrap_or(&wanted);
    let wanted = match wanted.strip_prefix("ro") {
        Some(rest) if rest.len() <= 2 && !rest.is_empty() => rest,
        _ => wanted,
    };
    let wanted = if wanted == "municipiulbucuresti" {
        "bucuresti"
    } else {
        wanted
    };
    counties()
        .iter()
        .find(|c| plain(c.code) == wanted || plain(c.name) == wanted)
        .copied()
}

/// The sector of an address in Bucharest.
pub(crate) fn sector(texts: &[&str]) -> Option<u8> {
    texts.iter().find_map(|text| {
        let plain = plain(text);
        let (_, after) = plain.split_once("sector")?;
        let after = after.strip_prefix("ul").unwrap_or(after);
        let digit = after.chars().next()?.to_digit(10)?;
        u8::try_from(digit).ok().filter(|d| (1..=6).contains(d))
    })
}

/// The digits of a tax code, without the country.
pub(crate) fn digits(tax_code: &str) -> String {
    tax_code.chars().filter(char::is_ascii_digit).collect()
}

/// The person who signs the files, and how to reach the company.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Declarant {
    pub last_name: String,
    pub first_name: String,
    pub function: String,
    pub phone: String,
    pub email: String,
}

const FIELDS: [&str; 5] = [
    "declarant_last",
    "declarant_first",
    "declarant_function",
    "declarant_phone",
    "declarant_email",
];

impl Ledger {
    /// The saved declarant, or else the signatory of the payroll.
    pub fn declarant(&self) -> Result<Declarant> {
        let mut values: [String; 5] = Default::default();
        for (value, key) in values.iter_mut().zip(FIELDS) {
            *value = self.setting(key)?.unwrap_or_default();
        }
        let [last_name, first_name, function, phone, email] = values;
        let mut declarant = Declarant {
            last_name,
            first_name,
            function,
            phone,
            email,
        };
        if declarant.last_name.is_empty() {
            let signatory = self.payroll_settings()?.representative;
            declarant.last_name = signatory.name;
            declarant.first_name = signatory.first_name;
            declarant.function = signatory.function;
        }
        Ok(declarant)
    }

    pub fn save_declarant(&mut self, actor: &Actor, declarant: &Declarant) -> Result<()> {
        let tx = self.write()?;
        let values = [
            &declarant.last_name,
            &declarant.first_name,
            &declarant.function,
            &declarant.phone,
            &declarant.email,
        ];
        for (key, value) in FIELDS.iter().zip(values) {
            put_setting(&tx, key, value.trim())?;
        }
        log(&tx, actor, "date declarant", &declarant.last_name)?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn counties_are_found_by_code_or_name() {
        assert_eq!(counties().len(), 42);
        for text in ["CJ", "ro-cj", "Cluj", "  cluj ", "Județul Cluj"] {
            assert_eq!(county(text).unwrap().code, "CJ", "{text}");
        }
        assert_eq!(county("Satu-Mare").unwrap().number, 30);
        assert_eq!(county("Municipiul București").unwrap().code, "B");
        assert_eq!(county("bistrita nasaud").unwrap().code, "BN");
        for text in ["", "XX", "Cluj-Napoca", "ro"] {
            assert!(county(text).is_none(), "{text}");
        }
        assert_eq!(sector(&["Bucuresti", "str. A, Sector 3"]), Some(3));
        assert_eq!(sector(&["SECTOR1"]), Some(1));
        assert_eq!(sector(&["sectorul 6"]), Some(6));
        assert_eq!(sector(&["sector 7", "Sectorului"]), None);
    }
}
