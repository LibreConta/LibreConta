//! The register of VAT payers of ANAF for the partners of the books: what is sent, and
//! what is kept of the answer.
//!
//! The client is [`crate::spv::register_many`]. It follows `doc_WS_V9.txt` of
//! static.anaf.ro (service v9, published 04.02.2025, read 27.12.2026): at most 100 codes
//! in a request and one request a second. Only a fiscal code and a date leave the computer.
//! Nothing about a person or a foreign partner is sent.

use chrono::{Local, NaiveDate};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::fiscal::county;
use crate::ledger::{Actor, Ledger, log};
use crate::partner::{Partner, PartnerKind};
use crate::spv::PartnerData;
use crate::{Error, Result};

/// The tax code as the register takes it: a Romanian code of 2 to 10 digits, with or
/// without `RO`. `None` for a foreign partner, a personal code (13 digits) and no code.
pub fn register_code(country: &str, tax_code: &str) -> Option<u64> {
    if !matches!(country, "" | "RO") {
        return None;
    }
    let text: String = tax_code.chars().filter(|c| !c.is_whitespace()).collect();
    let text = text.to_ascii_uppercase();
    let digits = text.strip_prefix("RO").unwrap_or(&text);
    let code = (2..=10).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit());
    code.then(|| digits.parse().ok())?.filter(|c| *c > 0)
}

/// A partner with what a check needs of it.
#[derive(Debug, Clone)]
pub struct ToCheck {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub tax_code: String,
    /// `None` when nothing of this partner is sent.
    pub register_code: Option<u64>,
}

/// What a check found for one partner.
#[derive(Debug, Clone, Serialize)]
pub struct Checked {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub tax_code: String,
    /// `verified`, `unknown`, `skipped` or `failed`.
    pub outcome: &'static str,
    pub message: String,
}

impl Checked {
    pub fn without_answer(partner: &ToCheck, outcome: &'static str, message: String) -> Self {
        Checked {
            id: partner.id,
            code: partner.code.clone(),
            name: partner.name.clone(),
            tax_code: partner.tax_code.clone(),
            outcome,
            message,
        }
    }
}

/// The check that is kept with a partner.
#[derive(Debug, Clone, Serialize)]
pub struct PartnerCheck {
    pub partner: i64,
    pub date: NaiveDate,
    pub known: bool,
    pub vat: bool,
    pub cash_vat: bool,
    pub inactive: bool,
    pub efactura: bool,
}

/// What the register says, in one line.
fn said(data: &PartnerData) -> String {
    let mut parts = vec![if data.vat {
        "plătitor de TVA"
    } else {
        "neplătitor de TVA"
    }];
    if data.cash_vat {
        parts.push("aplică TVA la încasare");
    }
    parts.push(if data.efactura {
        "înscris în RO e-Factura"
    } else {
        "neînscris în RO e-Factura"
    });
    if data.inactive {
        parts.push("INACTIV");
    }
    parts.join(", ")
}

impl Ledger {
    /// The partners of one kind after `after`, at most `limit`, in the order of their ids,
    /// and how many of the kind are still after `after`.
    pub fn partners_to_check(
        &self,
        kind: PartnerKind,
        after: i64,
        limit: usize,
    ) -> Result<(Vec<ToCheck>, usize)> {
        let left: i64 = self.conn.query_row(
            "SELECT count(*) FROM partner WHERE kind = ?1 AND id > ?2",
            params![kind.code(), after],
            |r| r.get(0),
        )?;
        let mut statement = self.conn.prepare(
            "SELECT id, code, name, tax_code, country FROM partner
             WHERE kind = ?1 AND id > ?2 ORDER BY id LIMIT ?3",
        )?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = statement.query_map(params![kind.code(), after, limit], |r| {
            let tax_code: String = r.get(3)?;
            let country: String = r.get(4)?;
            Ok(ToCheck {
                id: r.get(0)?,
                code: r.get(1)?,
                name: r.get(2)?,
                register_code: register_code(&country, &tax_code),
                tax_code,
            })
        })?;
        Ok((
            rows.collect::<rusqlite::Result<_>>()?,
            usize::try_from(left).unwrap_or_default(),
        ))
    }

    pub fn partner_to_check(&self, kind: PartnerKind, id: i64) -> Result<ToCheck> {
        let (found, _) = self.partners_to_check(kind, id.saturating_sub(1), 1)?;
        found
            .into_iter()
            .find(|p| p.id == id)
            .ok_or(Error::UnknownRecord("Partenerul"))
    }

