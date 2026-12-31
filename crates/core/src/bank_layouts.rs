//! Statements that the program knows by the names of their columns: banks, payment
//! processors and couriers. One table over the CSV and spreadsheet readers; a file with
//! none of these layouts goes on to the columns that the user chooses (bank_import.rs).
//!
//! The names were read on 28.12.2026 from samples that others published (Banca
//! Transilvania, BCR, ING, Raiffeisen, Revolut Business, Wise), from the documentation of
//! PayPal <https://developer.paypal.com/reports/activity-download> and PayU
//! <https://developers.payu.com/europe/docs/reporting/statements/>, and from the pictures
//! of SmartBill's import models <https://ajutor.smartbill.ro/> (2023) for Netopia,
//! euPlatesc and the couriers. No export of these services was made by us.

use std::collections::HashMap;

use chrono::NaiveDate;

use crate::bank_import::{
    BankFile, BankTransaction, MAX_TRANSACTIONS, compact, iban_in, parse_amount, short,
};
use crate::decimal::{divide, parse_fixed};
use crate::import_file::{decode, split};
use crate::money::Money;
use crate::{Error, Result, sheet};

/// The rows of a file are more than its transactions: a detail can take many lines.
const MOST_ROWS: usize = 60_000;
/// The row with the names is looked for among the first ones.
const PREAMBLE: usize = 60;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Bank,
    Processor,
    Courier,
}

/// Where the commission of a row stands.
#[derive(Clone, Copy)]
enum Fee {
    None,
    /// Written negative when it costs.
    Signed(&'static str),
    /// Written positive when it costs.
    Cost(&'static str),
    /// The total is what moved the account: what it has over the amount is the fee.
    Total {
        total: &'static str,
        fee: &'static str,
    },
}

/// One layout: its column for each thing. An empty name is a column that it does not have.
struct Layout {
    name: &'static str,
    source: Source,
    /// Columns that tell this layout from the others.
    need: &'static [&'static str],
    /// The first of these with a value counts.
    date: &'static [&'static str],
    /// The amount with its sign, when there are no columns for debit and credit.
    amount: &'static str,
    debit: &'static str,
    credit: &'static str,
    fee: Fee,
    fee_currency: &'static str,
    /// Money given back to the buyer, on the same row.
    refund: &'static str,
    /// The first of these with a value counts.
    reference: &'static [&'static str],
    name_in: &'static [&'static str],
    name_out: &'static [&'static str],
    /// The name is all of its columns, not the first one with a value.
    name_joined: bool,
    iban: &'static str,
    /// The columns of the details, with the word written before each.
    details: &'static [(&'static str, &'static str)],
    currency: &'static str,
    /// The column with the account of the statement itself.
    account: &'static str,
    /// Only rows with this value in this column moved money.
    only: (&'static str, &'static str),
    /// Rows with one of these values did not move money.
    skip: &'static [(&'static str, &'static str)],
    /// What a line of a processor or a courier is called.
    said: &'static str,
    /// The words before the day of the transfer, above the table.
    transfer: &'static [&'static str],
    /// A transaction goes on over the rows without a date, and the day has a month name.
    many_rows: bool,
}

const LAYOUT: Layout = Layout {
    name: "",
    source: Source::Bank,
    need: &[],
    date: &[],
    amount: "",
    debit: "",
    credit: "",
    fee: Fee::None,
    fee_currency: "",
    refund: "",
    reference: &[],
    name_in: &[],
    name_out: &[],
    name_joined: false,
    iban: "",
    details: &[],
    currency: "",
    account: "",
    only: ("", ""),
    skip: &[],
    said: "",
    transfer: &[],
    many_rows: false,
};

