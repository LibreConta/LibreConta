//! Files for the bank: a neutral CSV and the ISO 20022 credit transfer
//! `pain.001.001.09`, in lei.

use chrono::{NaiveDate, NaiveDateTime};
use serde::Serialize;

use crate::money::Money;
use crate::xml::Writer;
use crate::{Error, Result};

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Transfer {
    pub name: String,
    pub iban: String,
    pub amount: Money,
    pub details: String,
    /// Of an employee, for the salary files of the banks that ask for it.
    pub cnp: String,
    /// `Nr. de evidență a plății` of a payment to the Treasury.
    pub evidence: String,
}

/// The account a batch is paid from.
#[derive(Debug, Clone)]
pub struct Debtor<'a> {
    pub name: &'a str,
    pub iban: &'a str,
}

/// An IBAN without spaces, in capitals, when its check digits are right (ISO 13616).
pub fn iban(text: &str) -> Option<String> {
    let code: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if !(15..=34).contains(&code.len()) || !code.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    if code.starts_with("RO") && code.len() != 24 {
        return None;
    }
    let rearranged = code.get(4..)?.chars().chain(code.get(..4)?.chars());
    let mut rest = 0_u32;
    for c in rearranged {
        let value = c.to_digit(36)?;
        rest = (rest * if value > 9 { 100 } else { 10 } + value) % 97;
    }
    (rest == 1).then_some(code)
}

/// The characters that SEPA accepts, so that no bank refuses a name with diacritics.
pub(crate) fn latin(text: &str, limit: usize) -> String {
    let plain: String = text
        .chars()
        .map(|c| match c {
            'ă' | 'â' => 'a',
            'Ă' | 'Â' => 'A',
            'î' => 'i',
            'Î' => 'I',
            'ș' | 'ş' => 's',
            'Ș' | 'Ş' => 'S',
            'ț' | 'ţ' => 't',
            'Ț' | 'Ţ' => 'T',
            // Hungarian, German and other names of Romania's partners and employees.
            'á' | 'à' | 'ä' => 'a',
            'Á' | 'À' | 'Ä' => 'A',
            'é' | 'è' | 'ë' => 'e',
            'É' | 'È' | 'Ë' => 'E',
            'í' => 'i',
            'Í' => 'I',
            'ó' | 'ö' | 'ő' | 'ô' => 'o',
            'Ó' | 'Ö' | 'Ő' | 'Ô' => 'O',
            'ú' | 'ü' | 'ű' => 'u',
            'Ú' | 'Ü' | 'Ű' => 'U',
            'ç' => 'c',
            'Ç' => 'C',
            c if c.is_ascii_alphanumeric() || " /-?:().,'+".contains(c) => c,
            _ => ' ',
        })
        .collect();
    plain.trim().chars().take(limit).collect()
}

pub(crate) fn checked(debtor: &Debtor<'_>, transfers: &[Transfer]) -> Result<(String, Money)> {
    let from = iban(debtor.iban).ok_or(Error::Refused(
        "Contul IBAN al societății lipsește sau nu este corect (Configurare societăți)",
    ))?;
    if transfers.is_empty() {
        return Err(Error::Refused("Nu există sume de plătit"));
    }
    let wrong: Vec<String> = transfers
        .iter()
        .filter(|t| iban(&t.iban).is_none())
        .map(|t| format!("{}: contul IBAN lipsește sau nu este corect", t.name))
        .collect();
    if !wrong.is_empty() {
        return Err(Error::Report(wrong));
    }
    if transfers.iter().any(|t| t.amount <= Money::ZERO) {
        return Err(Error::OutOfRange("Suma"));
    }
    Ok((from, transfers.iter().map(|t| t.amount).sum()))
}

/// Semicolons and a comma for decimals, as spreadsheets set for Romanian expect. A cell
/// that would start a formula is quoted with an apostrophe.
pub fn transfers_csv(debtor: &Debtor<'_>, transfers: &[Transfer]) -> Result<Vec<u8>> {
    let (from, _) = checked(debtor, transfers)?;
    let cell = |text: &str| {
        // A program that splits at another separator sees the start of a cell inside too.
        let mut safe = String::new();
        let mut start = true;
        for c in text.chars() {
            if start && matches!(c, '=' | '+' | '-' | '@') {
                safe.push('\'');
            }
            start = matches!(c, ';' | ',' | '\t' | '\r' | '\n') || start && c == ' ';
            safe.push(c);
        }
        format!("\"{}\"", safe.replace('"', "\"\""))
    };
    let mut out = String::from("\u{feff}cont_platitor;nume;iban;suma;moneda;explicatie\r\n");
    for t in transfers {
        let amount = t.amount.to_string().replace('.', ",");
        let to = iban(&t.iban).unwrap_or_default();
        out.push_str(&format!(
            "{from};{};{to};{amount};RON;{}\r\n",
            cell(&t.name),
            cell(&t.details)
        ));
    }
    Ok(out.into_bytes())
}