    /// Records what the register said about the code `cui` on `date`: `RO` before the code
    /// of a VAT payer and not otherwise; the name, the address and the trade register only
    /// where they are empty; the status of VAT on collection; the date of the check.
    pub fn apply_check(
        &mut self,
        actor: &Actor,
        kind: PartnerKind,
        id: i64,
        cui: u64,
        date: NaiveDate,
        data: Option<&PartnerData>,
    ) -> Result<Checked> {
        let tx = self.write()?;
        let row: Option<[String; 8]> = tx
            .query_row(
                "SELECT code, name, tax_code, country, county, city, address, trade_register
                 FROM partner WHERE id = ?1 AND kind = ?2",
                params![id, kind.code()],
                |r| {
                    let mut row: [String; 8] = Default::default();
                    for (at, value) in row.iter_mut().enumerate() {
                        *value = r.get(at)?;
                    }
                    Ok(row)
                },
            )
            .optional()?;
        let Some(
            [
                code,
                name,
                tax_code,
                country,
                old_county,
                city,
                address,
                register,
            ],
        ) = row
        else {
            return Err(Error::UnknownRecord("Partenerul"));
        };
        // The answer is about the code that was sent, not about one typed meanwhile.
        if register_code(&country, &tax_code) != Some(cui) {
            return Err(Error::Refused(
                "Codul fiscal al partenerului s-a schimbat. Verificați din nou",
            ));
        }
        let fill = |old: &str, new: &str| {
            if old.trim().is_empty() {
                new.trim().to_owned()
            } else {
                old.to_owned()
            }
        };
        let (new_name, new_tax, new_county, new_city, new_address, new_register) = match data {
            Some(data) => (
                fill(&name, &data.name),
                if data.vat {
                    format!("RO{cui}")
                } else {
                    cui.to_string()
                },
                fill(
                    &old_county,
                    county(&data.county).map_or("", |found| found.code),
                ),
                fill(&city, &data.city),
                fill(&address, &data.address),
                fill(&register, &data.trade_register),
            ),
            None => (
                name.clone(),
                tax_code.clone(),
                old_county.clone(),
                city.clone(),
                address.clone(),
                register.clone(),
            ),
        };
        let changed = (&new_name, &new_tax, &new_county) != (&name, &tax_code, &old_county)
            || (&new_city, &new_address, &new_register) != (&city, &address, &register);
        if changed {
            tx.execute(
                "UPDATE partner SET name = ?2, tax_code = ?3, county = ?4, city = ?5,
                     address = ?6, trade_register = ?7 WHERE id = ?1",
                params![
                    id,
                    new_name,
                    new_tax,
                    new_county,
                    new_city,
                    new_address,
                    new_register
                ],
            )?;
        }
        let answer = data.cloned().unwrap_or_default();
        tx.execute(
            "INSERT INTO partner_check
                 (partner, date, code, known, vat, cash_vat, inactive, efactura)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (partner) DO UPDATE SET (date, code, known, vat, cash_vat, inactive,
                 efactura) = (?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                date,
                i64::try_from(cui).map_err(|_| Error::TooLarge)?,
                data.is_some(),
                answer.vat,
                answer.cash_vat,
                answer.inactive,
                answer.efactura
            ],
        )?;
        if data.is_some() {
            tx.execute(
                "INSERT INTO efactura_partner (partner, identifier, registered)
                 VALUES (?1, '', ?2)
                 ON CONFLICT (partner) DO UPDATE SET registered = excluded.registered",
                params![id, answer.efactura],
            )?;
            // A supplier with VAT on collection starts its purchases with TVA I.
            if kind == PartnerKind::Supplier {
                if answer.cash_vat {
                    tx.execute("INSERT OR IGNORE INTO cash_vat_partner VALUES (?1)", [id])?;
                } else {
                    tx.execute("DELETE FROM cash_vat_partner WHERE partner = ?1", [id])?;
                }
            }
        }
        let message = data.map_or_else(|| "ANAF nu cunoaște acest cod fiscal".to_owned(), said);
        log(
            &tx,
            actor,
            "verificare ANAF",
            &format!("{code} {new_name}: {message}"),
        )?;
        tx.commit()?;
        Ok(Checked {
            id,
            code,
            name: new_name,
            tax_code: new_tax,
            outcome: if data.is_some() {
                "verified"
            } else {
                "unknown"
            },
            message,
        })
    }

    /// "Verificare" with an answer of today, and the partner as it is after it.
    pub fn apply_register(
        &mut self,
        actor: &Actor,
        kind: PartnerKind,
        id: i64,
        data: &PartnerData,
    ) -> Result<Partner> {
        let partner = self.partner_to_check(kind, id)?;
        let cui = partner.register_code.ok_or(Error::Refused(
            "Partenerul nu are un cod fiscal românesc de verificat",
        ))?;
        let today = Local::now().date_naive();
        self.apply_check(actor, kind, id, cui, today, Some(data))?;
        self.partners(kind)?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or(Error::UnknownRecord("Partenerul"))
    }

    /// The checks of the partners of one kind.
    pub fn partner_checks(&self, kind: PartnerKind) -> Result<Vec<PartnerCheck>> {
        let mut statement = self.conn.prepare(
            "SELECT c.partner, c.date, c.known, c.vat, c.cash_vat, c.inactive, c.efactura
             FROM partner_check c JOIN partner p ON p.id = c.partner
             WHERE p.kind = ?1 ORDER BY c.partner",
        )?;
        let rows = statement.query_map([kind.code()], |r| {
            Ok(PartnerCheck {
                partner: r.get(0)?,
                date: r.get(1)?,
                known: r.get(2)?,
                vat: r.get(3)?,
                cash_vat: r.get(4)?,
                inactive: r.get(5)?,
                efactura: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What to say when a company without VAT on collection buys from a supplier whose
    /// status was never checked: not by ANAF, and not by hand.
    pub fn unchecked_supplier(&self, partner: i64) -> Result<Option<String>> {
        if self.options()?.cash_vat {
            return Ok(None);
        }
        let found: Option<(String, String, String, Option<i64>, bool)> = self
            .conn
            .query_row(
                "SELECT p.name, p.country, p.tax_code, c.code,
                     EXISTS (SELECT 1 FROM cash_vat_partner v WHERE v.partner = p.id)
                 FROM partner p LEFT JOIN partner_check c ON c.partner = p.id
                 WHERE p.id = ?1 AND p.kind = 'S'",
                [partner],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        let Some((name, country, tax_code, checked, ticked)) = found else {
            return Ok(None);
        };
        let Some(cui) = register_code(&country, &tax_code) else {
            return Ok(None);
        };
        if ticked || checked.is_some_and(|c| u64::try_from(c) == Ok(cui)) {
            return Ok(None);
        }
        Ok(Some(format!(
            "Furnizorul {name} nu a fost verificat la ANAF. Dacă aplică TVA la încasare, TVA-ul \
             se deduce la plată: apăsați „Verificare ANAF” în Furnizori."
        )))
    }
}
