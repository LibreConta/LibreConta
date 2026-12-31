//! The income tax that a company withholds from a supplier who is a person: which income it is
//! (`Tip impozit` of the supplier), its base and rate on the day of the purchase, and what
//! declarations 100 and 205 take of it. Rates and articles are in `data/withheld-tax.tsv`.

use chrono::NaiveDate;
use rusqlite::{Transaction, params};

use crate::account::Symbol;
use crate::company::has_valid_control_digit;
use crate::document::Document;
use crate::employee::Contract;
use crate::ledger::{Actor, Ledger, NewEntry};
use crate::money::Money;
use crate::partner::{Partner, PartnerKind};
use crate::period::Month;
use crate::shareholder::{Shareholder, dividend_rate};
use crate::{Error, Result};

const RULES: &str = include_str!("../data/withheld-tax.tsv");
/// The contribution to the environment fund that is withheld with the price of waste.
const FUND: &str = "447.PF";
pub(crate) const DIVIDEND: &str = "dividend";
pub(crate) const LEASE: &str = "lease";

/// How one kind of income is taxed from a month on.
struct Rule {
    /// Percentages in hundredths. A dividend has its rate in a table of its own.
    rate: i64,
    expense: i64,
    /// What is not taxed of each payment.
    free: Money,
    account: &'static str,
    fund: i64,
    name: &'static str,
}

struct Tax {
    base: Money,
    tax: Money,
    fund: Money,
}

fn rows(kind: &str) -> impl Iterator<Item = Vec<&'static str>> + '_ {
    RULES
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .filter(move |f| f.len() == 10 && f[0] == kind)
}

fn rule(kind: &str, date: NaiveDate) -> Option<Rule> {
    let month = Month::of(date);
    let row = rows(kind)
        .take_while(|f| f[1].parse::<Month>().is_ok_and(|since| since <= month))
        .last()?;
    let percent = |text: &str| text.parse::<Money>().map(Money::bani);
    let rate = if kind == DIVIDEND {
        dividend_rate(date).ok()?.units()
    } else {
        percent(row[2]).ok()?
    };
    Some(Rule {
        rate,
        expense: percent(row[3]).ok()?,
        free: row[4].parse().ok()?,
        account: row[5],
        fund: percent(row[8]).ok()?,
        name: row[9],
    })
}

/// A percentage of an amount in whole lei, as the tax is paid.
fn whole_part(amount: Money, percent: i64) -> Result<Money> {
    Ok(Money::from_bani(
        amount.scaled(percent, 1_000_000)?.bani() * 100,
    ))
}

impl Rule {
    /// A storno takes back what its document had, so a negative amount mirrors a positive one.
    fn of(&self, gross: Money) -> Result<Tax> {
        let taxed = (gross.abs() - self.free).max(Money::ZERO);
        let base = taxed - taxed.scaled(self.expense, 10_000)?;
        let sign = |amount: Money| if gross.is_negative() { -amount } else { amount };
        Ok(Tax {
            base: if self.rate == 0 {
                Money::ZERO
            } else {
                sign(base)
            },
            tax: sign(whole_part(base, self.rate)?),
            fund: sign(whole_part(gross.abs(), self.fund)?),
        })
    }
}

/// The kind of income of declaration 205 for a tax type of a supplier: one of the list, or a
/// code of the declaration, as companies chose before the list. `None` for another text, an
/// empty code for what that declaration does not have.
pub(crate) fn income_of(tax_kind: &str) -> Option<&str> {
    match rows(tax_kind).next() {
        Some(row) => Some(row[6]),
        None => crate::d205::known(tax_kind).then_some(tax_kind),
    }
}

/// The obligation of declaration 100 for a tax type of the list.
pub(crate) fn obligation_of(tax_kind: &str) -> Option<u32> {
    rows(tax_kind).next()?[7].parse().ok()
}

