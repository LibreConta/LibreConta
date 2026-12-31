//! The company's further settings: general information, automatic accounts and the
//! options of "Setări diverse", with the parts of other modules that they steer.
//! All are rows of the `setting` table of the company books.

use chrono::{Datelike, Days, NaiveDate, Weekday};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::account::Symbol;
use crate::company::street_address;
use crate::decimal::{Percent, Price, Quantity};
use crate::ledger::{Actor, Ledger, log, put_setting};
use crate::money::Money;
use crate::partner::{MAX_DUE_DAYS, PartnerKind};
use crate::{Error, Result};

pub const ACCOUNTING_TYPES: [&str; 4] = ["commercial", "nonprofit", "nonbank", "broker"];
pub const CASH_REGISTERS: [&str; 16] = [
    "",
    "DATECS",
    "ACTIVA",
    "PARTNER",
    "INCOTEX SUCCES M7",
    "CUSTOM",
    "DAISY",
    "OLIVETTI",
    "SAMSUNG",
    "EUROPRINTER",
    "ELTRADE",
    "OPTIMUS",
    "CHD",
    "ELKA",
    "XKUBE",
    "ACLAS",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompanyOptions {
    pub accounting_type: String,
    /// The company applies VAT on cash basis: new documents start with it.
    pub cash_vat: bool,
    /// Kept for information. No fiscal printer is driven.
    pub cash_register: String,
    pub sector: String,
    pub postal_code: String,
    pub phone: String,
    pub email: String,
    /// Empty when the fiscal address is the head office. `fiscal_address` is written from
    /// the street, number, block, staircase, floor and apartment when any is filled.
    pub fiscal_county: String,
    pub fiscal_city: String,
    pub fiscal_address: String,
    pub fiscal_sector: String,
    pub fiscal_street: String,
    pub fiscal_number: String,
    pub fiscal_postal_code: String,
    pub fiscal_block: String,
    pub fiscal_staircase: String,
    pub fiscal_floor: String,
    pub fiscal_apartment: String,
    pub fiscal_phone: String,
    pub fiscal_email: String,
    /// Payment terms and delays leave out Saturdays and Sundays, as in the reference program; legal
    /// holidays count.
    pub due_working_days: bool,
    /// The supplier's name in the explanations of purchase entries.
    pub partner_in_explanation: bool,
    pub item_in_explanation: bool,
    /// The same for sales: the customer's name and the items.
    pub partner_in_explanation_out: bool,
    pub item_in_explanation_out: bool,
    /// Sale amounts start from the unit price with VAT.
    pub prices_from_gross: bool,
    pub print_time: bool,
    pub disable_stock: bool,
    /// Only the stock part of the program is used: the accounting screens are hidden.
    pub disable_accounting: bool,
    /// One or two characters added to the codes given to the lists chosen below.
    pub branch_index: String,
    pub branch_suppliers: bool,
    pub branch_customers: bool,
    pub branch_warehouses: bool,
    pub branch_items: bool,
    pub has_branches: bool,
    pub stock_entries_on_operation_date: bool,
    pub transfer_entries: bool,
    pub forbid_negative_stock: bool,
    /// A sale line offers only the articles that had movements in its warehouse.
    pub items_with_movement: bool,
    pub last_sale_price: bool,
    /// Items marked "Cu loturi" are followed by lot and expiry.
    pub lot_tracking: bool,
    /// Production that lasts over a month: consumption is validated apart from the product.
    pub long_production: bool,
    /// Production of an unknown quantity, such as crops and animals.
    pub variable_production: bool,
    /// Days of new data after which a backup is proposed; 99 turns the question off.
    pub backup_days: String,
}

impl Default for CompanyOptions {
    fn default() -> Self {
        CompanyOptions {
            accounting_type: "commercial".to_owned(),
            cash_vat: false,
            cash_register: String::new(),
            sector: String::new(),
            postal_code: String::new(),
            phone: String::new(),
            email: String::new(),
            fiscal_county: String::new(),
            fiscal_city: String::new(),
            fiscal_address: String::new(),
            fiscal_sector: String::new(),
            fiscal_street: String::new(),
            fiscal_number: String::new(),
            fiscal_postal_code: String::new(),
            fiscal_block: String::new(),
            fiscal_staircase: String::new(),
            fiscal_floor: String::new(),
            fiscal_apartment: String::new(),
            fiscal_phone: String::new(),
            fiscal_email: String::new(),
            due_working_days: false,
            partner_in_explanation: true,
            item_in_explanation: false,
            partner_in_explanation_out: true,
            item_in_explanation_out: false,
            prices_from_gross: false,
            print_time: false,
            disable_stock: false,
            disable_accounting: false,
            branch_index: String::new(),
            branch_suppliers: true,
            branch_customers: true,
            branch_warehouses: true,
            branch_items: true,
            has_branches: false,
            stock_entries_on_operation_date: true,
            transfer_entries: true,
            forbid_negative_stock: false,
            items_with_movement: false,
            last_sale_price: false,
            lot_tracking: false,
            long_production: false,
            variable_production: false,
            backup_days: "10".to_owned(),
        }
    }
}

/// The accounts that the program uses on its own. An empty one is not used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoAccounts {
    pub suppliers: String,
    pub asset_suppliers: String,
    pub other_creditors: String,
    pub notes_payable: String,
    pub customers: String,
    pub other_debtors: String,
    pub notes_receivable: String,
    pub goods: String,
    pub taxes: String,
    pub profit_tax: String,
    pub income_tax: String,
    /// Where the profit tax and the micro tax are owed.
    pub profit_tax_payable: String,
    pub income_tax_payable: String,
    pub protocol: String,
    pub donations: String,
    pub cash: String,
    pub cash_currency: String,
    pub bank_1: String,
    pub bank_2: String,
    pub bank_3: String,
    pub bank_currency: String,
    pub advances_1: String,
    pub advances_2: String,
    pub advances_3: String,
    pub bank_currency_2: String,
    pub bank_currency_3: String,
    pub advances_currency_1: String,
    pub advances_currency_2: String,
    pub advances_currency_3: String,
    /// Exchange differences: expense and income.
    pub exchange_loss: String,
    pub exchange_gain: String,
    /// The accounts that VAT is posted to: the usual ones or their analytics.
    pub vat_payable: String,
    pub vat_recoverable: String,
    pub vat_deductible: String,
    pub vat_collected: String,
    pub vat_deferred_paid: String,
    pub vat_deferred_collected: String,
}

