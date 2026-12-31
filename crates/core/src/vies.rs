//! VIES, the check of the VAT numbers of the member states, which declaration 390 uses for
//! the partners. The contract is the one the Commission publishes:
//! <https://ec.europa.eu/assets/taxud/vow-information/swagger_publicVAT.yaml> (read
//! 27.12.2026). Nothing is asked until an Admin turns the check on for the company; then the
//! number of the partner and that of the company leave the computer.

use serde::Serialize;
use serde_json::{Value, json};

use crate::ledger::{Actor, Ledger, log, put_setting};
use crate::spv::{Http, Method, Request};
use crate::{Error, Result};

const SERVICE: &str = "https://ec.europa.eu/taxation_customs/vies/rest-api/check-vat-number";
const LIMIT: usize = 64 * 1024;
/// The member states and Northern Ireland, by the letters of their VAT numbers.
const STATES: [&str; 28] = [
    "AT", "BE", "BG", "CY", "CZ", "DE", "DK", "EE", "EL", "ES", "FI", "FR", "HR", "HU", "IE", "IT",
    "LT", "LU", "LV", "MT", "NL", "PL", "PT", "RO", "SE", "SI", "SK", "XI",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ViesAnswer {
    pub country: String,
    pub number: String,
    pub valid: bool,
    /// As the member state gives it; empty when it gives none.
    pub name: String,
    pub address: String,
    pub date: String,
    /// The number that proves the check, given when the company is a VAT payer.
    pub consultation: String,
}

/// The letters and the number of a VAT code as VIES takes them.
fn parts(country: &str, code: &str) -> Result<(&'static str, String)> {
    let country = match country.trim().to_ascii_uppercase().as_str() {
        "GR" => "EL".to_owned(),
        other => other.to_owned(),
    };
    let state = STATES
        .into_iter()
        .find(|s| *s == country)
        .ok_or_else(|| Error::Invalid(format!("Țara „{country}” nu este în VIES")))?;
    let mut number: String = code
        .chars()
        .filter(|c| !matches!(c, ' ' | '.' | '-'))
        .collect::<String>()
        .to_ascii_uppercase();
    for prefix in [state, if state == "EL" { "GR" } else { state }] {
        if let Some(rest) = number.strip_prefix(prefix) {
            number = rest.to_owned();
            break;
        }
    }
    // A longer Romanian number is a personal code, which is never sent.
    let longest = if state == "RO" { 10 } else { 15 };
    let fits = (2..=longest).contains(&number.len())
        && number
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'*');
    if !fits {
        return Err(Error::Invalid(
            "Codul de TVA al partenerului lipsește sau nu este corect".to_owned(),
        ));
    }
    Ok((state, number))
}

fn unreadable() -> Error {
    Error::Refused("Răspunsul VIES nu poate fi citit")
}

/// Asks about one number. `requester` is the company's own VAT number, without `RO`.
pub fn check(
    http: &dyn Http,
    country: &str,
    code: &str,
    requester: Option<&str>,
) -> Result<ViesAnswer> {
    let (state, number) = parts(country, code)?;
    let mut asked = json!({ "countryCode": state, "vatNumber": number });
    if let Some(own) = requester {
        asked["requesterMemberStateCode"] = json!("RO");
        asked["requesterNumber"] = json!(own);
    }
    let answer = http.send(Request {
        method: Method::Post,
        url: SERVICE.to_owned(),
        headers: vec![
            ("Content-Type", "application/json".to_owned()),
            ("Accept", "application/json".to_owned()),
        ],
        body: asked.to_string().into_bytes(),
        limit: LIMIT,
    })?;
    if answer.body.len() > LIMIT {
        return Err(unreadable());
    }
    let found: Value = serde_json::from_slice(&answer.body).map_err(|_| unreadable())?;
    let failed = found.get("actionSucceed") == Some(&Value::Bool(false));
    if failed || answer.status != 200 {
        // Only the code of the error is shown, such as MS_UNAVAILABLE.
        let why: String = found["errorWrappers"][0]["error"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_ascii_uppercase() || *c == '_')
            .take(40)
            .collect();
        return Err(Error::Invalid(format!(
            "VIES nu a verificat codul ({}). Încercați mai târziu.",
            if why.is_empty() { "fără motiv" } else { &why }
        )));
    }
    let text = |key: &str| {
        let value = found[key].as_str().unwrap_or_default().trim();
        // `---` is how a member state says that it does not publish the field.
        let value = if value == "---" { "" } else { value };
        value.chars().take(200).collect::<String>()
    };
    Ok(ViesAnswer {
        country: state.to_owned(),
        number,
        valid: found["valid"].as_bool().ok_or_else(unreadable)?,
        name: text("name"),
        address: text("address"),
        date: text("requestDate"),
        consultation: text("requestIdentifier"),
    })
}

impl Ledger {
    pub fn vies_enabled(&self) -> Result<bool> {
        Ok(self.setting("option.vies")?.as_deref() == Some("1"))
    }

    /// Only an Admin lets the numbers leave the computer.
    pub fn set_vies(&mut self, actor: &Actor, on: bool) -> Result<()> {
        if !actor.admin {
            return Err(Error::AdminOnly);
        }
        let tx = self.write()?;
        if on && !self.vies_enabled()? {
            actor.confirm(
                "La verificarea în VIES, serviciul Comisiei Europene primește codul de TVA al \
                 partenerului și codul de TVA al societății. Porniți verificarea?"
                    .to_owned(),
            )?;
        }
        put_setting(&tx, "option.vies", if on { "1" } else { "0" })?;
        log(
            &tx,
            actor,
            "verificare VIES",
            if on { "pornită" } else { "oprită" },
        )?;
        tx.commit()?;
        Ok(())
    }
}
