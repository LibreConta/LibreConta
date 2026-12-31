//! Bank statements from a file: MT940 (SWIFT customer statement), camt.053 (ISO 20022
//! bank to customer statement), the CSV and spreadsheet layouts that bank_layouts.rs knows
//! and any table with chosen columns. Each transaction is matched to a partner and to its
//! open invoices; the user checks the proposal before anything is recorded.
//!
//! The file is untrusted: its size, the number of transactions and the length of every
//! text are limited.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashSet};

use chrono::NaiveDate;
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::bank_layouts;
use crate::document::{Direction, Document};
use crate::fx_treasury::{FxAllocation, FxCashLine, is_currency_money};
use crate::import_file::{FILE_LIMIT, field_name, read, spreadsheet};
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::partner::Partner;
use crate::treasury::{Allocation, CashLine};
use crate::xml::{self, Node};
use crate::{Error, Result, sheet};

pub(crate) const MAX_TRANSACTIONS: usize = 5_000;
const TEXT: usize = 500;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BankTransaction {
    pub date: NaiveDate,
    /// Always positive. `incoming` says which way it went.
    pub amount: Money,
    pub incoming: bool,
    /// The other side, as far as the file names it.
    pub name: String,
    pub iban: String,
    pub reference: String,
    pub details: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct BankFile {
    pub format: &'static str,
    /// The account of the statement, when the file names it.
    pub iban: String,
    pub currency: String,
    pub opening: Option<Money>,
    pub closing: Option<Money>,
    pub transactions: Vec<BankTransaction>,
    /// The columns of a CSV file and the one taken for each field.
    pub columns: Vec<String>,
    pub mapping: BTreeMap<&'static str, String>,
    /// What the user has to know about the reading of the file.
    pub notes: Vec<String>,
}

/// The fields that a column of a CSV file can go to.
pub const CSV_FIELDS: [&str; 8] = [
    "date",
    "amount",
    "debit",
    "credit",
    "name",
    "iban",
    "reference",
    "details",
];

#[derive(Debug, Clone, Serialize)]
pub struct Matched {
    pub document: i64,
    pub number: String,
    pub date: NaiveDate,
    pub unpaid: Money,
    pub amount: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct MatchedPartner {
    pub id: i64,
    pub name: String,
    pub direction: Direction,
}

#[derive(Debug, Clone, Serialize)]
pub struct Proposal {
    #[serde(flatten)]
    pub transaction: BankTransaction,
    pub partner: Option<MatchedPartner>,
    /// The account on the other side of the entry.
    pub account: Symbol,
    pub documents: Vec<Matched>,
    /// The account already has a line of this day, amount and side.
    pub recorded: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Statement {
    #[serde(flatten)]
    pub file: BankFile,
    pub proposals: Vec<Proposal>,
}

/// One checked line, ready to record.
#[derive(Debug, Clone, Deserialize)]
pub struct Posted {
    pub date: NaiveDate,
    pub amount: Money,
    pub incoming: bool,
    pub account: Symbol,
    #[serde(default)]
    pub partner: Option<i64>,
    #[serde(default)]
    pub number: String,
    #[serde(default)]
    pub explanation: String,
    #[serde(default)]
    pub settle: Vec<Allocation>,
}

fn bad(text: impl Into<String>) -> Error {
    Error::Invalid(text.into())
}

pub(crate) fn short(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(TEXT)
        .collect()
}

/// `1.234,56`, `1,234.56`, `-12,5` and `12.`: the last separator is the decimal one.
pub(crate) fn parse_amount(text: &str) -> Option<Money> {
    let compact: String = text
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+'))
        .collect();
    let negative = compact.starts_with('-') || compact.ends_with('-');
    let digits = compact.trim_matches(['-', '+']);
    if digits.is_empty() || digits.contains(['-', '+']) {
        return None;
    }
    let (whole, cents) = match digits.rfind(['.', ',']) {
        // Three digits after the only separator are thousands: `1.000`.
        Some(at)
            if digits.len() - at - 1 == 3 && digits.matches(['.', ',']).count() == 1 && at > 0 =>
        {
            (digits, "")
        }
        Some(at) => (&digits[..at], &digits[at + 1..]),
        None => (digits, ""),
    };
    let whole: String = whole.chars().filter(char::is_ascii_digit).collect();
    if cents.len() > 2 || whole.len() > 14 {
        return None;
    }
    let bani = whole.parse::<i64>().unwrap_or(0).checked_mul(100)?
        + format!("{cents:0<2}").parse::<i64>().ok()?;
    // A batch adds up thousands of amounts, so each one stays within the usual limit.
    Money::from_bani(if negative { -bani } else { bani })
        .limited()
        .ok()
}

pub(crate) fn parse_date(text: &str) -> Option<NaiveDate> {
    let day = text.trim().split([' ', 'T']).next()?;
    ["%d.%m.%Y", "%Y-%m-%d", "%d/%m/%Y", "%d-%m-%Y", "%Y%m%d"]
        .iter()
        .find_map(|format| NaiveDate::parse_from_str(day, format).ok())
}

/// The first Romanian IBAN in a text.
pub(crate) fn iban_in(text: &str) -> String {
    let upper = text.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    bytes
        .windows(24)
        .find(|w| {
            w.starts_with(b"RO")
                && w[2..4].iter().all(u8::is_ascii_digit)
                && w[4..8].iter().all(u8::is_ascii_uppercase)
                && w[8..].iter().all(u8::is_ascii_alphanumeric)
        })
        .map_or_else(String::new, |w| String::from_utf8_lossy(w).into_owned())
}

/// `YYMMDD` of a SWIFT message.
fn swift_date(text: &str) -> Option<NaiveDate> {
    let digits = text.get(..6)?;
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let part = |at: usize| digits[at..at + 2].parse::<u32>().ok();
    NaiveDate::from_ymd_opt(2000 + part(0)? as i32, part(2)?, part(4)?)
}

/// Field `:61:`: value date, optional entry date, mark, optional funds code, amount, type,
/// reference and the reference of the bank after `//`.
fn statement_line(value: &str) -> Option<BankTransaction> {
    let mut lines = value.lines();
    let first = lines.next()?;
    let date = swift_date(first)?;
    let mut rest = first.get(6..)?;
    if rest.len() >= 4 && rest.bytes().take(4).all(|b| b.is_ascii_digit()) {
        rest = &rest[4..];
    }
    let (mark, incoming) = [("RC", false), ("RD", true), ("C", true), ("D", false)]
        .into_iter()
        .find(|(mark, _)| rest.starts_with(mark))?;
    rest = &rest[mark.len()..];
    // The third letter of the currency may come before the amount.
    if rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
        rest = rest.get(1..)?;
    }
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == ','))?;
    let amount = parse_amount(&rest[..end].replace(',', "."))?;
    // The transaction type is one letter and three characters.
    let after = rest.get(end + 4..).unwrap_or_default();
    let (own, bank) = after.split_once("//").unwrap_or((after, ""));
    let reference = match own.trim() {
        "" | "NONREF" => bank.trim(),
        own => own,
    };
    Some(BankTransaction {
        date,
        amount,
        incoming,
        reference: short(reference),
        details: short(&lines.collect::<Vec<_>>().join(" ")),
        ..BankTransaction::default()
    })
}

