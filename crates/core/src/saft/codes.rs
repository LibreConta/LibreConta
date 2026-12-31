//! The ANAF code tables of the SAF-T file and the rules that pick a VAT tax code from
//! the document of an entry.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use chrono::NaiveDate;
use serde::Serialize;

use crate::account::Symbol;
use crate::document::Deductibility;

const ACCOUNTS: &str = include_str!("../../data/saft/accounts.tsv");
const TAX_CODES: &str = include_str!("../../data/saft/tax-codes.tsv");

/// The tax type of value added tax.
pub(crate) const VAT: &str = "300";
pub(crate) const NO_TAX: &str = "000";
pub(crate) const NO_CODE: &str = "000000";
/// VAT closing entries.
pub(crate) const CLOSING: &str = "380200";

#[derive(Debug, Clone, Serialize)]
pub struct TaxCode {
    pub code: &'static str,
    /// The sheet of the ANAF list, for example `Livrari`.
    pub group: &'static str,
    pub rate: &'static str,
    pub name: &'static str,
}

impl TaxCode {
    pub(crate) fn tax_type(&self) -> &'static str {
        // Codes of taxes withheld at source start with their tax type.
        if self.group == "WHT" {
            &self.code[..3]
        } else {
            VAT
        }
    }
}

fn lines(data: &'static str) -> impl Iterator<Item = &'static str> {
    data.lines().filter(|l| !l.starts_with('#'))
}

pub(crate) static CODES: LazyLock<HashMap<&'static str, TaxCode>> = LazyLock::new(|| {
    lines(TAX_CODES)
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let code = TaxCode {
                code: fields.next()?,
                group: fields.next()?,
                rate: fields.next()?,
                name: fields.next()?,
            };
            Some((code.code, code))
        })
        .collect()
});

pub fn tax_codes() -> Vec<&'static TaxCode> {
    let mut codes: Vec<_> = CODES.values().collect();
    codes.sort_by_key(|c| c.code);
    codes
}

/// The chart of accounts for companies, as the SAF-T file knows it.
pub(crate) struct Chart {
    pub names: HashMap<&'static str, &'static str>,
    /// Grade 1 accounts that have grade 2 accounts, so entries may not use them.
    pub split: HashSet<&'static str>,
}

pub(crate) static CHART: LazyLock<Chart> = LazyLock::new(|| {
    let names: HashMap<_, _> = lines(ACCOUNTS).filter_map(|l| l.split_once('\t')).collect();
    // 6351 holds only the tax of some sectors; every other tax stays on 635 itself.
    let split = names
        .keys()
        .filter(|code| code.len() == 4)
        .map(|code| &code[..3])
        .filter(|code| *code != "635")
        .collect();
    Chart { names, split }
});

impl Chart {
    /// `AccountID`: ANAF's guide of D406 (section 2.1) asks for the analytic account, as
    /// `44260001`, and checks its first three or four characters. An analytic with letters
    /// cannot be written as a number, so it is reported on the account of the list, like one
    /// whose digits would read as another account of the list.
    pub(crate) fn id(&self, symbol: &Symbol) -> Option<String> {
        let synthetic = symbol.synthetic();
        let known = self.map(synthetic)?;
        let Some(analytic) = symbol.as_str().strip_prefix(synthetic) else {
            return Some(known.to_owned());
        };
        let digits: String = analytic.chars().filter(|c| *c != '.').collect();
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Some(known.to_owned());
        }
        let id = format!("{synthetic}{digits}");
        let misread = synthetic.len() == 3 && self.names.contains_key(&id[..4]);
        Some(if misread {
            format!("{synthetic}0{digits}")
        } else {
            id
        })
    }

    /// The account of the list that stands for an account of the company.
    pub(crate) fn map(&self, synthetic: &str) -> Option<&'static str> {
        self.names
            .get_key_value(synthetic)
            .or_else(|| self.names.get_key_value(synthetic.get(..3)?))
            .map(|(&code, _)| code)
    }
}

/// What the choice of a VAT code depends on.
pub(crate) struct Facts<'a> {
    pub purchase: bool,
    pub kind: &'a str,
    pub cash_vat: bool,
    /// Hundredths of a percent.
    pub rate: i64,
    pub country: &'a str,
    pub date: NaiveDate,
}

const EU: [&str; 26] = [
    "AT", "BE", "BG", "CY", "CZ", "DE", "DK", "EE", "ES", "FI", "FR", "GR", "HR", "HU", "IE", "IT",
    "LT", "LU", "LV", "MT", "NL", "PL", "PT", "SE", "SI", "SK",
];

pub(crate) fn in_eu(country: &str) -> bool {
    EU.contains(&country)
}