/// Where VAT is posted.
#[derive(Debug, Clone)]
pub(crate) struct VatAccounts {
    pub payable: Symbol,
    pub recoverable: Symbol,
    pub deductible: Symbol,
    pub collected: Symbol,
    /// VAT that waits for the payment of a purchase or of a sale.
    pub deferred_paid: Symbol,
    pub deferred_collected: Symbol,
}

impl Default for AutoAccounts {
    fn default() -> Self {
        let a = str::to_owned;
        AutoAccounts {
            suppliers: a("401"),
            asset_suppliers: a("404"),
            other_creditors: a("462"),
            notes_payable: a("403"),
            customers: a("4111"),
            other_debtors: a("461"),
            notes_receivable: a("413"),
            goods: a("371"),
            taxes: a("635"),
            profit_tax: a("691"),
            income_tax: a("698"),
            profit_tax_payable: a("4411"),
            income_tax_payable: a("4418"),
            protocol: a("6231"),
            donations: a("6582"),
            cash: a("5311"),
            cash_currency: a("5314"),
            bank_1: a("5121"),
            bank_2: a(""),
            bank_3: a(""),
            bank_currency: a("5124"),
            advances_1: a("542"),
            advances_2: a("581"),
            advances_3: a(""),
            bank_currency_2: a(""),
            bank_currency_3: a(""),
            advances_currency_1: a("542"),
            advances_currency_2: a(""),
            advances_currency_3: a(""),
            exchange_loss: a("6651"),
            exchange_gain: a("7651"),
            vat_payable: a("4423"),
            vat_recoverable: a("4424"),
            vat_deductible: a("4426"),
            vat_collected: a("4427"),
            vat_deferred_paid: a("4428.TP"),
            vat_deferred_collected: a("4428.TI"),
        }
    }
}

impl AutoAccounts {
    /// Whether an account of the books counts as the chosen one: it, an analytic or a
    /// grade II account of it. An empty choice takes none.
    pub(crate) fn takes(chosen: &str, account: &str) -> bool {
        !chosen.is_empty() && account.starts_with(chosen)
    }