/// Field `:86:`. Banks that use `?20` to `?63` subfields are read by subfield; else the
/// text is kept and the IBAN is searched in it.
fn information(transaction: &mut BankTransaction, value: &str) {
    let joined = value.lines().collect::<Vec<_>>().join("");
    if joined.contains("?2") {
        let mut details = String::new();
        let mut name = String::new();
        for part in joined.split('?').skip(1) {
            let (code, text) = part.split_at_checked(2).unwrap_or((part, ""));
            match code.parse::<u8>() {
                Ok(20..=29 | 60..=63) => details.push_str(text),
                Ok(31) => transaction.iban = text.trim().to_owned(),
                Ok(32 | 33) => name.push_str(text),
                _ => {}
            }
        }
        transaction.name = short(&name);
        transaction.details = short(&details);
    } else {
        let spaced = value.lines().collect::<Vec<_>>().join(" ");
        transaction.iban = iban_in(&joined);
        transaction.details = short(&spaced);
    }
}

fn mt940(text: &str) -> Result<BankFile> {
    // The fields with their continuation lines.
    let mut fields: Vec<(&str, String)> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end();
        let tagged = line
            .strip_prefix(':')
            .and_then(|rest| rest.split_once(':'))
            .filter(|(tag, _)| {
                (2..=3).contains(&tag.len()) && tag.bytes().all(|b| b.is_ascii_alphanumeric())
            });
        match tagged {
            Some((tag, value)) => fields.push((tag, value.to_owned())),
            // The end of a message block.
            None if line == "-" || line.starts_with("-}") || line.starts_with('{') => {
                fields.push(("", String::new()));
            }
            None => {
                if let Some((_, value)) = fields.last_mut()
                    && value.len() < 2 * TEXT
                {
                    value.push('\n');
                    value.push_str(line);
                }
            }
        }
    }
    let mut file = BankFile {
        format: "MT940",
        ..BankFile::default()
    };
    let balance = |value: &str| -> Option<(String, Money)> {
        let sign = value.get(..1)?;
        let currency = value.get(7..10)?;
        let amount = parse_amount(&value.get(10..)?.trim().replace(',', "."))?;
        let amount = if sign == "D" { -amount } else { amount };
        Some((currency.to_owned(), amount))
    };
    let mut open = false;
    for (tag, value) in &fields {
        match *tag {
            "25" => file.iban = iban_in(value),
            "60F" | "60M" => {
                let (currency, amount) =
                    balance(value).ok_or_else(|| bad("Soldul inițial din MT940 nu este corect"))?;
                file.currency = currency;
                file.opening.get_or_insert(amount);
            }
            "62F" | "62M" => file.closing = balance(value).map(|b| b.1),
            "61" => {
                let line = statement_line(value).ok_or_else(|| {
                    bad(format!(
                        "Linia „:61:{}” din MT940 nu poate fi citită",
                        value.lines().next().unwrap_or_default()
                    ))
                })?;
                if file.transactions.len() == MAX_TRANSACTIONS {
                    return Err(Error::TooLarge);
                }
                file.transactions.push(line);
                open = true;
                continue;
            }
            "86" if open => {
                if let Some(last) = file.transactions.last_mut() {
                    information(last, value);
                }
            }
            _ => {}
        }
        open = false;
    }
    if file.currency.is_empty() {
        return Err(bad(
            "Fișierul nu are formatul MT940 (lipsește câmpul :60F:)",
        ));
    }
    Ok(file)
}

