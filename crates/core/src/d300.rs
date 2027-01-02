//! Return 300 of a period: the computed rows, the typed changes, the balances carried
//! from the saved previous return and the XML of schema v12 (OPANAF 174/2026).

use std::collections::BTreeMap;

use chrono::{Days, Months, NaiveDate};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::closing::Step;
use crate::company::Company;
use crate::decimal::Percent;
use crate::declaration::{Draft, Fields, XmlFile, due_date, header_caen, payment_reference};
use crate::document::{Direction, DocumentFilter};
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::period::Month;
use crate::vat::{RETURN_ROWS, add_totals, lei};
use crate::xml::Writer;
use crate::{Error, Result};

const FORM: &str = "300";

/// The row numbers of the screen and the attribute of each in the file.
const ATTRIBUTES: [(&str, &str); 55] = [
    ("1", "R1"),
    ("2", "R2"),
    ("3", "R3"),
    ("3.1", "R3_1"),
    ("4", "R4"),
    ("5", "R5"),
    ("5.1", "R5_1"),
    ("6", "R6"),
    ("7", "R7"),
    ("7.1", "R7_1"),
    ("8", "R8"),
    ("9", "R9"),
    ("10", "R10"),
    ("11", "R11"),
    ("12", "R12"),
    ("12.1", "R12_1"),
    ("12.2", "R12_2"),
    ("13", "R13"),
    ("14", "R14"),
    ("15", "R15"),
    ("16", "R16"),
    ("17", "R64"),
    ("18", "R65"),
    ("19", "R17"),
    ("20", "R18"),
    ("20.1", "R18_1"),
    ("21", "R19"),
    ("22", "R20"),
    ("22.1", "R20_1"),
    ("23", "R21"),
    ("24", "R22"),
    ("25", "R23"),
    ("26", "R25"),
    ("26.1", "R25_1"),
    ("26.2", "R25_2"),
    ("27", "R43"),
    ("28", "R44"),
    ("29", "R26"),
    ("29.1", "R26_1"),
    ("30", "R27"),
    ("31", "R28"),
    ("32", "R29"),
    ("33", "R30"),
    ("34", "R31"),
    ("35", "R32"),
    ("36", "R33"),
    ("37", "R34"),
    ("38", "R35"),
    ("39", "R36"),
    ("40", "R37"),
    ("41", "R38"),
    ("42", "R39"),
    ("43", "R40"),
    ("44", "R41"),
    ("45", "R42"),
];

/// What each row of the form holds, in the order of `RETURN_ROWS`.
const NAMES: [&str; 55] = [
    "Livrări intracomunitare de bunuri scutite (art. 294 alin. (2) lit. a) și d))",
    "Regularizări la livrările intracomunitare scutite",
    "Livrări și prestări din afara țării și alte livrări intracomunitare scutite, din care:",
    "prestări intracomunitare de servicii taxabile în statul beneficiarului",
    "Regularizări la prestările intracomunitare de servicii",
    "Achiziții intracomunitare de bunuri cu taxare inversă, din care:",
    "de la furnizori înregistrați în scopuri de TVA în statul de plecare",
    "Regularizări la achizițiile intracomunitare de bunuri",
    "Alte achiziții de bunuri și servicii cu taxare inversă, din care:",
    "achiziții intracomunitare de servicii",
    "Regularizări la achizițiile cu taxare inversă",
    "Livrări și prestări taxabile, cota 21%",
    "Livrări și prestări taxabile, cota 11%",
    "Livrări și prestări taxabile, cota 9%",
    "Achiziții cu măsuri de simplificare (taxare inversă), din care:",
    "cota 21%",
    "bunuri, cota 11%",
    "Livrări și prestări cu taxare inversă",
    "Livrări și prestări scutite cu drept de deducere, altele decât la rd. 1-3",
    "Livrări și prestări scutite fără drept de deducere",
    "Regularizări ale taxei colectate",
    "Servicii intracomunitare cu locul în România (art. 278 alin. (8))",
    "Regularizări la serviciile de la art. 278 alin. (8)",
    "TOTAL taxă colectată",
    "Achiziții intracomunitare de bunuri cu taxare inversă, din care:",
    "de la furnizori înregistrați în scopuri de TVA în statul de plecare",
    "Regularizări la achizițiile intracomunitare de bunuri",
    "Alte achiziții de bunuri și servicii cu taxare inversă, din care:",
    "achiziții intracomunitare de servicii",
    "Regularizări la achizițiile cu taxare inversă",
    "Achiziții din țară și importuri, cota 21%",
    "Achiziții din țară și importuri, cota 11%",
    "Achiziții cu măsuri de simplificare (taxare inversă), din care:",
    "cota 21%",
    "bunuri, cota 11%",
    "Compensația în cotă forfetară (agricultori)",
    "Regularizări la compensația în cotă forfetară",
    "Achiziții scutite sau neimpozabile, din care:",
    "servicii intracomunitare scutite",
    "TOTAL taxă deductibilă",
    "Subtotal taxă dedusă",
    "TVA restituită cumpărătorilor străini",
    "Regularizări ale taxei deduse",
    "Ajustări conform pro-rata și ale taxei",
    "TOTAL taxă dedusă",
    "Suma negativă a TVA din perioadă",
    "TVA de plată din perioadă",
    "Sold de plată din decontul precedent, neachitat",
    "Diferențe de plată stabilite de inspecția fiscală, neachitate",
    "TVA de plată cumulată",
    "Sold negativ reportat din perioada precedentă",
    "Diferențe negative stabilite de inspecția fiscală",
    "Suma negativă a TVA cumulată",
    "Sold de TVA de plată la sfârșitul perioadei",
    "Sold negativ de TVA la sfârșitul perioadei",
];

