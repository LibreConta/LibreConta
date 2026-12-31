//! Shareholders, the data of the beneficial owners and the distribution of dividends with
//! the tax withheld at source.

use chrono::{Datelike, Months, NaiveDate};
use rusqlite::{OptionalExtension, Row, Transaction, named_params, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::beneficial::FormData;
use crate::decimal::Percent;
use crate::ledger::{Actor, Ledger, NewEntry, insert_entry, log};
use crate::master::required;
use crate::money::Money;
use crate::{Error, Result};

const RATES: &str = include_str!("../data/dividend-tax.tsv");

/// Over this share a natural person is a beneficial owner, in hundredths of a percent.
const BENEFICIAL_SHARE: i64 = 2_500;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shareholder {
    pub id: i64,
    /// The next free one when empty.
    pub code: String,
    pub name: String,
    pub first_name: String,
    pub legal_person: bool,
    /// CNP of a natural person, tax code of a company.
    pub tax_code: String,
    /// The legal representative.
    pub administrator: bool,
    pub share: Percent,
    pub shares: u32,
    /// `457.<code>` when empty.
    pub dividend_account: Option<Symbol>,
    pub id_series: String,
    pub id_issuer: String,
    pub id_date: Option<NaiveDate>,
    pub county: String,
    pub city: String,
    pub sector: String,
    pub street: String,
    pub street_number: String,
    pub block: String,
    pub staircase: String,
    pub floor: String,
    pub apartment: String,
    pub postal_code: String,
    pub country: String,
    pub citizenship: String,
    pub phone: String,
    pub email: String,
    pub iban: String,
    pub notes: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewDividend {
    /// The number of the decision of the general meeting.
    pub number: String,
    pub date: NaiveDate,
    /// The year whose profit is distributed.
    pub year: i32,
    /// The gross total, split by the shares.
    pub total: Money,
    /// Legal persons that are exempt under art. 43 alin. (4) of the Tax Code.
    #[serde(default)]
    pub exempt: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DividendLine {
    pub shareholder: i64,
    pub name: String,
    pub gross: Money,
    pub rate: Percent,
    pub tax: Money,
    pub net: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct Dividend {
    pub id: i64,
    pub number: String,
    pub date: NaiveDate,
    pub year: i32,
    pub lines: Vec<DividendLine>,
    /// The tax is due by the 25th of the month after the payment, and at the latest here.
    pub tax_deadline: NaiveDate,
}

/// The rate of dividend tax for a distribution decided on `date`.
pub fn dividend_rate(date: NaiveDate) -> Result<Percent> {
    RATES
        .lines()
        .filter(|l| !l.starts_with('#'))
        .rev()
        .find_map(|l| {
            let mut fields = l.split('\t');
            let since: NaiveDate = fields.next()?.parse().ok()?;
            let rate: i64 = fields.next()?.parse().ok()?;
            (since <= date).then_some(Percent::from_units(rate))
        })
        .ok_or_else(|| {
            Error::Rule(format!(
                "Programul nu are cota impozitului pe dividende pentru {}",
                date.format("%d.%m.%Y")
            ))
        })
}

impl Shareholder {
    /// Whether the shareholder lives, or has its seat, in another country.
    pub(crate) fn abroad(&self) -> bool {
        let country = self.country.trim().to_lowercase();
        !(country.is_empty() || country == "ro" || country.starts_with("rom"))
    }

    /// What the form asks for before it saves, as the reference program does: a natural person who lives in
    /// Romania has a CNP. Shareholders that are taken over keep what they have.
    pub fn check_typed(&self) -> Result<()> {
        let country = self.country.trim();
        if self.legal_person || !(country.is_empty() || country.eq_ignore_ascii_case("RO")) {
            return Ok(());
        }
        let cnp = self.tax_code.trim();
        if cnp.len() != 13 || !crate::company::has_valid_control_digit(cnp) {
            return Err(Error::Invalid(
                "CNP-ul lipsește sau nu este corect".to_owned(),
            ));
        }
        Ok(())
    }
}

impl Ledger {
    pub fn shareholders(&self) -> Result<Vec<Shareholder>> {
        let mut statement = self
            .conn
            .prepare("SELECT * FROM shareholder ORDER BY code")?;
        let rows = statement.query_map([], shareholder_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Law 129/2019 art. 4 (2) a) pct. 1: the natural persons with more than 25%, and those
    /// marked because they control the company in another way.
    pub fn beneficial_owners(&self) -> Result<Vec<Shareholder>> {
        let marked = self.stored::<FormData>("beneficial.")?.others;
        let marked: Vec<&str> = marked.split_whitespace().collect();
        let over = self.owners_by_share()?;
        let mut owners = self.shareholders()?;
        owners.retain(|s| {
            let marked = marked.contains(&s.id.to_string().as_str());
            !s.legal_person && (marked || over.iter().any(|o| o.id == s.id))
        });
        Ok(owners)
    }

    /// The natural persons with more than 25% of the capital.
    pub(crate) fn owners_by_share(&self) -> Result<Vec<Shareholder>> {
        let mut owners = self.shareholders()?;
        // The number of shares, when all have it, says what a rounded percent does not.
        let all: u64 = owners.iter().map(|s| u64::from(s.shares)).sum();
        let counted = owners.iter().all(|s| s.shares > 0);
        owners.retain(|s| {
            let over = if counted {
                u64::from(s.shares) * 4 > all
            } else {
                s.share.units() > BENEFICIAL_SHARE
            };
            !s.legal_person && over
        });
        Ok(owners)
    }

    /// Those that the declaration names: without an owner, all the administrators (pct. 2).
    /// The second value says that it is so.
    pub fn declared_owners(&self) -> Result<(Vec<Shareholder>, bool)> {
        let owners = self.beneficial_owners()?;
        if !owners.is_empty() {
            return Ok((owners, false));
        }
        let mut leaders = self.shareholders()?;
        leaders.retain(|s| s.administrator && !s.legal_person);
        Ok((leaders, true))
    }

    pub fn save_shareholder(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        data: &Shareholder,
    ) -> Result<Shareholder> {
        let name = required(&data.name, "Nume")?;
        let share = data.share.units();
        if !(0..=10_000).contains(&share) {
            return Err(Error::OutOfRange("Dețineri"));
        }
        let tax_code = data.tax_code.trim().to_uppercase();
        let country = match data.country.trim() {
            "" => "RO".to_owned(),
            code => code.to_uppercase(),
        };
        if !tax_code.is_empty()
            && country == "RO"
            && !crate::company::has_valid_control_digit(&tax_code)
        {
            actor.confirm(format!(
                "Cifra de control a codului {tax_code} nu este corectă. Continuați?"
            ))?;
        }
        let existing = self.shareholders()?;
        let others: i64 = existing
            .iter()
            .filter(|s| Some(s.id) != id)
            .map(|s| s.share.units())
            .sum();
        if others + share > 10_000 {
            return Err(Error::Rule(
                "Deținerile asociaților trec de 100%".to_owned(),
            ));
        }
        let old = id
            .map(|id| {
                existing
                    .iter()
                    .find(|s| s.id == id)
                    .ok_or(Error::UnknownRecord("Asociatul"))
            })
            .transpose()?;
        let code = match old {
            Some(old) => old.code.clone(),
            None => match data.code.trim() {
                "" => {
                    let last = existing
                        .iter()
                        .filter_map(|s| s.code.parse::<u32>().ok())
                        .max()
                        .unwrap_or(0);
                    format!("{:04}", last + 1)
                }
                code if code.len() <= 18 && code.bytes().all(|b| b.is_ascii_alphanumeric()) => {
                    code.to_owned()
                }
                code => return Err(Error::InvalidCode(code.to_owned())),
            },
        };
        let account = match (&data.dividend_account, old) {
            (Some(account), _) => account.clone(),
            (None, Some(old)) => old
                .dividend_account
                .clone()
                .ok_or(Error::MissingField("Cont dividende"))?,
            (None, None) => format!("457.{code}").parse()?,
        };
        if !account.belongs_to("457") {
            return Err(Error::WrongAnalytic(account.to_string(), "457"));
        }
        let tx = self.write()?;
        let full_name = format!("{name} {}", data.first_name.trim());
        self.ensure_account(&tx, actor, &account, full_name.trim())?;
        let sql = if id.is_some() {
            "UPDATE shareholder SET code = :code, name = :name, first_name = :first_name,
                legal_person = :legal_person, tax_code = :tax_code,
                administrator = :administrator, share = :share, shares = :shares,
                dividend_account = :account, id_series = :id_series, id_issuer = :id_issuer,
                id_date = :id_date, county = :county, city = :city, sector = :sector,
                street = :street, street_number = :street_number, block = :block,
                staircase = :staircase, floor = :floor, apartment = :apartment,
                postal_code = :postal_code, country = :country, citizenship = :citizenship,
                phone = :phone, email = :email, iban = :iban, notes = :notes WHERE id = :id"
        } else {
            "INSERT INTO shareholder VALUES (:id, :code, :name, :first_name, :legal_person,
                :tax_code, :administrator, :share, :shares, :account, :id_series, :id_issuer,
                :id_date, :county, :city, :sector, :street, :street_number, :block, :staircase,
                :floor, :apartment, :postal_code, :country, :citizenship, :phone, :email, :iban,
                :notes)"
        };
        tx.execute(
            sql,
            named_params! {
                ":id": id, ":code": code, ":name": name, ":first_name": data.first_name.trim(),
                ":legal_person": data.legal_person, ":tax_code": tax_code,
                ":administrator": data.administrator, ":share": share, ":shares": data.shares,
                ":account": account, ":id_series": data.id_series, ":id_issuer": data.id_issuer,
                ":id_date": data.id_date, ":county": data.county, ":city": data.city,
                ":sector": data.sector, ":street": data.street,
                ":street_number": data.street_number, ":block": data.block,
                ":staircase": data.staircase, ":floor": data.floor,
                ":apartment": data.apartment, ":postal_code": data.postal_code,
                ":country": country, ":citizenship": data.citizenship, ":phone": data.phone,
                ":email": data.email, ":iban": data.iban, ":notes": data.notes,
            },
        )
        .map_err(crate::master::taken(&code))?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        log(&tx, actor, "salvare asociat", &format!("{code} {name}"))?;
        tx.commit()?;
        self.shareholders()?
            .into_iter()
            .find(|s| s.id == id)
            .ok_or(Error::UnknownRecord("Asociatul"))
    }

    pub fn delete_shareholder(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        crate::master::delete_record(
            &tx,
            actor,
            "DELETE FROM shareholder WHERE id = ?1",
            id,
            "ștergere asociat",
            format!("asociatul {id}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The split of a distribution, before it is booked.
    pub fn split_dividend(&self, new: &NewDividend) -> Result<Vec<DividendLine>> {
        if new.total <= Money::ZERO {
            return Err(Error::OutOfRange("Dividende brute"));
        }
        let mut owners = self.shareholders()?;
        owners.retain(|s| s.share.units() > 0);
        if owners.iter().map(|s| s.share.units()).sum::<i64>() != 10_000 {
            return Err(Error::Rule(
                "Deținerile asociaților trebuie să însumeze 100%".to_owned(),
            ));
        }
        let rate = dividend_rate(new.date)?;
        let mut left = new.total;
        let mut rest = 10_000;
        let mut lines = Vec::with_capacity(owners.len());
        for owner in owners {
            // Each takes its share of what is left, so the last one takes the remainder.
            let gross = left.scaled(owner.share.units(), rest)?;
            left -= gross;
            rest -= owner.share.units();
            let rate = if owner.legal_person && new.exempt.contains(&owner.id) {
                Percent::ZERO
            } else {
                rate
            };
            // The tax is paid in whole lei.
            let tax = Money::from_bani(gross.scaled(rate.units(), 1_000_000)?.bani() * 100);
            lines.push(DividendLine {
                shareholder: owner.id,
                name: format!("{} {}", owner.name, owner.first_name)
                    .trim()
                    .to_owned(),
                gross,
                rate,
                tax,
                net: gross - tax,
            });
        }
        Ok(lines)
    }

    /// Books the decision: `117 = 457` with the gross amount and `457 = 446` with the tax.
    pub fn distribute_dividend(&mut self, actor: &Actor, new: &NewDividend) -> Result<i64> {
        let tx = self.write()?;
        let number = required(&new.number, "Nr. hotărârii")?;
        self.check_date(actor, new.date)?;
        if new.year >= new.date.year() {
            return Err(Error::Rule(
                "Dividendele interimare (din profitul anului în curs) nu sunt contabilizate de \
                 program. Înregistrați-le din Articole contabile."
                    .to_owned(),
            ));
        }
        let lines = self.split_dividend(new)?;
        let owners = self.shareholders()?;
        let result: Symbol = "117".parse()?;
        // Once 446 has the analytics of the suppliers, this tax goes on that of dividends.
        let split = self
            .conn
            .prepare("SELECT 1 FROM account WHERE symbol LIKE '446.%'")?
            .exists([])?;
        let withheld: Symbol = if split { "446.DIV" } else { "446" }.parse()?;
        self.ensure_account(
            &tx,
            actor,
            &withheld,
            "Impozit reținut, venituri din dividende",
        )?;
        let available = -self
            .leaf_balances(new.date, |s| s.synthetic() == "117")?
            .into_iter()
            .map(|(_, net)| net)
            .sum::<Money>();
        if available < new.total {
            actor.confirm(format!(
                "Soldul creditor al contului 117 este {available}, mai mic decât dividendele de \
                 {}. Profitul anului precedent se mută din 121 în 117 înainte de repartizare. \
                 Continuați?",
                new.total
            ))?;
        }
        if owners
            .iter()
            .any(|o| o.legal_person && !new.exempt.contains(&o.id))
        {
            actor.confirm(
                "Există asociați persoane juridice. Dacă dețin cel puțin 10% de un an, \
                 dividendul lor este scutit (art. 43 alin. (4) Cod fiscal). Rețineți impozit?"
                    .to_owned(),
            )?;
        }
        if owners.iter().any(|o| o.country != "RO") {
            actor.confirm(
                "Există asociați nerezidenți. Convenția de evitare a dublei impuneri poate da altă \
                 cotă. Programul reține cota din Codul fiscal. Continuați?"
                    .to_owned(),
            )?;
        }
        tx.execute(
            "INSERT INTO dividend (number, date, year) VALUES (?1, ?2, ?3)",
            params![number, new.date, new.year],
        )?;
        let id = tx.last_insert_rowid();
        for line in &lines {
            tx.execute(
                "INSERT INTO dividend_line VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    id,
                    line.shareholder,
                    line.gross,
                    line.rate.units(),
                    line.tax
                ],
            )?;
            let account = owners
                .iter()
                .find(|o| o.id == line.shareholder)
                .and_then(|o| o.dividend_account.clone())
                .ok_or(Error::MissingField("Cont dividende"))?;
            let gross = (result.clone(), account.clone(), line.gross, "Dividende");
            let tax = (account, withheld.clone(), line.tax, "Impozit dividende");
            for (debit, credit, amount, what) in [gross, tax] {
                if !amount.is_zero() {
                    book(
                        &tx,
                        id,
                        &number,
                        new.date,
                        (debit, credit, amount),
                        what,
                        &line.name,
                    )?;
                }
            }
        }
        log(
            &tx,
            actor,
            "repartizare dividende",
            &format!("{number} {}", new.total),
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub fn dividends(&self) -> Result<Vec<Dividend>> {
        let mut heads = self
            .conn
            .prepare("SELECT id, number, date, year FROM dividend ORDER BY date DESC, id DESC")?;
        let mut lines = self.conn.prepare(
            "SELECT l.shareholder, trim(s.name || ' ' || s.first_name), l.gross, l.rate, l.tax
             FROM dividend_line l JOIN shareholder s ON s.id = l.shareholder
             WHERE l.dividend = ?1 ORDER BY s.code",
        )?;
        let rows = heads.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get(1)?,
                r.get::<_, NaiveDate>(2)?,
                r.get(3)?,
            ))
        })?;
        let mut dividends = Vec::new();
        for row in rows {
            let (id, number, date, year) = row?;
            let lines = lines
                .query_map([id], |r| {
                    let (gross, tax): (Money, Money) = (r.get(2)?, r.get(4)?);
                    Ok(DividendLine {
                        shareholder: r.get(0)?,
                        name: r.get(1)?,
                        gross,
                        rate: Percent::from_units(r.get(3)?),
                        tax,
                        net: gross - tax,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let tax_deadline = NaiveDate::from_ymd_opt(date.year(), 1, 25)
                .and_then(|d| d.checked_add_months(Months::new(12)))
                .ok_or(Error::InvalidPeriod)?;
            dividends.push(Dividend {
                id,
                number,
                date,
                year,
                lines,
                tax_deadline,
            });
        }
        Ok(dividends)
    }

    pub fn delete_dividend(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let date: NaiveDate = self
            .conn
            .query_row("SELECT date FROM dividend WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()?
            .ok_or(Error::UnknownRecord("Repartizarea"))?;
        self.check_date(actor, date)?;
        // What was paid out of the dividend account must go first.
        let paid: bool = self.conn.query_row(
            "SELECT EXISTS (
                 SELECT 1 FROM dividend_line l JOIN shareholder s ON s.id = l.shareholder
                 WHERE l.dividend = ?1 AND l.gross - l.tax >
                     (SELECT coalesce(sum(CASE WHEN credit = s.dividend_account
                                               THEN amount ELSE -amount END), 0)
                      FROM entry WHERE s.dividend_account IN (debit, credit)))",
            [id],
            |r| r.get(0),
        )?;
        if paid {
            return Err(Error::Rule(
                "Dividendele au fost plătite, total sau parțial. Ștergeți mai întâi plățile"
                    .to_owned(),
            ));
        }
        actor.confirm("Ștergeți repartizarea și notele ei contabile?".to_owned())?;
        tx.execute(
            "DELETE FROM entry WHERE id IN (SELECT entry FROM dividend_entry WHERE dividend = ?1)",
            [id],
        )?;
        tx.execute("DELETE FROM dividend WHERE id = ?1", [id])?;
        log(&tx, actor, "ștergere dividende", &format!("#{id}"))?;
        tx.commit()?;
        Ok(())
    }
}

fn book(
    tx: &Transaction<'_>,
    dividend: i64,
    number: &str,
    date: NaiveDate,
    (debit, credit, amount): (Symbol, Symbol, Money),
    what: &str,
    name: &str,
) -> Result<()> {
    let entry = NewEntry {
        date,
        document: number.to_owned(),
        debit,
        credit,
        amount,
        explanation: format!("{what} {name}"),
        kind: "Diverse".to_owned(),
    };
    let entry = insert_entry(tx, &entry, None)?;
    tx.execute(
        "INSERT INTO dividend_entry VALUES (?1, ?2)",
        [dividend, entry],
    )?;
    Ok(())
}

fn shareholder_from_row(row: &Row<'_>) -> rusqlite::Result<Shareholder> {
    Ok(Shareholder {
        id: row.get("id")?,
        code: row.get("code")?,
        name: row.get("name")?,
        first_name: row.get("first_name")?,
        legal_person: row.get("legal_person")?,
        tax_code: row.get("tax_code")?,
        administrator: row.get("administrator")?,
        share: Percent::from_units(row.get("share")?),
        shares: row.get("shares")?,
        dividend_account: Some(row.get("dividend_account")?),
        id_series: row.get("id_series")?,
        id_issuer: row.get("id_issuer")?,
        id_date: row.get("id_date")?,
        county: row.get("county")?,
        city: row.get("city")?,
        sector: row.get("sector")?,
        street: row.get("street")?,
        street_number: row.get("street_number")?,
        block: row.get("block")?,
        staircase: row.get("staircase")?,
        floor: row.get("floor")?,
        apartment: row.get("apartment")?,
        postal_code: row.get("postal_code")?,
        country: row.get("country")?,
        citizenship: row.get("citizenship")?,
        phone: row.get("phone")?,
        email: row.get("email")?,
        iban: row.get("iban")?,
        notes: row.get("notes")?,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_rate_follows_the_date_of_the_decision() {
        let rate = |d: &str| dividend_rate(d.parse().unwrap()).map(|r| r.units());
        assert_eq!(rate("2023-01-01").unwrap(), 800);
        assert_eq!(rate("2025-12-31").unwrap(), 1_000);
        assert_eq!(rate("2026-01-01").unwrap(), 1_600);
        assert!(rate("2022-12-31").is_err());
    }
}
