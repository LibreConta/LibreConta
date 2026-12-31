//! Configurare salarii: percentages, other pay items, accounts, the signer of
//! declaration 112, the minimum wage by month and the holidays.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::company::Companies;
use crate::decimal::Percent;
use crate::employee::whole_lei;
use crate::ledger::{Actor, Ledger, log, put_setting};
use crate::master::required;
use crate::money::Money;
use crate::period::Month;
use crate::salary::{is_weekend, legal_holidays};
use crate::{Error, Result};

const MINIMUM_WAGES: &str = include_str!("../data/minimum-wage.tsv");
const RULES: &str = include_str!("../data/payroll-rules.tsv");

/// The value of a rule of `payroll-rules.tsv` with a first month, and that month.
fn dated_rule(name: &str, month: Month) -> Result<Option<(Month, Money)>> {
    let mut found = None;
    for line in RULES.lines() {
        if let [rule, since, amount] = line.split('\t').collect::<Vec<_>>()[..]
            && rule == name
            && since.parse::<Month>()? <= month
        {
            found = Some((since.parse()?, amount.parse()?));
        }
    }
    Ok(found)
}

/// The amount of a rule in a month; zero when the rule has none yet.
pub(crate) fn rule_amount(name: &str, month: Month) -> Result<Money> {
    Ok(dated_rule(name, month)?.map_or(Money::ZERO, |r| r.1))
}

/// The gross minimum wage of one hour (HG 1506/2024 and HG 146/2026).
pub fn hour_wage(month: Month) -> Result<Money> {
    rule_amount("hour_wage", month)
}

/// The other pay items of the `Detalii` panel.
pub const PAY_ITEMS: [&str; 7] = [
    "Indemnizație cf. OUG132",
    "Venituri fără contribuții",
    "Indemnizație OUG30 recuperată",
    "Diurnă impozabilă",
    "Depășiri de plan",
    "Alte venituri",
    "Compensație CO neefectuat",
];

/// The predefined types of hours, in the order of `LineInput`.
pub const HOUR_TYPES: [&str; 3] = ["Ore suplimentare 1", "Ore suplimentare 2", "Ore de noapte"];

/// What the user changed at a predefined type of hours or pay item.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Predefined {
    /// Empty: the name of the program.
    pub name: String,
    /// What a payroll line proposes for a pay item, of the salary for the time worked. The
    /// types of hours have theirs in the settings.
    pub percent: Percent,
    /// `Blocat`: not offered on payroll lines any more.
    pub blocked: bool,
}

/// `Ore suplimentare sau de noapte` and `Prime, depășiri de plan, alte drepturi`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PredefinedKinds {
    pub hours: [Predefined; 3],
    pub items: [Predefined; 7],
}

impl PredefinedKinds {
    /// Fills in the names of the program.
    fn named(mut self) -> Self {
        let hours = self.hours.iter_mut().zip(HOUR_TYPES);
        for (kind, name) in hours.chain(self.items.iter_mut().zip(PAY_ITEMS)) {
            if kind.name.trim().is_empty() {
                name.clone_into(&mut kind.name);
            }
        }
        self
    }
}

/// What is due on one pay item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemRule {
    pub cas: bool,
    pub cass: bool,
    pub tax: bool,
    pub cam: bool,
}