/// The account of the books that a row speaks of, by its place in the form.
fn account_of(row: &str) -> &'static str {
    match row.split('.').next().and_then(|n| n.parse::<u32>().ok()) {
        Some(..=19) => "4427",
        Some(20..=35) => "4426",
        Some(36 | 41..=43 | 45) => "4424",
        _ => "4423",
    }
}

/// Totals that the program computes and the accountant cannot type.
const TOTALS: [&str; 11] = [
    "12", "19", "26", "30", "35", "36", "37", "40", "43", "44", "45",
];

/// Written even when zero.
const ALWAYS: [&str; 10] = ["19", "30", "31", "35", "36", "37", "40", "43", "44", "45"];

#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub row: &'static str,
    pub name: &'static str,
    pub account: &'static str,
    pub base: Option<i64>,
    pub vat: Option<i64>,
    /// Typed by hand.
    pub manual: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Return300 {
    pub month: Month,
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// Every row of the form, in order.
    pub rows: Vec<Row>,
    /// A copy of this period is saved.
    pub saved: bool,
    pub refund: bool,
    pub notices: Vec<String>,
    pub fields: Fields,
    pub books: Books,
}

/// `Rezultate contabile`: what the accounts of VAT say about the period.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Books {
    /// The debit turnover of 4426 and the credit turnover of 4427.
    pub deductible: Money,
    pub collected: Money,
    /// The final balances of 4423 and 4424.
    pub payable: Money,
    pub negative: Money,
}

fn amount(rows: &[Row], wanted: &str) -> (i64, i64) {
    rows.iter()
        .find(|r| r.row == wanted)
        .map_or((0, 0), |r| (r.base.unwrap_or(0), r.vat.unwrap_or(0)))
}

/// `base;vat` as typed, in whole lei.
fn typed(value: &str) -> Result<(i64, i64)> {
    let (base, vat) = value.split_once(';').unwrap_or((value, ""));
    let read = |text: &str| match text.trim() {
        "" => Ok(0),
        text => text
            .parse::<i64>()
            .ok()
            .filter(|n| n.abs() <= 999_999_999_999)
            .ok_or(Error::OutOfRange("Sumă în lei întregi")),
    };
    Ok((read(base)?, read(vat)?))
}