    fn treasury(&self) -> [&str; 14] {
        [
            &self.cash,
            &self.cash_currency,
            &self.bank_1,
            &self.bank_2,
            &self.bank_3,
            &self.bank_currency,
            &self.advances_1,
            &self.advances_2,
            &self.advances_3,
            &self.bank_currency_2,
            &self.bank_currency_3,
            &self.advances_currency_1,
            &self.advances_currency_2,
            &self.advances_currency_3,
        ]
    }

    /// The register screen of an account: `cash`, `bank` or `advances`.
    pub fn register_of(&self, account: &Symbol) -> &'static str {
        let any = |list: &[&String]| {
            list.iter()
                .any(|a| !a.is_empty() && account.belongs_to(a.as_str()))
        };
        if any(&[&self.cash, &self.cash_currency]) {
            "cash"
        } else if any(&[
            &self.bank_1,
            &self.bank_2,
            &self.bank_3,
            &self.bank_currency,
            &self.bank_currency_2,
            &self.bank_currency_3,
        ]) {
            "bank"
        } else {
            "advances"
        }
    }
}

impl Ledger {
    /// The settings under one prefix, over their default values.
    pub(crate) fn stored<T: Default + Serialize + DeserializeOwned>(
        &self,
        prefix: &str,
    ) -> Result<T> {
        let damaged = |_| Error::Refused("Setările societății nu pot fi citite");
        let mut value = serde_json::to_value(T::default()).map_err(damaged)?;
        let mut statement = self
            .conn
            .prepare_cached("SELECT key, value FROM setting WHERE key GLOB ?1 || '*'")?;
        let rows = statement.query_map([prefix], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (key, text) = row?;
            let key = key.strip_prefix(prefix).unwrap_or(&key);
            if let Some(slot) = value.get_mut(key) {
                *slot = match slot {
                    Value::Bool(_) => Value::Bool(text == "1"),
                    _ => Value::String(text),
                };
            }
        }
        serde_json::from_value(value).map_err(damaged)
    }

    pub(crate) fn store<T: Serialize>(
        &mut self,
        actor: &Actor,
        prefix: &str,
        record: &T,
        action: &str,
        extra: &[(&str, &str)],
    ) -> Result<()> {
        let value = serde_json::to_value(record)
            .map_err(|_| Error::Refused("Setările nu pot fi salvate"))?;
        let tx = self.write()?;
        for (key, value) in value.as_object().into_iter().flatten() {
            let text = match value {
                Value::Bool(on) => if *on { "1" } else { "0" }.to_owned(),
                Value::String(text) => text.trim().to_owned(),
                other => other.to_string(),
            };
            put_setting(&tx, &format!("{prefix}{key}"), &text)?;
        }
        for (key, text) in extra {
            put_setting(&tx, key, text)?;
        }
        log(&tx, actor, action, "")?;
        tx.commit()?;
        Ok(())
    }

    pub fn options(&self) -> Result<CompanyOptions> {
        self.stored("option.")
    }

    pub fn save_options(&mut self, actor: &Actor, options: &CompanyOptions) -> Result<()> {
        if !ACCOUNTING_TYPES.contains(&options.accounting_type.as_str()) {
            return Err(Error::OutOfRange("Tip contabilitate"));
        }
        if !CASH_REGISTERS.contains(&options.cash_register.as_str()) {
            return Err(Error::OutOfRange("Casa de marcat"));
        }
        let index = options.branch_index.trim();
        // It starts with a letter, so that a numeric code never ends with it.
        let well_formed = index.len() <= 2
            && index.starts_with(|c: char| c.is_ascii_uppercase())
            && index
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
        if !index.is_empty() && !well_formed {
            return Err(Error::Invalid(
                "Indicele de filială are cel mult 2 caractere: o literă mare și, la nevoie, încă \
                 o literă sau o cifră"
                    .to_owned(),
            ));
        }
        if options.backup_days.parse::<u16>().is_err() {
            return Err(Error::OutOfRange("Interval de salvare"));
        }
        let texts = [
            &options.sector,
            &options.postal_code,
            &options.phone,
            &options.email,
            &options.fiscal_county,
            &options.fiscal_city,
            &options.fiscal_address,
            &options.fiscal_sector,
            &options.fiscal_street,
            &options.fiscal_number,
            &options.fiscal_postal_code,
            &options.fiscal_block,
            &options.fiscal_staircase,
            &options.fiscal_floor,
            &options.fiscal_apartment,
            &options.fiscal_phone,
            &options.fiscal_email,
        ];
        if texts.iter().any(|t| t.chars().count() > 200) {
            return Err(Error::OutOfRange("Informații generale"));
        }
        let mut options = options.clone();
        let composed = street_address([
            &options.fiscal_street,
            &options.fiscal_number,
            &options.fiscal_block,
            &options.fiscal_staircase,
            &options.fiscal_floor,
            &options.fiscal_apartment,
        ]);
        if !composed.is_empty() {
            options.fiscal_address = composed;
        }
        self.store(actor, "option.", &options, "setări societate", &[])
    }