fn percent_text(hundredths: i64) -> String {
    let text = Money::from_bani(hundredths).to_string();
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

impl Ledger {
    /// Withholds the tax of a purchase from a person: gives its entries and what the supplier
    /// is owed less, notes base and tax for the declarations and says it in a message.
    pub(crate) fn withhold(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        document: &Document,
        account: &Symbol,
        in_currency: bool,
        warnings: &mut Vec<String>,
    ) -> Result<(Vec<NewEntry>, Money)> {
        let nothing = (Vec::new(), Money::ZERO);
        let (header, gross) = (&document.header, document.value);
        let (tax_kind, cnp): (String, String) = self.conn.query_row(
            "SELECT tax_kind, tax_code FROM partner WHERE id = ?1",
            [header.partner],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let (number, person) = (&header.number, &document.partner_name);
        if tax_kind.is_empty() || gross.is_zero() {
            return Ok(nothing);
        }
        let Some(rule) = rule(&tax_kind, header.date) else {
            // A code of declaration 205 only names the income; its tax is booked by hand.
            if income_of(&tax_kind).is_none() {
                warnings.push(format!(
                    "{number}: alegeți din listă „Tip impozit” al furnizorului {person}. Nu s-a \
                     reținut impozit"
                ));
            }
            return Ok(nothing);
        };
        if in_currency {
            warnings.push(format!(
                "{number}: documentul este în valută. Impozitul pentru veniturile {} ale \
                 furnizorului {person} nu s-a reținut; înregistrați-l din Articole contabile",
                rule.name
            ));
            return Ok(nothing);
        }
        if tax_kind == LEASE
            && self
                .employees()?
                .iter()
                .any(|e| e.contract == Contract::Lease && e.cnp == cnp)
        {
            warnings.push(format!(
                "{number}: {person} are contract de arendă în Salariați, iar impozitul se reține \
                 din ecranul de arendă. Aici nu s-a înregistrat"
            ));
            return Ok(nothing);
        }
        if tax_kind == DIVIDEND
            && !gross.is_negative()
            && self.has_decided_dividend(&cnp, account, header.date)?
        {
            actor.confirm(format!(
                "Dividendele pentru {person} au fost repartizate și impozitate anul acesta din \
                 Acționari. Documentul {number} reține încă o dată impozit. Continuați?"
            ))?;
        }
        let Tax { base, tax, fund } = rule.of(gross)?;
        let entry = |credit: &str, amount: Money, what: String| -> Result<NewEntry> {
            let credit: Symbol = credit.parse()?;
            let named = if credit.synthetic() == "447" {
                "Fond pentru mediu reținut".to_owned()
            } else {
                format!("Impozit reținut, venituri {}", rule.name)
            };
            self.ensure_account(tx, actor, &credit, &named)?;
            Ok(NewEntry {
                date: header.date,
                document: number.clone(),
                debit: account.clone(),
                credit,
                amount,
                explanation: format!("{what} {person}"),
                kind: "Intrări".to_owned(),
            })
        };
        let mut entries = Vec::new();
        let mut said = Vec::new();
        if !fund.is_zero() {
            let percent = percent_text(rule.fund);
            entries.push(entry(FUND, fund, format!("Fond mediu {percent}%"))?);
            said.push(format!("fondul pentru mediu de {percent}%, {fund} lei"));
        }
        if !tax.is_zero() {
            let percent = percent_text(rule.rate);
            let what = if tax_kind == DIVIDEND {
                "Impozit dividende"
            } else {
                "Impozit"
            };
            entries.push(entry(rule.account, tax, format!("{what} {percent}%"))?);
            let from = if base == gross {
                String::new()
            } else {
                format!(" din {base} lei")
            };
            said.push(format!("impozitul de {percent}%{from}, {tax} lei"));
        }
        tx.execute(
            "INSERT INTO withheld_tax VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![document.id, tax_kind, gross, base, tax, fund],
        )?;
        let income = format!("{number}: {person} obține venituri {}", rule.name);
        let mut message = if said.is_empty() {
            format!("{income}. Nu se datorează impozit pentru această sumă")
        } else {
            let left = document.total - tax - fund;
            let verb = if said.len() > 1 {
                "S-au reținut"
            } else {
                "S-a reținut"
            };
            format!(
                "{income}. {verb} {}. Rest de plată: {left} lei",
                said.join(" și ")
            )
        };
        if tax_kind == LEASE {
            message.push_str(
                ". Impozitul pe arendă se declară în D112, care ia numai contractele de arendă \
                 din Salariați",
            );
        }
        warnings.push(message);
        Ok((entries, tax + fund))
    }

    /// Whether `Acționari` has a dividend of that year for the person of a supplier.
    fn has_decided_dividend(&self, cnp: &str, account: &Symbol, date: NaiveDate) -> Result<bool> {
        Ok(self
            .conn
            .prepare(
                "SELECT 1 FROM dividend d JOIN dividend_line l ON l.dividend = d.id
                 JOIN shareholder s ON s.id = l.shareholder
                 WHERE (s.tax_code = ?1 OR s.dividend_account = ?2)
                     AND substr(d.date, 1, 4) = ?3",
            )?
            .exists(params![cnp, account, date.format("%Y").to_string()])?)
    }

    /// The tax of lease that purchases of a month withheld. It belongs to declaration 112.
    pub(crate) fn lease_withheld(&self, month: Month) -> Result<Money> {
        Ok(self.conn.query_row(
            "SELECT coalesce(sum(w.tax), 0) FROM withheld_tax w JOIN document d ON d.id = w.document
             WHERE w.kind = ?1 AND d.date BETWEEN ?2 AND ?3",
            params![LEASE, month.first_day(), month.last_day()],
            |r| r.get(0),
        )?)
    }

    fn missing_supplier(&self, id: i64) -> Result<Option<Shareholder>> {
        let owner = self
            .shareholders()?
            .into_iter()
            .find(|s| s.id == id)
            .ok_or(Error::UnknownRecord("Asociatul"))?;
        let person = !owner.legal_person
            // The dividends of non-residents go on declaration 207, not with those of suppliers.
            && !owner.abroad()
            && owner.tax_code.len() == 13
            && has_valid_control_digit(&owner.tax_code);
        let known = self
            .conn
            .prepare("SELECT 1 FROM partner WHERE kind = 'S' AND tax_code = ?1")?
            .exists([&owner.tax_code])?;
        Ok((person && !known).then_some(owner))
    }

    /// Whether a shareholder is a person whom the list of suppliers does not have yet.
    pub fn lacks_supplier(&self, id: i64) -> Result<bool> {
        Ok(self.missing_supplier(id)?.is_some())
    }

    /// Adds a shareholder who is a person to the suppliers, with the account of its dividends.
    pub fn add_shareholder_supplier(&mut self, actor: &Actor, id: i64) -> Result<Partner> {
        let owner = self.missing_supplier(id)?.ok_or(Error::Refused(
            "Asociatul este deja furnizor sau nu este o persoană cu CNP",
        ))?;
        let supplier = Partner {
            name: format!("{} {}", owner.name, owner.first_name)
                .trim()
                .to_owned(),
            tax_code: owner.tax_code,
            account: owner.dividend_account,
            country: owner.country,
            county: owner.county,
            city: owner.city,
            address: format!("{} {}", owner.street, owner.street_number)
                .trim()
                .to_owned(),
            iban: owner.iban,
            phone: owner.phone,
            email: owner.email,
            tax_kind: DIVIDEND.to_owned(),
            ..Partner::default()
        };
        self.save_partner(actor, PartnerKind::Supplier, None, &supplier)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// 1 000 lei of each kind on 15.01.2027, as the reference program books them, then an amount
    /// with bani, a prize under the limit and a storno.
    #[test]
    fn each_kind_of_income_has_the_tax_of_the_reference() {
        for (kind, gross, base, tax, fund) in [
            ("waste_metal", "1000", "1000", "100", "20"),
            ("waste", "1000", "0", "0", "20"),
            ("lease", "1000", "800", "80", "0"),
            ("prize", "1000", "400", "40", "0"),
            ("dividend", "1000", "1000", "160", "0"),
            ("tips", "1000", "1000", "100", "0"),
            ("rent", "1000", "800", "80", "0"),
            ("other10", "1000", "1000", "100", "0"),
            ("other16", "1000", "1000", "160", "0"),
            ("other10", "1005.55", "1005.55", "101", "0"),
            ("waste_metal", "1027.55", "1027.55", "103", "21"),
            ("prize", "500", "0", "0", "0"),
            ("prize", "-1000", "-400", "-40", "0"),
            ("rent", "-1000", "-800", "-80", "0"),
        ] {
            let date = "2027-01-15".parse().unwrap();
            let got = rule(kind, date)
                .unwrap()
                .of(gross.parse().unwrap())
                .unwrap();
            let expected = [base, tax, fund].map(|m| m.parse::<Money>().unwrap());
            assert_eq!([got.base, got.tax, got.fund], expected, "{kind} {gross}");
        }
        // Dividends decided in 2025 bear 10% (Legea 141/2025 art. VII).
        let old = rule("dividend", "2025-12-31".parse().unwrap()).unwrap();
        assert_eq!(old.rate, 1_000);
        assert!(rule("rent", "2024-12-31".parse().unwrap()).is_none());
        assert_eq!(income_of("rent"), Some("29"));
        assert_eq!(income_of("29"), Some("29"));
        assert_eq!(income_of("altceva"), None);
    }
}
