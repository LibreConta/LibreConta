//! The yearly forms of the December closing: the values of declarations 392 and 700,
//! declaration 107 of the sponsorships and the request 177 to redirect the tax.
//!
//! D107 follows the structure `structura_D107_2024_010726` and D177 the schema
//! `d177_20260309.xsd` of ANAF (static.anaf.ro, read 27.12.2026).

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::company::{Company, has_valid_control_digit};
use crate::credit_transfer::iban;
use crate::d100::YEARLY_PROFIT;
use crate::d205::declarant;
use crate::declaration::{full_address, payment_reference};
use crate::document::Direction;
use crate::employee::PAY_LIMIT;
use crate::fiscal::digits;
use crate::ledger::{Actor, Ledger, VatMode, log, put_setting};
use crate::money::Money;
use crate::partner::PartnerKind;
use crate::payroll_setup::Representative;
use crate::period::Month;
use crate::tax::Regime;
use crate::vat::lei;
use crate::xml::Writer;
use crate::{Error, Result};

/// The turnover under which art. 324 (4)-(6) asks for declarations 392.
const TURNOVER_392: i64 = 300_000;
/// The exemption ceiling of art. 310 from September 2025 (Legea 141/2025).
const EXEMPTION_CEILING: i64 = 395_000;
/// Art. 322 (2): a quarter as tax period up to this turnover in euro.
const QUARTER_CEILING_EUR: i64 = 100_000;
/// Art. 47 (1) c): the income ceiling of a micro company in euro.
const MICRO_CEILING_EUR: i64 = 100_000;
const FIELDS_FORM: &str = "392";