    pub fn auto_accounts(&self) -> Result<AutoAccounts> {
        let mut accounts: AutoAccounts = self.stored("auto.")?;
        // The tax accounts cannot be switched off: an empty one is the usual one.
        let usual = AutoAccounts::default();
        for (account, usual) in [
            (&mut accounts.profit_tax, usual.profit_tax),
            (&mut accounts.income_tax, usual.income_tax),
            (&mut accounts.profit_tax_payable, usual.profit_tax_payable),
            (&mut accounts.income_tax_payable, usual.income_tax_payable),
            (&mut accounts.vat_payable, usual.vat_payable),
            (&mut accounts.vat_recoverable, usual.vat_recoverable),
            (&mut accounts.vat_deductible, usual.vat_deductible),
            (&mut accounts.vat_collected, usual.vat_collected),
            (&mut accounts.vat_deferred_paid, usual.vat_deferred_paid),
            (
                &mut accounts.vat_deferred_collected,
                usual.vat_deferred_collected,
            ),
        ] {
            if account.is_empty() {
                *account = usual;
            }
        }
        Ok(accounts)
    }

    pub(crate) fn vat_accounts(&self) -> Result<VatAccounts> {
        let chosen = self.auto_accounts()?;
        Ok(VatAccounts {
            payable: chosen.vat_payable.parse()?,
            recoverable: chosen.vat_recoverable.parse()?,
            deductible: chosen.vat_deductible.parse()?,
            collected: chosen.vat_collected.parse()?,
            deferred_paid: chosen.vat_deferred_paid.parse()?,
            deferred_collected: chosen.vat_deferred_collected.parse()?,
        })
    }

    /// The journals and returns follow the synthetic accounts of the law, so only their
    /// analytics can take their place. Deferred VAT leaves the account that it entered.
    fn check_vat_accounts(&self, old: &AutoAccounts, new: &AutoAccounts) -> Result<()> {
        for (account, synthetic) in [
            (&new.vat_payable, "4423"),
            (&new.vat_recoverable, "4424"),
            (&new.vat_deductible, "4426"),
            (&new.vat_collected, "4427"),
            (&new.vat_deferred_paid, "4428"),
            (&new.vat_deferred_collected, "4428"),
        ] {
            let account = account.trim();
            if !account.is_empty() && !account.parse::<Symbol>()?.belongs_to(synthetic) {
                return Err(Error::WrongAnalytic(account.to_owned(), synthetic));
            }
        }
        let last = NaiveDate::from_ymd_opt(9999, 12, 31).ok_or(Error::InvalidPeriod)?;
        for (before, after) in [
            (&old.vat_deferred_paid, &new.vat_deferred_paid),
            (&old.vat_deferred_collected, &new.vat_deferred_collected),
        ] {
            let before: Symbol = before.parse()?;
            if after.trim() != before.as_str()
                && self
                    .leaf_balances(last, |s| *s == before)?
                    .iter()
                    .any(|(_, net)| !net.is_zero())
            {
                return Err(Error::Refused(
                    "Contul de TVA neexigibilă are sold: TVA care așteaptă plata iese din contul \
                     în care a intrat. Schimbați contul când soldul este zero",
                ));
            }
        }
        Ok(())
    }