/// A layout that needs more columns stands before one that needs some of them.
const LAYOUTS: &[Layout] = &[
    Layout {
        name: "Extras Banca Transilvania (cu tipul tranzacției)",
        need: &[
            "Data tranzactie",
            "Tip tranzactie",
            "Descriere",
            "Debit",
            "Credit",
        ],
        date: &["Data tranzactie"],
        debit: "Debit",
        credit: "Credit",
        reference: &["Referinta tranzactiei", "Referinta"],
        details: &[("", "Tip tranzactie"), ("", "Descriere")],
        ..LAYOUT
    },
    Layout {
        name: "Extras Banca Transilvania",
        need: &[
            "Data tranzactie",
            "Descriere",
            "Referinta tranzactiei",
            "Debit",
            "Credit",
            "Sold contabil",
        ],
        date: &["Data tranzactie"],
        debit: "Debit",
        credit: "Credit",
        reference: &["Referinta tranzactiei"],
        details: &[("", "Descriere")],
        ..LAYOUT
    },
    Layout {
        name: "Extras BCR (e-BCR, George)",
        need: &[
            "Data finalizarii tranzactiei",
            "Tranzactii finalizate (detalii)",
            "Debit (suma)",
            "Credit (suma)",
        ],
        date: &["Data finalizarii tranzactiei"],
        debit: "Debit (suma)",
        credit: "Credit (suma)",
        reference: &["Referinta Oper. Document"],
        details: &[("", "Tranzactii finalizate (detalii)")],
        currency: "Valuta",
        account: "Contul pentru care s-a generat extrasul",
        ..LAYOUT
    },
    Layout {
        name: "Extras ING",
        need: &["Data", "Detalii tranzactie", "Debit", "Credit"],
        date: &["Data"],
        debit: "Debit",
        credit: "Credit",
        details: &[("", "Detalii tranzactie")],
        many_rows: true,
        ..LAYOUT
    },
    Layout {
        name: "Extras Raiffeisen",
        need: &[
            "Data inregistrare",
            "Suma debit",
            "Suma credit",
            "Descrierea tranzactiei",
        ],
        date: &["Data inregistrare", "Data tranzactiei"],
        debit: "Suma debit",
        credit: "Suma credit",
        reference: &["Nr. OP"],
        name_in: &["Nume/Denumire ordonator/beneficiar", "Ordonator final"],
        name_out: &["Nume/Denumire ordonator/beneficiar", "Beneficiar final"],
        iban: "Nr. cont in/din care se efectueaza tranzactiile",
        details: &[("", "Descrierea tranzactiei")],
        ..LAYOUT
    },
    Layout {
        name: "Extras Revolut Business",
        need: &[
            "Date completed (UTC)",
            "State",
            "Payment currency",
            "Amount",
        ],
        date: &["Date completed (UTC)"],
        amount: "Amount",
        fee: Fee::Total {
            total: "Total amount",
            fee: "Fee",
        },
        reference: &["ID"],
        name_in: &["Payer"],
        name_out: &["Description"],
        iban: "Beneficiary IBAN",
        details: &[("", "Description"), ("", "Reference")],
        currency: "Payment currency",
        only: ("State", "COMPLETED"),
        said: "Revolut",
        ..LAYOUT
    },
    // The fee of Wise stays inside the amount: the file may also list it on its own row.
    Layout {
        name: "Extras Wise",
        need: &["TransferWise ID", "Date", "Amount", "Currency"],
        date: &["Date"],
        amount: "Amount",
        reference: &["TransferWise ID"],
        name_in: &["Payer Name"],
        name_out: &["Payee Name", "Merchant"],
        details: &[("", "Description"), ("", "Payment Reference")],
        currency: "Currency",
        ..LAYOUT
    },
    Layout {
        name: "Activitate PayPal",
        source: Source::Processor,
        need: &["Date", "Gross", "Fee", "Net", "Transaction ID", "Currency"],
        date: &["Date"],
        amount: "Gross",
        fee: Fee::Signed("Fee"),
        reference: &["Transaction ID"],
        name_in: &["Name"],
        name_out: &["Name"],
        details: &[
            ("", "Subject"),
            ("", "Item Title"),
            ("", "Note"),
            ("Comanda ", "Invoice Number"),
            ("Comanda ", "Invoice Number Text"),
        ],
        currency: "Currency",
        skip: &[
            ("Balance Impact", "Memo"),
            ("Status", "Pending"),
            ("Status", "Denied"),
            ("Status", "Expired"),
            ("Status", "Voided"),
            ("Status", "Canceled"),
            ("Status", "Created"),
            ("Status", "Processing"),
            ("Status", "Unverified"),
            ("Status", "Active"),
        ],
        said: "PayPal",
        ..LAYOUT
    },
    Layout {
        name: "Raport PayU",
        source: Source::Processor,
        need: &["Type of operation", "Date", "Trans ID", "Amount"],
        date: &["Date"],
        amount: "Amount",
        fee: Fee::Signed("Commission"),
        fee_currency: "Commission currency",
        reference: &["Trans ID"],
        details: &[("Comanda ", "Order ID"), ("", "Description")],
        currency: "Currency",
        skip: &[("Change account balance", "false")],
        said: "PayU",
        ..LAYOUT
    },
    // The meaning of `Procesat`, `Creditat` and, below, `Minim1RON` is our reading of the
    // sample rows; no description of these two files is public.
    Layout {
        name: "Decont Netopia",
        source: Source::Processor,
        need: &[
            "ID Trx",
            "Id Comanda",
            "Data platii",
            "Procesat",
            "Creditat",
            "Comision",
        ],
        date: &["Data platii", "Data operatiei"],
        amount: "Procesat",
        fee: Fee::Cost("Comision"),
        refund: "Creditat",
        reference: &["Id Comanda"],
        name_in: &["Prenume", "Nume"],
        name_out: &["Prenume", "Nume"],
        name_joined: true,
        details: &[("Comanda ", "Id Comanda"), ("", "Descriere")],
        currency: "Moneda",
        said: "Netopia",
        ..LAYOUT
    },
    Layout {
        name: "Decont euPlatesc",
        source: Source::Processor,
        need: &["MerchantID", "InvoiceId", "Suma", "Data incasarii"],
        date: &["Data incasarii", "Data Aprobarii"],
        amount: "Suma",
        fee: Fee::Cost("Minim1RON"),
        refund: "Suma refund",
        reference: &["RRN"],
        name_in: &["Nume client"],
        name_out: &["Nume client"],
        details: &[("Comanda ", "InvoiceId"), ("", "Descriere")],
        currency: "Moneda",
        said: "euPlatesc",
        ..LAYOUT
    },
    Layout {
        name: "Borderou ramburs FAN Courier",
        source: Source::Courier,
        need: &["SumaDeIncasat", "Nr AWB", "Data AWB"],
        date: &["Data AWB"],
        amount: "SumaDeIncasat",
        reference: &["Nr AWB"],
        name_in: &["Destinatar"],
        details: &[("", "Continut")],
        said: "Ramburs FAN",
        ..LAYOUT
    },
    Layout {
        name: "Borderou ramburs Cargus",
        source: Source::Courier,
        need: &["Awb", "Data tur", "Destinatar", "Suma", "Data OP"],
        date: &["Data OP", "Data", "Data tur"],
        amount: "Suma",
        reference: &["Awb"],
        name_in: &["Destinatar"],
        details: &[
            ("Ref. ", "RefExp1"),
            ("Ref. ", "RefExp2"),
            ("Factura ", "RefFact"),
            ("", "Observatii"),
        ],
        said: "Ramburs Cargus",
        ..LAYOUT
    },
    Layout {
        name: "Borderou ramburs Sameday",
        source: Source::Courier,
        need: &[
            "AWB",
            "Nume destinatar",
            "Suma ramburs",
            "Data colectare ramburs",
        ],
        date: &["Data colectare ramburs", "Data"],
        amount: "Suma ramburs",
        reference: &["AWB"],
        name_in: &["Nume destinatar"],
        details: &[("Comanda ", "Referinta client")],
        said: "Ramburs Sameday",
        ..LAYOUT
    },
    Layout {
        name: "Borderou ramburs DPD",
        source: Source::Courier,
        need: &[
            "Waybill",
            "Delivery date",
            "Recipient",
            "Amount",
            "Currency",
        ],
        date: &["Delivery date", "Pickup date"],
        amount: "Amount",
        reference: &["Waybill"],
        name_in: &["Recipient"],
        details: &[
            ("", "Reference 1"),
            ("", "Reference 2"),
            ("Comanda ", "OrderID"),
            ("", "Note(Client)"),
        ],
        currency: "Currency",
        said: "Ramburs DPD",
        ..LAYOUT
    },
    Layout {
        name: "Borderou ramburs GLS",
        source: Source::Courier,
        need: &["Numar colet", "Suma ramburs", "Livrat la data"],
        date: &["Livrat la data"],
        amount: "Suma ramburs",
        reference: &["Numar colet"],
        name_in: &["PostalAddr"],
        details: &[("", "Referire la ramb."), ("Ref. ", "Numar referinta")],
        said: "Ramburs GLS",
        // The file itself misspells the word.
        transfer: &["Data tranferarii banilor", "Data transferarii banilor"],
        ..LAYOUT
    },
];

