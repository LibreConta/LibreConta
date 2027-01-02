//! Declarația 205: the tax withheld at source for each person of a year, from the
//! purchases of persons with a tax type and from rows typed by hand. The schema is
//! `mfp:anaf:dgti:d205:declaratie:v3` (structure of 12.02.2026). Salaries, copyright,
//! sports and lease income go on declaration 112 instead (Cod fiscal art. 132 (2)).

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate};
use rusqlite::{Row, params};
use serde::{Deserialize, Serialize};

use crate::company::{Company, has_valid_control_digit};
use crate::declaration::full_address;
use crate::employee::whole_lei;
use crate::ledger::{Actor, Ledger, VatMode, log};
use crate::money::Money;
use crate::payroll_setup::Representative;
use crate::salary::share;
use crate::withheld::{DIVIDEND, income_of};
use crate::xml::Writer;
use crate::{Error, Result};

/// The kinds of income of the schema that a payer can still report. Kind 22, which the reference program
/// lists, is among the abolished kinds of the D205 structure of 15.01.2026 (gains from
/// securities, now kinds 26 and 27).
pub const D205_KINDS: [(&str, &str); 13] = [
    (
        "04",
        "Venituri din activități independente și din alte surse (art. 114 (2) k^1))",
    ),
    ("08", "Venituri din dividende"),
    ("09", "Venituri din dobânzi"),
    ("11", "Venituri din lichidarea unei persoane juridice"),
    ("12", "Venituri din premii"),
    ("16", "Venituri din alte surse"),
    ("18", "Venituri din jocuri de noroc"),
    ("25", "Venituri din transferul aurului de investiții"),
    (
        "26",
        "Venituri din titluri de valoare deținute cel puțin 365 de zile",
    ),
    (
        "27",
        "Venituri din titluri de valoare deținute sub 365 de zile",
    ),
    ("28", "Venituri din bacșiș"),
    (
        "29",
        "Venituri din cedarea folosinței bunurilor, fără arendă",
    ),
    (
        "30",
        "Venituri din transferul dezmembrămintelor dreptului de proprietate",
    ),
];
const DIVIDENDS: &str = "08";
const GOLD: &str = "25";
const RENT: &str = "29";
/// Art. 84^1 (3): the flat expenses of rent.
const RENT_EXPENSE_PERCENT: i64 = 20;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct D205Row {
    pub id: i64,
    pub year: i32,
    /// Taken from the purchases.
    pub auto: bool,
    pub kind: String,
    pub name: String,
    pub cnp: String,
    pub nonresident: bool,
    /// The tax code abroad, of a non-resident.
    pub foreign_code: String,
    /// The country of residence of a non-resident, two letters.
    pub state: String,
    /// 0 none, 2 final tax, 3 exempt under a treaty.
    pub regime: u32,
    pub base: Money,
    pub tax: Money,
    pub gain: Money,
    pub loss: Money,
    /// Dividends distributed and paid.
    pub distributed: Money,
    pub paid: Money,
    /// Rent paid only in kind, and the guarantee used as rent.
    pub in_kind: Money,
    pub guarantee: Money,
}

/// What a person had in the year of one kind of income, by one source of the books.
struct Withheld {
    kind: String,
    name: String,
    cnp: String,
    account: Option<String>,
    gross: Money,
    base: Money,
    tax: Money,
    /// A dividend whose payments are looked up. The others count as paid.
    by_payment: bool,
}

fn row(r: &Row<'_>) -> rusqlite::Result<D205Row> {
    Ok(D205Row {
        id: r.get("id")?,
        year: r.get("year")?,
        auto: r.get("auto")?,
        kind: r.get("kind")?,
        name: r.get("name")?,
        cnp: r.get("cnp")?,
        nonresident: r.get("nonresident")?,
        foreign_code: r.get("foreign_code")?,
        state: r.get("state")?,
        regime: r.get("regime")?,
        base: r.get("base")?,
        tax: r.get("tax")?,
        gain: r.get("gain")?,
        loss: r.get("loss")?,
        distributed: r.get("distributed")?,
        paid: r.get("paid")?,
        in_kind: r.get("in_kind")?,
        guarantee: r.get("guarantee")?,
    })
}