const ALL_DUE: ItemRule = ItemRule {
    cas: true,
    cass: true,
    tax: true,
    cam: true,
};
const NO_CAM: ItemRule = ItemRule {
    cam: false,
    ..ALL_DUE
};
const TAX_ONLY: ItemRule = ItemRule {
    cas: false,
    cass: false,
    ..NO_CAM
};
const DEFAULT_RULES: [ItemRule; 7] = [NO_CAM, TAX_ONLY, NO_CAM, ALL_DUE, ALL_DUE, ALL_DUE, ALL_DUE];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayrollAccounts {
    pub expense: Symbol,
    pub salaries: Symbol,
    pub tax: Symbol,
    pub cas: Symbol,
    pub cass: Symbol,
    pub cam_expense: Symbol,
    pub cam: Symbol,
    pub advances: Symbol,
    pub retentions: Symbol,
    pub cas_difference: Symbol,
    pub cass_difference: Symbol,
    /// Medical leave paid by the health fund: the claim on it and the debt to the employee.
    pub sick_fund: Symbol,
    pub sick_payable: Symbol,
    /// Meal vouchers, other tickets and benefits in kind: their expense and what gives them.
    #[serde(default = "account::<6422>")]
    pub voucher_expense: Symbol,
    #[serde(default = "account::<5328>")]
    pub vouchers: Symbol,
    #[serde(default = "account::<6421>")]
    pub benefit_expense: Symbol,
    #[serde(default = "account::<5328>")]
    pub benefit: Symbol,
    /// The income tax that goes to an entity (art. 123^1 Cod fiscal).
    #[serde(default = "account::<446>")]
    pub redirected: Symbol,
    /// Day labourers, copyright, lease and sports: expense, debt, tax and other
    /// retentions from the net income.
    #[serde(default = "account::<621>")]
    pub other_expense: Symbol,
    #[serde(default = "account::<401>")]
    pub other_payable: Symbol,
    #[serde(default = "account::<444>")]
    pub other_tax: Symbol,
    #[serde(default = "account::<425>")]
    pub other_retentions: Symbol,
    /// CAM of those who are not employees.
    #[serde(default = "account::<6462>")]
    pub cam_other_expense: Symbol,
    #[serde(default = "account::<436>")]
    pub cam_other: Symbol,
    /// The amount owed for the persons with a disability that were not hired
    /// (L. 448/2006 art. 78).
    #[serde(default = "account::<635>")]
    pub disability_expense: Symbol,
    #[serde(default = "account::<447>")]
    pub disability: Symbol,
    /// The employer's CAS for work in hard or special conditions.
    #[serde(default = "account::<6451>")]
    pub cas_employer_expense: Symbol,
    #[serde(default = "account::<4311>")]
    pub cas_employer: Symbol,
    /// What a benefit in kind was booked on when the employer paid for it. The benefit goes
    /// through the pay (642 = 421, OMFP 1802/2014) and settles it.
    #[serde(default = "account::<4282>")]
    pub in_kind: Symbol,
}

/// The default account of the reference program for a field that older settings do not have.
fn account<const N: u32>() -> Symbol {
    match N.to_string().parse() {
        Ok(symbol) => symbol,
        Err(_) => unreachable!("a number of an account is a symbol"),
    }
}

const DEFAULT_ACCOUNTS: &str = "641 421 444 4315 4316 6461 436 425 427 6458 6458 4382 423 \
     6422 5328 6421 5328 446 621 401 444 425 6462 436 635 447 6451 4311 4282";

impl PayrollAccounts {
    fn parse(text: &str) -> Result<Self> {
        let mut all: Vec<Symbol> = text
            .split_whitespace()
            .map(str::parse)
            .collect::<Result<_>>()?;
        // Settings saved before the newer accounts hold the first thirteen or twenty-six.
        if matches!(all.len(), 13 | 26 | 28) {
            for text in DEFAULT_ACCOUNTS.split_whitespace().skip(all.len()) {
                all.push(text.parse()?);
            }
        }
        let Ok(
            [
                expense,
                salaries,
                tax,
                cas,
                cass,
                cam_expense,
                cam,
                advances,
                retentions,
                cas_difference,
                cass_difference,
                sick_fund,
                sick_payable,
                voucher_expense,
                vouchers,
                benefit_expense,
                benefit,
                redirected,
                other_expense,
                other_payable,
                other_tax,
                other_retentions,
                cam_other_expense,
                cam_other,
                disability_expense,
                disability,
                cas_employer_expense,
                cas_employer,
                in_kind,
            ],
        ) = <[Symbol; 29]>::try_from(all)
        else {
            return Err(Error::Refused("Conturile de salarii nu sunt complete"));
        };
        Ok(PayrollAccounts {
            expense,
            salaries,
            tax,
            cas,
            cass,
            cam_expense,
            cam,
            advances,
            retentions,
            cas_difference,
            cass_difference,
            sick_fund,
            sick_payable,
            voucher_expense,
            vouchers,
            benefit_expense,
            benefit,
            redirected,
            other_expense,
            other_payable,
            other_tax,
            other_retentions,
            cam_other_expense,
            cam_other,
            disability_expense,
            disability,
            cas_employer_expense,
            cas_employer,
            in_kind,
        })
    }

    fn all(&self) -> [&Symbol; 29] {
        [
            &self.expense,
            &self.salaries,
            &self.tax,
            &self.cas,
            &self.cass,
            &self.cam_expense,
            &self.cam,
            &self.advances,
            &self.retentions,
            &self.cas_difference,
            &self.cass_difference,
            &self.sick_fund,
            &self.sick_payable,
            &self.voucher_expense,
            &self.vouchers,
            &self.benefit_expense,
            &self.benefit,
            &self.redirected,
            &self.other_expense,
            &self.other_payable,
            &self.other_tax,
            &self.other_retentions,
            &self.cam_other_expense,
            &self.cam_other,
            &self.disability_expense,
            &self.disability,
            &self.cas_employer_expense,
            &self.cas_employer,
            &self.in_kind,
        ]
    }
}