fn bad(text: impl Into<String>) -> Error {
    Error::Invalid(text.into())
}

/// The statement of a file with a known layout, or `None`. `foreign` says that the account
/// is in currency, for a file that mixes currencies.
pub(crate) fn recognise(name: &str, bytes: &[u8], foreign: bool) -> Result<Option<BankFile>> {
    let extension = name
        .rsplit_once('.')
        .map_or("", |(_, e)| e)
        .to_ascii_lowercase();
    match extension.as_str() {
        "xlsx" | "xls" => read(&sheet::grid(bytes, extension == "xls")?, true, foreign),
        "xml" | "dbf" => Ok(None),
        _ => {
            let text = decode(bytes);
            // The preamble does not tell the separator: each one is tried.
            for separator in [';', ',', '\t'] {
                let Ok(rows) = split(&text, separator, MOST_ROWS) else {
                    continue;
                };
                if let Some(file) = read(&rows, false, foreign)? {
                    return Ok(Some(file));
                }
            }
            Ok(None)
        }
    }
}

/// The row with the names and its layout.
fn header(rows: &[Vec<String>]) -> Option<(usize, &'static Layout)> {
    rows.iter()
        .take(PREAMBLE)
        .enumerate()
        .find_map(|(at, row)| {
            let names: Vec<String> = row.iter().map(|c| compact(c)).collect();
            LAYOUTS
                .iter()
                .find(|l| {
                    l.need.iter().all(|n| names.contains(&compact(n)))
                        && (!l.many_rows
                            || rows[at + 1..]
                                .iter()
                                .take(40)
                                .any(|r| r.iter().any(|c| long_date(c).is_some())))
                })
                .map(|l| (at, l))
        })
}