/// The VAT code, or why the program cannot tell it. A purchase with half or no deduction
/// takes the codes of those cases through [`deductibility_codes`].
pub(crate) fn vat_code(facts: &Facts<'_>) -> Result<String, &'static str> {
    let home = facts.country == "RO";
    // The index of the rate inside a family of purchase codes.
    let index = |own: [u8; 2]| match facts.rate {
        1_900 => Ok(1),
        900 => Ok(2),
        500 => Ok(3),
        2_100 => Ok(own[0]),
        1_100 => Ok(own[1]),
        _ => Err("cota de TVA nu are cod în nomenclator"),
    };
    let code = if facts.purchase {
        match facts.kind {
            "U" | "H" => return Err("regimul marjei de profit"),
            "n" => "308302".to_owned(),
            "T" if home => format!("3009{:02}", index([6, 7])?),
            "T" => {
                return Err(
                    "taxare inversă de la un furnizor din afara țării: bunuri sau servicii",
                );
            }
            _ if facts.rate == 0 => "308302".to_owned(),
            _ if !home => return Err("TVA pe o factură de la un furnizor din afara țării"),
            _ if facts.cash_vat => format!("3013{:02}", index([5, 6])?),
            _ => format!("3011{:02}", index([4, 5])?),
        }
    } else {
        let code = match facts.kind {
            "U" | "H" => return Err("regimul marjei de profit"),
            "n" => "310324",
            "D" => "310341",
            "d" => "310342",
            "T" if home => "310312",
            "T" => return Err("taxare inversă către un client din afara țării"),
            "S" if home => "310314",
            "S" if in_eu(facts.country) => {
                return Err("scutire către un client din UE: livrare de bunuri sau serviciu");
            }
            "S" => "310313",
            _ => match (facts.rate, facts.cash_vat) {
                (0, _) => return Err("vânzare fără TVA: cu sau fără drept de deducere"),
                (2_100, false) => "310344",
                (1_100, false) => "310351",
                // The 9% of Law 141/2025 art. III is only for some homes.
                (900, false)
                    if facts.date < NaiveDate::from_ymd_opt(2025, 8, 1).unwrap_or_default() =>
                {
                    "310310"
                }
                (900, false) => "310357",
                (1_900, false) => "310309",
                (500, false) => "310311",
                (2_100, true) => "310350",
                (1_100, true) => "310354",
                (1_900, true) => "310335",
                (900, true) => "310336",
                (500, true) => "310337",
                _ => return Err("cota de TVA nu are cod în nomenclator"),
            },
        };
        code.to_owned()
    };
    Ok(code)
}

/// The code of a purchase whose VAT is deducted by the pro-rata: the sheet
/// `Achizitii baserate`. What has no VAT has nothing to deduct.
pub(crate) fn pro_rata_code(kind: &str, rate: i64, code: String) -> String {
    if matches!(kind, "P" | "I") && rate > 0 {
        format!("36{}", &code[2..])
    } else {
        code
    }
}

/// Whether the pro-rata of the company goes with a code, as its `BaseRate`.
pub(crate) fn follows_pro_rata(code: &str) -> bool {
    ["32", "36"].iter().any(|family| code.starts_with(family))
}

/// The codes of a purchase by its right to deduct, with the parts of the VAT for each.
pub(crate) fn deductibility_codes(code: &str, deductibility: Deductibility) -> Vec<String> {
    let family = |prefix: &str| format!("{prefix}{}", &code[2..]);
    match deductibility {
        Deductibility::Full => vec![code.to_owned()],
        Deductibility::NonDeductible => vec![family("35")],
        Deductibility::Half => vec![family("34"), family("39")],
    }
}

/// VAT that is not yet due: cash VAT and delivery notes.
pub(crate) fn not_due(rate: i64) -> Option<&'static str> {
    Some(match rate {
        1_900 => "380101",
        900 => "380102",
        500 => "380103",
        2_100 => "380106",
        1_100 => "380107",
        _ => return None,
    })
}

/// The UN/ECE code of a unit and its name.
pub(crate) fn unit_code(unit: &str) -> Option<(&'static str, &'static str)> {
    let unit = if unit.trim().is_empty() { "BUC" } else { unit };
    let code = crate::efactura::unit_code(unit)?;
    let named = |(_, c, name): &(&str, &str, &str)| *c == code && !name.is_empty();
    crate::efactura::units()
        .find(named)
        .map(|(_, code, name)| (code, name))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn every_rule_gives_a_code_of_the_anaf_list() {
        let date = "2026-02-01".parse().unwrap();
        for purchase in [true, false] {
            for kind in [
                "", "B", "C", "T", "e", "n", "S", "D", "d", "M", "L", "O", "Z", "R", "f",
            ] {
                for cash_vat in [false, true] {
                    for rate in [0, 500, 900, 1_100, 1_900, 2_100] {
                        for country in ["RO", "DE", "US"] {
                            let facts = Facts {
                                purchase,
                                kind,
                                cash_vat,
                                rate,
                                country,
                                date,
                            };
                            let Ok(code) = vat_code(&facts) else { continue };
                            assert!(CODES.contains_key(code.as_str()), "{code} {kind} {rate}");
                            if purchase && rate > 0 && code != "308302" {
                                for d in [Deductibility::NonDeductible, Deductibility::Half] {
                                    for code in deductibility_codes(&code, d) {
                                        assert!(CODES.contains_key(code.as_str()), "{code}");
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        for rate in [500, 900, 1_100, 1_900, 2_100] {
            assert!(CODES.contains_key(not_due(rate).unwrap()));
            let plain = vat_code(&Facts {
                purchase: true,
                kind: "P",
                cash_vat: false,
                rate,
                country: "RO",
                date,
            });
            let code = pro_rata_code("P", rate, plain.unwrap());
            assert!(CODES.contains_key(code.as_str()), "{code}");
        }
        assert!(CODES.contains_key(CLOSING));
    }

    #[test]
    fn accounts_map_to_the_list_of_companies() {
        assert_eq!(CHART.map("401"), Some("401"));
        assert_eq!(CHART.map("5121"), Some("5121"));
        assert_eq!(CHART.map("999"), None);
        assert!(CHART.split.contains("512"));
        assert!(!CHART.split.contains("635"));
        for (symbol, id) in [
            ("4111.00001", "411100001"),
            ("401.00001", "40100001"),
            ("4426", "4426"),
            // 512.1 is not 5121, and letters are no number.
            ("512.1", "51201"),
            ("446.CV", "446"),
        ] {
            let symbol = symbol.parse().unwrap();
            assert_eq!(CHART.id(&symbol).as_deref(), Some(id));
        }
    }
}