/// Who signs declaration 112.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Representative {
    pub name: String,
    pub first_name: String,
    pub function: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayrollSettings {
    /// The pay of one overtime hour, in percent of the hourly wage.
    pub overtime_1: Percent,
    pub overtime_2: Percent,
    /// What a night hour adds, in percent of the hourly wage.
    pub night: Percent,
    /// Overtime and night percentages apply to the salary with its permanent bonuses.
    pub on_bonuses: bool,
    /// The same for each predefined type on its own: overtime 1, overtime 2, night.
    #[serde(default)]
    pub bases: Option<[bool; 3]>,
    /// One rule for each of `PAY_ITEMS`.
    pub items: [ItemRule; 7],
    /// Without it a save leaves the names, percentages and locks as they are.
    #[serde(default)]
    pub kinds: Option<PredefinedKinds>,
    pub accounts: PayrollAccounts,
    pub representative: Representative,
    /// The percentage of the salary paid in technical unemployment.
    #[serde(default = "technical_percent")]
    pub technical: Percent,
    /// Counts CAM on the medical leave paid by the employer.
    #[serde(default = "yes")]
    pub cam_on_sick: bool,
}

fn technical_percent() -> Percent {
    Percent::from_units(7_500)
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MinimumWage {
    /// The first month of the value.
    pub month: Month,
    pub amount: Money,
    #[serde(default)]
    pub source: String,
}

/// The settings of pay beyond the percentages and accounts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PayrollOptions {
    /// The working hours shown on the timesheet of an employee with none of their own.
    pub start_hour: String,
    pub end_hour: String,
    /// The taxable per diem reaches the payroll as a net amount.
    pub per_diem_net: bool,
    /// The people who sign the printed documents, by role.
    pub signers: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holiday {
    pub date: NaiveDate,
    #[serde(default)]
    pub name: String,
    /// False makes a legal holiday a working day.
    pub free: bool,
}

/// The legal calendar holds for every company of the program.
impl Companies {
    pub fn save_holiday_everywhere(&self, actor: &Actor, holiday: &Holiday) -> Result<()> {
        for company in self.list()? {
            self.ledger(&company.code)?.save_holiday(actor, holiday)?;
        }
        Ok(())
    }

    pub fn delete_holiday_everywhere(&self, actor: &Actor, date: NaiveDate) -> Result<()> {
        let mut found = false;
        for company in self.list()? {
            match self.ledger(&company.code)?.delete_holiday(actor, date) {
                Ok(()) => found = true,
                Err(Error::UnknownRecord(_)) => {}
                Err(other) => return Err(other),
            }
        }
        if found {
            Ok(())
        } else {
            Err(Error::UnknownRecord("Modificarea zilei"))
        }
    }

    /// Gives a new company the holidays of the others.
    pub(crate) fn copy_holidays(&self, actor: &Actor, code: &str) -> Result<()> {
        let Some(other) = self.list()?.into_iter().rfind(|c| c.code != code) else {
            return Ok(());
        };
        let changes = self.ledger(&other.code)?.holiday_changes()?;
        let mut ledger = self.ledger(code)?;
        for holiday in changes {
            ledger.save_holiday(actor, &holiday)?;
        }
        Ok(())
    }
}

pub(crate) fn insert_minimum_wages(tx: &Transaction<'_>) -> Result<()> {
    for line in MINIMUM_WAGES.lines().filter(|l| !l.starts_with('#')) {
        let fields: Vec<&str> = line.split('\t').collect();
        if let [month, amount, source] = fields[..] {
            let amount: Money = amount.parse()?;
            tx.execute(
                "INSERT INTO minimum_wage VALUES (?1, ?2, ?3)",
                params![month, amount, source],
            )?;
        }
    }
    Ok(())
}

impl Ledger {
    pub fn payroll_settings(&self) -> Result<PayrollSettings> {
        let percent = |key: &str, default: i64| -> Result<Percent> {
            match self.setting(key)? {
                Some(text) => text.parse(),
                None => Ok(Percent::from_units(default)),
            }
        };
        let text = |key: &str| -> Result<String> { Ok(self.setting(key)?.unwrap_or_default()) };
        let mut items = DEFAULT_RULES;
        if let Some(saved) = self.setting("payroll.items")? {
            for (rule, flags) in items.iter_mut().zip(saved.split_whitespace()) {
                let due = |at: usize| flags.as_bytes().get(at) == Some(&b'1');
                *rule = ItemRule {
                    cas: due(0),
                    cass: due(1),
                    tax: due(2),
                    cam: due(3),
                };
            }
        }
        let accounts = self.setting("payroll.accounts")?;
        // The presets are the legal minimum of art. 123 and 142 Codul muncii. Companies
        // saved before kept the addition under the old key.
        let overtime = |key: &str, addition: &str, default: i64| -> Result<Percent> {
            match self.setting(addition)? {
                Some(old) if self.setting(key)?.is_none() => Ok(Percent::from_units(
                    old.parse::<Percent>()?.units() + 10_000,
                )),
                _ => percent(key, default),
            }
        };
        let on_bonuses = self.setting("payroll.on_bonuses")?;
        Ok(PayrollSettings {
            overtime_1: overtime("payroll.overtime_1_pay", "payroll.overtime_1", 17_500)?,
            overtime_2: overtime("payroll.overtime_2_pay", "payroll.overtime_2", 20_000)?,
            night: percent("payroll.night", 2_500)?,
            on_bonuses: on_bonuses.as_deref() == Some("1"),
            bases: match text("payroll.bases")?.as_bytes() {
                [a, b, c] => Some([*a == b'1', *b == b'1', *c == b'1']),
                // Never saved: as the reference program, overtime stands on the salary with its
                // permanent bonuses and night work on the salary.
                _ if on_bonuses.is_none() => Some([true, true, false]),
                _ => None,
            },
            items,
            kinds: Some(
                self.setting("payroll.kinds")?
                    .and_then(|kept| serde_json::from_str(&kept).ok())
                    .unwrap_or(PredefinedKinds {
                        hours: Default::default(),
                        items: Default::default(),
                    })
                    .named(),
            ),
            accounts: PayrollAccounts::parse(accounts.as_deref().unwrap_or(DEFAULT_ACCOUNTS))?,
            representative: Representative {
                name: text("payroll.signer_name")?,
                first_name: text("payroll.signer_first_name")?,
                function: text("payroll.signer_function")?,
            },
            technical: percent("payroll.technical", 7_500)?,
            cam_on_sick: text("payroll.cam_on_sick")? != "0",
        })
    }

    pub fn save_payroll_settings(
        &mut self,
        actor: &Actor,
        settings: &PayrollSettings,
    ) -> Result<()> {
        for percent in [settings.overtime_1, settings.overtime_2, settings.night] {
            if !(0..=100_000).contains(&percent.units()) {
                return Err(Error::OutOfRange("Procent"));
            }
        }
        if !(7_500..=10_000).contains(&settings.technical.units()) {
            // Art. 53 Codul muncii: not under 75%.
            return Err(Error::OutOfRange("Procent șomaj tehnic"));
        }
        for account in settings.accounts.all() {
            self.account(account)?;
        }
        let kinds = match &settings.kinds {
            None => None,
            Some(kinds) => {
                for kind in kinds.hours.iter().chain(&kinds.items) {
                    if kind.name.chars().count() > 100 {
                        return Err(Error::OutOfRange("Denumire"));
                    }
                    if !(0..=100_000).contains(&kind.percent.units()) {
                        return Err(Error::OutOfRange("Procent"));
                    }
                }
                Some(serde_json::to_string(kinds).map_err(|_| Error::TooLarge)?)
            }
        };
        let items: Vec<String> = settings
            .items
            .iter()
            .map(|r| {
                [r.cas, r.cass, r.tax, r.cam]
                    .map(|due| if due { '1' } else { '0' })
                    .iter()
                    .collect()
            })
            .collect();
        let accounts = settings.accounts.all().map(Symbol::as_str).join(" ");
        let bases: String = settings
            .bases
            .iter()
            .flatten()
            .map(|on| if *on { '1' } else { '0' })
            .collect();
        let signer = &settings.representative;
        let tx = self.conn.transaction()?;
        for (key, value) in [
            ("payroll.overtime_1_pay", settings.overtime_1.to_string()),
            ("payroll.overtime_2_pay", settings.overtime_2.to_string()),
            ("payroll.night", settings.night.to_string()),
            (
                "payroll.on_bonuses",
                u8::from(settings.on_bonuses).to_string(),
            ),
            ("payroll.items", items.join(" ")),
            ("payroll.bases", bases),
            ("payroll.accounts", accounts),
            ("payroll.signer_name", signer.name.clone()),
            ("payroll.signer_first_name", signer.first_name.clone()),
            ("payroll.signer_function", signer.function.clone()),
            ("payroll.technical", settings.technical.to_string()),
            (
                "payroll.cam_on_sick",
                u8::from(settings.cam_on_sick).to_string(),
            ),
        ] {
            put_setting(&tx, key, &value)?;
        }
        if let Some(kinds) = kinds {
            put_setting(&tx, "payroll.kinds", &kinds)?;
        }
        log(&tx, actor, "configurare salarii", "")?;
        tx.commit()?;
        Ok(())
    }

    pub fn minimum_wages(&self) -> Result<Vec<MinimumWage>> {
        let mut statement = self
            .conn
            .prepare("SELECT month, amount, source FROM minimum_wage ORDER BY month")?;
        let rows =
            statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?)))?;
        rows.map(|row| {
            let (month, amount, source) = row?;
            Ok(MinimumWage {
                month: month.parse()?,
                amount,
                source,
            })
        })
        .collect()
    }

    pub fn payroll_options(&self) -> Result<PayrollOptions> {
        let text = |key: &str| -> Result<String> { Ok(self.setting(key)?.unwrap_or_default()) };
        let signers = text("payroll.signers")?;
        Ok(PayrollOptions {
            start_hour: text("payroll.start_hour")?,
            end_hour: text("payroll.end_hour")?,
            per_diem_net: text("payroll.per_diem_net")? == "1",
            signers: serde_json::from_str(&signers).unwrap_or_default(),
        })
    }

    pub fn save_payroll_options(&mut self, actor: &Actor, options: &PayrollOptions) -> Result<()> {
        let tx = self.write()?;
        for hour in [&options.start_hour, &options.end_hour] {
            if !hour.is_empty() && chrono::NaiveTime::parse_from_str(hour, "%H:%M").is_err() {
                return Err(Error::Refused("Ora se scrie în forma 08:30"));
            }
        }
        if options.signers.len() > 10
            || options.signers.iter().any(|(k, v)| k.len() + v.len() > 200)
        {
            return Err(Error::TooLarge);
        }
        let signers = serde_json::to_string(&options.signers).map_err(|_| Error::TooLarge)?;
        for (key, value) in [
            ("payroll.start_hour", options.start_hour.clone()),
            ("payroll.end_hour", options.end_hour.clone()),
            (
                "payroll.per_diem_net",
                u8::from(options.per_diem_net).to_string(),
            ),
            ("payroll.signers", signers),
        ] {
            put_setting(&tx, key, &value)?;
        }
        log(&tx, actor, "opțiuni salarizare", "")?;
        tx.commit()?;
        Ok(())
    }

    /// The average gross salary of the values of the user and of the law.
    pub fn average_wages(&self) -> Result<Vec<MinimumWage>> {
        let mut values: BTreeMap<String, MinimumWage> = BTreeMap::new();
        for line in RULES.lines() {
            if let ["average_wage", since, amount] = line.split('\t').collect::<Vec<_>>()[..] {
                values.insert(
                    since.to_owned(),
                    MinimumWage {
                        month: since.parse()?,
                        amount: amount.parse()?,
                        source: "legea bugetului asigurărilor sociale".to_owned(),
                    },
                );
            }
        }
        let mut statement = self
            .conn
            .prepare_cached("SELECT month, amount, source FROM average_wage")?;
        let rows =
            statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?)))?;
        for row in rows {
            let (month, amount, source) = row?;
            values.insert(
                month.clone(),
                MinimumWage {
                    month: month.parse()?,
                    amount,
                    source,
                },
            );
        }
        Ok(values.into_values().collect())
    }

    /// The average gross salary used in a month.
    pub fn average_wage(&self, month: Month) -> Result<Money> {
        self.average_wages()?
            .into_iter()
            .rfind(|w| w.month <= month)
            .map(|w| w.amount)
            .ok_or(Error::Refused("Nu există salariu mediu pentru luna aleasă"))
    }

    pub fn save_average_wage(&mut self, actor: &Actor, wage: &MinimumWage) -> Result<()> {
        let tx = self.write()?;
        whole_lei(wage.amount, "Salariu mediu")?;
        if wage.amount.is_zero() {
            return Err(Error::OutOfRange("Salariu mediu"));
        }
        let source = required(&wage.source, "Actul normativ")?;
        tx.execute(
            "INSERT OR REPLACE INTO average_wage VALUES (?1, ?2, ?3)",
            params![wage.month.to_string(), wage.amount, source],
        )?;
        let detail = format!("{} {}", wage.month, wage.amount);
        log(&tx, actor, "salariu mediu", &detail)?;
        tx.commit()?;
        Ok(())
    }

    /// The minimum wage in force in a month.
    pub fn minimum_wage(&self, month: Month) -> Result<Money> {
        self.conn
            .query_row(
                "SELECT amount FROM minimum_wage WHERE month <= ?1 ORDER BY month DESC LIMIT 1",
                [month.to_string()],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::Refused(
                "Nu există salariu minim pentru luna aleasă. Completați-l în Configurare salarii",
            ))
    }

    /// Adds a value, or else replaces the one of the same month.
    pub fn save_minimum_wage(&mut self, actor: &Actor, wage: &MinimumWage) -> Result<()> {
        whole_lei(wage.amount, "Salariu minim")?;
        if wage.amount.is_zero() {
            return Err(Error::OutOfRange("Salariu minim"));
        }
        let source = required(&wage.source, "Actul normativ")?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO minimum_wage VALUES (?1, ?2, ?3)
             ON CONFLICT (month) DO UPDATE SET amount = ?2, source = ?3",
            params![wage.month.to_string(), wage.amount, source],
        )?;
        let detail = format!("{} {}", wage.month, wage.amount);
        log(&tx, actor, "salariu minim", &detail)?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_minimum_wage(&mut self, actor: &Actor, month: Month) -> Result<()> {
        let tx = self.conn.transaction()?;
        let month = month.to_string();
        if tx.execute("DELETE FROM minimum_wage WHERE month = ?1", [&month])? == 0 {
            return Err(Error::UnknownRecord("Salariul minim"));
        }
        log(&tx, actor, "ștergere salariu minim", &month)?;
        tx.commit()?;
        Ok(())
    }

    /// The legal holidays of a year with the changes of the user.
    pub fn holidays(&self, year: i32) -> Result<Vec<Holiday>> {
        let mut days: Vec<Holiday> = legal_holidays(year)
            .into_iter()
            .map(|(date, name)| Holiday {
                date,
                name: name.to_owned(),
                free: true,
            })
            .collect();
        let mut statement = self
            .conn
            .prepare_cached("SELECT date, name, free FROM holiday ORDER BY date")?;
        let changes = statement.query_map([], |r| {
            Ok(Holiday {
                date: r.get(0)?,
                name: r.get(1)?,
                free: r.get(2)?,
            })
        })?;
        for change in changes {
            let change = change?;
            if change.date.year() == year {
                days.retain(|d| d.date != change.date);
                days.push(change);
            }
        }
        days.sort_by_key(|d| d.date);
        Ok(days)
    }

    pub fn save_holiday(&mut self, actor: &Actor, holiday: &Holiday) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO holiday VALUES (?1, ?2, ?3)
             ON CONFLICT (date) DO UPDATE SET name = ?2, free = ?3",
            params![holiday.date, holiday.name.trim(), holiday.free],
        )?;
        log(&tx, actor, "sărbătoare legală", &holiday.date.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// Goes back to what the law says for the day.
    pub fn delete_holiday(&mut self, actor: &Actor, date: NaiveDate) -> Result<()> {
        let tx = self.conn.transaction()?;
        if tx.execute("DELETE FROM holiday WHERE date = ?1", [date])? == 0 {
            return Err(Error::UnknownRecord("Modificarea zilei"));
        }
        log(&tx, actor, "ștergere sărbătoare", &date.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// The days that the user changed.
    fn holiday_changes(&self) -> Result<Vec<Holiday>> {
        let mut statement = self
            .conn
            .prepare("SELECT date, name, free FROM holiday ORDER BY date")?;
        let rows = statement.query_map([], |r| {
            Ok(Holiday {
                date: r.get(0)?,
                name: r.get(1)?,
                free: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Monday to Friday without the holidays.
    pub fn working_days(&self, month: Month) -> Result<Vec<NaiveDate>> {
        let holidays = self.holidays(month.year())?;
        Ok(month
            .first_day()
            .iter_days()
            .take_while(|day| *day <= month.last_day())
            .filter(|day| !is_weekend(*day))
            .filter(|day| !holidays.iter().any(|h| h.free && h.date == *day))
            .collect())
    }
}