/// Where each column stands, by its name without case, diacritics and punctuation.
struct Columns(HashMap<String, usize>);

impl Columns {
    fn new(names: &[String]) -> Self {
        let mut found = HashMap::new();
        for (at, name) in names.iter().enumerate() {
            let name = compact(name);
            if !name.is_empty() {
                found.entry(name).or_insert(at);
            }
        }
        Columns(found)
    }

    fn at(&self, column: &str) -> Option<usize> {
        self.0.get(&compact(column)).copied()
    }

    fn get<'a>(&self, row: &'a [String], column: &str) -> &'a str {
        self.at(column)
            .and_then(|at| row.get(at))
            .map_or("", |v| v.trim())
    }

    fn first<'a>(&self, row: &'a [String], columns: &[&str]) -> &'a str {
        columns
            .iter()
            .map(|c| self.get(row, c))
            .find(|v| !v.is_empty())
            .unwrap_or_default()
    }
}

/// The rows of ING: each value goes under the nearest name, since the values can stand one
/// cell before it, and the rows without a date go on with the details.
fn joined(names: &[String], rows: &[Vec<String>], layout: &Layout) -> Vec<Vec<String>> {
    let columns = Columns::new(names);
    let (Some(date), Some(details)) = (columns.at(layout.date[0]), columns.at(layout.details[0].1))
    else {
        return Vec::new();
    };
    let places: Vec<usize> = (0..names.len())
        .filter(|&at| !names[at].trim().is_empty())
        .collect();
    let mut found: Vec<Vec<String>> = Vec::new();
    let mut open = false;
    for row in rows {
        let mut own = vec![String::new(); names.len()];
        for (at, value) in row.iter().enumerate() {
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            if let Some(&place) = places.iter().min_by_key(|&&p| (p.abs_diff(at), p < at)) {
                if !own[place].is_empty() {
                    own[place].push(' ');
                }
                own[place].push_str(value);
            }
        }
        let balance = row.iter().any(|c| {
            let c = compact(c);
            c.starts_with("SOLDINITIAL") || c.starts_with("SOLDFINAL")
        });
        if long_date(&own[date]).is_some() {
            found.push(own);
            open = true;
        } else if own[date].is_empty() && !balance && open {
            if let Some(last) = found.last_mut()
                && !own[details].is_empty()
            {
                last[details].push_str("; ");
                last[details].push_str(&own[details]);
            }
        } else if compact(&own[date]) != "DATA" {
            // A page repeats the names; anything else ends the transaction.
            open = false;
        }
    }
    found
}

