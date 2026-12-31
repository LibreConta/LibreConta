use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use crate::idle::Idle;
use crate::ledger::{Actor, Ledger};
use crate::maintenance::{ARCHIVES, DELETED};
use crate::versions::{STEPS, renewable};
use crate::{Error, Result};

pub(crate) const LEDGER_FILE: &str = "registre.db";
/// A company with the parts of its address, which a company made before them lacks, and with
/// where it was taken over from.
const COMPANIES: &str = "SELECT c.*, coalesce(a.street, '') AS street,
    coalesce(a.number, '') AS number, coalesce(a.block, '') AS block,
    coalesce(a.staircase, '') AS staircase, coalesce(a.floor, '') AS floor,
    coalesce(a.apartment, '') AS apartment,
    coalesce(o.place, '') AS origin, coalesce(o.taken, '') AS taken
    FROM company c LEFT JOIN company_address a USING (code)
    LEFT JOIN company_origin o USING (code)";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Company {
    /// Four digits, given by the program. It is also the folder name.
    pub code: String,
    pub name: String,
    pub tax_code: String,
    pub trade_register: String,
    pub blocked: bool,
    pub caen: String,
    pub share_capital: String,
    pub county: String,
    pub city: String,
    /// The street address as every file and print shows it. It is written from the parts
    /// below when any of them is filled.
    pub address: String,
    pub street: String,
    pub number: String,
    pub block: String,
    pub staircase: String,
    pub floor: String,
    pub apartment: String,
    pub iban_1: String,
    pub bank_1: String,
    pub branch_1: String,
    pub iban_2: String,
    pub bank_2: String,
    pub branch_2: String,
    /// The database of SAGA C that it was last taken over from, and when. Only shown.
    pub origin: String,
    pub taken: String,
}

/// The first words that already say what kind of way a street is.
const WAYS: [&str; 12] = [
    "str",
    "strada",
    "bd",
    "bdul",
    "bulevardul",
    "calea",
    "aleea",
    "piața",
    "piata",
    "șos",
    "splaiul",
    "drumul",
];

/// "Str. Lunga, nr. 1, bl. A, sc. 2, et. 3, ap. 4" from the parts that are filled; empty
/// without any.
pub(crate) fn street_address(parts: [&str; 6]) -> String {
    let [street, number, block, staircase, floor, apartment] = parts.map(str::trim);
    let first: String = street
        .split([' ', '.'])
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_alphabetic())
        .collect::<String>()
        .to_lowercase();
    let street = if street.is_empty() || WAYS.contains(&first.as_str()) {
        street.to_owned()
    } else {
        format!("Str. {street}")
    };
    [
        ("", street.as_str()),
        ("nr. ", number),
        ("bl. ", block),
        ("sc. ", staircase),
        ("et. ", floor),
        ("ap. ", apartment),
    ]
    .into_iter()
    .filter(|(_, value)| !value.is_empty())
    .map(|(label, value)| format!("{label}{value}"))
    .collect::<Vec<_>>()
    .join(", ")
}

/// The classes of CAEN Rev.3, `code<TAB>name` lines after the comments.
pub const CAEN_CODES: &str = include_str!("../data/caen.tsv");

/// All companies kept in one data folder.
pub struct Companies {
    pub(crate) folder: PathBuf,
    pub(crate) conn: Connection,
    /// Opened books of companies, ready for the next request.
    pub(crate) idle: Arc<Idle>,
}