/// The name of a party in the old and in the newer versions of the message.
fn party_name<'a>(parties: &'a Node, role: &str) -> &'a str {
    parties.at(role).map_or("", |node| {
        let direct = node.value("Nm");
        if direct.is_empty() {
            node.value("Pty/Nm")
        } else {
            direct
        }
    })
}

fn camt_entry(entry: &Node, transactions: &mut Vec<BankTransaction>) -> Result<()> {
    // Only booked entries are money on the account.
    let status = match entry.value("Sts/Cd") {
        "" => entry.value("Sts"),
        code => code,
    };
    if !matches!(status, "" | "BOOK") {
        return Ok(());
    }
    let date = ["BookgDt/Dt", "BookgDt/DtTm", "ValDt/Dt", "ValDt/DtTm"]
        .iter()
        .find_map(|path| parse_date(entry.value(path)))
        .ok_or_else(|| bad("O operațiune din camt.053 nu are dată"))?;
    let amount_of = |text: &str| {
        parse_amount(text)
            .filter(|a| !a.is_negative())
            .ok_or_else(|| bad("O operațiune din camt.053 are suma greșită"))
    };
    let whole = amount_of(entry.value("Amt"))?;
    let credit = entry.value("CdtDbtInd") == "CRDT";
    let details: Vec<&Node> = entry
        .all("NtryDtls")
        .flat_map(|d| d.all("TxDtls"))
        .collect();
    // A batch has an amount for each of its transactions.
    let each = |t: &Node| {
        let text = match t.value("AmtDtls/TxAmt/Amt") {
            "" => t.value("Amt"),
            text => text,
        };
        parse_amount(text).filter(|a| !a.is_negative())
    };
    let amounts: Vec<Option<Money>> = details.iter().map(|t| each(t)).collect();
    let split = details.len() > 1
        && amounts.iter().all(Option::is_some)
        && amounts.iter().flatten().copied().sum::<Money>() == whole;
    let parts = if split { details.len() } else { 1 };
    // What the entry says once for all its transactions is read once: a batch has
    // thousands of them.
    let reference = short(match entry.value("AcctSvcrRef") {
        "" => entry.value("NtryRef"),
        reference => reference,
    });
    let additional = short(entry.value("AddtlNtryInf"));
    for (part, own) in amounts
        .iter()
        .copied()
        .chain([None])
        .take(parts)
        .enumerate()
    {
        let mut made = BankTransaction {
            date,
            amount: own.filter(|_| split).unwrap_or(whole),
            incoming: credit,
            reference: reference.clone(),
            ..BankTransaction::default()
        };
        let mut text: Vec<&str> = Vec::new();
        if let Some(t) = details.get(part) {
            if let Some(parties) = t.child("RltdPties") {
                let (role, account) = if credit {
                    ("Dbtr", "DbtrAcct/Id/IBAN")
                } else {
                    ("Cdtr", "CdtrAcct/Id/IBAN")
                };
                made.name = short(party_name(parties, role));
                made.iban = short(parties.value(account));
            }
            if let Some(remittance) = t.child("RmtInf") {
                text.extend(remittance.all("Ustrd").map(|n| n.text.trim()));
                text.extend(
                    remittance
                        .all("Strd")
                        .map(|n| n.value("CdtrRefInf/Ref"))
                        .filter(|r| !r.is_empty()),
                );
            }
            let end = t.value("Refs/EndToEndId");
            if !end.is_empty() && end != "NOTPROVIDED" && made.reference.is_empty() {
                made.reference = short(end);
            }
            text.push(t.value("AddtlTxInf"));
        }
        if text.iter().all(|t| t.is_empty()) {
            text.push(&additional);
        }
        made.details = short(&text.join(" "));
        if transactions.len() == MAX_TRANSACTIONS {
            return Err(Error::TooLarge);
        }
        transactions.push(made);
    }
    Ok(())
}