/// A credit transfer initiation. `salary` marks the batch with the purpose `SALA`.
pub fn pain001(
    debtor: &Debtor<'_>,
    transfers: &[Transfer],
    message_id: &str,
    created: NaiveDateTime,
    execution: NaiveDate,
    salary: bool,
) -> Result<Vec<u8>> {
    let (from, total) = checked(debtor, transfers)?;
    let count = transfers.len().to_string();
    let total = total.to_string();
    let name = latin(debtor.name, 70);
    let id = latin(message_id, 35);
    let mut xml = Writer::new();
    xml.open(
        "Document",
        &[("xmlns", "urn:iso:std:iso:20022:tech:xsd:pain.001.001.09")],
    );
    xml.start("CstmrCdtTrfInitn");
    xml.start("GrpHdr");
    xml.leaf("MsgId", &id);
    xml.leaf("CreDtTm", &created.format("%Y-%m-%dT%H:%M:%S").to_string());
    xml.leaf("NbOfTxs", &count);
    xml.leaf("CtrlSum", &total);
    xml.start("InitgPty");
    xml.leaf("Nm", &name);
    xml.close();
    xml.close();
    xml.start("PmtInf");
    xml.leaf("PmtInfId", &id);
    xml.leaf("PmtMtd", "TRF");
    xml.leaf("NbOfTxs", &count);
    xml.leaf("CtrlSum", &total);
    if salary {
        xml.start("PmtTpInf");
        xml.start("CtgyPurp");
        xml.leaf("Cd", "SALA");
        xml.close();
        xml.close();
    }
    xml.start("ReqdExctnDt");
    xml.leaf("Dt", &execution.to_string());
    xml.close();
    xml.start("Dbtr");
    xml.leaf("Nm", &name);
    xml.close();
    xml.start("DbtrAcct");
    xml.start("Id");
    xml.leaf("IBAN", &from);
    xml.close();
    xml.close();
    // The bank of the payer follows from the account.
    xml.start("DbtrAgt");
    xml.start("FinInstnId");
    xml.start("Othr");
    xml.leaf("Id", "NOTPROVIDED");
    xml.close();
    xml.close();
    xml.close();
    for (at, t) in transfers.iter().enumerate() {
        xml.start("CdtTrfTxInf");
        xml.start("PmtId");
        xml.leaf("EndToEndId", &latin(&format!("{}-{}", id, at + 1), 35));
        xml.close();
        xml.start("Amt");
        xml.leaf_with("InstdAmt", &[("Ccy", "RON")], &t.amount.to_string());
        xml.close();
        xml.start("Cdtr");
        xml.leaf("Nm", &latin(&t.name, 70));
        xml.close();
        xml.start("CdtrAcct");
        xml.start("Id");
        xml.leaf("IBAN", &iban(&t.iban).unwrap_or_default());
        xml.close();
        xml.close();
        xml.start("RmtInf");
        xml.leaf("Ustrd", &latin(&t.details, 140));
        xml.close();
        xml.close();
    }
    Ok(xml.finish().into_bytes())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn iban_check_digits() {
        assert_eq!(
            iban("ro49 aaaa 1b31 0075 9384 0000").unwrap(),
            "RO49AAAA1B31007593840000"
        );
        for wrong in ["", "RO49AAAA1B31007593840001", "RO49AAAA", "RO49ăăăă"] {
            assert_eq!(iban(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn names_lose_diacritics_and_formulas_are_quoted() {
        assert_eq!(latin("Ștefan Țârlea & Fiii", 70), "Stefan Tarlea   Fiii");
        let debtor = Debtor {
            name: "X",
            iban: "RO49AAAA1B31007593840000",
        };
        let transfer = Transfer {
            name: "=cmd".into(),
            iban: "RO49AAAA1B31007593840000".into(),
            amount: Money::from_bani(150),
            details: "a;\"b".into(),
            ..Transfer::default()
        };
        let csv = String::from_utf8(transfers_csv(&debtor, &[transfer]).unwrap()).unwrap();
        assert!(
            csv.contains("\"'=cmd\";RO49AAAA1B31007593840000;1,50;RON;\"a;\"\"b\""),
            "{csv}"
        );
    }
}