impl Companies {
    pub fn open(folder: &Path) -> Result<Self> {
        fs::create_dir_all(folder)?;
        // Salaries and identity codes: only the account that runs the program may read them.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
        }
        let conn = Connection::open(folder.join("societati.db"))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS company (
                code TEXT PRIMARY KEY, name TEXT NOT NULL, tax_code TEXT NOT NULL,
                trade_register TEXT NOT NULL, blocked INTEGER NOT NULL, caen TEXT NOT NULL,
                share_capital TEXT NOT NULL, county TEXT NOT NULL, city TEXT NOT NULL,
                address TEXT NOT NULL,
                iban_1 TEXT NOT NULL, bank_1 TEXT NOT NULL, branch_1 TEXT NOT NULL,
                iban_2 TEXT NOT NULL, bank_2 TEXT NOT NULL, branch_2 TEXT NOT NULL
            ) STRICT;
            CREATE TABLE IF NOT EXISTS company_address (
                code TEXT PRIMARY KEY, street TEXT NOT NULL, number TEXT NOT NULL,
                block TEXT NOT NULL, staircase TEXT NOT NULL, floor TEXT NOT NULL,
                apartment TEXT NOT NULL
            ) STRICT;
            CREATE TABLE IF NOT EXISTS company_origin (
                code TEXT PRIMARY KEY, place TEXT NOT NULL, taken TEXT NOT NULL
            ) STRICT;
            CREATE TABLE IF NOT EXISTS takeover_report (
                code TEXT PRIMARY KEY, report TEXT NOT NULL
            ) STRICT;",
        )?;
        Ok(Companies {
            folder: folder.to_owned(),
            conn,
            idle: Arc::default(),
        })
    }

    /// A second handle on the same companies, for long work that must not hold up the users of
    /// the first one. Both know which opened books wait.
    pub fn beside(&self) -> Result<Self> {
        Ok(Companies {
            idle: self.idle.clone(),
            ..Self::open(&self.folder)?
        })
    }

    /// The data folder.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn list(&self) -> Result<Vec<Company>> {
        let mut statement = self.conn.prepare(&format!("{COMPANIES} ORDER BY code"))?;
        let rows = statement.query_map([], from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get(&self, code: &str) -> Result<Company> {
        self.conn
            .query_row(&format!("{COMPANIES} WHERE code = ?1"), [code], from_row)
            .optional()?
            .ok_or_else(|| Error::UnknownCompany(code.to_owned()))
    }

    /// The highest code ever used. Archives and rights of a deleted company keep its code,
    /// so it is not given again.
    pub(crate) fn last_code(&self) -> Result<u32> {
        let mut codes: Vec<String> = self.list()?.into_iter().map(|c| c.code).collect();
        for folder in [ARCHIVES, DELETED] {
            let Ok(entries) = fs::read_dir(self.folder.join(folder)) else {
                continue;
            };
            for entry in entries {
                codes.push(entry?.file_name().to_string_lossy().into_owned());
            }
        }
        // A deleted company has its time after the code: `0003-20260101`.
        Ok(codes
            .iter()
            .filter_map(|c| c.split('-').next()?.parse().ok())
            .max()
            .unwrap_or(0))
    }

    /// Creates the company folder and its books. The code follows the highest one ever used.
    pub fn create(&mut self, actor: &Actor, company: &Company) -> Result<Company> {
        let company = validated(actor, company)?;
        let next = self.last_code()? + 1;
        let company = Company {
            code: format!("{next:04}"),
            ..company
        };
        let folder = self.folder.join(&company.code);
        fs::create_dir(&folder)?;
        Ledger::create(&folder.join(LEDGER_FILE))?;
        self.save(&company)?;
        self.copy_holidays(actor, &company.code)?;
        Ok(company)
    }

    pub fn update(&mut self, actor: &Actor, company: &Company) -> Result<()> {
        self.get(&company.code)?;
        self.save(&validated(actor, company)?)
    }

    pub(crate) fn save(&self, c: &Company) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO company
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                     ?16)",
            params![
                c.code,
                c.name.trim(),
                c.tax_code,
                c.trade_register,
                c.blocked,
                c.caen,
                c.share_capital,
                c.county,
                c.city,
                c.address,
                c.iban_1,
                c.bank_1,
                c.branch_1,
                c.iban_2,
                c.bank_2,
                c.branch_2
            ],
        )?;
        self.conn.execute(
            "INSERT OR REPLACE INTO company_address VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                c.code,
                c.street.trim(),
                c.number.trim(),
                c.block.trim(),
                c.staircase.trim(),
                c.floor.trim(),
                c.apartment.trim()
            ],
        )?;
        Ok(())
    }

    pub fn ledger(&self, code: &str) -> Result<Ledger> {
        let company = self.get(code)?;
        let books = self.folder.join(company.code).join(LEDGER_FILE);
        crate::repair::require_not_in_repair(&books)?;
        let mut ledger = match self.idle.take(&books) {
            Some(conn) => Ledger::around(conn),
            None => match Ledger::open(&books) {
                Err(Error::OtherVersion(version)) if renewable(version) => {
                    self.renew_books(&self.get(code)?, STEPS)?;
                    Ledger::open(&books)?
                }
                opened => opened?,
            },
        };
        ledger.conn.belongs_to(&self.idle, &books);
        ledger.set_own_tax_code(&company.tax_code);
        crate::guard::apply(&ledger)?;
        crate::guard::apply_trial(&mut ledger)?;
        Ok(ledger)
    }
}

