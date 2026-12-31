//! Two more sources of the statement of a register: the XML files of collections and
//! payments that "Import date" describes, and the cash-on-delivery payouts of DPD Romania.
//! Both become a statement, matched and checked as one of a file (bank_import.rs).
//!
//! DPD: Web API of DPD Romania, <https://api.dpd.ro/api/docs/> (read 27.12.2026), section
//! 2.10, `POST https://api.dpd.ro/v1/payments` with the structures 3.30 `Payout` and 3.30.1
//! `PayoutDetails`. It sends the user, the password and the period.
//!
//! The reference program also reads the statement of Libra Bank online. The API of that bank is documented
//! only behind a sign-in, so it is not built.

use chrono::NaiveDate;
use serde_json::{Value, json};

use crate::account::Symbol;
use crate::bank_import::{
    BankFile, BankTransaction, MAX_TRANSACTIONS, Statement, parse_amount, parse_date,
};
use crate::fx_treasury::is_currency_money;
use crate::ledger::Ledger;
use crate::money::Money;
use crate::online_store::Connection;
use crate::shop::{money, text};
use crate::spv::{Http, Method, Request};
use crate::{Error, Result, xml};

const DPD: &str = "https://api.dpd.ro/v1/payments";
const ANSWER: usize = 8 * 1024 * 1024;

fn bad(text: impl Into<String>) -> Error {
    Error::Invalid(text.into())
}

/// A file `<Incasari>` or `<Plati>` as a statement of `account`; `None` for another file.
/// A line that names another treasury account is left out.
pub(crate) fn cash_xml(bytes: &[u8], account: &Symbol) -> Result<Option<BankFile>> {
    let start = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if !start.trim_ascii_start().starts_with(b"<") {
        return Ok(None);
    }
    let Ok(root) = xml::parse(bytes) else {
        return Ok(None);
    };
    let incoming = match root.name.as_str() {
        "Incasari" => true,
        "Plati" => false,
        _ => return Ok(None),
    };
    let mut file = BankFile {
        format: if incoming {
            "XML încasări"
        } else {
            "XML plăți"
        },
        ..BankFile::default()
    };
    for (at, line) in root.all("Linie").enumerate() {
        let row = at + 1;
        let own = line.value("Cont");
        if !own.is_empty()
            && !own
                .parse::<Symbol>()
                .is_ok_and(|s| s.belongs_to(account.as_str()))
        {
            continue;
        }
        let date = parse_date(line.value("Data"))
            .ok_or_else(|| bad(format!("Linia {row}: data nu este corectă")))?;
        let amount = parse_amount(line.value("Suma"))
            .filter(|a| !a.is_zero())
            .ok_or_else(|| bad(format!("Linia {row}: suma nu este corectă")))?;
        let currency = line.value("Moneda").to_ascii_uppercase();
        if !currency.is_empty() {
            if !file.currency.is_empty() && file.currency != currency {
                return Err(bad("Fișierul are sume în mai multe monede"));
            }
            file.currency = currency;
        }
        let invoice = line.value("FacturaNumar");
        let details = [
            if invoice.is_empty() {
                String::new()
            } else {
                format!("factura {invoice}")
            },
            line.value("Explicatie").to_owned(),
            line.value("CodFiscal").to_owned(),
        ]
        .join(" ");
        if file.transactions.len() == MAX_TRANSACTIONS {
            return Err(Error::TooLarge);
        }
        file.transactions.push(BankTransaction {
            date,
            amount: amount.abs(),
            incoming: incoming != amount.is_negative(),
            reference: line.value("Numar").chars().take(100).collect(),
            details: details.trim().chars().take(500).collect(),
            ..BankTransaction::default()
        });
    }
    Ok(Some(file))
}

/// The payouts of the period as a statement: one line for each shipment, or for the payout
/// when DPD gives no details. `lei` says the currency of the account that takes them.
pub fn dpd_statement(
    connection: &Connection,
    http: &dyn Http,
    from: NaiveDate,
    to: NaiveDate,
    lei: bool,
) -> Result<BankFile> {
    if from > to || (to - from).num_days() > 366 {
        return Err(Error::InvalidPeriod);
    }
    let body = json!({
        "userName": connection.user,
        "password": connection.secret,
        "language": "EN",
        "fromDate": format!("{from}T00:00:00+0200"),
        "toDate": format!("{to}T23:59:59+0200"),
        "includeDetails": true,
    });
    let answer = http.send(Request {
        method: Method::Post,
        url: DPD.to_owned(),
        headers: vec![("Content-Type", "application/json; charset=utf-8".to_owned())],
        body: body.to_string().into_bytes(),
        limit: ANSWER,
    })?;
    let refused = || {
        bad(format!(
            "DPD nu a dat plățile (cod {}). Verificați utilizatorul și parola",
            answer.status
        ))
    };
    if answer.status != 200 || answer.body.len() > ANSWER {
        return Err(refused());
    }
    let value: Value = serde_json::from_slice(&answer.body).map_err(|_| refused())?;
    // DPD answers 200 also with an error.
    if value.get("error").is_some_and(|e| !e.is_null()) {
        return Err(refused());
    }
    let payouts = value
        .get("payouts")
        .and_then(Value::as_array)
        .ok_or_else(refused)?;
    let mut file = BankFile {
        format: "DPD",
        ..BankFile::default()
    };
    let odd = || bad("DPD: o plată nu poate fi citită");
    for payout in payouts {
        let currency = text(payout, "currency");
        if (currency == "RON") != lei {
            continue;
        }
        if !file.currency.is_empty() && file.currency != currency {
            return Err(bad("DPD are în perioadă plăți în mai multe valute"));
        }
        file.currency = currency;
        let date = parse_date(&text(payout, "date")).ok_or_else(odd)?;
        let document = text(payout, "docId");
        let mut add = |amount: Money, name: String, reference: String, details: String| {
            if amount.is_zero() {
                return Ok(());
            }
            if file.transactions.len() == MAX_TRANSACTIONS {
                return Err(Error::TooLarge);
            }
            file.transactions.push(BankTransaction {
                date,
                amount: amount.abs(),
                incoming: !amount.is_negative(),
                name,
                iban: String::new(),
                reference,
                details,
            });
            Ok(())
        };
        let details = payout
            .get("details")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        if details.is_empty() {
            let amount = money(payout, "amount").ok_or_else(odd)?;
            let said = format!("Decont DPD {document}");
            add(amount, String::new(), document.clone(), said)?;
            continue;
        }
        for row in details {
            let amount = money(row, "amount").ok_or_else(odd)?;
            let shipment = text(row, "shipmentId");
            let said = [
                "Ramburs DPD AWB".to_owned(),
                shipment.clone(),
                text(row, "ref1"),
                text(row, "ref2"),
                text(row, "note"),
                format!("decont {document}"),
            ]
            .join(" ");
            let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
            add(amount, text(row, "recipient"), shipment, said)?;
        }
    }
    Ok(file)
}

impl Ledger {
    /// The payouts of DPD with what is proposed for each, for the register of `account`.
    pub fn dpd_preview(
        &self,
        account: &Symbol,
        connection: &Connection,
        http: &dyn Http,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Statement> {
        self.require_treasury(account)?;
        let file = dpd_statement(connection, http, from, to, !is_currency_money(account))?;
        self.match_statement(account, file)
    }
}