fn camt053(bytes: &[u8]) -> Result<BankFile> {
    let root = xml::parse(bytes)?;
    let message = root
        .child("BkToCstmrStmt")
        .ok_or_else(|| bad("Fișierul XML nu este un extras camt.053"))?;
    let mut file = BankFile {
        format: "camt.053",
        ..BankFile::default()
    };
    for statement in message.all("Stmt") {
        let iban = statement.value("Acct/Id/IBAN");
        if !file.iban.is_empty() && file.iban != iban {
            return Err(bad("Fișierul conține extrase ale mai multor conturi"));
        }
        file.iban = iban.to_owned();
        file.currency = statement.value("Acct/Ccy").to_owned();
        for balance in statement.all("Bal") {
            let code = balance.value("Tp/CdOrPrtry/Cd");
            let amount = parse_amount(balance.value("Amt")).map(|a| {
                if balance.value("CdtDbtInd") == "DBIT" {
                    -a
                } else {
                    a
                }
            });
            if let Some(found) = balance.child("Amt")
                && file.currency.is_empty()
            {
                file.currency = found.attribute("Ccy").to_owned();
            }
            match code {
                "OPBD" => file.opening = file.opening.or(amount),
                "CLBD" => file.closing = amount,
                _ => {}
            }
        }
        for entry in statement.all("Ntry") {
            camt_entry(entry, &mut file.transactions)?;
        }
    }
    Ok(file)
}