/// `24 septembrie 2026`.
fn long_date(text: &str) -> Option<NaiveDate> {
    const MONTHS: [&str; 12] = [
        "IANUARIE",
        "FEBRUARIE",
        "MARTIE",
        "APRILIE",
        "MAI",
        "IUNIE",
        "IULIE",
        "AUGUST",
        "SEPTEMBRIE",
        "OCTOMBRIE",
        "NOIEMBRIE",
        "DECEMBRIE",
    ];
    let mut words = text.split_whitespace();
    let day = words.next()?.parse().ok()?;
    let name = compact(words.next()?);
    let month = MONTHS.iter().position(|m| *m == name)?;
    let year = words.next()?.parse().ok()?;
    NaiveDate::from_ymd_opt(year, u32::try_from(month).ok()? + 1, day)
}

fn date(text: &str, month_first: bool) -> Option<NaiveDate> {
    if let Some(date) = long_date(text) {
        return Some(date);
    }
    let day = text.split([' ', 'T']).next()?;
    let parts: Vec<&str> = day.split(['.', '/', '-']).collect();
    let (year, month, day) = match parts[..] {
        [all] if all.len() == 8 => return NaiveDate::parse_from_str(all, "%Y%m%d").ok(),
        [year, month, day] if year.len() == 4 => (year, month, day),
        [month, day, year] if month_first && text.contains('/') => (year, month, day),
        [day, month, year] => (year, month, day),
        _ => return None,
    };
    let number = |t: &str| t.parse::<u32>().ok();
    let year = match year.len() {
        4 => number(year)?,
        2 => 2000 + number(year)?,
        _ => return None,
    };
    NaiveDate::from_ymd_opt(i32::try_from(year).ok()?, number(month)?, number(day)?)
}

/// Whether the dates with `/` write the month first, when one of them tells it.
fn month_first<'a>(dates: impl Iterator<Item = &'a str>) -> Option<bool> {
    dates
        .filter_map(|d| {
            let mut parts = d.split([' ', 'T']).next()?.split('/');
            let first: u32 = parts.next()?.parse().ok()?;
            let second: u32 = parts.next()?.parse().ok()?;
            (first <= 31 && (first > 12 || second > 12)).then_some(second > 12)
        })
        .next()
}

fn amount(text: &str, sheet: bool) -> Option<Money> {
    // A number cell of a spreadsheet has a point and may have more decimals than money.
    if sheet
        && !text.contains(',')
        && let Some(units) = parse_fixed(text, 6)
    {
        let bani = i64::try_from(divide(units.into(), 10_000)).ok()?;
        return Money::from_bani(bani).limited().ok();
    }
    parse_amount(text)
}

/// A currency code, with the old and the spoken names of the leu.
fn currency(text: &str) -> String {
    let code = text.trim().to_ascii_uppercase();
    match code.as_str() {
        "LEI" | "ROL" => "RON".to_owned(),
        _ if code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()) => code,
        _ => String::new(),
    }
}

/// The account and the currency that the text above the table names.
fn above(cells: &[&str]) -> (String, String) {
    let iban = cells
        .iter()
        .map(|c| iban_in(c))
        .find(|i| !i.is_empty())
        .unwrap_or_default();
    let code = cells.iter().enumerate().find_map(|(at, cell)| {
        let label = compact(cell);
        if !["VALUTA", "MONEDA", "NUMARCONT"]
            .iter()
            .any(|l| label.starts_with(l))
        {
            return None;
        }
        // The value is in the next cell, or the last word of this one.
        [cells.get(at + 1).copied(), Some(*cell)]
            .into_iter()
            .flatten()
            .filter_map(|t| t.split([' ', ':']).next_back())
            .map(currency)
            .find(|c| !c.is_empty())
    });
    (iban, code.unwrap_or_default())
}

fn transfer_day(cells: &[&str], labels: &[&str]) -> Option<NaiveDate> {
    cells.iter().enumerate().find_map(|(at, cell)| {
        let found = compact(cell);
        if !labels.iter().any(|l| found.starts_with(&compact(l))) {
            return None;
        }
        let after = cell.split_once(':').map_or("", |(_, t)| t.trim());
        date(after, false).or_else(|| date(cells.get(at + 1)?, false))
    })
}