/// The company with only the digits of its tax code, so `RO 1234` becomes `1234`.
fn validated(actor: &Actor, company: &Company) -> Result<Company> {
    if company.name.trim().is_empty() {
        return Err(Error::MissingField("Denumirea societății"));
    }
    if company.name.trim().chars().count() > 100 {
        return Err(Error::OutOfRange(
            "Denumirea societății (cel mult 100 de caractere)",
        ));
    }
    let tax_code: String = company
        .tax_code
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    if tax_code.is_empty() {
        return Err(Error::MissingField("Cod fiscal"));
    }
    if !has_valid_control_digit(&tax_code) {
        actor.confirm(format!(
            "Cifra de control a codului fiscal {tax_code} nu este corectă. Continuați?"
        ))?;
    }
    let parts = [
        &company.street,
        &company.number,
        &company.block,
        &company.staircase,
        &company.floor,
        &company.apartment,
    ];
    if parts.iter().any(|p| p.chars().count() > 100) {
        return Err(Error::OutOfRange("Sediul social"));
    }
    let composed = street_address(parts.map(String::as_str));
    Ok(Company {
        tax_code,
        address: if composed.is_empty() {
            company.address.clone()
        } else {
            composed
        },
        ..company.clone()
    })
}

/// Checks a company tax code (CUI), or a personal code (CNP) when it has 13 digits.
/// The `RO` of a VAT payer may stand in front.
pub(crate) fn has_valid_control_digit(code: &str) -> bool {
    let code = code.strip_prefix("RO").unwrap_or(code).trim_start();
    if !code.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let digits: Vec<u32> = code.chars().filter_map(|c| c.to_digit(10)).collect();
    let Some((control, body)) = digits.split_last() else {
        return false;
    };
    let weighted = |key: &[u32]| -> u32 {
        let pairs = body.iter().rev().zip(key.iter().rev());
        pairs.map(|(digit, weight)| digit * weight).sum()
    };
    let expected = match body.len() {
        1..=9 => weighted(&[7, 5, 3, 2, 1, 7, 5, 3, 2]) * 10 % 11 % 10,
        12 => match weighted(&[2, 7, 9, 1, 4, 6, 3, 5, 8, 2, 7, 9]) % 11 {
            10 => 1,
            rest => rest,
        },
        _ => return false,
    };
    *control == expected
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<Company> {
    Ok(Company {
        code: row.get("code")?,
        name: row.get("name")?,
        tax_code: row.get("tax_code")?,
        trade_register: row.get("trade_register")?,
        blocked: row.get("blocked")?,
        caen: row.get("caen")?,
        share_capital: row.get("share_capital")?,
        county: row.get("county")?,
        city: row.get("city")?,
        address: row.get("address")?,
        street: row.get("street")?,
        number: row.get("number")?,
        block: row.get("block")?,
        staircase: row.get("staircase")?,
        floor: row.get("floor")?,
        apartment: row.get("apartment")?,
        iban_1: row.get("iban_1")?,
        bank_1: row.get("bank_1")?,
        branch_1: row.get("branch_1")?,
        iban_2: row.get("iban_2")?,
        bank_2: row.get("bank_2")?,
        branch_2: row.get("branch_2")?,
        origin: row.get("origin")?,
        taken: row.get("taken")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_digits() {
        for code in ["1235", "RO1235", "RO 98765438", "1960101410019"] {
            assert!(has_valid_control_digit(code), "{code}");
        }
        for code in [
            "",
            "7",
            "1234",
            "RO",
            "RO1234",
            "12a35",
            "14399841",
            "1960101410018",
            "12345678901",
        ] {
            assert!(!has_valid_control_digit(code), "{code}");
        }
    }
}