/// The header names that usually stand for each field, in small letters.
const COLUMN_NAMES: [(&str, &[&str]); 8] = [
    (
        "date",
        &[
            "data",
            "date",
            "datatranzactiei",
            "datavalutei",
            "datadecontarii",
            "datainregistrarii",
        ],
    ),
    (
        "amount",
        &["suma", "amount", "valoare", "sumaramburs", "ramburs", "net"],
    ),
    ("debit", &["debit", "sumadebit", "plati"]),
    ("credit", &["credit", "sumacredit", "incasari"]),
    (
        "name",
        &[
            "nume",
            "name",
            "partener",
            "beneficiar",
            "platitor",
            "destinatar",
            "client",
            "numepartener",
        ],
    ),
    ("iban", &["iban", "cont", "contpartener", "contbeneficiar"]),
    (
        "reference",
        &[
            "referinta",
            "reference",
            "nrdoc",
            "document",
            "awb",
            "idtranzactie",
            "numardocument",
        ],
    ),
    (
        "details",
        &[
            "detalii",
            "details",
            "descriere",
            "description",
            "explicatie",
            "explicatii",
            "detaliitranzactie",
        ],
    ),
];

fn csv(name: &str, bytes: &[u8], chosen: &BTreeMap<String, String>) -> Result<BankFile> {
    let data = match extension(name).as_str() {
        // The first row with a cell holds the names, wherever it stands.
        kind @ ("xlsx" | "xls") => spreadsheet(sheet::grid(bytes, kind == "xls")?)?,
        _ => read(name, bytes)?,
    };
    let mut mapping = BTreeMap::new();
    for (field, usual) in COLUMN_NAMES {
        let column = match chosen.get(field) {
            Some(column) if column.is_empty() => None,
            Some(column) => data.columns.iter().find(|c| *c == column),
            None => data.columns.iter().find(|c| {
                let plain = plain(&field_name(c)).to_ascii_lowercase();
                usual.contains(&plain.as_str())
            }),
        };
        if let Some(column) = column {
            mapping.insert(field, column.clone());
        }
    }
    let mut file = BankFile {
        format: "CSV",
        columns: data.columns.clone(),
        mapping,
        ..BankFile::default()
    };
    let has = |field: &str| file.mapping.contains_key(field);
    // The columns are asked for before anything is read.
    if !has("date") || !(has("amount") || has("debit") || has("credit")) {
        return Ok(file);
    }
    for (at, record) in data.records.iter().enumerate() {
        let value = |field: &str| {
            file.mapping
                .get(field)
                .and_then(|column| record.fields.get(&field_name(column)))
                .map_or("", |v| v.trim())
        };
        let amount_of = |field: &str| parse_amount(value(field)).filter(|a| !a.is_zero());
        // A total or an empty row at the end has no date.
        let Some(date) = parse_date(value("date")) else {
            if value("date").is_empty() || value("date").starts_with(char::is_alphabetic) {
                continue;
            }
            return Err(bad(format!("Rândul {}: data nu este corectă", at + 2)));
        };
        let signed = match (amount_of("credit"), amount_of("debit"), amount_of("amount")) {
            (Some(credit), _, _) => credit.abs(),
            (None, Some(debit), _) => -debit.abs(),
            (None, None, Some(amount)) => amount,
            _ => continue,
        };
        if file.transactions.len() == MAX_TRANSACTIONS {
            return Err(Error::TooLarge);
        }
        file.transactions.push(BankTransaction {
            date,
            amount: signed.abs(),
            incoming: !signed.is_negative(),
            name: short(value("name")),
            iban: short(value("iban")),
            reference: short(value("reference")),
            details: short(value("details")),
        });
    }
    Ok(file)
}

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map_or("", |(_, e)| e)
        .to_ascii_lowercase()
}