pub(crate) fn known(kind: &str) -> bool {
    D205_KINDS.iter().any(|k| k.0 == kind)
}

fn regime_of(kind: &str) -> u32 {
    if kind == GOLD { 0 } else { 2 }
}

/// Whole lei, rounded half up.
fn lei(amount: Money) -> Result<Money> {
    share(amount, 1, 1)
}

fn check(r: &D205Row) -> Result<()> {
    if !known(&r.kind) {
        return Err(Error::OutOfRange("Tip de venit"));
    }
    if r.name.trim().is_empty() {
        return Err(Error::MissingField("Nume și prenume"));
    }
    if r.cnp.len() != 13 || !has_valid_control_digit(&r.cnp) {
        // The code is personal data, so the message does not repeat it.
        return Err(Error::Report(vec![format!(
            "CNP sau NIF invalid pentru {}",
            r.name.trim()
        )]));
    }
    let resident_only = matches!(r.kind.as_str(), "08" | "09" | "11" | "12");
    if r.nonresident && resident_only {
        return Err(Error::Refused(
            "Dividendele, dobânzile, lichidările și premiile nerezidenților se declară în D207",
        ));
    }
    if r.nonresident && r.state.len() != 2 {
        return Err(Error::MissingField("Statul de rezidență"));
    }
    let regimes: &[u32] = match r.kind.as_str() {
        GOLD => &[0],
        "26" | "27" => &[2, 3],
        _ => &[2],
    };
    if !regimes.contains(&r.regime) {
        return Err(Error::OutOfRange("Regim fiscal"));
    }
    let amounts = [
        r.base,
        r.tax,
        r.gain,
        r.loss,
        r.distributed,
        r.paid,
        r.in_kind,
        r.guarantee,
    ];
    for amount in amounts {
        whole_lei(amount, "Sume în lei întregi")?;
    }
    let gold = r.kind == GOLD;
    let unused = (gold && !(r.base.is_zero() && r.tax.is_zero()))
        || (!gold && !(r.gain.is_zero() && r.loss.is_zero()))
        || (r.kind != DIVIDENDS && !(r.distributed.is_zero() && r.paid.is_zero()))
        || (r.kind != RENT && !(r.in_kind.is_zero() && r.guarantee.is_zero()));
    if unused {
        return Err(Error::Refused(
            "Sunt completate coloane care nu se folosesc la acest tip de venit",
        ));
    }
    Ok(())
}

impl Ledger {
    pub fn d205_rows(&self, year: i32) -> Result<Vec<D205Row>> {
        let mut statement = self
            .conn
            .prepare("SELECT * FROM d205_row WHERE year = ?1 ORDER BY kind, name, id")?;
        let rows = statement.query_map([year], row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn insert_d205(&self, id: Option<i64>, r: &D205Row) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO d205_row VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10,
                 ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
            params![
                id,
                r.year,
                r.auto,
                r.kind,
                r.name,
                r.cnp,
                r.nonresident,
                r.foreign_code,
                r.state,
                r.regime,
                r.base,
                r.tax,
                r.gain,
                r.loss,
                r.distributed,
                r.paid,
                r.in_kind,
                r.guarantee
            ],
        )?;
        Ok(())
    }

    pub fn save_d205_row(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        new: &D205Row,
    ) -> Result<D205Row> {
        let tx = self.write()?;
        if !(2025..=2100).contains(&new.year) {
            return Err(Error::Refused(
                "Declarația 205 se completează de la anul 2025",
            ));
        }
        let saved = D205Row {
            auto: false,
            name: new.name.trim().to_owned(),
            cnp: new.cnp.trim().to_owned(),
            state: new.state.trim().to_uppercase(),
            foreign_code: new.foreign_code.trim().to_owned(),
            ..new.clone()
        };
        check(&saved)?;
        if let Some(id) = id {
            self.find(
                "SELECT kind, name FROM d205_row WHERE id = ?1",
                [id],
                "Poziția",
            )?;
        }
        self.insert_d205(id, &saved)?;
        let id = id.unwrap_or_else(|| tx.last_insert_rowid());
        log(&tx, actor, "poziție D205", &saved.year.to_string())?;
        tx.commit()?;
        Ok(D205Row { id, ..saved })
    }

