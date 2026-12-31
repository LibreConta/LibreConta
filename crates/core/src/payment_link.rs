//! The payment link of a sale, with euPlătesc or Netopia. The link is kept with the sale
//! and printed on the invoice while the sale still owes that amount.
//!
//! - euPlătesc, <https://manager.euplatesc.ro/v3/?page=docs> (read 27.12.2026): the address
//!   of the payment page with `amount, curr, invoice_id, order_desc, merch_id, timestamp,
//!   nonce` and `fp_hash`, the HMAC-MD5 with the secret key over the length and the value of
//!   each of those seven. It is made here: nothing is sent.
//! - Netopia Payments API v2, document 2.10 of 12.11.2026, <https://doc.netopia-payments.com/>:
//!   `POST /payment/card/start` with the API key in `Authorization` gives `paymentURL`.
//!
//! The program does not learn that a link was paid: the money is booked from the statement.

use chrono::{NaiveDate, NaiveDateTime};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};

use crate::company::Company;
use crate::document::Direction;
use crate::ledger::{Actor, Ledger, log};
use crate::md5::hmac_md5;
use crate::money::Money;
use crate::online_store::{Connection, Service};
use crate::partner::{Partner, PartnerKind};
use crate::spv::{Http, Method, Request, encoded};
use crate::{Error, Result};

const EUPLATESC: &str = "https://secure.euplatesc.ro/tdsprocess/tranzactd.php";
const NETOPIA: &str = "https://secure.mobilpay.ro/pay/payment/card/start";
const ANSWER: usize = 64 * 1024;
const URL: usize = 2_000;

#[derive(Debug, Clone, Serialize)]
pub struct PaymentLink {
    pub document: i64,
    pub provider: String,
    pub url: String,
    pub amount: Money,
    pub currency: String,
    pub created: String,
    /// The sale is validated and still owes exactly this amount.
    pub current: bool,
}

/// Plain ASCII text of at most `limit` characters, without Romanian marks.
fn plain(text: &str, limit: usize) -> String {
    text.chars()
        .map(|c| match c {
            'ă' | 'â' => 'a',
            'Ă' | 'Â' => 'A',
            'î' => 'i',
            'Î' => 'I',
            'ș' | 'ş' => 's',
            'Ș' | 'Ş' => 'S',
            'ț' | 'ţ' => 't',
            'Ț' | 'Ţ' => 'T',
            c if c == ' ' || c.is_ascii_graphic() => c,
            _ => '?',
        })
        .take(limit)
        .collect()
}

fn hex_key(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}

/// What euPlătesc asks of one payment.
pub struct EuPlatescOrder<'a> {
    pub amount: Money,
    pub currency: &'a str,
    pub invoice: &'a str,
    pub description: &'a str,
    /// GMT.
    pub time: NaiveDateTime,
    /// 32 to 64 random hexadecimal characters.
    pub nonce: &'a str,
}

/// The address of the payment page of euPlătesc, signed.
pub fn euplatesc_url(connection: &Connection, order: &EuPlatescOrder<'_>) -> Result<String> {
    let key = hex_key(&connection.secret).ok_or(Error::Refused(
        "Cheia secretă euPlătesc nu este hexazecimală",
    ))?;
    let fields = [
        ("amount", order.amount.to_string()),
        ("curr", order.currency.to_owned()),
        ("invoice_id", plain(order.invoice, 45)),
        ("order_desc", plain(order.description, 127)),
        ("merch_id", connection.user.clone()),
        ("timestamp", order.time.format("%Y%m%d%H%M%S").to_string()),
        ("nonce", order.nonce.to_owned()),
    ];
    let signed: String = fields
        .iter()
        .map(|(_, value)| match value.len() {
            0 => "-".to_owned(),
            length => format!("{length}{value}"),
        })
        .collect();
    let hash: String = hmac_md5(&key, signed.as_bytes())
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect();
    let query: Vec<String> = fields
        .iter()
        .chain([&("fp_hash", hash)])
        .map(|(name, value)| format!("{name}={}", encoded(value)))
        .collect();
    Ok(format!("{EUPLATESC}?{}", query.join("&")))
}

/// Asks Netopia for a payment page for one sale. Sends the amount, the number of the
/// invoice and the contact data of the buyer.
fn netopia_url(
    connection: &Connection,
    http: &dyn Http,
    company: &Company,
    buyer: &Partner,
    order: &EuPlatescOrder<'_>,
) -> Result<String> {
    if buyer.email.trim().is_empty() || buyer.phone.trim().is_empty() {
        return Err(Error::Refused(
            "Netopia cere e-mailul și telefonul clientului: completați-le în Clienți",
        ));
    }
    // A company has one name; a person the given and the family name.
    let (first, last) = buyer
        .name
        .split_once(' ')
        .unwrap_or((buyer.name.as_str(), buyer.name.as_str()));
    let body = json!({
        "config": {
            "notifyUrl": connection.address,
            "redirectUrl": connection.address,
            "language": "ro",
        },
        "order": {
            "posSignature": connection.user,
            "orderID": format!(
                "{}-{}-{}",
                company.code,
                order.invoice,
                order.time.format("%Y%m%d%H%M%S")
            ),
            "dateTime": order.time.format("%Y-%m-%dT%H:%M:%S+00:00").to_string(),
            "description": order.description,
            "amount": amount_number(order.amount),
            "currency": order.currency,
            "billing": {
                "email": buyer.email.trim(),
                "phone": buyer.phone.trim(),
                "firstName": first,
                "lastName": last,
                "city": buyer.city,
                "country": 642,
                "countryName": "Romania",
                "state": buyer.county,
                "postalCode": "",
                "details": buyer.address,
            },
        },
        "payment": { "options": { "installments": 0 }, "instrument": { "type": "card" } },
    });
    let answer = http.send(Request {
        method: Method::Post,
        url: NETOPIA.to_owned(),
        headers: vec![
            ("Authorization", connection.secret.clone()),
            ("Content-Type", "application/json".to_owned()),
        ],
        body: body.to_string().into_bytes(),
        limit: ANSWER,
    })?;
    let refused = || {
        Error::Invalid(format!(
            "Netopia nu a creat linkul (cod {}). Verificați cheia API, semnătura POS și datele \
             clientului",
            answer.status
        ))
    };
    if !(200..300).contains(&answer.status) || answer.body.len() > ANSWER {
        return Err(refused());
    }
    let value: Value = serde_json::from_slice(&answer.body).map_err(|_| refused())?;
    let url = value
        .pointer("/payment/paymentURL")
        .and_then(Value::as_str)
        .ok_or_else(refused)?;
    // The address goes on an invoice.
    let usable = url.starts_with("https://")
        && url.len() <= URL
        && url.bytes().all(|b| b.is_ascii_graphic());
    if usable {
        Ok(url.to_owned())
    } else {
        Err(refused())
    }
}

