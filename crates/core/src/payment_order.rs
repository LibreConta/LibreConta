//! Ordine de plată to the Treasury (`OP - FV`) for the obligations of declarations 100 and
//! 112: one order for the single account and one for CAM, which has its own account
//! (Cod fiscal art. 220^6 (1)). The user gives the accounts of the Treasury.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use rusqlite::{Row, params};
use serde::{Deserialize, Serialize};

use crate::company::Company;
use crate::credit_transfer::{Transfer, iban};
use crate::d100::{due_of, kind_of};
use crate::declaration::{due_date, payment_reference};
use crate::ledger::{Actor, Ledger, log, put_setting};
use crate::money::Money;
use crate::period::Month;
use crate::words::amount_in_words;
use crate::{Error, Result};

/// The obligation of CAM in declaration 112.
const CAM: &str = "480";
/// The orders of the VAT returns, which the single account does not take.
const VAT: &str = "300";
const VAT301: &str = "301";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Treasury {
    /// The unit of the Treasury, for example `Trezoreria Cluj-Napoca`.
    pub name: String,
    pub single_account: String,
    pub cam_account: String,
    /// VAT has its own account of the state budget, outside the single account.
    pub vat_account: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OrderLine {
    pub code: String,
    pub name: String,
    pub amount: Money,
    /// `Nr. de evidență a plății`. Declaration 112 has none.
    pub evidence: String,
    /// The budget account, when it is neither the single account nor one of those that
    /// [`Treasury`] names.
    pub budget: String,
}

/// What the single account takes (`5503`), so that no account of its own is needed.
fn own_budget(budget: &str) -> String {
    if budget.starts_with("5503") {
        String::new()
    } else {
        budget.to_owned()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PaymentOrder {
    pub date: NaiveDate,
    pub due: NaiveDate,
    pub payer: String,
    pub payer_code: String,
    pub payer_iban: String,
    pub payer_bank: String,
    pub beneficiary: String,
    pub beneficiary_iban: String,
    pub amount: Money,
    /// The amount in words, for the order and for the cash deposit slip.
    pub words: String,
    pub details: String,
    pub lines: Vec<OrderLine>,
    /// Which account of the budget it goes to: empty for the single one, or a budget code.
    pub key: String,
    /// The beneficiary's account was worked out from another one of the same treasury.
    pub derived: bool,
}

/// The part of the account of the treasury that names the budget (13 characters).
fn budget_part(key: &str) -> String {
    let code = match key {
        "" => "5503",
        CAM => "20A470300",
        VAT => return "20A100101XTVA".to_owned(),
        budget => budget,
    };
    format!("{code:X<13}")
}

impl Treasury {
    /// An account of the same treasury unit, from one of those that the user gave: an IBAN of
    /// the treasury is `RO`, two check digits, `TREZ`, the unit and the budget account.
    fn derive(&self, key: &str) -> Option<String> {
        let unit = [&self.single_account, &self.vat_account, &self.cam_account]
            .into_iter()
            .find_map(|a| a.get(4..11).filter(|part| part.starts_with("TREZ")))?;
        let own = format!("{unit}{}", budget_part(key));
        // The two digits are the ones that make the account right (ISO 13616).
        (2..=98)
            .map(|digits| format!("RO{digits:02}{own}"))
            .find_map(|text| iban(&text))
    }
}

impl PaymentOrder {
    pub fn transfer(&self) -> Transfer {
        Transfer {
            name: self.beneficiary.clone(),
            iban: self.beneficiary_iban.clone(),
            amount: self.amount,
            details: self.details.clone(),
            cnp: String::new(),
            // An order of one obligation carries its number.
            evidence: match self.lines.as_slice() {
                [one] => one.evidence.clone(),
                _ => String::new(),
            },
        }
    }
}

/// An obligation marked `Preluat` on a declaration screen.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Chosen {
    pub code: String,
    #[serde(default)]
    pub amount: Option<Money>,
    /// The day of payment on declaration 100; the usual one when empty.
    #[serde(default)]
    pub due: Option<NaiveDate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum OrderSource {
    #[serde(rename = "100")]
    Declaration100,
    #[serde(rename = "112")]
    Declaration112,
    /// The VAT that return 300 shows as payable.
    #[serde(rename = "300")]
    Return300,
    /// The VAT of the acquisitions of return 301.
    #[serde(rename = "301")]
    Return301,
    /// The difference that declaration 101 of the year shows.
    #[serde(rename = "101")]
    Declaration101,
}

impl Ledger {
    pub fn treasury_accounts(&self) -> Result<Treasury> {
        let text = |key: &str| -> Result<String> { Ok(self.setting(key)?.unwrap_or_default()) };
        Ok(Treasury {
            name: text("treasury.name")?,
            single_account: text("treasury.single_account")?,
            cam_account: text("treasury.cam_account")?,
            vat_account: text("treasury.vat_account")?,
        })
    }

    pub fn save_treasury_accounts(&mut self, actor: &Actor, treasury: &Treasury) -> Result<()> {
        let account = |text: &str| -> Result<String> {
            if text.trim().is_empty() {
                return Ok(String::new());
            }
            iban(text).ok_or(Error::Refused("Contul IBAN al trezoreriei nu este corect"))
        };
        let single = account(&treasury.single_account)?;
        let cam = account(&treasury.cam_account)?;
        let vat = account(&treasury.vat_account)?;
        let tx = self.write()?;
        put_setting(&tx, "treasury.name", treasury.name.trim())?;
        put_setting(&tx, "treasury.single_account", &single)?;
        put_setting(&tx, "treasury.cam_account", &cam)?;
        put_setting(&tx, "treasury.vat_account", &vat)?;
        log(&tx, actor, "conturi trezorerie", "")?;
        tx.commit()?;
        Ok(())
    }

    /// The obligations of the month with something to pay.
    fn treasury_lines(&self, source: OrderSource, month: Month) -> Result<Vec<OrderLine>> {
        let mut lines: Vec<OrderLine> = Vec::new();
        let mut add = |code: &str, name: &str, amount: Money, evidence: String, budget: String| {
            if amount <= Money::ZERO {
                return;
            }
            let same = |l: &&mut OrderLine| l.code == code && l.evidence == evidence;
            match lines.iter_mut().find(same) {
                Some(line) => line.amount += amount,
                None => lines.push(OrderLine {
                    code: code.to_owned(),
                    name: name.to_owned(),
                    amount,
                    evidence,
                    budget,
                }),
            }
        };
        match source {
            OrderSource::Return300 => {
                let rows = self.return_300(month)?.rows;
                // Row 44 is the VAT payable at the end of the period.
                let payable = rows.iter().find(|r| r.row == "44").and_then(|r| r.vat);
                add(
                    VAT,
                    "TVA de plată, decont 300",
                    Money::from_bani(payable.unwrap_or(0) * 100),
                    self.vat_reference(month)?,
                    String::new(),
                );
            }
            OrderSource::Return301 => {
                let declared = self.declaration_301(month)?;
                let due: i64 = declared.acquisitions.iter().map(|a| a.vat).sum();
                add(
                    VAT301,
                    "TVA, decont special 301",
                    Money::from_bani(due * 100),
                    declared.reference(month)?,
                    String::new(),
                );
            }
            OrderSource::Declaration100 => {
                for row in self.declaration_100(month)?.rows {
                    let due = match row.due {
                        Some(due) if row.taken => due,
                        _ => continue,
                    };
                    let (payable, _) = kind_of(row.code, month)?.settle(
                        month,
                        row.due_amount,
                        row.deductible,
                        row.bonus,
                    )?;
                    add(
                        &row.code.to_string(),
                        &row.name,
                        payable,
                        payment_reference(&row.code.to_string(), month, due),
                        own_budget(&row.budget),
                    );
                }
            }
            OrderSource::Declaration101 => {
                let d = self.declaration_101_of(Some(month.year()))?;
                add(
                    &d.payer.to_string(),
                    "Impozit pe profit anual, declarația 101",
                    d.value("P52"),
                    crate::d101::evidence_number(d.payer, d.year, d.due),
                    String::new(),
                );
            }
            OrderSource::Declaration112 => {
                let payroll = self
                    .payrolls()?
                    .into_iter()
                    .find(|p| p.month == month && p.validated);
                // The declaration of the payroll already counts the other contracts.
                match payroll {
                    Some(payroll) => {
                        for row in self.declaration_112(payroll.id)?.rows {
                            add(row.code, row.name, row.amount, String::new(), String::new());
                        }
                    }
                    None => {
                        for row in self.income_obligations(month)? {
                            add(row.code, row.name, row.amount, String::new(), String::new());
                        }
                    }
                }
            }
        }
        Ok(lines)
    }

    pub fn payment_orders(
        &self,
        company: &Company,
        source: OrderSource,
        month: Month,
        date: NaiveDate,
    ) -> Result<Vec<PaymentOrder>> {
        let lines = self.treasury_lines(source, month)?;
        self.orders_of(company, source, month, date, lines)
    }

    /// The orders of the obligations marked `Preluat` on a declaration screen. The amounts
    /// typed there win over those of the books.
    pub fn payment_orders_chosen(
        &self,
        company: &Company,
        source: OrderSource,
        month: Month,
        date: NaiveDate,
        chosen: &[Chosen],
    ) -> Result<Vec<PaymentOrder>> {
        const POSITIVE: &str = "Selectați o obligație cu sumă pozitivă la „Datorat”";
        let known = self.treasury_lines(source, month)?;
        let mut lines = Vec::new();
        for wanted in chosen {
            let mut line = match source {
                // Any obligation can be typed on declaration 100.
                OrderSource::Declaration100 => {
                    let code = wanted.code.parse().map_err(|_| Error::OutOfRange("Cod"))?;
                    let kind = kind_of(code, month)?;
                    let due = match wanted.due {
                        Some(due) => due,
                        None => due_of(&kind, month)?,
                    };
                    let evidence = payment_reference(&wanted.code, month, due);
                    let found = known.iter().find(|l| l.evidence == evidence);
                    OrderLine {
                        code: wanted.code.clone(),
                        name: kind.name.to_owned(),
                        amount: found.map_or(Money::ZERO, |l| l.amount),
                        evidence,
                        budget: own_budget(&kind.budget),
                    }
                }
                _ => match known.iter().find(|l| l.code == wanted.code) {
                    Some(line) => line.clone(),
                    None => return Err(Error::Refused(POSITIVE)),
                },
            };
            if let Some(amount) = wanted.amount {
                line.amount = amount;
            }
            if line.amount <= Money::ZERO || line.amount.bani() % 100 != 0 {
                return Err(Error::Refused(POSITIVE));
            }
            lines.push(line);
        }
        if lines.is_empty() {
            return Err(Error::Refused(POSITIVE));
        }
        self.orders_of(company, source, month, date, lines)
    }

    fn orders_of(
        &self,
        company: &Company,
        source: OrderSource,
        month: Month,
        date: NaiveDate,
        lines: Vec<OrderLine>,
    ) -> Result<Vec<PaymentOrder>> {
        if lines.is_empty() {
            return Err(Error::Refused(
                "Nu există sume de plată pentru luna aleasă (pentru D112 statul trebuie validat)",
            ));
        }
        let treasury = self.treasury_accounts()?;
        let own = self.budget_accounts()?;
        // One order for each account: the single one, CAM, VAT and those of other budget codes.
        let mut accounts: Vec<(String, String, Vec<OrderLine>)> = Vec::new();
        for line in lines {
            let (key, account) = match line.code.as_str() {
                CAM => (CAM, treasury.cam_account.clone()),
                VAT | VAT301 => (VAT, treasury.vat_account.clone()),
                _ if line.budget.is_empty() => ("", treasury.single_account.clone()),
                _ => {
                    let known = own.get(&line.budget).cloned();
                    (line.budget.as_str(), known.unwrap_or_default())
                }
            };
            match accounts.iter_mut().find(|a| a.0 == key) {
                Some(found) => found.2.push(line),
                None => accounts.push((key.to_owned(), account, vec![line])),
            }
        }
        let due = match source {
            OrderSource::Declaration101 => self.declaration_101_of(Some(month.year()))?.due,
            _ => due_date(month)?,
        };
        let name = if treasury.name.is_empty() {
            "Trezorerie".to_owned()
        } else {
            treasury.name.clone()
        };
        accounts
            .into_iter()
            .map(|(key, account, lines)| {
                let worked_out = if account.is_empty() {
                    treasury.derive(&key)
                } else {
                    None
                };
                let codes: Vec<&str> = lines.iter().map(|l| l.code.as_str()).collect();
                let evidence = match lines.as_slice() {
                    [one] if !one.evidence.is_empty() => format!(", nr. evid. {}", one.evidence),
                    _ => String::new(),
                };
                Ok(PaymentOrder {
                    date,
                    due,
                    payer: company.name.clone(),
                    payer_code: company.tax_code.clone(),
                    payer_iban: company.iban_1.clone(),
                    payer_bank: company.bank_1.clone(),
                    beneficiary: name.clone(),
                    derived: worked_out.is_some(),
                    beneficiary_iban: worked_out.unwrap_or(account),
                    key,
                    amount: lines.iter().map(|l| l.amount).sum(),
                    words: amount_in_words(lines.iter().map(|l| l.amount).sum(), None),
                    details: format!(
                        "CUI {} oblig. {} luna {month}{evidence}",
                        company.tax_code,
                        codes.join(",")
                    ),
                    lines,
                })
            })
            .collect()
    }
}

/// An order of payment (`OP`) or a cash slip (`FV`) as it was printed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaxOrder {
    pub id: i64,
    /// `OP` or `FV`.
    pub kind: String,
    pub number: String,
    pub date: NaiveDate,
    /// The declaration: `100`, `101`, `112`, `300` or `301`.
    pub source: String,
    pub month: String,
    /// The obligations, with commas between.
    pub codes: String,
    pub payer_iban: String,
    pub payer_bank: String,
    pub beneficiary: String,
    /// The tax code of who owes: the company itself.
    pub beneficiary_code: String,
    pub beneficiary_iban: String,
    pub beneficiary_bank: String,
    pub amount: Money,
    pub details: String,
    pub evidence: String,
    /// The amount in words, made when it is read.
    #[serde(skip_deserializing)]
    pub words: String,
    /// The account of the budget to remember the beneficiary's IBAN for; not kept.
    #[serde(skip_serializing)]
    pub key: Option<String>,
}

const BUDGET_ACCOUNTS: &str = "treasury.budget_accounts";
const SOURCES: [&str; 5] = ["100", "101", "112", "300", "301"];

fn tax_order(r: &Row<'_>) -> rusqlite::Result<TaxOrder> {
    let amount: Money = r.get("amount")?;
    Ok(TaxOrder {
        id: r.get("id")?,
        kind: r.get("kind")?,
        number: r.get("number")?,
        date: r.get("date")?,
        source: r.get("source")?,
        month: r.get("month")?,
        codes: r.get("codes")?,
        payer_iban: r.get("payer_iban")?,
        payer_bank: r.get("payer_bank")?,
        beneficiary: r.get("beneficiary")?,
        beneficiary_code: r.get("beneficiary_code")?,
        beneficiary_iban: r.get("beneficiary_iban")?,
        beneficiary_bank: r.get("beneficiary_bank")?,
        amount,
        details: r.get("details")?,
        evidence: r.get("evidence")?,
        words: amount_in_words(amount, None),
        key: None,
    })
}

impl Ledger {
    /// The accounts of the budget codes that are neither the single account, nor VAT or CAM.
    fn budget_accounts(&self) -> Result<BTreeMap<String, String>> {
        Ok(match self.setting(BUDGET_ACCOUNTS)? {
            Some(text) => serde_json::from_str(&text).unwrap_or_default(),
            None => BTreeMap::new(),
        })
    }

    /// The orders made in a period. A screen shows those of its own declarations; the
    /// declarations screen, without a source, shows all.
    pub fn tax_orders(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        sources: &[&str],
    ) -> Result<Vec<TaxOrder>> {
        let mut statement = self
            .conn
            .prepare("SELECT * FROM tax_order WHERE date BETWEEN ?1 AND ?2 ORDER BY date, id")?;
        let rows = statement.query_map(params![from, to], tax_order)?;
        let mut orders: Vec<TaxOrder> = rows.collect::<rusqlite::Result<_>>()?;
        orders.retain(|o| sources.is_empty() || sources.contains(&o.source.as_str()));
        Ok(orders)
    }

    /// The number after the highest one of the year.
    pub fn next_tax_order(&self, year: i32) -> Result<u64> {
        let mut statement = self
            .conn
            .prepare("SELECT number FROM tax_order WHERE substr(date, 1, 4) = ?1")?;
        let numbers = statement.query_map([format!("{year:04}")], |r| r.get::<_, String>(0))?;
        let mut highest = 0;
        for number in numbers {
            highest = highest.max(number?.parse::<u64>().unwrap_or(0));
        }
        Ok(highest.saturating_add(1))
    }

    /// Keeps an order: a new one, or with its `id` one that was made before.
    pub fn save_tax_order(&mut self, actor: &Actor, order: &TaxOrder) -> Result<TaxOrder> {
        let mut new = order.clone();
        for text in [
            &mut new.number,
            &mut new.beneficiary,
            &mut new.beneficiary_code,
            &mut new.beneficiary_bank,
            &mut new.payer_bank,
            &mut new.details,
            &mut new.evidence,
            &mut new.codes,
        ] {
            *text = text.trim().to_owned();
            if text.chars().count() > 300 {
                return Err(Error::TooLarge);
            }
        }
        if !matches!(new.kind.as_str(), "OP" | "FV") || !SOURCES.contains(&new.source.as_str()) {
            return Err(Error::OutOfRange("Felul ordinului"));
        }
        new.month.parse::<Month>()?;
        if !(2000..=2100).contains(&new.date.year()) {
            return Err(Error::MissingField("Data ordinului"));
        }
        for (value, field) in [
            (&new.number, "Numărul ordinului"),
            (&new.beneficiary, "Beneficiarul"),
            (&new.details, "Explicația"),
        ] {
            if value.is_empty() {
                return Err(Error::MissingField(field));
            }
        }
        if new.amount <= Money::ZERO {
            return Err(Error::OutOfRange("Suma"));
        }
        for (account, what) in [
            (
                &mut new.payer_iban,
                "Contul IBAN al plătitorului nu este corect",
            ),
            (
                &mut new.beneficiary_iban,
                "Contul IBAN al trezoreriei nu este corect",
            ),
        ] {
            *account = match account.trim() {
                "" => String::new(),
                text => iban(text).ok_or(Error::Refused(what))?,
            };
        }
        let digits = new.evidence.bytes().all(|b| b.is_ascii_digit());
        if !(new.evidence.is_empty() || (digits && new.evidence.len() == 23)) {
            return Err(Error::Refused(
                "Numărul de evidență a plății are 23 de cifre",
            ));
        }
        if new.beneficiary_iban.is_empty() || (new.kind == "OP" && new.payer_iban.is_empty()) {
            actor.confirm(
                "Lipsește un cont IBAN și ordinul nu se poate plăti așa. Îl păstrați?".to_owned(),
            )?;
        }
        let same: i64 = self.conn.query_row(
            "SELECT count(*) FROM tax_order
             WHERE number = ?1 AND substr(date, 1, 4) = ?2 AND id <> ?3",
            params![new.number, new.date.format("%Y").to_string(), new.id],
            |r| r.get(0),
        )?;
        if same > 0 {
            actor.confirm(format!(
                "Există deja un ordin cu numărul {} în {}. Îl păstrați și pe acesta?",
                new.number,
                new.date.year()
            ))?;
        }
        let tx = self.write()?;
        if new.id == 0 {
            tx.execute(
                "INSERT INTO tax_order (kind, number, date, source, month, codes, payer_iban,
                     payer_bank, beneficiary, beneficiary_code, beneficiary_iban,
                     beneficiary_bank, amount, details, evidence)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                params![
                    new.kind,
                    new.number,
                    new.date,
                    new.source,
                    new.month,
                    new.codes,
                    new.payer_iban,
                    new.payer_bank,
                    new.beneficiary,
                    new.beneficiary_code,
                    new.beneficiary_iban,
                    new.beneficiary_bank,
                    new.amount,
                    new.details,
                    new.evidence,
                ],
            )?;
            new.id = tx.last_insert_rowid();
        } else {
            // The source stands in the condition, because the right to change follows it.
            let changed = tx.execute(
                "UPDATE tax_order SET kind = ?1, number = ?2, date = ?3, payer_iban = ?4,
                     payer_bank = ?5, beneficiary = ?6, beneficiary_code = ?7,
                     beneficiary_iban = ?8, beneficiary_bank = ?9, amount = ?10, details = ?11,
                     evidence = ?12
                 WHERE id = ?13 AND source = ?14",
                params![
                    new.kind,
                    new.number,
                    new.date,
                    new.payer_iban,
                    new.payer_bank,
                    new.beneficiary,
                    new.beneficiary_code,
                    new.beneficiary_iban,
                    new.beneficiary_bank,
                    new.amount,
                    new.details,
                    new.evidence,
                    new.id,
                    new.source,
                ],
            )?;
            if changed == 0 {
                return Err(Error::UnknownRecord("Ordinul"));
            }
        }
        if let Some(key) = new.key.take().filter(|_| !new.beneficiary_iban.is_empty()) {
            self.remember_account(&tx, &key, &new.beneficiary_iban)?;
        }
        log(&tx, actor, "ordin de plată taxe", &new.number)?;
        tx.commit()?;
        new.words = amount_in_words(new.amount, None);
        Ok(new)
    }

    /// Keeps the account of a budget for the next order. The three that have a field on the
    /// page of the treasury accounts are filled only while they are empty there.
    fn remember_account(
        &self,
        tx: &rusqlite::Transaction<'_>,
        key: &str,
        account: &str,
    ) -> Result<()> {
        let setting = match key {
            "" => "treasury.single_account",
            CAM => "treasury.cam_account",
            VAT => "treasury.vat_account",
            _ => {
                let mut own = self.budget_accounts()?;
                if key.len() == 10 && key.bytes().all(|b| b.is_ascii_alphanumeric()) {
                    own.insert(key.to_owned(), account.to_owned());
                }
                let text = serde_json::to_string(&own).map_err(|_| Error::TooLarge)?;
                return put_setting(tx, BUDGET_ACCOUNTS, &text);
            }
        };
        if self.setting(setting)?.unwrap_or_default().is_empty() {
            put_setting(tx, setting, account)?;
        }
        Ok(())
    }

    /// Deletes orders of one declaration.
    pub fn delete_tax_orders(&mut self, actor: &Actor, source: &str, ids: &[i64]) -> Result<()> {
        let tx = self.write()?;
        for id in ids {
            let deleted = tx.execute(
                "DELETE FROM tax_order WHERE id = ?1 AND source = ?2",
                params![id, source],
            )?;
            if deleted == 0 {
                return Err(Error::UnknownRecord("Ordinul"));
            }
        }
        log(
            &tx,
            actor,
            "ștergere ordin de plată taxe",
            &ids.len().to_string(),
        )?;
        tx.commit()?;
        Ok(())
    }
}