    /// Saves the automatic accounts. The cash, bank and settlement accounts among them
    /// become the ones that the registers accept.
    pub fn save_auto_accounts(&mut self, actor: &Actor, accounts: &AutoAccounts) -> Result<()> {
        let value = serde_json::to_value(accounts)
            .map_err(|_| Error::Refused("Setările nu pot fi salvate"))?;
        let old = self.auto_accounts()?;
        let before =
            serde_json::to_value(&old).map_err(|_| Error::Refused("Setările nu pot fi salvate"))?;
        for (key, text) in value.as_object().into_iter().flatten() {
            let text = text.as_str().unwrap_or_default().trim();
            // The standard ones stay accepted also in a chart that lacks them.
            if !text.is_empty() && before.get(key).and_then(Value::as_str) != Some(text) {
                self.account(&text.parse()?)?;
            }
        }
        for (required, name) in [
            (&accounts.suppliers, "Furnizori"),
            (&accounts.customers, "Clienți"),
            (&accounts.cash, "Casa"),
            (&accounts.bank_1, "Banca 1"),
            (&accounts.exchange_loss, "Cheltuieli din diferențe de curs"),
            (&accounts.exchange_gain, "Venituri din diferențe de curs"),
        ] {
            if required.trim().is_empty() {
                return Err(Error::MissingField(name));
            }
        }
        self.check_vat_accounts(&old, accounts)?;
        let mut treasury = self.settings()?.treasury;
        treasury.retain(|a| !old.treasury().contains(&a.as_str()));
        for account in accounts.treasury() {
            if !account.trim().is_empty() {
                let account: Symbol = account.parse()?;
                if !treasury.contains(&account) {
                    treasury.push(account);
                }
            }
        }
        let list: Vec<&str> = treasury.iter().map(Symbol::as_str).collect();
        let list = list.join(" ");
        let extra = [("treasury", list.as_str())];
        self.store(actor, "auto.", accounts, "conturi automate", &extra)
    }

    /// The synthetic account under which each partner gets its analytic.
    pub(crate) fn partner_synthetic(&self, kind: PartnerKind) -> Result<Symbol> {
        let accounts = self.auto_accounts()?;
        match kind {
            PartnerKind::Supplier => accounts.suppliers,
            PartnerKind::Customer => accounts.customers,
        }
        .parse()
    }

    /// The type of the entry that moves money on this account.
    pub(crate) fn money_kind(&self, account: &Symbol) -> Result<&'static str> {
        Ok(match self.auto_accounts()?.register_of(account) {
            "cash" => "Casa",
            "bank" => "Banca",
            _ => "Deconturi",
        })
    }

    /// How late a payment is on a day: in calendar days, or without the weekends when the
    /// company counts due dates so. Not late is zero or less, in calendar days.
    pub(crate) fn days_late(&self, due: NaiveDate, on: NaiveDate) -> Result<i64> {
        let calendar = (on - due).num_days();
        if calendar <= 0 || !self.options()?.due_working_days {
            return Ok(calendar);
        }
        // Longer delays than this make no difference to anyone.
        let days = due.iter_days().skip(1).take(calendar.min(20_000) as usize);
        Ok(days.filter(|day| !weekend(*day)).count() as i64)
    }

    /// The due date of a document, in calendar days or without the weekends.
    pub(crate) fn due_date(&self, date: NaiveDate, days: u32) -> Result<NaiveDate> {
        // A larger number that is stored already must not stop an invoice.
        let days = days.min(MAX_DUE_DAYS);
        if !self.options()?.due_working_days {
            return date
                .checked_add_days(Days::new(days.into()))
                .ok_or(Error::OutOfRange("Scadent"));
        }
        let mut day = date;
        let mut left = days;
        while left > 0 {
            day = day.succ_opt().ok_or(Error::OutOfRange("Scadent"))?;
            if !weekend(day) {
                left -= 1;
            }
        }
        Ok(day)
    }
}

fn weekend(day: NaiveDate) -> bool {
    matches!(day.weekday(), Weekday::Sat | Weekday::Sun)
}

/// The total of a sale line that starts from the unit price with VAT, rounded to bani as
/// a cash register does: first the unit price, then the line.
pub fn gross_total(quantity: Quantity, price: Price, rate: Percent) -> Result<Money> {
    let gross = price.scaled(10_000 + rate.units(), 10_000)?;
    let unit = Quantity::from_units(1_000).times(gross)?;
    quantity.times(Price::from_units(
        unit.bani().checked_mul(100).ok_or(Error::TooLarge)?,
    ))
}