/// The amount as a JSON number, as the documents of Netopia have it.
#[allow(clippy::cast_precision_loss)]
fn amount_number(amount: Money) -> f64 {
    amount.bani() as f64 / 100.0
}

impl Ledger {
    /// What a validated sale still owes, in its own currency.
    fn owed_now(&self, document: i64) -> Result<(Money, String)> {
        let found = self.document(document)?;
        if found.header.direction != Direction::Out || !found.validated {
            return Err(Error::Refused(
                "Linkul de plată se face pentru o ieșire validată",
            ));
        }
        Ok(match self.currency_of(document)? {
            Some(currency) => (self.unpaid_fx(document)?, currency),
            None => (found.unpaid, "RON".to_owned()),
        })
    }

    pub fn payment_link(&self, document: i64) -> Result<Option<PaymentLink>> {
        let found: Option<(String, String, Money, String, String)> = self
            .conn
            .query_row(
                "SELECT provider, url, amount, currency, created FROM payment_link
                 WHERE document = ?1",
                [document],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        let Some((provider, url, amount, currency, created)) = found else {
            return Ok(None);
        };
        let current = self
            .owed_now(document)
            .is_ok_and(|(owed, unit)| owed == amount && unit == currency);
        Ok(Some(PaymentLink {
            document,
            provider,
            url,
            amount,
            currency,
            created,
            current,
        }))
    }

    /// Makes the link for what the sale still owes. A link of Netopia sends data of the
    /// buyer, so it is asked first.
    #[allow(clippy::too_many_arguments)]
    pub fn make_payment_link(
        &mut self,
        actor: &Actor,
        company: &Company,
        service: Service,
        connection: &Connection,
        http: &dyn Http,
        document: i64,
        time: NaiveDateTime,
        nonce: &str,
    ) -> Result<PaymentLink> {
        let provider = match service {
            Service::Euplatesc => "euplatesc",
            Service::Netopia => "netopia",
            _ => return Err(Error::Refused("Serviciul nu face linkuri de plată")),
        };
        let (amount, currency) = self.owed_now(document)?;
        if amount <= Money::ZERO {
            return Err(Error::Refused("Factura nu mai are sumă de încasat"));
        }
        let found = self.document(document)?;
        let buyer = self
            .partners(PartnerKind::Customer)?
            .into_iter()
            .find(|p| p.id == found.header.partner)
            .ok_or(Error::UnknownRecord("Clientul"))?;
        let number = found.header.number;
        let date: NaiveDate = found.header.date;
        let description = plain(
            &format!(
                "Factura {number} din {} - {}",
                date.format("%d.%m.%Y"),
                company.name
            ),
            127,
        );
        let order = EuPlatescOrder {
            amount,
            currency: &currency,
            invoice: &number,
            description: &description,
            time,
            nonce,
        };
        let url = if service == Service::Netopia {
            actor.confirm(format!(
                "Se trimit la Netopia suma {amount} {currency}, numărul facturii {number} și \
                 numele, adresa, telefonul și e-mailul clientului {}. Continuați?",
                buyer.name
            ))?;
            netopia_url(connection, http, company, &buyer, &order)?
        } else {
            euplatesc_url(connection, &order)?
        };
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO payment_link (document, provider, url, amount, currency, created)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (document) DO UPDATE SET
                 (provider, url, amount, currency, created) = (?2, ?3, ?4, ?5, ?6)",
            params![
                document,
                provider,
                url,
                amount,
                currency,
                time.format("%Y-%m-%d %H:%M:%S").to_string()
            ],
        )?;
        log(
            &tx,
            actor,
            "link de plată",
            &format!("{number} {provider} {amount} {currency}"),
        )?;
        tx.commit()?;
        self.payment_link(document)?
            .ok_or(Error::UnknownRecord("Linkul de plată"))
    }

    pub fn delete_payment_link(&mut self, actor: &Actor, document: i64) -> Result<()> {
        let tx = self.write()?;
        let removed = tx.execute("DELETE FROM payment_link WHERE document = ?1", [document])?;
        if removed == 0 {
            return Err(Error::UnknownRecord("Linkul de plată"));
        }
        log(&tx, actor, "ștergere link de plată", &document.to_string())?;
        tx.commit()?;
        Ok(())
    }
}