impl Ledger {
    /// The saved row of the latest return before a period.
    fn carried(&self, from: NaiveDate, months: u32) -> Result<Option<(i64, i64, bool)>> {
        let previous = from
            .checked_sub_months(Months::new(1))
            .map(Month::of)
            .ok_or(Error::InvalidPeriod)?;
        // A quarterly return may have been filed for the second month only.
        let earlier = previous
            .first_day()
            .checked_sub_months(Months::new(months - 1))
            .map_or(previous, Month::of);
        let found: Option<(String, bool)> = self
            .conn
            .query_row(
                "SELECT period, refund FROM d300_saved WHERE period BETWEEN ?1 AND ?2
                 ORDER BY period DESC LIMIT 1",
                [earlier.to_string(), previous.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((period, refund)) = found else {
            return Ok(None);
        };
        let row = |wanted: &str| -> Result<i64> {
            Ok(self
                .conn
                .query_row(
                    "SELECT vat FROM d300_row WHERE period = ?1 AND row = ?2",
                    [&period, wanted],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or(0))
        };
        Ok(Some((row("44")?, row("45")?, refund)))
    }

    /// What of the VAT payable of earlier periods is still not paid at `to`, in whole lei:
    /// the credit of 4423 before the period, less what was paid in it.
    fn unpaid_vat(&self, from: NaiveDate, to: NaiveDate) -> Result<i64> {
        let before = from
            .checked_sub_days(Days::new(1))
            .ok_or(Error::InvalidPeriod)?;
        let owed: Money = -self
            .leaf_balances(before, |account| account.belongs_to("4423"))?
            .into_iter()
            .map(|(_, net)| net)
            .sum::<Money>();
        // An offset made by the closing of this period is not a payment of the earlier one.
        let paid: Money = self.conn.query_row(
            "SELECT coalesce(sum(amount), 0) FROM entry
             WHERE date BETWEEN ?1 AND ?2 AND (debit = '4423' OR debit LIKE '4423.%')
                 AND id NOT IN (SELECT entry FROM closing_entry)",
            [from, to],
            |r| r.get(0),
        )?;
        lei((owed - paid).max(Money::ZERO))
    }

    pub fn return_300(&self, month: Month) -> Result<Return300> {
        let (from, to, months) = self.declaration_period(month)?;
        let fields = self.declaration_fields(FORM, &month.to_string())?;
        let flag = |name: &str| fields.get(name).is_some_and(|v| v == "1");
        let computed = self.return_cells(from, to)?;
        let mut cells = computed.cells;
        let mut notices = computed.notices;
        notices.extend(self.receipt_invoice_notice(from, to)?);
        let closed = self.step_id(month, Step::Vat)?.is_some();
        // Balances of the saved previous return go to rows 38 and 41.
        if fields.get("carry").is_none_or(|v| v != "0") {
            if !closed {
                notices.push(
                    "TVA-ul lunii nu este închis. Sumele din deconturile precedente nu se \
                     preiau."
                        .to_owned(),
                );
            } else if let Some((payable, negative, refund)) = self.carried(from, months)? {
                // Only what the books still owe of it is unpaid.
                let owed = payable.min(self.unpaid_vat(from, to)?);
                if owed != payable {
                    notices.push(format!(
                        "Rândul 38: din soldul de plată de {payable} lei al decontului precedent \
                         contul 4423 mai are {owed} lei neachitați."
                    ));
                }
                cells.insert("38", (0, owed));
                cells.insert("41", (0, if refund { 0 } else { negative }));
            } else {
                notices.push(
                    "Nu există un decont salvat pentru perioada precedentă: rândurile 38 și 41 \
                     rămân necompletate."
                        .to_owned(),
                );
            }
        }
        let mut manual = Vec::new();
        let mut subtotal = None;
        for (name, value) in &fields {
            let Some(row) = name.strip_prefix("row:") else {
                continue;
            };
            let Some((row, _, _)) = RETURN_ROWS.iter().find(|r| r.0 == row) else {
                return Err(Error::OutOfRange("Rând"));
            };
            if TOTALS.contains(row) {
                return Err(Error::Refused("Totalurile decontului se calculează"));
            }
            let (base, vat) = typed(value)?;
            if *row == "31" {
                subtotal = Some(vat);
            }
            cells.insert(row, (base, vat));
            manual.push(*row);
        }
        add_totals(&mut cells, computed.not_deducted, subtotal);
        let pro_rata = fields.get("pro_rata").map_or("100", String::as_str);
        let pro_rata: Percent = pro_rata.parse()?;
        // Row 31 is what is deducted: the pro-rata takes from the purchases that follow it.
        let kept = self.pro_rata_kept(from, to, pro_rata)?;
        if kept != 0 && !manual.contains(&"31") {
            let deductible = cells.get("30").map_or(0, |c| c.1);
            let deducted = deductible - computed.not_deducted - kept;
            add_totals(&mut cells, computed.not_deducted, Some(deducted));
            notices.push(format!(
                "Pro-rata {pro_rata}%: la rândul 31 nu se deduc {kept} lei din TVA achizițiilor \
                 de tip P și I."
            ));
        }
        let saved = self
            .conn
            .prepare("SELECT 1 FROM d300_saved WHERE period = ?1")?
            .exists([month.to_string()])?;
        let rows = RETURN_ROWS
            .iter()
            .zip(NAMES)
            .map(|((row, has_base, has_vat), name)| {
                let (base, vat) = cells.get(row).copied().unwrap_or_default();
                Row {
                    row,
                    name,
                    account: account_of(row),
                    base: has_base.then_some(base),
                    vat: has_vat.then_some(vat),
                    manual: manual.contains(row),
                }
            })
            .collect();
        Ok(Return300 {
            month,
            from,
            to,
            rows,
            saved,
            refund: flag("refund"),
            notices,
            fields,
            books: self.vat_books(from, to)?,
        })
    }

    fn vat_books(&self, from: NaiveDate, to: NaiveDate) -> Result<Books> {
        let turnover = |sql: &str| -> Result<Money> {
            Ok(self.conn.query_row(sql, [from, to], |r| r.get(0))?)
        };
        let balance = |account: &'static str| -> Result<Money> {
            let leaves = self.leaf_balances(to, |a| a.belongs_to(account))?;
            Ok(leaves.into_iter().map(|(_, net)| net).sum())
        };
        Ok(Books {
            deductible: turnover(
                "SELECT coalesce(sum(amount), 0) FROM entry
                 WHERE date BETWEEN ?1 AND ?2 AND (debit = '4426' OR debit LIKE '4426.%')",
            )?,
            collected: turnover(
                "SELECT coalesce(sum(amount), 0) FROM entry
                 WHERE date BETWEEN ?1 AND ?2 AND (credit = '4427' OR credit LIKE '4427.%')",
            )?,
            payable: -balance("4423")?,
            negative: balance("4424")?,
        })
    }

    /// Keeps the return as it is now, so that the next period can carry its balances.
    pub fn save_return_300(&mut self, actor: &Actor, month: Month) -> Result<()> {
        let tx = self.write()?;
        let data = self.return_300(month)?;
        let months = self.declaration_period(month)?.2;
        if data.refund {
            self.check_refund(&data)?;
        }
        let period = month.to_string();
        tx.execute("DELETE FROM d300_saved WHERE period = ?1", [&period])?;
        tx.execute(
            "INSERT INTO d300_saved VALUES (?1, ?2, ?3)",
            params![period, months, data.refund],
        )?;
        for row in &data.rows {
            let (base, vat) = (row.base.unwrap_or(0), row.vat.unwrap_or(0));
            if base != 0 || vat != 0 {
                tx.execute(
                    "INSERT INTO d300_row VALUES (?1, ?2, ?3, ?4)",
                    params![period, row.row, base, vat],
                )?;
            }
        }
        log(&tx, actor, "salvare decont 300", &period)?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_return_300(&mut self, actor: &Actor, month: Month) -> Result<()> {
        let tx = self.write()?;
        let period = month.to_string();
        if tx.execute("DELETE FROM d300_saved WHERE period = ?1", [&period])? == 0 {
            return Err(Error::UnknownRecord("Decontul salvat"));
        }
        log(&tx, actor, "ștergere decont 300", &period)?;
        tx.commit()?;
        Ok(())
    }

    /// A refund needs a closed VAT month and at least 5 000 lei (art. 303).
    fn check_refund(&self, data: &Return300) -> Result<()> {
        if self.step_id(data.month, Step::Vat)?.is_none() {
            return Err(Error::Refused(
                "Rambursarea se cere doar după închiderea TVA a lunii",
            ));
        }
        if amount(&data.rows, "45").1 < 5_000 {
            return Err(Error::Refused(
                "Rambursarea se cere doar pentru o sumă negativă de cel puțin 5 000 lei",
            ));
        }
        Ok(())
    }

    /// Value and VAT of cash-VAT documents that were still unsettled at the date, all of
    /// them and those of the last six months.
    pub(crate) fn unsettled(
        &self,
        direction: Direction,
        to: NaiveDate,
    ) -> Result<[(Money, Money); 2]> {
        let filter = DocumentFilter {
            to: Some(to),
            validated: Some(true),
            ..DocumentFilter::default()
        };
        let recent = to.checked_sub_months(Months::new(6)).unwrap_or(to);
        let mut paid = self.conn.prepare(
            "SELECT coalesce(sum(v.total - v.vat), 0), coalesce(sum(v.vat), 0)
             FROM payment_vat v JOIN payment p ON p.id = v.payment
             WHERE p.document = ?1 AND p.date <= ?2",
        )?;
        let mut sums = [(Money::ZERO, Money::ZERO); 2];
        for document in self.documents(direction, &filter)? {
            if !document.cash_vat() {
                continue;
            }
            let (base, vat): (Money, Money) =
                paid.query_row(params![document.id, to], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let left = (document.value - base, document.vat - vat);
            let recent = document.header.date > recent;
            for (at, sum) in sums.iter_mut().enumerate() {
                if at == 0 || recent {
                    sum.0 += left.0;
                    sum.1 += left.1;
                }
            }
        }
        Ok(sums)
    }

    /// The payment reference of return 300: obligation 301 for a month, 302 for a quarter.
    pub(crate) fn vat_reference(&self, month: Month) -> Result<String> {
        let months = self.declaration_period(month)?.2;
        let obligation = if months == 1 { "301" } else { "302" };
        Ok(payment_reference(obligation, month, due_date(month)?))
    }

    pub fn return_300_xml(&self, company: &Company, month: Month) -> Result<XmlFile> {
        self.return_300_draft(company, month)?.finished()
    }

    pub(crate) fn return_300_draft(&self, company: &Company, month: Month) -> Result<Draft> {
        let data = self.return_300(month)?;
        let months = self.declaration_period(month)?.2;
        let mut problems = Vec::new();
        let payer = self.payer(company, &mut problems)?;
        let field = |name: &str| data.fields.get(name).map_or("", String::as_str);
        let bank = match field("bank") {
            "" => company.bank_1.trim(),
            bank => bank,
        };
        let account = match field("account") {
            "" => company.iban_1.replace(' ', ""),
            account => account.replace(' ', ""),
        };
        if bank.is_empty() || account.is_empty() {
            problems.push("Completați banca și contul societății".to_owned());
        }
        if bank.contains([',', '#']) || account.contains([',', '#']) {
            problems.push("Banca și contul nu pot conține „,” sau „#”".to_owned());
        }
        let caen = header_caen(company, &data.fields, &mut problems);
        if data.refund
            && let Err(error) = self.check_refund(&data)
        {
            problems.push(error.to_string());
        }

        let flag = |name: &str| if field(name) == "1" { "D" } else { "N" }.to_owned();
        let kind = if months == 1 { "L" } else { "T" };
        let number = |month: Month| month.first_day().format("%-m").to_string();
        let mut attributes: Vec<(String, String)> = Vec::new();
        let mut add = |name: &str, value: String| attributes.push((name.to_owned(), value));
        add("xmlns", "mfp:anaf:dgti:d300:declaratie:v12".to_owned());
        add("luna", number(month));
        add("an", month.year().to_string());
        add("depusReprezentant", "0".to_owned());
        add("bifa_interne", "0".to_owned());
        add("temei", "0".to_owned());
        let cut = |text: &str, limit: usize| text.chars().take(limit).collect::<String>();
        add("nume_declar", cut(&payer.declarant.last_name, 75));
        add("prenume_declar", cut(&payer.declarant.first_name, 75));
        add("functie_declar", cut(&payer.declarant.function, 50));
        add("cui", payer.cui.clone());
        add("den", payer.name.clone());
        add("adresa", payer.address.clone());
        if !payer.declarant.phone.is_empty() {
            add("telefon", cut(&payer.declarant.phone, 15));
        }
        if !payer.declarant.email.is_empty() {
            add("mail", cut(&payer.declarant.email, 200));
        }
        add("banca", cut(bank, 50));
        add("cont", cut(&account, 50));
        add("caen", caen);
        add("tip_decont", kind.to_owned());
        let pro_rata = match field("pro_rata") {
            "" => "100".to_owned(),
            text => text.parse::<Percent>()?.to_string(),
        };
        add("pro_rata", pro_rata);
        add("bifa_cereale", flag("cereale"));
        add("bifa_mob", flag("mobile"));
        add("bifa_disp", flag("cipuri"));
        add("bifa_cons", flag("console"));
        add("solicit_ramb", flag("refund"));
        add("nr_evid", self.vat_reference(month)?);

        let mut cells: BTreeMap<String, i64> = BTreeMap::new();
        for row in &data.rows {
            let Some((_, attribute)) = ATTRIBUTES.iter().find(|a| a.0 == row.row) else {
                continue;
            };
            let always = ALWAYS.contains(&row.row);
            for (suffix, value) in [(1, row.base), (2, row.vat)] {
                if let Some(value) = value.filter(|v| *v != 0 || always) {
                    cells.insert(format!("{attribute}_{suffix}"), value);
                }
            }
        }
        // The control sum adds the rows only, not the information on cash VAT.
        let total: i64 = cells.values().sum();
        // Value and VAT go together, also when one of them is zero.
        for pair in self.return_information_of(data.to, &data.fields)?.chunks(2) {
            if pair.iter().any(|i| i.value != 0) {
                for i in pair {
                    cells.insert(i.key.to_owned(), i.value);
                }
            }
        }
        add("totalPlata_A", total.to_string());
        attributes.extend(cells.into_iter().map(|(k, v)| (k, v.to_string())));
        let mut w = Writer::new();
        w.empty("declaratie300", &attributes);
        let file = XmlFile {
            name: format!("D300_{}_{month}.xml", payer.cui),
            xml: w.finish(),
        };
        Ok(Draft { file, problems })
    }
}