/// Reads a statement. The format follows the content; `columns` maps a table that has no
/// known layout, or one that the user reads another way.
pub fn parse_statement(
    name: &str,
    bytes: &[u8],
    columns: &BTreeMap<String, String>,
) -> Result<BankFile> {
    statement(name, bytes, columns, false)
}

/// `foreign` says that the account is in currency.
fn statement(
    name: &str,
    bytes: &[u8],
    columns: &BTreeMap<String, String>,
    foreign: bool,
) -> Result<BankFile> {
    if bytes.len() > FILE_LIMIT {
        return Err(bad("Fișierul depășește 5 MB"));
    }
    let table = matches!(extension(name).as_str(), "xlsx" | "xls");
    let start = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if !table && start.trim_ascii_start().starts_with(b"<") {
        return camt053(bytes);
    }
    // Before the look for MT940: a time such as `08:20:15` in a table has its first tag.
    if columns.is_empty()
        && let Some(file) = bank_layouts::recognise(name, bytes, foreign)?
    {
        return Ok(file);
    }
    let text = String::from_utf8_lossy(start);
    if !table && text.contains(":20:") && text.contains(":60") {
        return mt940(&text);
    }
    csv(name, bytes, columns)
}

/// Capital letters without diacritics.
fn plain(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'ă' | 'â' | 'Ă' | 'Â' => 'A',
            'î' | 'Î' => 'I',
            'ș' | 'ş' | 'Ș' | 'Ş' => 'S',
            'ț' | 'ţ' | 'Ț' | 'Ţ' => 'T',
            c => c.to_ascii_uppercase(),
        })
        .collect()
}