/// One value of the page of declarations 392 and 700.
#[derive(Debug, Clone, Serialize)]
pub struct YearField {
    pub key: &'static str,
    /// `392` or `700`.
    pub section: &'static str,
    pub label: &'static str,
    /// What the accountant should know to fill it, shown in red.
    pub guidance: &'static str,
    /// What the program reads it from.
    pub source: &'static str,
    pub value: String,
    pub computed: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct YearValues {
    pub year: i32,
    /// `392A` for a VAT payer, `392B` else.
    pub form: &'static str,
    pub fields: Vec<YearField>,
    pub notices: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sponsored {
    pub name: String,
    pub tax_code: String,
    pub address: String,
    pub amount: Money,
    /// `Suma reportată`.
    pub reported: Money,
    /// `Suma dedusă`.
    pub deducted: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct Declaration107 {
    pub year: i32,
    /// The tax that the company paid in that year.
    pub regime: Regime,
    pub lines: Vec<Sponsored>,
    /// The lines were saved by the user.
    pub typed: bool,
    /// The sponsorship of the books that no line names yet.
    pub unnamed: Money,
}

/// A beneficiary of request 177.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Redirected {
    /// 1 association or church, 2 other sponsorship, 3 patronage, 4 private scholarship,
    /// 5 international organisation.
    pub kind: u8,
    pub tax_code: String,
    pub name: String,
    pub address: String,
    /// `număr / data` of the contract.
    pub contract: String,
    pub iban: String,
    pub amount: Money,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Request177 {
    /// What was redirected by requests filed earlier.
    pub previous: Money,
    pub beneficiaries: Vec<Redirected>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Declaration177 {
    pub year: i32,
    /// The most that the law lets redirect.
    pub maximum: Money,
    /// Already subtracted from the tax in the books.
    pub used: Money,
    pub remaining: Money,
    pub request: Request177,
}

fn thousands(value: i64) -> String {
    value.to_string()
}

impl Ledger {
    /// The year of the page: that of the month which is being closed, or one that is over,
    /// because these forms are filed months later.
    fn december(&self, year: Option<i32>) -> Result<i32> {
        let current = self.current_month()?;
        let december = match year {
            Some(year) => Month::new(year, 12)?,
            None => current,
        };
        if !december.is_year_end() || december > current || december < self.require_start()? {
            return Err(Error::Refused(
                "Pagina se completează la închiderea lunii decembrie",
            ));
        }
        Ok(december.year())
    }

    fn year_values_from_books(&self, year: i32) -> Result<BTreeMap<&'static str, String>> {
        let month = Month::new(year, 12)?;
        let from = month.year_start().max(self.require_start()?.year_start());
        let to = month.last_day();
        let registered = |code: &str| code.trim().to_uppercase().starts_with("RO");
        let mut sums: BTreeMap<&'static str, Money> = BTreeMap::new();
        let mut turnover = Money::ZERO;
        for row in self.vat_journal(Direction::Out, from, to)?.rows {
            if row.mirrored() || row.deposit {
                continue;
            }
            turnover += row.amounts.base;
            let (base, vat) = if registered(&row.tax_code) {
                ("out_payers_base", "out_payers_vat")
            } else {
                ("out_others_base", "out_others_vat")
            };
            *sums.entry(base).or_default() += row.amounts.base;
            *sums.entry(vat).or_default() += row.amounts.vat;
        }
        let mut union_goods = false;
        for row in self.vat_journal(Direction::In, from, to)?.rows {
            if row.reference == "11-12" {
                union_goods = true;
            }
            if registered(&row.tax_code) {
                *sums.entry("in_payers_base").or_default() += row.amounts.base;
                *sums.entry("in_payers_vat").or_default() += row.amounts.vat;
            } else {
                *sums.entry("in_others_base").or_default() += row.amounts.total;
            }
        }
        let mut values = BTreeMap::new();
        for key in [
            "out_payers_base",
            "out_payers_vat",
            "out_others_base",
            "out_others_vat",
            "in_payers_base",
            "in_payers_vat",
            "in_others_base",
        ] {
            let sum = sums.get(key).copied().unwrap_or_default();
            values.insert(key, thousands(lei(sum)?));
        }
        values.insert("turnover", thousands(lei(turnover)?));
        values.insert(
            "union_goods",
            if union_goods { "da" } else { "nu" }.to_owned(),
        );
        let income: Money = -self
            .result_turnover(from, to)?
            .into_iter()
            .filter(|(account, _)| account.starts_with('7'))
            .map(|(_, net)| net)
            .sum::<Money>();
        values.insert("income", thousands(lei(income)?));
        let rate = self.closing_rate("EUR", month)?.map(|r| r.rate);
        let in_lei = |euro: i64| -> Result<Option<i64>> {
            match rate {
                Some(rate) => {
                    let amount = crate::currency::in_lei(Money::from_bani(euro * 100), rate)?;
                    Ok(Some(lei(amount)?))
                }
                None => Ok(None),
            }
        };
        let quarter = in_lei(QUARTER_CEILING_EUR)?;
        values.insert(
            "quarter_ceiling",
            quarter.map(thousands).unwrap_or_default(),
        );
        values.insert(
            "micro_ceiling",
            in_lei(MICRO_CEILING_EUR)?
                .map(thousands)
                .unwrap_or_default(),
        );
        let period = match quarter {
            Some(limit) if lei(turnover)? <= limit && !union_goods => "trimestru",
            Some(_) => "lună",
            None => "",
        };
        values.insert("period", period.to_owned());
        Ok(values)
    }

    /// `Declarația 392 / 700`: the values of the year, with what the user typed over them.
    pub fn year_values(&self, year: Option<i32>) -> Result<YearValues> {
        let year = self.december(year)?;
        let computed = self.year_values_from_books(year)?;
        let typed = self.declaration_fields(FIELDS_FORM, &year.to_string())?;
        let payer = self.settings()?.vat != VatMode::None;
        let form = if payer { "392A" } else { "392B" };
        let mut fields = Vec::new();
        for (key, section, label, guidance, source) in YEAR_FIELDS {
            let only = match key {
                "out_payers_vat" | "out_others_vat" => Some(true),
                "in_payers_base" | "in_payers_vat" | "in_others_base" => Some(false),
                _ => None,
            };
            if only.is_some_and(|p| p != payer) {
                continue;
            }
            let computed = computed.get(key).cloned().unwrap_or_default();
            fields.push(YearField {
                key,
                section,
                label,
                guidance,
                source,
                value: typed.get(key).cloned().unwrap_or_else(|| computed.clone()),
                computed,
            });
        }
        let value = |key: &str| -> i64 {
            fields
                .iter()
                .find(|f| f.key == key)
                .and_then(|f| f.value.parse().ok())
                .unwrap_or(0)
        };
        let turnover = value("turnover");
        let mut notices = vec![
            "Aplicarea art. 324 alin. (4)-(6) (declarațiile 392 și 393) este suspendată până la \
             31.12.2026 (OUG 115/2023 art. LXII). Verificați pe anaf.ro dacă se depune pentru anul \
             în curs."
                .to_owned(),
        ];
        notices.push(if turnover < TURNOVER_392 {
            format!("Cifra de afaceri ({turnover} lei) este sub {TURNOVER_392} lei: formularul {form} privește societatea.")
        } else {
            format!("Cifra de afaceri ({turnover} lei) depășește {TURNOVER_392} lei: formularul {form} nu se depune.")
        });
        if !payer && turnover > EXEMPTION_CEILING {
            notices.push(format!(
                "Cifra de afaceri depășește plafonul de scutire de {EXEMPTION_CEILING} lei \
                 (art. 310): cereți înregistrarea în scopuri de TVA prin declarația 700."
            ));
        }
        Ok(YearValues {
            year,
            form,
            fields,
            notices,
        })
    }

    /// Writes values of the page. An empty value gives the computed one back.
    pub fn save_year_values(
        &mut self,
        actor: &Actor,
        year: Option<i32>,
        values: &BTreeMap<String, String>,
    ) -> Result<()> {
        let year = self.december(year)?;
        for key in values.keys() {
            if !YEAR_FIELDS.iter().any(|f| f.0 == key) {
                return Err(Error::OutOfRange("Câmp"));
            }
        }
        self.save_declaration_fields(actor, FIELDS_FORM, &year.to_string(), values)
    }

    /// `Actualizare date`: drops what was typed over the books.
    pub fn refresh_year_values(&mut self, actor: &Actor, year: Option<i32>) -> Result<()> {
        let year = self.december(year)?;
        let typed = self.declaration_fields(FIELDS_FORM, &year.to_string())?;
        let cleared = typed.into_keys().map(|k| (k, String::new())).collect();
        self.save_declaration_fields(actor, FIELDS_FORM, &year.to_string(), &cleared)
    }

    /// The sponsorships of the year from the books, one line for each supplier.
    fn sponsorships(&self, year: i32) -> Result<(Vec<Sponsored>, Money)> {
        let day = |m, d| NaiveDate::from_ymd_opt(year, m, d).ok_or(Error::InvalidPeriod);
        let mut partners = Vec::new();
        for kind in [PartnerKind::Supplier, PartnerKind::Customer] {
            partners.extend(self.partners(kind)?);
        }
        let of = |account: &Symbol| {
            partners
                .iter()
                .find(|p| p.account.as_ref() == Some(account))
        };
        let mut lines: Vec<(i64, Sponsored)> = Vec::new();
        let mut unnamed = Money::ZERO;
        let account = self.auto_accounts()?.donations;
        for entry in self.entries(day(1, 1)?, day(12, 31)?)? {
            // The closing of the expenses is not a sponsorship.
            let (amount, other) = if entry.debit.belongs_to(&account) {
                (entry.amount, &entry.credit)
            } else if entry.credit.belongs_to(&account) && entry.debit.synthetic() != "121" {
                (-entry.amount, &entry.debit)
            } else {
                continue;
            };
            let Some(partner) = of(other) else {
                unnamed += amount;
                continue;
            };
            match lines.iter_mut().find(|l| l.0 == partner.id) {
                Some((_, line)) => line.amount += amount,
                None => lines.push((
                    partner.id,
                    Sponsored {
                        name: partner.name.clone(),
                        tax_code: digits(&partner.tax_code),
                        address: [&partner.address, &partner.city, &partner.county]
                            .into_iter()
                            .filter(|p| !p.trim().is_empty())
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", "),
                        amount,
                        ..Sponsored::default()
                    },
                )),
            }
        }
        Ok((lines.into_iter().map(|l| l.1).collect(), unnamed))
    }

    /// What the tax of the year had subtracted as sponsorship.
    fn sponsorship_deducted(&self, year: i32) -> Result<Money> {
        let statement = self.tax_statement_of(Month::new(year, 12)?)?;
        Ok(match statement.regime {
            Regime::Profit => statement.sponsorship,
            Regime::Micro => statement.input.sponsorship.unwrap_or_default(),
        })
    }

    pub fn declaration_107(&self, year: Option<i32>) -> Result<Declaration107> {
        let year = self.december(year)?;
        let saved: Option<Vec<Sponsored>> = self
            .setting(&format!("d107.{year}"))?
            .and_then(|text| serde_json::from_str(&text).ok());
        let (mut lines, unnamed) = self.sponsorships(year)?;
        let typed = saved.is_some();
        if let Some(saved) = saved {
            lines = saved;
        } else {
            // The deducted part goes to the lines in their order.
            let mut left = self.sponsorship_deducted(year)?;
            for line in &mut lines {
                line.deducted = left.min(line.amount).max(Money::ZERO);
                left -= line.deducted;
            }
        }
        Ok(Declaration107 {
            year,
            regime: self.regime_booked(Month::new(year, 12)?)?,
            lines,
            typed,
            unnamed,
        })
    }

    /// Keeps the lines as the user wrote them. No lines give the books back.
    pub fn save_declaration_107(
        &mut self,
        actor: &Actor,
        year: Option<i32>,
        lines: &[Sponsored],
    ) -> Result<()> {
        let year = self.december(year)?;
        if lines.len() > 500 {
            return Err(Error::TooLarge);
        }
        for line in lines {
            let amounts = [line.amount, line.reported, line.deducted];
            if amounts
                .into_iter()
                .any(|m| m.is_negative() || m > PAY_LIMIT || m.bani() % 100 != 0)
            {
                return Err(Error::OutOfRange("Sume în lei întregi"));
            }
            if line.name.chars().count() > 200 || line.address.chars().count() > 1000 {
                return Err(Error::TooLarge);
            }
        }
        let text = serde_json::to_string(lines).map_err(|_| Error::TooLarge)?;
        let tx = self.write()?;
        if lines.is_empty() {
            tx.execute(
                "DELETE FROM setting WHERE key = ?1",
                [format!("d107.{year}")],
            )?;
        } else {
            put_setting(&tx, &format!("d107.{year}"), &text)?;
        }
        log(&tx, actor, "declarația 107", &year.to_string())?;
        tx.commit()?;
        Ok(())
    }

    pub fn declaration_177(&self, year: Option<i32>) -> Result<Declaration177> {
        let year = self.december(year)?;
        let request: Request177 = self
            .setting(&format!("d177.{year}"))?
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        // Art. 25 (4) i) and art. 56: the limit of the sponsorship less what is used.
        let statement = self.tax_statement_of(Month::new(year, 12)?)?;
        let maximum = match statement.regime {
            Regime::Profit => statement.sponsorship_limit,
            Regime::Micro => crate::salary::share(statement.tax, 20, 100)?,
        };
        let maximum = Money::from_bani(lei(maximum)? * 100);
        let used = Money::from_bani(lei(self.sponsorship_deducted(year)?)? * 100);
        let remaining = (maximum - used - request.previous).max(Money::ZERO);
        Ok(Declaration177 {
            year,
            maximum,
            used,
            remaining,
            request,
        })
    }

    pub fn save_declaration_177(
        &mut self,
        actor: &Actor,
        year: Option<i32>,
        request: &Request177,
    ) -> Result<()> {
        let year = self.december(year)?;
        if request.beneficiaries.len() > 100 || request.previous.is_negative() {
            return Err(Error::OutOfRange("Cererea 177"));
        }
        for b in &request.beneficiaries {
            if b.amount.is_negative() || b.amount > PAY_LIMIT || b.amount.bani() % 100 != 0 {
                return Err(Error::OutOfRange("Sume în lei întregi"));
            }
        }
        let text = serde_json::to_string(request).map_err(|_| Error::TooLarge)?;
        let tx = self.write()?;
        put_setting(&tx, &format!("d177.{year}"), &text)?;
        log(&tx, actor, "cererea 177", &year.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// What ANAF's form of declaration 107 is filled from. It names the obligation of the
    /// company: the official file says 103 for every profit tax, while the yearly payer of 104
    /// has its own, due on 25 February.
    pub(crate) fn declaration_107_for_form(
        &self,
        company: &Company,
        signer: &Representative,
        year: Option<i32>,
    ) -> Result<String> {
        let d = self.declaration_107(year)?;
        let code = match d.regime {
            Regime::Profit => self.profit_code()?,
            Regime::Micro => 121,
        };
        let due = due_after(d.year, if code == YEARLY_PROFIT { 2 } else { 6 })?;
        let december = Month::new(d.year, 12)?;
        let owed = Owed {
            code,
            due,
            reference: Some(payment_reference(&code.to_string(), december, due)),
        };
        declaration_107_draft(company, signer, &d, &owed)
    }
}

fn cut(text: &str, limit: usize) -> String {
    text.trim().chars().take(limit).collect()
}

fn whole(amount: Money) -> String {
    (amount.bani() / 100).to_string()
}

fn any_sponsorship(d: &Declaration107) -> Result<()> {
    if d.lines.is_empty() {
        return Err(Error::Refused("Nu există sponsorizări de declarat"));
    }
    Ok(())
}

/// The day of `year` + 1 on which what follows from `year` is due.
fn due_after(year: i32, month: u32) -> Result<NaiveDate> {
    NaiveDate::from_ymd_opt(year + 1, month, 25).ok_or(Error::InvalidPeriod)
}

/// The obligation that declaration 107 names, with its due day.
struct Owed {
    code: u32,
    due: NaiveDate,
    /// The payment reference, which the official file does not carry.
    reference: Option<String>,
}

/// The XML of declaration 107.
pub fn declaration_107_xml(
    company: &Company,
    signer: &Representative,
    d: &Declaration107,
) -> Result<Vec<u8>> {
    declarant(company, signer)?;
    any_sponsorship(d)?;
    for line in &d.lines {
        if line.name.trim().is_empty() || line.address.trim().is_empty() {
            return Err(Error::MissingField("Denumirea și adresa beneficiarului"));
        }
        let code = digits(&line.tax_code);
        if code.is_empty() || !has_valid_control_digit(&code) {
            return Err(Error::Invalid(format!(
                "{}: codul fiscal al beneficiarului nu este corect",
                line.name
            )));
        }
    }
    // The due day of the yearly profit tax; the micro tax of the last quarter.
    let owed = Owed {
        code: match d.regime {
            Regime::Profit => 103,
            Regime::Micro => 121,
        },
        due: due_after(d.year, 6)?,
        reference: None,
    };
    Ok(declaration_107_draft(company, signer, d, &owed)?.into_bytes())
}

/// The declaration also with what its official file would refuse, except that there is nothing
/// to declare.
fn declaration_107_draft(
    company: &Company,
    signer: &Representative,
    d: &Declaration107,
    owed: &Owed,
) -> Result<String> {
    any_sponsorship(d)?;
    let payer = match d.regime {
        Regime::Profit => "1",
        Regime::Micro => "2",
    };
    let sum = |pick: fn(&Sponsored) -> Money| -> Money { d.lines.iter().map(pick).sum() };
    let totals = [sum(|l| l.amount), sum(|l| l.reported), sum(|l| l.deducted)];
    let control: Money = totals.into_iter().sum();
    let year = d.year.to_string();
    let attributes = [
        ("xmlns", "mfp:anaf:dgti:d107:declaratie:v1".to_owned()),
        ("d_rec", "0".to_owned()),
        ("cod_oblig", owed.code.to_string()),
        ("luna_i", "1".to_owned()),
        ("an_i", year.clone()),
        ("luna", "12".to_owned()),
        ("an", year),
        ("d_PM", payer.to_owned()),
        ("d_alte", "0".to_owned()),
        ("Data_I", format!("01.01.{}", d.year)),
        ("Data_S", format!("31.12.{}", d.year)),
        ("scadenta", owed.due.format("%d%m%y").to_string()),
        ("cod_bug", "5503XXXXXX".to_owned()),
        ("d_succ", "0".to_owned()),
        ("cui", company.tax_code.clone()),
        ("denC", cut(&company.name, 200)),
        ("adresaC", cut(&full_address(company), 1000)),
        (
            "denS",
            cut(&format!("{} {}", signer.name, signer.first_name), 75),
        ),
        ("totalPlata_A", whole(control)),
        ("Val2_NI", "0".to_owned()),
        ("Val3_NI", "0".to_owned()),
        ("TVal1", whole(totals[0])),
        ("TVal2", whole(totals[1])),
        ("TVal3", whole(totals[2])),
    ];
    let mut attributes = attributes.to_vec();
    if let Some(reference) = &owed.reference {
        attributes.push(("nr_evid", reference.clone()));
    }
    let mut xml = Writer::new();
    xml.open("d107", &attributes);
    for line in &d.lines {
        xml.empty(
            "entit",
            &[
                ("denE", cut(&line.name, 200)),
                ("cifE", digits(&line.tax_code)),
                ("adrE", cut(&line.address, 1000)),
                ("Val1", whole(line.amount)),
                ("Val2", whole(line.reported)),
                ("Val3", whole(line.deducted)),
            ],
        );
    }
    xml.close();
    Ok(xml.finish())
}

fn any_beneficiary(d: &Declaration177) -> Result<()> {
    if d.request.beneficiaries.is_empty() {
        return Err(Error::Refused("Adăugați cel puțin un beneficiar"));
    }
    Ok(())
}

/// A Romanian account as it is written in the file, or nothing when the typed one is wrong.
fn romanian_iban(typed: &str) -> Option<String> {
    iban(typed).filter(|a| a.starts_with("RO"))
}

/// The XML of request 177.
pub fn declaration_177_xml(
    company: &Company,
    signer: &Representative,
    d: &Declaration177,
) -> Result<Vec<u8>> {
    declarant(company, signer)?;
    any_beneficiary(d)?;
    let chosen = &d.request.beneficiaries;
    let total: Money = chosen.iter().map(|b| b.amount).sum();
    if total.is_zero() || total > d.remaining {
        return Err(Error::Invalid(format!(
            "Suma redirecționată trebuie să fie între 1 și {} lei",
            whole(d.remaining)
        )));
    }
    for b in chosen {
        if !(1..=5).contains(&b.kind) || b.name.trim().is_empty() {
            return Err(Error::MissingField("Tipul și denumirea beneficiarului"));
        }
        if !has_valid_control_digit(&digits(&b.tax_code)) {
            return Err(Error::Invalid(format!("{}: cod fiscal greșit", b.name)));
        }
        if romanian_iban(&b.iban).is_none() {
            return Err(Error::Invalid(format!("{}: IBAN românesc greșit", b.name)));
        }
        if b.kind < 5 && b.contract.trim().is_empty() {
            return Err(Error::MissingField("Numărul și data contractului"));
        }
    }
    Ok(declaration_177_draft(company, d)?.into_bytes())
}

/// The request also with what its official file would refuse, except that it names nobody.
pub(crate) fn declaration_177_draft(company: &Company, d: &Declaration177) -> Result<String> {
    any_beneficiary(d)?;
    let year = d.year.to_string();
    let attributes = [
        ("xmlns", "mfp:anaf:dgti:d177:declaratie:v1".to_owned()),
        ("d_rec", "0".to_owned()),
        ("d_rec_notif", "0".to_owned()),
        ("an", year),
        ("luna", "12".to_owned()),
        ("dataInceput", format!("01.01.{}", d.year)),
        ("dataSfarsit", format!("31.12.{}", d.year)),
        ("totalPlata_A", "0".to_owned()),
        ("cif", company.tax_code.clone()),
        ("denC", cut(&company.name, 250)),
        ("sumaMax", whole(d.maximum)),
        ("sumaAnt", whole(d.request.previous)),
        ("sumaRest", whole(d.remaining)),
        ("adresaC", cut(&full_address(company), 500)),
    ];
    let mut xml = Writer::new();
    xml.open("D177", &attributes);
    for b in &d.request.beneficiaries {
        let account = romanian_iban(&b.iban).unwrap_or_else(|| b.iban.trim().to_owned());
        let mut fields = vec![
            ("acord", "1".to_owned()),
            ("tipB", b.kind.to_string()),
            ("cuiB", digits(&b.tax_code)),
            ("denB", cut(&b.name, 250)),
            ("ibanB", account),
            ("sumaB", whole(b.amount)),
        ];
        if !b.address.trim().is_empty() {
            fields.push(("adresaB", cut(&b.address, 500)));
        }
        if !b.contract.trim().is_empty() {
            fields.push(("contractB", cut(&b.contract, 500)));
        }
        xml.empty("beneficiar", &fields);
    }
    xml.close();
    Ok(xml.finish())
}

/// Key, section, label, guidance and source of each value of the page.
const YEAR_FIELDS: [(&str, &str, &str, &str, &str); 13] = [
    (
        "turnover",
        "700",
        "Cifra de afaceri pentru TVA a anului (lei)",
        "Se compară cu plafonul de scutire de 395 000 lei, cu plafonul de TVA la încasare și cu \
         echivalentul a 100 000 euro pentru perioada fiscală trimestrială.",
        "Baza jurnalului de vânzări, 1 ianuarie - 31 decembrie",
    ),
    (
        "out_payers_base",
        "392",
        "Livrări și prestări către persoane înregistrate în scopuri de TVA (lei)",
        "Partenerul cu cod fiscal cu prefix RO este considerat plătitor de TVA. Verificați codurile \
         din Clienți.",
        "Jurnalul de vânzări",
    ),
    (
        "out_payers_vat",
        "392",
        "TVA aferentă livrărilor către plătitori (lei)",
        "Numai pentru societățile înregistrate în scopuri de TVA (formularul 392A).",
        "Jurnalul de vânzări",
    ),
    (
        "out_others_base",
        "392",
        "Livrări și prestări către persoane neînregistrate în scopuri de TVA (lei)",
        "Include bonurile fiscale și persoanele fizice.",
        "Jurnalul de vânzări",
    ),
    (
        "out_others_vat",
        "392",
        "TVA aferentă livrărilor către neplătitori (lei)",
        "Numai pentru societățile înregistrate în scopuri de TVA (formularul 392A).",
        "Jurnalul de vânzări",
    ),
    (
        "in_payers_base",
        "392",
        "Achiziții de la persoane înregistrate în scopuri de TVA (lei)",
        "Numai pentru neplătitori (formularul 392B).",
        "Jurnalul de cumpărări",
    ),
    (
        "in_payers_vat",
        "392",
        "TVA aferentă achizițiilor de la plătitori (lei)",
        "TVA din facturile furnizorilor, chiar dacă nu o deduceți.",
        "Jurnalul de cumpărări",
    ),
    (
        "in_others_base",
        "392",
        "Achiziții de la persoane neînregistrate în scopuri de TVA (lei)",
        "Valoarea totală a documentelor.",
        "Jurnalul de cumpărări",
    ),
    (
        "union_goods",
        "700",
        "Achiziții intracomunitare de bunuri în an (da / nu)",
        "Cu o achiziție intracomunitară de bunuri, perioada fiscală rămâne luna (art. 322 (5)).",
        "Jurnalul de cumpărări, coloana achiziții intracomunitare",
    ),
    (
        "quarter_ceiling",
        "700",
        "Plafonul pentru perioada trimestrială, în lei (100 000 euro)",
        "La cursul BNR din 31 decembrie. Introduceți cursul în Cursuri valutare dacă lipsește.",
        "Cursuri valutare",
    ),
    (
        "period",
        "700",
        "Perioada fiscală TVA propusă pentru anul următor (lună / trimestru)",
        "Schimbarea se declară prin D700 până la 25 ianuarie (fostul formular 094, cuprins în D700 \
         din 2023).",
        "Cifra de afaceri și achizițiile intracomunitare",
    ),
    (
        "income",
        "700",
        "Veniturile anului pentru plafonul de microîntreprindere (lei)",
        "Peste echivalentul a 100 000 euro societatea trece la impozit pe profit (declarat prin \
         D700).",
        "Conturile de venituri",
    ),
    (
        "micro_ceiling",
        "700",
        "Plafonul de microîntreprindere în lei (100 000 euro)",
        "La cursul BNR de la închiderea anului.",
        "Cursuri valutare",
    ),
];
