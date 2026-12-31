//! Suppliers, customers and sales agents.

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{Row, Transaction, named_params, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::catalog::GroupCategory;
use crate::company::has_valid_control_digit;
use crate::decimal::Percent;
use crate::efactura_settings::clean_address;
use crate::ledger::{Actor, Ledger, log};
use crate::master::{List, delete_record, required, taken};
use crate::money::Money;
use crate::{Error, Result};

/// Ten years. A due date counts days, and working days one by one.
pub(crate) const MAX_DUE_DAYS: u32 = 3650;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PartnerKind {
    Supplier,
    Customer,
}

impl PartnerKind {
    pub(crate) const fn code(self) -> &'static str {
        match self {
            PartnerKind::Supplier => "S",
            PartnerKind::Customer => "C",
        }
    }

    const fn list(self) -> List {
        match self {
            PartnerKind::Supplier => List::Suppliers,
            PartnerKind::Customer => List::Customers,
        }
    }

    const fn groups(self) -> GroupCategory {
        match self {
            PartnerKind::Supplier => GroupCategory::Suppliers,
            PartnerKind::Customer => GroupCategory::Customers,
        }
    }

    const fn noun(self) -> &'static str {
        match self {
            PartnerKind::Supplier => "furnizor",
            PartnerKind::Customer => "client",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PartnerStatus {
    #[default]
    Active,
    Blocked,
    /// The program warns when the partner is used.
    Warning,
    Affiliate,
}

impl PartnerStatus {
    const fn code(self) -> &'static str {
        match self {
            PartnerStatus::Active => "active",
            PartnerStatus::Blocked => "blocked",
            PartnerStatus::Warning => "warning",
            PartnerStatus::Affiliate => "affiliate",
        }
    }
}

impl FromSql for PartnerStatus {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "active" => Ok(PartnerStatus::Active),
            "blocked" => Ok(PartnerStatus::Blocked),
            "warning" => Ok(PartnerStatus::Warning),
            "affiliate" => Ok(PartnerStatus::Affiliate),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeliveryAddress {
    /// A GLN goes into the e-invoice as it is.
    pub code: String,
    pub name: String,
    pub address: String,
    pub city: String,
    pub county: String,
    pub postal_code: String,
    pub phone: String,
    pub email: String,
}

/// A supplier or a customer. Fields that do not apply to its kind are not kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Partner {
    pub id: i64,
    /// The next free one when empty. It stays fixed once the partner exists.
    pub code: String,
    pub name: String,
    /// Keeps the `RO` of a VAT payer.
    pub tax_code: String,
    /// `401.<code>` or `4111.<code>` when empty. Created in the chart when missing.
    pub account: Option<Symbol>,
    /// Two letters, `RO` when empty.
    pub country: String,
    pub county: String,
    pub city: String,
    pub address: String,
    pub iban: String,
    pub bank: String,
    pub phone: String,
    pub email: String,
    pub trade_register: String,
    pub agent: Option<i64>,
    pub group: Option<i64>,
    pub delegate: String,
    pub id_series: String,
    pub id_number: String,
    pub id_issuer: String,
    pub vehicle: String,
    pub discount: Percent,
    pub due_days: u32,
    pub status: PartnerStatus,
    pub balance_limit: Money,
    /// Only for a supplier with a personal code (CNP).
    pub tax_kind: String,
    pub notes: String,
    pub addresses: Vec<DeliveryAddress>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Agent {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub phone: String,
    pub id_series: String,
    pub id_number: String,
    pub id_issuer: String,
    pub vehicle: String,
}

impl Ledger {
    pub fn partners(&self, kind: PartnerKind) -> Result<Vec<Partner>> {
        let mut statement = self
            .conn
            .prepare("SELECT * FROM partner WHERE kind = ?1 ORDER BY code")?;
        let rows = statement.query_map([kind.code()], partner_from_row)?;
        let mut partners: Vec<Partner> = rows.collect::<rusqlite::Result<_>>()?;
        let mut addresses = self.conn.prepare(
            "SELECT code, name, street, city, county, postal_code, phone, email
             FROM delivery_place
             WHERE partner = ?1 ORDER BY id",
        )?;
        for partner in &mut partners {
            let rows = addresses.query_map([partner.id], |r| {
                Ok(DeliveryAddress {
                    code: r.get(0)?,
                    name: r.get(1)?,
                    address: r.get(2)?,
                    city: r.get(3)?,
                    county: r.get(4)?,
                    postal_code: r.get(5)?,
                    phone: r.get(6)?,
                    email: r.get(7)?,
                })
            })?;
            partner.addresses = rows.collect::<rusqlite::Result<_>>()?;
        }
        Ok(partners)
    }

    /// Adds a partner when `id` is empty, or else changes that one.
    pub fn save_partner(
        &mut self,
        actor: &Actor,
        kind: PartnerKind,
        id: Option<i64>,
        partner: &Partner,
    ) -> Result<Partner> {
        let tx = self.write()?;
        let saved = self.put_partner(&tx, actor, kind, id, partner)?;
        tx.commit()?;
        Ok(saved)
    }

    /// What the reference program asks before a typed partner is saved. Imported ones are not asked about.
    pub fn confirm_partner(
        &self,
        actor: &Actor,
        kind: PartnerKind,
        id: Option<i64>,
        partner: &Partner,
    ) -> Result<()> {
        let (one, domestic) = match kind {
            PartnerKind::Supplier => ("furnizor", country(&partner.country)? == "RO"),
            PartnerKind::Customer => ("client", country(&partner.country)? == "RO"),
        };
        let blank = |text: &str| text.trim().is_empty();
        if domestic && (blank(&partner.tax_code) || blank(&partner.address)) {
            actor.confirm(format!(
                "Fără cod fiscal (CNP) sau adresă, facturile acestui {one} nu ajung corect în \
                 declarațiile 394 și 406. Continuați?"
            ))?;
        }
        let name = partner.name.trim().to_lowercase();
        let same = |p: &Partner| Some(p.id) != id && p.name.trim().to_lowercase() == name;
        if let Some(other) = self.partners(kind)?.into_iter().find(same) {
            actor.confirm(format!(
                "Există un {one} cu aceeași denumire, la codul {}. Continuați?",
                other.code
            ))?;
        }
        if !blank(&partner.iban) && crate::credit_transfer::iban(&partner.iban).is_none() {
            actor.confirm(format!(
                "Codul IBAN {} nu este corect. Continuați?",
                partner.iban.trim()
            ))?;
        }
        Ok(())
    }

    /// `save_partner` inside a transaction of the caller.
    pub(crate) fn put_partner(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        kind: PartnerKind,
        id: Option<i64>,
        partner: &Partner,
    ) -> Result<Partner> {
        let code = match id {
            Some(id) => self.partner_name(kind, id)?.0,
            None => self.new_code(kind.list(), &partner.code)?,
        };
        let mut saved = Partner {
            code,
            name: required(&partner.name, "Denumire")?,
            tax_code: partner.tax_code.trim().to_uppercase(),
            country: country(&partner.country)?,
            ..partner.clone()
        };
        match kind {
            PartnerKind::Supplier => {
                let personal = saved.tax_code.len() == 13
                    && saved.tax_code.bytes().all(|b| b.is_ascii_digit());
                saved = Partner {
                    tax_kind: if personal {
                        saved.tax_kind
                    } else {
                        String::new()
                    },
                    delegate: String::new(),
                    id_series: String::new(),
                    id_number: String::new(),
                    id_issuer: String::new(),
                    vehicle: String::new(),
                    discount: Percent::ZERO,
                    balance_limit: Money::ZERO,
                    addresses: Vec::new(),
                    ..saved
                };
            }
            PartnerKind::Customer => saved.tax_kind.clear(),
        }
        if !(0..=10_000).contains(&saved.discount.units()) {
            return Err(Error::OutOfRange("Discount"));
        }
        if saved.balance_limit.is_negative() {
            return Err(Error::OutOfRange("Limită de sold"));
        }
        if saved.due_days > MAX_DUE_DAYS {
            return Err(Error::OutOfRange("Zile scadență (cel mult 3650)"));
        }
        for delivery in &mut saved.addresses {
            required(&delivery.address, "Adresa de livrare")?;
            *delivery = clean_address(delivery)?;
        }
        if let Some(agent) = saved.agent {
            let sql = "SELECT code, name FROM agent WHERE id = ?1";
            self.find(sql, [agent], "Agentul")?;
        }
        self.require_group(kind.groups(), saved.group)?;
        let account: Symbol = match &partner.account {
            Some(account) => account.clone(),
            None => format!("{}.{}", self.partner_synthetic(kind)?, saved.code).parse()?,
        };
        if saved.country == "RO"
            && !saved.tax_code.is_empty()
            && !has_valid_control_digit(&saved.tax_code)
        {
            actor.confirm(format!(
                "Cifra de control a codului fiscal {} nu este corectă. Continuați?",
                saved.tax_code
            ))?;
        }
        self.ensure_account(tx, actor, &account, &saved.name)?;
        tx.execute(
            "INSERT INTO partner (id, kind, code, name, tax_code, account, country, county, city,
                 address, iban, bank, phone, email, trade_register, agent, grp, delegate,
                 id_series, id_number, id_issuer, vehicle, discount, due_days, status,
                 balance_limit, tax_kind, notes)
             VALUES (:id, :kind, :code, :name, :tax_code, :account, :country, :county, :city,
                 :address, :iban, :bank, :phone, :email, :trade_register, :agent, :grp, :delegate,
                 :id_series, :id_number, :id_issuer, :vehicle, :discount, :due_days, :status,
                 :balance_limit, :tax_kind, :notes)
             ON CONFLICT (id) DO UPDATE SET (name, tax_code, account, country, county, city,
                 address, iban, bank, phone, email, trade_register, agent, grp, delegate,
                 id_series, id_number, id_issuer, vehicle, discount, due_days, status,
                 balance_limit, tax_kind, notes)
             = (:name, :tax_code, :account, :country, :county, :city,
                 :address, :iban, :bank, :phone, :email, :trade_register, :agent, :grp, :delegate,
                 :id_series, :id_number, :id_issuer, :vehicle, :discount, :due_days, :status,
                 :balance_limit, :tax_kind, :notes)",
            named_params! {
                ":id": id,
                ":kind": kind.code(),
                ":code": saved.code,
                ":name": saved.name,
                ":tax_code": saved.tax_code,
                ":account": account,
                ":country": saved.country,
                ":county": saved.county,
                ":city": saved.city,
                ":address": saved.address,
                ":iban": saved.iban,
                ":bank": saved.bank,
                ":phone": saved.phone,
                ":email": saved.email,
                ":trade_register": saved.trade_register,
                ":agent": saved.agent,
                ":grp": saved.group,
                ":delegate": saved.delegate,
                ":id_series": saved.id_series,
                ":id_number": saved.id_number,
                ":id_issuer": saved.id_issuer,
                ":vehicle": saved.vehicle,
                ":discount": saved.discount,
                ":due_days": saved.due_days,
                ":status": saved.status.code(),
                ":balance_limit": saved.balance_limit,
                ":tax_kind": saved.tax_kind,
                ":notes": saved.notes,
            },
        )
        .map_err(taken(&saved.code))?;
        saved.id = id.unwrap_or_else(|| tx.last_insert_rowid());
        saved.account = Some(account);
        tx.execute("DELETE FROM delivery_place WHERE partner = ?1", [saved.id])?;
        for delivery in &saved.addresses {
            tx.execute(
                "INSERT INTO delivery_place
                     (partner, code, name, street, city, county, postal_code, phone, email)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    saved.id,
                    delivery.code,
                    delivery.name,
                    delivery.address,
                    delivery.city,
                    delivery.county,
                    delivery.postal_code,
                    delivery.phone,
                    delivery.email
                ],
            )?;
        }
        let action = if id.is_none() {
            "adăugare"
        } else {
            "modificare"
        };
        log(
            tx,
            actor,
            &format!("{action} {}", kind.noun()),
            &format!("{} {}", saved.code, saved.name),
        )?;
        Ok(saved)
    }

    /// The analytic account stays in the chart.
    pub fn delete_partner(&mut self, actor: &Actor, kind: PartnerKind, id: i64) -> Result<()> {
        let tx = self.write()?;
        let (code, name) = self.partner_name(kind, id)?;
        delete_record(
            &tx,
            actor,
            "DELETE FROM partner WHERE id = ?1",
            id,
            &format!("ștergere {}", kind.noun()),
            format!("{}ul {code} {name}", kind.noun()),
        )?;
        tx.commit()?;
        Ok(())
    }

    fn partner_name(&self, kind: PartnerKind, id: i64) -> Result<(String, String)> {
        let what = match kind {
            PartnerKind::Supplier => "Furnizorul",
            PartnerKind::Customer => "Clientul",
        };
        let sql = "SELECT code, name FROM partner WHERE id = ?1 AND kind = ?2";
        self.find(sql, params![id, kind.code()], what)
    }

    pub fn agents(&self) -> Result<Vec<Agent>> {
        let mut statement = self.conn.prepare("SELECT * FROM agent ORDER BY code")?;
        let rows = statement.query_map([], |r| {
            Ok(Agent {
                id: r.get("id")?,
                code: r.get("code")?,
                name: r.get("name")?,
                phone: r.get("phone")?,
                id_series: r.get("id_series")?,
                id_number: r.get("id_number")?,
                id_issuer: r.get("id_issuer")?,
                vehicle: r.get("vehicle")?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_agent(&mut self, actor: &Actor, id: Option<i64>, agent: &Agent) -> Result<Agent> {
        let tx = self.write()?;
        let code = match id {
            Some(id) => self.agent_name(id)?.0,
            None => self.new_code(List::Agents, &agent.code)?,
        };
        let mut saved = Agent {
            code,
            name: required(&agent.name, "Denumire")?,
            ..agent.clone()
        };
        tx.execute(
            "INSERT INTO agent VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (id) DO UPDATE SET (name, phone, id_series, id_number, id_issuer, vehicle)
             = (?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                saved.code,
                saved.name,
                saved.phone,
                saved.id_series,
                saved.id_number,
                saved.id_issuer,
                saved.vehicle
            ],
        )
        .map_err(taken(&saved.code))?;
        saved.id = id.unwrap_or_else(|| tx.last_insert_rowid());
        let action = if id.is_none() {
            "adăugare agent"
        } else {
            "modificare agent"
        };
        log(
            &tx,
            actor,
            action,
            &format!("{} {}", saved.code, saved.name),
        )?;
        tx.commit()?;
        Ok(saved)
    }

    pub fn delete_agent(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let (code, name) = self.agent_name(id)?;
        delete_record(
            &tx,
            actor,
            "DELETE FROM agent WHERE id = ?1",
            id,
            "ștergere agent",
            format!("agentul {code} {name}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    fn agent_name(&self, id: i64) -> Result<(String, String)> {
        let sql = "SELECT code, name FROM agent WHERE id = ?1";
        self.find(sql, [id], "Agentul")
    }
}

fn country(text: &str) -> Result<String> {
    match text.trim().to_ascii_uppercase() {
        code if code.is_empty() => Ok("RO".to_owned()),
        code if code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase()) => Ok(code),
        _ => Err(Error::OutOfRange("Țara")),
    }
}

fn partner_from_row(row: &Row<'_>) -> rusqlite::Result<Partner> {
    Ok(Partner {
        id: row.get("id")?,
        code: row.get("code")?,
        name: row.get("name")?,
        tax_code: row.get("tax_code")?,
        account: row.get("account")?,
        country: row.get("country")?,
        county: row.get("county")?,
        city: row.get("city")?,
        address: row.get("address")?,
        iban: row.get("iban")?,
        bank: row.get("bank")?,
        phone: row.get("phone")?,
        email: row.get("email")?,
        trade_register: row.get("trade_register")?,
        agent: row.get("agent")?,
        group: row.get("grp")?,
        delegate: row.get("delegate")?,
        id_series: row.get("id_series")?,
        id_number: row.get("id_number")?,
        id_issuer: row.get("id_issuer")?,
        vehicle: row.get("vehicle")?,
        discount: row.get("discount")?,
        due_days: row.get("due_days")?,
        status: row.get("status")?,
        balance_limit: row.get("balance_limit")?,
        tax_kind: row.get("tax_kind")?,
        notes: row.get("notes")?,
        addresses: Vec::new(),
    })
}