/// The words of a name without the legal form.
fn name_words(text: &str) -> String {
    plain(text)
        .replace('.', "")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| {
            !matches!(
                *w,
                "" | "SC" | "SRL" | "SA" | "PFA" | "II" | "IF" | "SNC" | "SCS" | "GMBH" | "LTD"
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn compact(text: &str) -> String {
    plain(text)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect()
}

/// What a partner is known by in a statement. Built once for all the transactions.
struct Known {
    iban: String,
    /// The digits of the tax code, when they are enough to tell it.
    code: Option<String>,
    /// The words of the name between spaces, when they are enough to tell it.
    name: Option<String>,
}

impl Known {
    fn new(partner: &Partner) -> Self {
        let code: String = partner
            .tax_code
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        let name = name_words(&partner.name);
        Known {
            iban: compact(&partner.iban),
            code: Some(code).filter(|c| c.len() >= 4),
            name: (name.len() >= 3).then(|| format!(" {name} ")),
        }
    }
}

/// What a transaction says of the other side, built once for all the partners.
struct Said {
    iban: String,
    /// The words of the name and the details, also without a leading `RO`.
    tokens: HashSet<String>,
    words: String,
}

impl Said {
    fn new(transaction: &BankTransaction) -> Self {
        let text = format!("{} {}", transaction.name, transaction.details);
        let tokens = plain(&text)
            .split(|c: char| !c.is_alphanumeric())
            .flat_map(|t| [Some(t), t.strip_prefix("RO")])
            .flatten()
            .map(str::to_owned)
            .collect();
        Said {
            iban: compact(&transaction.iban),
            tokens,
            words: format!(" {} ", name_words(&text)),
        }
    }
}

/// Whether the partner is the other side of a transaction: by account, by tax code, by
/// name.
fn matches_partner(known: &Known, said: &Said) -> u8 {
    if !known.iban.is_empty() && known.iban == said.iban {
        3
    } else if known.code.as_ref().is_some_and(|c| said.tokens.contains(c)) {
        2
    } else if known.name.as_ref().is_some_and(|n| said.words.contains(n)) {
        1
    } else {
        0
    }
}

/// The invoices that a payment settles: those whose numbers the details name, else the
/// only one with exactly this amount.
fn matched_documents(open: &[Document], amount: Money, details: &str) -> Vec<Matched> {
    let details = plain(details);
    let tokens: Vec<&str> = details
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    // A short number is taken only after a word for invoice.
    let invoice_word = |t: &str| {
        matches!(
            t,
            "F" | "FF" | "FACT" | "FACTURA" | "FACTURII" | "NR" | "INV"
        )
    };
    let named = |number: &str| {
        let wanted = compact(number);
        let bare = wanted.trim_start_matches('0');
        !bare.is_empty()
            && tokens.iter().enumerate().any(|(at, t)| {
                let token = t.trim_start_matches('0');
                let glued = ["FACT", "FF", "F"].iter().any(|p| {
                    t.strip_prefix(p)
                        .is_some_and(|n| n.trim_start_matches('0') == bare)
                });
                glued
                    || token == bare && (bare.len() >= 3 || at > 0 && invoice_word(tokens[at - 1]))
            })
    };
    let mut chosen: Vec<&Document> = open.iter().filter(|d| named(&d.header.number)).collect();
    if chosen.is_empty() {
        let same: Vec<&Document> = open.iter().filter(|d| d.unpaid == amount).collect();
        if same.len() == 1 {
            chosen = same;
        }
    }
    chosen.sort_by_key(|d| (d.header.date, d.id));
    let mut left = amount;
    chosen
        .into_iter()
        .map_while(|d| {
            let settled = left.min(d.unpaid);
            left -= settled;
            (settled > Money::ZERO).then(|| Matched {
                document: d.id,
                number: d.header.number.clone(),
                date: d.header.date,
                unpaid: d.unpaid,
                amount: settled,
            })
        })
        .collect()
}

impl Ledger {
    /// The statement of a file with what is proposed for each transaction.
    pub fn preview_statement(
        &self,
        account: &Symbol,
        name: &str,
        bytes: &[u8],
        columns: &BTreeMap<String, String>,
    ) -> Result<Statement> {
        self.require_treasury(account)?;
        let file = match crate::statement_online::cash_xml(bytes, account)? {
            Some(file) => file,
            None => statement(name, bytes, columns, is_currency_money(account))?,
        };
        self.match_statement(account, file)
    }

    /// What is proposed for each transaction of a statement that was read.
    pub fn match_statement(&self, account: &Symbol, file: BankFile) -> Result<Statement> {
        self.require_treasury(account)?;
        let currency = is_currency_money(account);
        let lei = matches!(file.currency.as_str(), "" | "RON" | "ROL");
        if !file.currency.is_empty() && lei == currency {
            return Err(bad(format!(
                "Extrasul este în {}, iar contul {account} este în {}",
                file.currency,
                if currency { "valută" } else { "lei" }
            )));
        }
        let kinds = [Direction::In, Direction::Out];
        let mut partners = Vec::new();
        for direction in kinds {
            for partner in self.partners(direction.partner_kind())? {
                partners.push((direction, Known::new(&partner), partner));
            }
        }
        let mut open: BTreeMap<i64, Vec<Document>> = BTreeMap::new();
        let mut proposals = Vec::new();
        for transaction in &file.transactions {
            // Money in usually comes from a customer, money out goes to a supplier.
            let expected = if transaction.incoming {
                Direction::Out
            } else {
                Direction::In
            };
            let said = Said::new(transaction);
            let found = partners
                .iter()
                .map(|(direction, known, partner)| {
                    let score = matches_partner(known, &said);
                    (score, *direction == expected, *direction, partner)
                })
                .filter(|found| found.0 > 0)
                .max_by_key(|found| (found.0, found.1, found.3.name.len()));
            let text = plain(&transaction.details);
            let other = found.and_then(|(_, _, _, partner)| partner.account.clone());
            let other = match other {
                Some(account) => account,
                None => {
                    let symbol = if text.contains("COMISION") && !transaction.incoming {
                        "627"
                    } else if text.contains("DOBAND") {
                        if transaction.incoming { "766" } else { "666" }
                    } else {
                        "473"
                    };
                    symbol.parse()?
                }
            };
            let mut documents = Vec::new();
            if let Some((_, true, direction, partner)) = found
                && !currency
            {
                if let Entry::Vacant(slot) = open.entry(partner.id) {
                    let mut found = self.open_documents(direction, partner.id)?;
                    found.retain(|d| d.unpaid > Money::ZERO);
                    slot.insert(found);
                }
                if let Some(invoices) = open.get_mut(&partner.id) {
                    documents =
                        matched_documents(invoices, transaction.amount, &transaction.details);
                    // What one transaction takes is no longer open for the next.
                    for matched in &documents {
                        if let Some(d) = invoices.iter_mut().find(|d| d.id == matched.document) {
                            d.unpaid -= matched.amount;
                        }
                    }
                    invoices.retain(|d| d.unpaid > Money::ZERO);
                }
            }
            let side = if transaction.incoming {
                "debit"
            } else {
                "credit"
            };
            let recorded = self
                .conn
                .prepare(&format!(
                    "SELECT 1 FROM entry e LEFT JOIN entry_fx f
                         ON f.entry = e.id AND f.account = e.{side}
                     WHERE e.{side} = ?1 AND e.date = ?2 AND coalesce(abs(f.amount), e.amount) = ?3"
                ))?
                .exists(params![account, transaction.date, transaction.amount])?;
            proposals.push(Proposal {
                transaction: transaction.clone(),
                partner: found.map(|(_, _, direction, partner)| MatchedPartner {
                    id: partner.id,
                    name: partner.name.clone(),
                    direction,
                }),
                account: other,
                documents,
                recorded,
            });
        }
        Ok(Statement { file, proposals })
    }

    /// Records the checked lines of a statement in one register, all or none.
    pub fn post_statement(
        &mut self,
        actor: &Actor,
        account: &Symbol,
        currency: &str,
        lines: &[Posted],
    ) -> Result<usize> {
        if lines.len() > MAX_TRANSACTIONS {
            return Err(Error::TooLarge);
        }
        let tx = self.write()?;
        for (at, line) in lines.iter().enumerate() {
            let (debit, credit) = if line.incoming {
                (account.clone(), line.account.clone())
            } else {
                (line.account.clone(), account.clone())
            };
            let explanation = short(&line.explanation);
            let number: String = line.number.trim().chars().take(30).collect();
            let made = if is_currency_money(account) {
                let settle = line
                    .settle
                    .iter()
                    .map(|a| FxAllocation {
                        document: a.document,
                        amount: a.amount,
                        paid: None,
                    })
                    .collect();
                self.put_fx_cash_line(
                    &tx,
                    actor,
                    &FxCashLine {
                        account: account.clone(),
                        date: line.date,
                        number,
                        currency: currency.to_owned(),
                        rate: None,
                        debit,
                        credit,
                        amount: line.amount,
                        explanation,
                        partner: line.partner,
                        settle,
                        project: None,
                    },
                )
            } else {
                self.put_cash_line(
                    &tx,
                    actor,
                    &CashLine {
                        account: account.clone(),
                        date: line.date,
                        number,
                        debit,
                        credit,
                        amount: line.amount,
                        explanation,
                        partner: line.partner,
                        settle: line.settle.clone(),
                        project: None,
                    },
                )
            };
            match made {
                Ok(_) => {}
                Err(error @ (Error::Database(_) | Error::Io(_) | Error::Confirm(_))) => {
                    return Err(error);
                }
                Err(error) => {
                    let date = line.date.format("%d.%m.%Y");
                    return Err(bad(format!(
                        "Linia {} ({date}, {}): {error}",
                        at + 1,
                        line.amount
                    )));
                }
            }
        }
        let detail = format!("{account} {} linii", lines.len());
        log(&tx, actor, "import extras de cont", &detail)?;
        tx.commit()?;
        Ok(lines.len())
    }
}