/// The text after one of these words, up to the next `;`.
fn after<'a>(text: &'a str, labels: &[&str]) -> &'a str {
    labels
        .iter()
        .find_map(|label| text.split_once(label))
        .and_then(|(_, rest)| rest.split(';').next())
        .map_or("", str::trim)
}

fn read(rows: &[Vec<String>], sheet: bool, foreign: bool) -> Result<Option<BankFile>> {
    let Some((at, layout)) = header(rows) else {
        return Ok(None);
    };
    let names = &rows[at];
    let columns = Columns::new(names);
    let preamble: Vec<&str> = rows[..at]
        .iter()
        .flatten()
        .map(|c| c.trim())
        .filter(|c| !c.is_empty())
        .collect();
    let (mut own_iban, above_currency) = if layout.source == Source::Bank {
        above(&preamble)
    } else {
        Default::default()
    };
    let transferred = transfer_day(&preamble, layout.transfer);
    let merged;
    let body = if layout.many_rows {
        merged = joined(names, &rows[at + 1..], layout);
        &merged[..]
    } else {
        &rows[at + 1..]
    };
    let order = month_first(body.iter().map(|r| columns.first(r, layout.date)));
    let mut found: Vec<(String, BankTransaction)> = Vec::new();
    let (mut left, mut fees_left) = (0, 0);
    let mut slashes = false;
    for row in body {
        let get = |column: &str| columns.get(row, column);
        let written = columns.first(row, layout.date);
        // A total, a balance or a repeated header has no date.
        if transferred.is_none() && (written.is_empty() || written.starts_with(char::is_alphabetic))
        {
            continue;
        }
        let (only, wanted) = layout.only;
        if !only.is_empty() && compact(get(only)) != compact(wanted)
            || layout
                .skip
                .iter()
                .any(|(column, value)| compact(get(column)) == compact(value))
        {
            left += 1;
            continue;
        }
        let mut reference = columns.first(row, layout.reference).to_owned();
        if layout.source == Source::Courier {
            // Excel writes a parcel number as `'524…` or `80,009,…`.
            reference.retain(|c| c.is_alphanumeric() || c == '-');
            // The row of totals has none.
            if reference.is_empty() {
                continue;
            }
        }
        let day = match transferred {
            Some(day) => day,
            None => date(written, order == Some(true))
                .ok_or_else(|| bad(format!("Data „{written}” nu este corectă")))?,
        };
        slashes |= written.contains('/');
        let money = |column: &str| -> Result<Money> {
            let text = get(column);
            if !text.bytes().any(|b| b.is_ascii_digit()) {
                return Ok(Money::ZERO);
            }
            amount(text, sheet).ok_or_else(|| {
                bad(format!(
                    "Operațiunea din {written}: suma din coloana „{column}” nu poate fi citită"
                ))
            })
        };
        let main = if layout.debit.is_empty() {
            money(layout.amount)?
        } else {
            let (credit, debit) = (money(layout.credit)?, money(layout.debit)?);
            if credit.is_zero() {
                -debit.abs()
            } else {
                credit.abs()
            }
        };
        let mut code = currency(get(layout.currency));
        if code.is_empty()
            && layout.source == Source::Courier
            && let Some(next) = columns.at(layout.amount).map(|c| c + 1)
            && names.get(next).is_some_and(|n| n.trim().is_empty())
        {
            code = currency(row.get(next).map_or("", String::as_str));
        }
        let mut fee = match layout.fee {
            Fee::None => Money::ZERO,
            Fee::Signed(column) => money(column)?,
            Fee::Cost(column) => -money(column)?,
            Fee::Total { total, fee } => {
                if get(total).is_empty() {
                    -money(fee)?.abs()
                } else {
                    money(total)? - main
                }
            }
        };
        let fee_code = currency(get(layout.fee_currency));
        if !fee.is_zero() && !fee_code.is_empty() && fee_code != code {
            fee = Money::ZERO;
            fees_left += 1;
        }
        let refund = -money(layout.refund)?.abs();

        let mut details: Vec<String> = layout
            .details
            .iter()
            .filter(|(_, column)| !get(column).is_empty())
            .map(|(word, column)| format!("{word}{}", get(column)))
            .collect();
        if layout.source == Source::Courier {
            details.insert(0, format!("{}, AWB {reference}", layout.said));
        }
        let details = details.join("; ");
        let incoming = !main.is_negative();
        let wanted = if incoming {
            layout.name_in
        } else {
            layout.name_out
        };
        let mut name = if layout.name_joined {
            let parts: Vec<&str> = wanted.iter().map(|c| get(c)).collect();
            parts.join(" ").trim().to_owned()
        } else {
            columns.first(row, wanted).to_owned()
        };
        let mut iban = get(layout.iban).to_owned();
        match layout.source {
            Source::Courier => {
                // The address follows the name: `(str. …)` at DPD, `RO-500004 …` at GLS.
                let end = [name.find('('), name.find(" RO-")].into_iter().flatten();
                name.truncate(end.min().unwrap_or(name.len()));
            }
            Source::Bank => {
                if own_iban.is_empty() || !layout.account.is_empty() {
                    let account = iban_in(get(layout.account));
                    if !account.is_empty() {
                        own_iban = account;
                    }
                }
                if name.is_empty() {
                    let labels: &[&str] = if incoming {
                        &["Ordonator:", "Platitor:"]
                    } else {
                        &["Beneficiar:"]
                    };
                    name = after(&details, labels).to_owned();
                }
                if iban.is_empty() {
                    iban = Some(iban_in(&details))
                        .filter(|i| *i != own_iban)
                        .unwrap_or_default();
                }
                if reference.is_empty() {
                    reference = after(&details, &["Referinta:"]).to_owned();
                }
            }
            Source::Processor => {}
        }
        let mut add = |amount: Money, name: &str, iban: &str, details: &str| {
            if amount.is_zero() {
                return Ok(());
            }
            if found.len() == MAX_TRANSACTIONS {
                return Err(Error::TooLarge);
            }
            let line = BankTransaction {
                date: day,
                amount: amount.abs(),
                incoming: !amount.is_negative(),
                name: short(name),
                iban: short(iban),
                reference: short(&reference),
                details: short(details),
            };
            found.push((code.clone(), line));
            Ok(())
        };
        add(main, &name, &iban, &details)?;
        let back = format!("Rambursare {}; {details}", layout.said);
        add(refund, &name, "", &back)?;
        // The word `Comision` proposes the account of bank charges; no name of a buyer
        // may stand here, or the fee would go to the buyer.
        let charge = format!("Comision {}, tranzacția {reference}", layout.said);
        add(fee, "", "", &charge)?;
    }

    let mut notes = Vec::new();
    let mut codes: Vec<&str> = found.iter().map(|f| f.0.as_str()).collect();
    codes.retain(|c| !c.is_empty());
    codes.sort_unstable();
    codes.dedup();
    let chosen = match codes[..] {
        [] => above_currency,
        [one] => one.to_owned(),
        _ => {
            let fitting: Vec<&&str> = codes.iter().filter(|c| (**c != "RON") == foreign).collect();
            let [one] = fitting[..] else {
                return Err(bad(format!(
                    "Fișierul are operațiuni în mai multe monede ({}). Exportați câte un fișier \
                     pentru fiecare monedă",
                    codes.join(", ")
                )));
            };
            let one = (*one).to_owned();
            let before = found.len();
            found.retain(|(code, _)| code.is_empty() || *code == one);
            notes.push(format!(
                "Au rămas deoparte {} operațiuni în alte monede decât {one}",
                before - found.len()
            ));
            one
        }
    };
    if left > 0 {
        notes.push(format!(
            "Au rămas deoparte {left} rânduri nefinalizate (în așteptare, refuzate sau fără \
             mișcare de bani)"
        ));
    }
    if fees_left > 0 {
        notes.push(format!(
            "{fees_left} comisioane sunt în altă monedă și nu au fost preluate"
        ));
    }
    if layout.name == "Activitate PayPal" && slashes && order.is_none() {
        notes.push(
            "Datele au fost citite zi/lună/an. Verificați-le: un cont PayPal poate scrie luna \
             înaintea zilei"
                .to_owned(),
        );
    }
    Ok(Some(BankFile {
        format: layout.name,
        iban: own_iban,
        currency: chosen,
        transactions: found.into_iter().map(|f| f.1).collect(),
        notes,
        ..BankFile::default()
    }))
}