    pub fn delete_d205_row(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        if tx.execute("DELETE FROM d205_row WHERE id = ?1", [id])? == 0 {
            return Err(Error::UnknownRecord("Poziția"));
        }
        log(&tx, actor, "ștergere poziție D205", &id.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// The rows that the books give: what the validated purchases withheld, by the tax type of
    /// their day, then the purchases without it and the tax booked by hand, by the tax type
    /// that the supplier has now, and the dividends of `Acționari`. One row for each person
    /// and kind of income.
    fn d205_from_books(&self, year: i32) -> Result<Vec<D205Row>> {
        let day = |m, d| NaiveDate::from_ymd_opt(year, m, d).ok_or(Error::InvalidPeriod);
        let (first, last) = (day(1, 1)?, day(12, 31)?);
        let mut people = Vec::new();
        let mut problems = BTreeSet::new();
        let mut statement = self.conn.prepare(
            "SELECT p.name, p.tax_code, w.kind, p.account, sum(w.gross), sum(w.base), sum(w.tax)
             FROM withheld_tax w JOIN document d ON d.id = w.document
             JOIN partner p ON p.id = d.partner
             WHERE d.date BETWEEN ?1 AND ?2 GROUP BY p.id, w.kind ORDER BY p.name",
        )?;
        let mut rows = statement.query(params![first, last])?;
        while let Some(r) = rows.next()? {
            let kind: String = r.get(2)?;
            let Some(income) = income_of(&kind).filter(|i| !i.is_empty()) else {
                continue;
            };
            people.push(Withheld {
                by_payment: kind == DIVIDEND,
                kind: income.to_owned(),
                name: r.get(0)?,
                cnp: r.get(1)?,
                account: r.get(3)?,
                gross: r.get(4)?,
                base: r.get(5)?,
                tax: r.get(6)?,
            });
        }
        // `Acționari` declares the dividends it booked, except for a supplier with the code 08,
        // who stands for them. The dividends that are not in the profit of `Acționari`, like
        // the interim ones, are written by hand on the account of the supplier.
        let mut statement = self.conn.prepare(
            "SELECT p.name, p.tax_code, p.tax_kind, p.account,
                 (SELECT coalesce(sum(d.owed + (SELECT coalesce(sum(e.amount), 0)
                      FROM document_entry de JOIN entry e ON e.id = de.entry
                      WHERE de.document = d.id AND e.debit = d.account
                          AND substr(e.credit, 1, 3) IN ('444', '446', '447'))), 0)
                  FROM document d
                  WHERE d.partner = p.id AND d.direction = 'in' AND d.date BETWEEN ?1 AND ?2
                      AND d.id NOT IN (SELECT document FROM withheld_tax)),
                 (SELECT coalesce(sum(e.amount), 0) FROM entry e
                  WHERE e.credit = p.account AND p.tax_kind = 'dividend'
                      AND e.date BETWEEN ?1 AND ?2
                      AND substr(e.debit, 1, 3) IN ('117', '129', '463')
                      AND e.id NOT IN (SELECT entry FROM document_entry
                                       UNION ALL SELECT entry FROM dividend_entry)),
                 (SELECT coalesce(sum(e.amount), 0) FROM entry e
                  WHERE e.debit = p.account AND e.date BETWEEN ?1 AND ?2
                      AND (e.credit LIKE '444%' OR e.credit LIKE '446%')
                      AND e.id NOT IN (SELECT de.entry FROM document_entry de
                                       JOIN withheld_tax w ON w.document = de.document)
                      AND (p.tax_kind <> 'dividend'
                           OR e.id NOT IN (SELECT entry FROM dividend_entry)))
             FROM partner p WHERE p.kind = 'S' AND p.tax_kind <> '' ORDER BY p.name",
        )?;
        let mut rows = statement.query(params![first, last])?;
        while let Some(r) = rows.next()? {
            let name: String = r.get(0)?;
            let kind: String = r.get(2)?;
            let gross = r.get::<_, Money>(4)? + r.get::<_, Money>(5)?;
            let tax: Money = r.get(6)?;
            if gross.is_zero() && tax.is_zero() {
                continue;
            }
            match income_of(&kind) {
                Some("") => {}
                None | Some(GOLD) => {
                    problems.insert(name);
                }
                Some(income) => people.push(Withheld {
                    by_payment: kind == DIVIDEND,
                    kind: income.to_owned(),
                    name,
                    cnp: r.get(1)?,
                    account: r.get(3)?,
                    gross,
                    base: if income == RENT {
                        gross - share(gross, RENT_EXPENSE_PERCENT, 100)?
                    } else {
                        gross
                    },
                    tax,
                }),
            }
        }
        self.d205_dividends(year, &mut people, &mut problems)?;
        let mut merged: BTreeMap<(String, String), Withheld> = BTreeMap::new();
        for new in people {
            match merged.entry((new.kind.clone(), new.cnp.clone())) {
                Entry::Vacant(place) => {
                    place.insert(new);
                }
                Entry::Occupied(mut place) => {
                    let row = place.get_mut();
                    row.gross += new.gross;
                    row.base += new.base;
                    row.tax += new.tax;
                }
            }
        }
        let mut result = Vec::new();
        for (_, w) in merged {
            if w.base.is_negative() || w.tax.is_negative() {
                problems.insert(w.name);
                continue;
            }
            // Also a prize that is not taxed because it is small.
            if w.base.is_zero() && w.tax.is_zero() {
                continue;
            }
            let dividend = w.kind == DIVIDENDS;
            let paid = match &w.account {
                _ if !dividend => Money::ZERO,
                Some(account) if w.by_payment => self.paid_of(account, &w, first, last)?,
                _ => w.gross,
            };
            result.push(D205Row {
                year,
                auto: true,
                regime: regime_of(&w.kind),
                kind: w.kind,
                name: w.name,
                cnp: w.cnp,
                base: lei(w.base)?,
                tax: lei(w.tax)?,
                distributed: if dividend { lei(w.gross)? } else { Money::ZERO },
                paid: lei(paid)?,
                ..D205Row::default()
            });
        }
        if !problems.is_empty() {
            return Err(Error::Report(vec![format!(
                "Tip de impozit necunoscut sau sume negative la furnizorii: {}",
                problems.into_iter().collect::<Vec<_>>().join(", ")
            )]));
        }
        Ok(result)
    }

    /// The part of a dividend that was paid in the year, with the tax that goes with it.
    fn paid_of(
        &self,
        account: &str,
        dividend: &Withheld,
        first: NaiveDate,
        last: NaiveDate,
    ) -> Result<Money> {
        let paid: Money = self.conn.query_row(
            "SELECT coalesce(sum(amount), 0) FROM entry
             WHERE debit = ?1 AND credit NOT LIKE '446%' AND date BETWEEN ?2 AND ?3",
            params![account, first, last],
            |r| r.get(0),
        )?;
        let net = dividend.gross - dividend.tax;
        if net.is_zero() {
            return Ok(Money::ZERO);
        }
        let paid = paid.min(net).max(Money::ZERO);
        dividend.gross.scaled(paid.bani(), net.bani())
    }

    /// The dividends of `Acționari` decided in the year for natural persons, unless a
    /// supplier with the code 08 and the same CNP already stands for them. Without a CNP the
    /// person is named among the problems.
    fn d205_dividends(
        &self,
        year: i32,
        people: &mut Vec<Withheld>,
        problems: &mut BTreeSet<String>,
    ) -> Result<()> {
        let dividends = self.dividends()?;
        for owner in self.shareholders()? {
            if owner.legal_person {
                continue;
            }
            let lines: Vec<_> = dividends
                .iter()
                .filter(|d| d.date.year() == year)
                .flat_map(|d| &d.lines)
                .filter(|l| l.shareholder == owner.id)
                .collect();
            let gross: Money = lines.iter().map(|l| l.gross).sum();
            if gross.is_zero() {
                continue;
            }
            let name = format!("{} {}", owner.name, owner.first_name)
                .trim()
                .to_owned();
            if owner.tax_code.is_empty() {
                problems.insert(format!("{name} (fără CNP în Acționari)"));
                continue;
            }
            if people
                .iter()
                .any(|r| r.kind == DIVIDENDS && !r.by_payment && r.cnp == owner.tax_code)
            {
                continue;
            }
            people.push(Withheld {
                by_payment: true,
                kind: DIVIDENDS.to_owned(),
                name,
                cnp: owner.tax_code,
                account: owner.dividend_account.map(|a| a.to_string()),
                gross,
                base: gross,
                tax: lines.iter().map(|l| l.tax).sum(),
            });
        }
        Ok(())
    }

    /// Declaration 205 for ANAF's form, which takes it with its gaps, and beside it what the
    /// official XML says of them. The form also shows the prefix of a company registered for
    /// VAT, and how to reach who signs.
    pub(crate) fn d205_for_form(
        &self,
        company: &Company,
        year: i32,
        rectifying: bool,
        chosen: Option<&[i64]>,
    ) -> Result<(String, Result<Vec<u8>>)> {
        let mut rows = self.d205_rows(year)?;
        if let Some(chosen) = chosen.filter(|_| rectifying) {
            rows.retain(|r| chosen.contains(&r.id));
        }
        let signer = self.payroll_settings()?.representative;
        let official = d205_xml_of(company, &signer, year, &rows, rectifying);
        let contact = self.declarant()?;
        let prefix = match self.settings()?.vat {
            VatMode::None => "",
            _ => "RO",
        };
        let more = [
            ("RO", prefix),
            ("telefon", contact.phone.as_str()),
            ("mail", contact.email.as_str()),
        ];
        let (xml, _) = d205_draft(company, &signer, year, &rows, rectifying, &more)?;
        Ok((xml, official))
    }

    /// `Actualizare date`: builds the year again and drops the changes made by hand.
    pub fn refresh_d205(&mut self, actor: &Actor, year: i32) -> Result<Vec<D205Row>> {
        let tx = self.write()?;
        let new = self.d205_from_books(year)?;
        if self.d205_rows(year)?.iter().any(|r| !r.auto) {
            actor.confirm(
                "Actualizarea șterge pozițiile completate sau modificate de mână. Continuați?"
                    .to_owned(),
            )?;
        }
        tx.execute("DELETE FROM d205_row WHERE year = ?1", [year])?;
        for r in &new {
            self.insert_d205(None, r)?;
        }
        log(&tx, actor, "actualizare D205", &year.to_string())?;
        tx.commit()?;
        self.d205_rows(year)
    }
}

/// The XML of declaration 205, as a first return.
pub fn d205_xml(
    company: &Company,
    signer: &Representative,
    year: i32,
    rows: &[D205Row],
) -> Result<Vec<u8>> {
    d205_xml_of(company, signer, year, rows, false)
}

/// The XML of declaration 205. A rectifying return (`d_rec` 1) holds only the positions
/// that correct the first one; one is deleted with its amounts at zero.
pub fn d205_xml_of(
    company: &Company,
    signer: &Representative,
    year: i32,
    rows: &[D205Row],
    rectifying: bool,
) -> Result<Vec<u8>> {
    // Who signs and where the company is come first among the refusals.
    declarant(company, signer)?;
    let (xml, complete) = d205_draft(company, signer, year, rows, rectifying, &[])?;
    complete?;
    Ok(xml.into_bytes())
}

/// Each row is right in itself, and no person stands twice with one kind of income.
fn check_rows(rows: &[D205Row]) -> Result<()> {
    for r in rows {
        check(r)?;
    }
    let mut pairs = BTreeSet::new();
    for r in rows.iter().filter(|r| r.kind != GOLD) {
        if !pairs.insert((&r.kind, &r.cnp)) {
            return Err(Error::Report(vec![format!(
                "{} apare de două ori cu același tip de venit",
                r.name
            )]));
        }
    }
    Ok(())
}

/// Declaration 205 as far as its rows give it, and what keeps it from being filed. `more` are
/// attributes of the head that only ANAF's form shows.
fn d205_draft(
    company: &Company,
    signer: &Representative,
    year: i32,
    rows: &[D205Row],
    rectifying: bool,
    more: &[(&str, &str)],
) -> Result<(String, Result<()>)> {
    if rows.is_empty() {
        return Err(Error::Refused("Declarația 205 nu are poziții"));
    }
    let complete = check_rows(rows);
    let address = full_address(company);
    let number = |m: Money| (m.bani() / 100).to_string();
    let kinds: BTreeSet<&str> = rows.iter().map(|r| r.kind.as_str()).collect();
    let mut sections = Vec::new();
    let mut control = 0_i64;
    for kind in kinds {
        let of = |pick: fn(&D205Row) -> Money| -> Money {
            rows.iter().filter(|r| r.kind == kind).map(pick).sum()
        };
        let count = i64::try_from(rows.iter().filter(|r| r.kind == kind).count())
            .map_err(|_| Error::TooLarge)?;
        let sums = [
            of(|r| r.gain),
            of(|r| r.loss),
            of(|r| r.base),
            of(|r| r.tax),
            of(|r| r.in_kind),
            of(|r| r.guarantee),
        ];
        control += count + sums.iter().map(|m| m.bani() / 100).sum::<i64>();
        sections.push((kind, count.to_string(), sums.map(number)));
    }
    let year = year.to_string();
    let control = control.to_string();
    let mut head = vec![
        ("xmlns", "mfp:anaf:dgti:d205:declaratie:v3"),
        ("luna", "12"),
        ("an", &year),
        ("d_rec", if rectifying { "1" } else { "0" }),
        ("d_succ", "0"),
        ("nume_declar", &signer.name),
        ("prenume_declar", &signer.first_name),
        ("functie_declar", &signer.function),
        ("cui", &company.tax_code),
        ("den", &company.name),
        ("adresa", &address),
        ("totalPlata_A", &control),
    ];
    head.extend_from_slice(more);
    let mut xml = Writer::new();
    xml.open("declaratie205", &head);
    for (kind, count, [gain, loss, base, tax, in_kind, guarantee]) in &sections {
        xml.empty(
            "sect_II",
            &[
                ("tip_venit", *kind),
                ("nrben", count),
                ("Tcastig", gain),
                ("Tpierd", loss),
                ("Tbaza", base),
                ("Timp", tax),
                ("T_VB", in_kind),
                ("T_GAR", guarantee),
            ],
        );
    }
    for (position, r) in rows.iter().enumerate() {
        let id = (position + 1).to_string();
        let regime = r.regime.to_string();
        let residence = if r.nonresident { "2" } else { "1" };
        let amounts = [
            r.gain,
            r.loss,
            r.base,
            r.tax,
            r.distributed,
            r.paid,
            r.in_kind,
            r.guarantee,
        ]
        .map(number);
        let [gain, loss, base, tax, distributed, paid, in_kind, guarantee] = &amounts;
        let mut attributes = vec![
            ("id_inreg", id.as_str()),
            ("tip_venit1", r.kind.as_str()),
            ("den1", r.name.as_str()),
            ("cifR", r.cnp.as_str()),
            ("tip_plata", regime.as_str()),
            ("Rezid", residence),
        ];
        if r.nonresident {
            attributes.push(("Stat_R", r.state.as_str()));
            if !r.foreign_code.is_empty() {
                attributes.push(("cifS", r.foreign_code.as_str()));
            }
        }
        if r.kind == GOLD {
            attributes.extend([("castig1", gain.as_str()), ("pierdere1", loss.as_str())]);
        } else {
            attributes.extend([("baza1", base.as_str()), ("imp1", tax.as_str())]);
        }
        if r.kind == DIVIDENDS {
            attributes.extend([
                ("divid_D", distributed.as_str()),
                ("divid_P", paid.as_str()),
            ]);
        }
        if r.kind == RENT {
            attributes.extend([("VB", in_kind.as_str()), ("GAR", guarantee.as_str())]);
        }
        xml.empty("benef", &attributes);
    }
    Ok((xml.finish(), complete))
}

/// The address and the person who signs, both mandatory on the declarations.
pub(crate) fn declarant(
    company: &Company,
    signer: &Representative,
) -> Result<(String, Representative)> {
    for (value, field) in [
        (&signer.name, "Numele declarantului (Configurare salarii)"),
        (&signer.first_name, "Prenumele declarantului"),
        (&signer.function, "Funcția declarantului"),
    ] {
        if value.trim().is_empty() {
            return Err(Error::MissingField(field));
        }
    }
    let address = full_address(company);
    if address.is_empty() {
        return Err(Error::MissingField("Adresa societății"));
    }
    Ok((address, signer.clone()))
}
