//! Declarația 100: the obligations to the state budget, by the nomenclature that ANAF
//! publishes (`data/d100-obligations.tsv`). The program proposes the amounts that the books
//! hold; the user writes over them, adds others and takes them away again.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::company::Company;
use crate::d205::declarant;
use crate::declaration::{due_date, full_address, payment_reference};
use crate::employee::PAY_LIMIT;
use crate::ledger::{Actor, Ledger, log, put_setting};
use crate::money::Money;
use crate::payroll_setup::Representative;
use crate::period::Month;
use crate::tax::whole;
use crate::withheld::obligation_of;
use crate::xml::Writer;
use crate::{Error, Result};

const NOMENCLATURE: &str = include_str!("../data/d100-obligations.tsv");
/// The last year with the reduction of OUG 153/2020, and with 25 June for the micro tax of
/// its last quarter.
const LAST_REDUCED_YEAR: i32 = 2025;
/// The profit tax of a Romanian company. Declaration 101 names the other payers.
pub(crate) const PROFIT: u32 = 103;
pub(crate) const MICRO: u32 = 121;
/// Who pays a yearly tax does not file declaration 100 for it (art. 41 (5)).
pub(crate) const YEARLY_PROFIT: u32 = 104;

/// How the amounts of an obligation go together, by the numbers of ANAF's document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Model {
    /// 1: what is due is paid.
    Plain,
    /// 2: exempt, so nothing is paid.
    Exempt,
    /// 5 and 7: the deductible part can pass what is due, and the rest is given back.
    Settled,
    /// 6: the deductible part goes up to what is due.
    Deducted,
    /// 9: the micro tax, with its reduction.
    Micro,
}

/// One obligation of the nomenclature.
#[derive(Debug, Clone)]
pub(crate) struct Kind {
    pub code: u32,
    /// Its place in the order of ANAF; 0 when the order has none.
    pub position: u32,
    /// The budget account, ten characters long.
    pub budget: String,
    pub name: &'static str,
    since: Option<Month>,
    until: Option<Month>,
    months: &'static str,
    due: &'static str,
    model: Model,
}

/// The day of the month so many months after another one.
fn later(month: Month, months: u32, day: u32) -> Result<NaiveDate> {
    let mut then = month;
    for _ in 0..months {
        then = then.next();
    }
    then.first_day().with_day(day).ok_or(Error::InvalidPeriod)
}

impl Kind {
    fn read(line: &'static str) -> Option<Kind> {
        let fields: Vec<&'static str> = line.split('\t').collect();
        let [
            code,
            position,
            budget,
            since,
            until,
            months,
            due,
            model,
            name,
        ] = fields[..]
        else {
            return None;
        };
        Some(Kind {
            code: code.parse().ok()?,
            position: position.parse().ok()?,
            budget: format!("{budget:X<10}"),
            name,
            since: since.parse().ok(),
            until: until.parse().ok(),
            months,
            due,
            model: match model {
                "2" => Model::Exempt,
                "5" | "7" => Model::Settled,
                "6" => Model::Deducted,
                "9" => Model::Micro,
                _ => Model::Plain,
            },
        })
    }

    /// Whether the obligation can be declared for a month.
    fn holds(&self, month: Month) -> bool {
        let number = month.first_day().month();
        self.since.is_none_or(|m| m <= month)
            && self.until.is_none_or(|m| m >= month)
            && match self.months {
                "quarter" => month.is_quarter_end(),
                "december" => month.is_year_end(),
                "first" => number <= 3,
                "may" => number == 5,
                "eleven" => !month.is_year_end(),
                _ => true,
            }
    }

    /// The days on which it can be due, the usual one first.
    fn dues(&self, month: Month) -> Result<Vec<NaiveDate>> {
        let year = month.year();
        let on = |year, month, day| {
            NaiveDate::from_ymd_opt(year, month, day).ok_or(Error::InvalidPeriod)
        };
        let next = later(month, 1, 25)?;
        let december = month.is_year_end();
        let reduced = year <= LAST_REDUCED_YEAR;
        Ok(match self.due {
            // The advance of the last quarter is paid in its own month.
            "advance" if december => vec![on(year, 12, 25)?],
            "second" => vec![later(month, 2, 25)?],
            "volume" => vec![later(month, 2, 25)?, later(month, 4, 25)?],
            "sixth" => vec![later(month, 6, 25)?],
            "mining" if december => vec![on(year, 12, 25)?],
            // The 210th day of the year.
            "july" => vec![
                on(year, 1, 1)?
                    .with_ordinal(210)
                    .ok_or(Error::InvalidPeriod)?,
            ],
            "march30" => vec![on(year, 3, 30)?],
            "march31" if month.first_day().month() <= 3 => vec![next, on(year, 3, 31)?],
            "vice" => {
                let mut days = vec![next];
                for quarter in [3, 6, 9, 12] {
                    let day = on(year, quarter, 25)?;
                    let day = if day < month.first_day() {
                        on(year + 1, quarter, 25)?
                    } else {
                        day
                    };
                    if day != next {
                        days.push(day);
                    }
                }
                days
            }
            "end" => vec![next, month.last_day()],
            "buildings" => vec![on(year, 6, 30)?],
            "june30" => vec![on(year + 1, 6, 30)?],
            "bank" if december => vec![on(year + 1, 3, 25)?],
            "oil" if december => vec![on(year + 1, 6, 25)?],
            // Art. 42 (4^1) and 56 (2^3): with the return of the year.
            "profit" => vec![later(month, if reduced { 6 } else { 3 }, 25)?],
            "micro" => vec![later(month, if reduced { 6 } else { 1 }, 25)?],
            // Art. 56 (1); up to 2025 OUG 153/2020 moved the last quarter to 25 June.
            _ if self.code == MICRO && december && reduced => vec![on(year + 1, 6, 25)?],
            _ => vec![next],
        })
    }

    /// Any other day of the month can be the due one too: excises and the gambling fees.
    fn any_day(&self) -> bool {
        matches!(self.due, "excise" | "free" | "volume")
    }

    /// Only an excise can stand on the return more than once, with other due days.
    pub(crate) fn repeats(&self) -> bool {
        self.due == "excise"
    }

    /// What is to pay and what is to be given back, or the reason why the amounts are wrong.
    pub(crate) fn settle(
        &self,
        month: Month,
        due: Money,
        deductible: Money,
        bonus: Money,
    ) -> Result<(Money, Money)> {
        if [due, deductible, bonus]
            .into_iter()
            .any(|m| m.is_negative() || m > PAY_LIMIT || m.bani() % 100 != 0)
        {
            return Err(Error::OutOfRange("Sume în lei întregi"));
        }
        let wrong = |what: &str| Err(Error::Rule(format!("Obligația {}: {what}", self.code)));
        if !deductible.is_zero() && !self.deducts() {
            return wrong("nu are sumă deductibilă");
        }
        if !bonus.is_zero() && !self.reduces(month) {
            return wrong("nu are bonificație pentru perioada aceasta");
        }
        let net = due - deductible - bonus;
        match self.model {
            Model::Exempt => Ok((Money::ZERO, Money::ZERO)),
            Model::Settled => Ok((net.max(Money::ZERO), (-net).max(Money::ZERO))),
            _ if net.is_negative() => wrong("suma de plată este negativă"),
            _ => Ok((net, Money::ZERO)),
        }
    }

    fn deducts(&self) -> bool {
        !matches!(self.model, Model::Plain | Model::Exempt)
    }

    fn reduces(&self, month: Month) -> bool {
        self.model == Model::Micro && month.year() <= LAST_REDUCED_YEAR
    }

    /// The percentage of the micro tax that the file names: 1 from 2026 on, 1 or 3 before.
    pub(crate) fn rate(&self, month: Month, typed: u32) -> Option<String> {
        let rate = if month.year() <= LAST_REDUCED_YEAR && typed == 3 {
            3
        } else {
            1
        };
        (self.code == MICRO).then(|| rate.to_string())
    }

    pub(crate) fn check_day(&self, month: Month, day: NaiveDate) -> Result<()> {
        if self.dues(month)?.contains(&day) || (self.any_day() && Month::of(day) == month) {
            return Ok(());
        }
        Err(Error::Rule(format!(
            "Obligația {} nu poate avea scadența {} pentru {}",
            self.code,
            day.format("%d.%m.%Y"),
            month.title()
        )))
    }
}

fn nomenclature() -> impl Iterator<Item = Kind> {
    NOMENCLATURE
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(Kind::read)
}

/// An obligation that can be declared for a month.
pub(crate) fn kind_of(code: u32, month: Month) -> Result<Kind> {
    let kind = nomenclature()
        .find(|k| k.code == code)
        .ok_or(Error::OutOfRange("Cod obligație"))?;
    if kind.holds(month) {
        return Ok(kind);
    }
    Err(Error::Rule(format!(
        "Obligația {code} nu se declară pentru {}",
        month.title()
    )))
}

/// The usual day on which an obligation of a month is due.
pub(crate) fn due_of(kind: &Kind, month: Month) -> Result<NaiveDate> {
    kind.dues(month)?
        .first()
        .copied()
        .ok_or(Error::InvalidPeriod)
}

/// One obligation of declaration 100. Amounts are whole lei.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Obligation {
    pub code: u32,
    #[serde(default)]
    pub name: String,
    pub due_amount: Money,
    #[serde(default)]
    pub deductible: Money,
    #[serde(default)]
    pub bonus: Money,
    /// `Preluat`.
    pub taken: bool,
    /// The day of payment; the usual one when empty.
    #[serde(default)]
    pub due: Option<NaiveDate>,
    /// The percentage of the micro tax, 1 or 3.
    #[serde(default)]
    pub rate: u32,
}

/// An obligation as the screen shows it.
#[derive(Debug, Clone, Serialize)]
pub struct ObligationRow {
    #[serde(flatten)]
    pub obligation: Obligation,
    pub position: u32,
    pub budget: String,
    /// The days that can be chosen, and whether any day of the month can.
    pub dues: Vec<NaiveDate>,
    pub any_day: bool,
    /// It can stand on the return again, with another day.
    pub repeats: bool,
    pub deducts: bool,
    pub reduces: bool,
    /// The user wrote over what the books give.
    pub typed: bool,
}

impl std::ops::Deref for ObligationRow {
    type Target = Obligation;

    fn deref(&self) -> &Obligation {
        &self.obligation
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Declaration100 {
    pub month: Month,
    pub due: NaiveDate,
    pub rows: Vec<ObligationRow>,
    pub notices: Vec<String>,
}

impl Declaration100 {
    pub fn obligations(&self) -> Vec<Obligation> {
        self.rows.iter().map(|r| r.obligation.clone()).collect()
    }
}

/// The obligation of a tax withheld at source, by the tax type of the supplier: a type of the
/// list or a kind of income of declaration 205.
fn withheld_code(kind: &str) -> Option<u32> {
    if let Some(code) = obligation_of(kind) {
        return Some(code);
    }
    Some(match kind {
        "04" => 626,
        "08" => 604,
        "09" => 605,
        "11" => 606,
        "12" => 608,
        // Tips are taxed as income from other sources: OUG 28/1999 art. 2^3 (10) sends to
        // art. 115 of the fiscal code.
        "16" | "28" => 690,
        "18" => 621,
        "26" | "27" => 642,
        "29" => 628,
        "30" => 629,
        _ => return None,
    })
}

/// A dividend with the tax withheld from it. A storno has them negative.
#[derive(Clone, Copy)]
struct TaxedDividend {
    date: NaiveDate,
    net: Money,
    tax: Money,
}

/// The dividends up to a day, in order, without those that a storno took back.
fn standing(lines: &[TaxedDividend], until: NaiveDate) -> Vec<TaxedDividend> {
    let mut result: Vec<TaxedDividend> = Vec::new();
    for line in lines.iter().filter(|l| l.date <= until) {
        match result.iter().rposition(|l| l.net == -line.net) {
            Some(at) if line.net.is_negative() => {
                result.remove(at);
            }
            _ => result.push(*line),
        }
    }
    result
}

fn setting_of(month: Month) -> String {
    format!("d100.{month}")
}

impl Ledger {
    /// The obligation of the profit tax of the company: who it is stands on declaration 101.
    pub fn profit_code(&self) -> Result<u32> {
        Ok(self
            .setting("tax.payer")?
            .and_then(|code| code.parse().ok())
            .unwrap_or(PROFIT))
    }

    /// What is booked on the credit of an account on the last day of a quarter.
    fn booked_at_quarter_end(&self, account: &str, quarter: Month) -> Result<Money> {
        Ok(self
            .entries(quarter.first_day(), quarter.last_day())?
            .iter()
            .filter(|e| e.credit.belongs_to(account) && e.date == quarter.last_day())
            .map(|e| e.amount)
            .sum())
    }

    /// What the books give for the profit tax of each of the first quarters of a year, and
    /// what declaration 100 holds of it. Art. 41 (1): a quarter owes what the year so far
    /// adds to what was declared before it. A quarter below that declares nothing.
    fn profit_quarters(&self, year: i32, quarters: u32) -> Result<Vec<(Money, Money)>> {
        let code = self.profit_code()?;
        let mut declared = Money::ZERO;
        let mut cumulated = Money::ZERO;
        let mut result = Vec::new();
        let payable = self.auto_accounts()?.profit_tax_payable;
        for quarter in 1..=quarters {
            let month = Month::new(year, quarter * 3)?;
            cumulated += self.booked_at_quarter_end(&payable, month)?;
            let owed = if code == YEARLY_PROFIT {
                Money::ZERO
            } else {
                whole((cumulated - declared).max(Money::ZERO))
            };
            let typed = self.typed_obligations(month)?;
            let filed = typed
                .iter()
                .find(|o| o.code == code)
                .map_or(owed, |o| if o.taken { o.due_amount } else { Money::ZERO });
            declared += filed;
            result.push((owed, filed));
        }
        Ok(result)
    }

    /// The profit tax that declaration 100 holds for each of the first quarters of a year.
    pub(crate) fn profit_declared(&self, year: i32, quarters: u32) -> Result<Vec<Money>> {
        let quarters = self.profit_quarters(year, quarters)?;
        Ok(quarters.into_iter().map(|(_, filed)| filed).collect())
    }

    /// The tax withheld in a month from persons who are suppliers with a tax type, by
    /// obligation: at the validation of their purchases, or booked by hand. Art. 132 (1): it
    /// is declared for the month in which it was withheld. The dividends withheld at a
    /// purchase and those of `Acționari` follow their payment, in `dividend_tax_of`.
    fn withheld_tax_of(&self, month: Month) -> Result<BTreeMap<u32, Money>> {
        let mut statement = self.conn.prepare(
            "SELECT w.kind, sum(w.tax) FROM withheld_tax w JOIN document d ON d.id = w.document
             WHERE d.date BETWEEN ?1 AND ?2 AND w.kind <> 'dividend' GROUP BY w.kind
             UNION ALL
             SELECT p.tax_kind, sum(e.amount) FROM entry e
             JOIN (SELECT account, min(tax_kind) AS tax_kind FROM partner
                   WHERE kind = 'S' AND tax_kind <> '' GROUP BY account) p ON p.account = e.debit
             WHERE e.date BETWEEN ?1 AND ?2 AND (e.credit LIKE '444%' OR e.credit LIKE '446%')
                 AND e.id NOT IN (SELECT de.entry FROM document_entry de
                                  JOIN withheld_tax w ON w.document = de.document)
                 AND (p.tax_kind <> 'dividend' OR e.id NOT IN (SELECT entry FROM dividend_entry))
             GROUP BY p.tax_kind",
        )?;
        let mut rows = statement.query(params![month.first_day(), month.last_day()])?;
        let mut result: BTreeMap<u32, Money> = BTreeMap::new();
        while let Some(row) = rows.next()? {
            if let Some(code) = withheld_code(&row.get::<_, String>(0)?) {
                *result.entry(code).or_default() += row.get::<_, Money>(1)?;
            }
        }
        Ok(result)
    }

    /// The CNP of the suppliers that already stand for a dividend, as on declaration 205.
    fn dividend_suppliers(&self) -> Result<BTreeSet<String>> {
        let mut statement = self.conn.prepare(
            "SELECT tax_code FROM partner WHERE kind = 'S' AND tax_kind = '08' AND tax_code <> ''",
        )?;
        let codes = statement.query_map([], |r| r.get(0))?;
        Ok(codes.collect::<rusqlite::Result<_>>()?)
    }

    /// Every dividend with its tax: those of `Acționari` and those of the purchases, by the
    /// account that pays them, with the obligation of the tax.
    fn taxed_dividends(&self) -> Result<BTreeMap<String, (u32, Vec<TaxedDividend>)>> {
        let suppliers = self.dividend_suppliers()?;
        let dividends = self.dividends()?;
        let mut result: BTreeMap<String, (u32, Vec<TaxedDividend>)> = BTreeMap::new();
        let mut codes = BTreeMap::new();
        for owner in self.shareholders()? {
            // Art. 223 (1) a): the dividends of non-residents have their own obligation.
            let code = match (owner.abroad(), owner.legal_person) {
                (true, _) => 631,
                (false, true) => 150,
                (false, false) => 604,
            };
            if !owner.tax_code.is_empty() {
                codes.insert(owner.tax_code.clone(), code);
            }
            let Some(account) = &owner.dividend_account else {
                continue;
            };
            if !owner.legal_person && suppliers.contains(&owner.tax_code) {
                continue;
            }
            let lines = dividends
                .iter()
                .flat_map(|d| d.lines.iter().map(move |l| (d.date, l)))
                .filter(|(_, l)| l.shareholder == owner.id)
                .map(|(date, l)| TaxedDividend {
                    date,
                    net: l.net,
                    tax: l.tax,
                });
            let place = result.entry(account.to_string());
            place.or_insert((code, Vec::new())).1.extend(lines);
        }
        let mut statement = self.conn.prepare(
            "SELECT d.account, p.tax_code, d.date, w.gross - w.tax, w.tax
             FROM withheld_tax w JOIN document d ON d.id = w.document
             JOIN partner p ON p.id = d.partner WHERE w.kind = 'dividend' ORDER BY d.date, d.id",
        )?;
        let mut rows = statement.query([])?;
        while let Some(r) = rows.next()? {
            let new = TaxedDividend {
                date: r.get(2)?,
                net: r.get(3)?,
                tax: r.get(4)?,
            };
            let code = codes.get(&r.get::<_, String>(1)?).copied().unwrap_or(604);
            let place = result.entry(r.get(0)?);
            place.or_insert((code, Vec::new())).1.push(new);
        }
        for (_, lines) in result.values_mut() {
            lines.sort_by_key(|l| l.date);
        }
        Ok(result)
    }

    /// The dividend tax that declaration 100 of a month takes, by obligation code. Art. 43
    /// and 97 (7): it goes with the payment of the dividend, and what is still unpaid at the
    /// end of the year goes with December.
    fn dividend_tax_of(&self, month: Month) -> Result<BTreeMap<u32, Money>> {
        let previous = month.first_day().pred_opt().ok_or(Error::InvalidPeriod)?;
        let mut result: BTreeMap<u32, Money> = BTreeMap::new();
        for (account, (code, lines)) in self.taxed_dividends()? {
            // The tax declared up to a day: that of what was paid, the oldest dividend
            // first, and at least all of the years that are over.
            let declared = |until: NaiveDate| -> Result<Money> {
                let mut paid: Money = self.conn.query_row(
                    "SELECT coalesce(sum(amount), 0) FROM entry
                     WHERE debit = ?1 AND credit NOT LIKE '446%' AND date <= ?2",
                    params![account, until],
                    |r| r.get(0),
                )?;
                let year_over = until.month() == 12 && until.day() == 31;
                let (mut by_payment, mut by_year) = (Money::ZERO, Money::ZERO);
                for line in standing(&lines, until) {
                    if line.date.year() < until.year() || year_over {
                        by_year += line.tax;
                    }
                    let part = paid.min(line.net).max(Money::ZERO);
                    paid -= part;
                    if !line.net.is_zero() {
                        by_payment += line.tax.scaled(part.bani(), line.net.bani())?;
                    }
                }
                Ok(whole(by_payment.max(by_year)))
            };
            let due = declared(month.last_day())? - declared(previous)?;
            if !due.is_zero() {
                *result.entry(code).or_default() += due;
            }
        }
        Ok(result)
    }

    /// The taxes withheld in a month, by obligation; a storno can make one negative.
    fn withheld_obligations(&self, month: Month) -> Result<BTreeMap<u32, Money>> {
        let mut amounts = self.dividend_tax_of(month)?;
        for (code, tax) in self.withheld_tax_of(month)? {
            *amounts.entry(code).or_default() += tax;
        }
        Ok(amounts)
    }

    /// What the books give for each obligation of a month.
    fn proposed_obligations(&self, month: Month) -> Result<BTreeMap<u32, Money>> {
        let mut amounts = self.withheld_obligations(month)?;
        // The codes of the taxes follow what was booked for the quarter, so they stay when
        // the company changes its regime later. The profit tax of the last quarter is
        // settled by declaration 101.
        if month.is_quarter_end() {
            if !month.is_year_end() {
                let quarter = month.first_day().month0() / 3 + 1;
                let quarters = self.profit_quarters(month.year(), quarter)?;
                let owed = quarters.last().map_or(Money::ZERO, |q| q.0);
                amounts.insert(self.profit_code()?, owed);
            }
            let payable = self.auto_accounts()?.income_tax_payable;
            amounts.insert(MICRO, self.booked_at_quarter_end(&payable, month)?);
        }
        for amount in amounts.values_mut() {
            *amount = whole((*amount).max(Money::ZERO));
        }
        amounts.retain(|_, amount| !amount.is_zero());
        Ok(amounts)
    }

    /// The rows that the user wrote for a month.
    fn typed_obligations(&self, month: Month) -> Result<Vec<Obligation>> {
        Ok(match self.setting(&setting_of(month))? {
            Some(text) => serde_json::from_str(&text).unwrap_or_default(),
            None => Vec::new(),
        })
    }

    /// The return of a month: every obligation that can be declared for it, those with
    /// something on them first.
    pub fn declaration_100(&self, month: Month) -> Result<Declaration100> {
        let proposed = self.proposed_obligations(month)?;
        let typed = self.typed_obligations(month)?;
        let micro_rate = self.tax_settings()?.micro_rate;
        let mut rows = Vec::new();
        for kind in nomenclature().filter(|k| k.holds(month)) {
            let dues = kind.dues(month)?;
            let usual = dues.first().copied();
            let mut own: Vec<(Obligation, bool)> = typed
                .iter()
                .filter(|o| o.code == kind.code)
                .map(|o| (o.clone(), true))
                .collect();
            if !own.iter().any(|(o, _)| o.due == usual) && (kind.repeats() || own.is_empty()) {
                let amount = proposed.get(&kind.code).copied().unwrap_or_default();
                let obligation = Obligation {
                    code: kind.code,
                    due_amount: amount,
                    taken: !amount.is_zero(),
                    due: usual,
                    ..Obligation::default()
                };
                own.insert(0, (obligation, false));
            }
            for (obligation, typed) in own {
                rows.push(ObligationRow {
                    obligation: Obligation {
                        name: kind.name.to_owned(),
                        rate: kind
                            .rate(month, micro_rate)
                            .and_then(|r| r.parse().ok())
                            .unwrap_or(0),
                        ..obligation
                    },
                    position: kind.position,
                    budget: kind.budget.clone(),
                    dues: dues.clone(),
                    any_day: kind.any_day(),
                    repeats: kind.repeats(),
                    deducts: kind.deducts(),
                    reduces: kind.reduces(month),
                    typed,
                });
            }
        }
        rows.sort_by_key(|r| !r.taken);
        let mut notices = Vec::new();
        for (code, amount) in &proposed {
            if !rows.iter().any(|r| r.code == *code) {
                notices.push(format!(
                    "Impozitul reținut de {amount} lei are obligația {code}, care nu se poate \
                     declara prin formularul 100 pentru {}",
                    month.title()
                ));
            }
        }
        for (code, amount) in self.withheld_obligations(month)? {
            if amount.is_negative() {
                notices.push(format!(
                    "Stornările din {} trec cu {} lei peste impozitul reținut la obligația \
                     {code}. Corectați prin declarația 710 luna în care a fost declarat",
                    month.title(),
                    -amount
                ));
            }
        }
        let lease = self.lease_withheld(month)?;
        if !lease.is_zero() {
            notices.push(format!(
                "Impozitul pe arendă de {lease} lei, reținut la validarea intrărilor, se declară \
                 în D112, nu aici (art. 132 alin. (2)). D112 ia numai contractele de arendă din \
                 Salariați"
            ));
        }
        if month.is_year_end() && month.year() > LAST_REDUCED_YEAR {
            let micro = rows.iter().any(|r| r.code == MICRO && r.taken);
            if micro {
                notices.push(format!(
                    "Impozitul micro al trimestrului IV se declară și se plătește până la \
                     25.01.{} (art. 56 alin. (1) din Codul fiscal). Validatorul ANAF din \
                     14.09.2026 cerea încă 25 iunie: dacă respinge fișierul, actualizați \
                     DUKIntegrator.",
                    month.year() + 1
                ));
            }
        }
        Ok(Declaration100 {
            month,
            due: due_date(month)?,
            rows,
            notices,
        })
    }

    /// Keeps what the user wrote over the proposals: only the rows that differ from them.
    pub fn save_declaration_100(
        &mut self,
        actor: &Actor,
        month: Month,
        rows: &[Obligation],
    ) -> Result<()> {
        if rows.len() > 500 {
            return Err(Error::TooLarge);
        }
        let proposed = self.proposed_obligations(month)?;
        let mut kept: Vec<Obligation> = Vec::new();
        for row in checked(month, rows)? {
            let kind = kind_of(row.code, month)?;
            let amount = proposed.get(&row.code).copied().unwrap_or_default();
            let as_proposed = row.due_amount == amount
                && row.taken != amount.is_zero()
                && row.deductible.is_zero()
                && row.bonus.is_zero()
                && row.due == Some(due_of(&kind, month)?);
            if !as_proposed {
                kept.push(Obligation {
                    name: String::new(),
                    ..row
                });
            }
        }
        // A proposal that was taken out stays out.
        for code in proposed.keys() {
            if kind_of(*code, month).is_ok() && !rows.iter().any(|r| r.code == *code) {
                kept.push(Obligation {
                    code: *code,
                    due: Some(due_of(&kind_of(*code, month)?, month)?),
                    ..Obligation::default()
                });
            }
        }
        let text = serde_json::to_string(&kept).map_err(|_| Error::TooLarge)?;
        let tx = self.write()?;
        put_setting(&tx, &setting_of(month), &text)?;
        log(&tx, actor, "declarația 100", &month.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// `Actualizare date`: the books again, without what the user wrote.
    pub fn refresh_declaration_100(&mut self, actor: &Actor, month: Month) -> Result<()> {
        let tx = self.write()?;
        if !self.typed_obligations(month)?.is_empty() {
            actor.confirm(format!(
                "Actualizarea înlocuiește sumele scrise de dvs. în declarația 100 pentru {} cu \
                 cele din contabilitate. Continuați?",
                month.title()
            ))?;
        }
        tx.execute("DELETE FROM setting WHERE key = ?1", [setting_of(month)])?;
        log(&tx, actor, "actualizare D100", &month.to_string())?;
        tx.commit()?;
        Ok(())
    }
}

/// The rows of a return with their due days, each obligation once.
fn checked(month: Month, rows: &[Obligation]) -> Result<Vec<Obligation>> {
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for row in rows {
        let kind = kind_of(row.code, month)?;
        let due = match row.due {
            Some(day) => day,
            None => due_of(&kind, month)?,
        };
        kind.check_day(month, due)?;
        kind.settle(month, row.due_amount, row.deductible, row.bonus)?;
        let day = if kind.repeats() { Some(due) } else { None };
        if !seen.insert((row.code, day)) {
            return Err(Error::Rule(format!(
                "Obligația {} apare de două ori{}",
                row.code,
                if kind.repeats() {
                    " cu aceeași scadență"
                } else {
                    ""
                }
            )));
        }
        result.push(Obligation {
            due: Some(due),
            ..row.clone()
        });
    }
    Ok(result)
}

/// The XML of declaration 100 (schema `mfp:anaf:dgti:d100:declaratie:v2`).
pub fn declaration_100_xml(
    company: &Company,
    signer: &Representative,
    month: Month,
    rows: &[Obligation],
) -> Result<Vec<u8>> {
    declarant(company, signer)?;
    Ok(declaration_100_draft(company, signer, month, rows)?.into_bytes())
}

/// The return also without an address and the names of who signs: they can be typed in ANAF's
/// form.
pub(crate) fn declaration_100_draft(
    company: &Company,
    signer: &Representative,
    month: Month,
    rows: &[Obligation],
) -> Result<String> {
    let taken: Vec<Obligation> = rows.iter().filter(|r| r.taken).cloned().collect();
    if taken.is_empty() {
        return Err(Error::Refused("Nu este preluată nicio obligație"));
    }
    let lei = |m: Money| (m.bani() / 100).to_string();
    let mut total = Money::ZERO;
    let mut lines = Vec::new();
    for row in checked(month, &taken)? {
        let kind = kind_of(row.code, month)?;
        let due = row.due.ok_or(Error::InvalidPeriod)?;
        let (payable, back) = kind.settle(month, row.due_amount, row.deductible, row.bonus)?;
        total += row.due_amount + row.deductible + row.bonus + payable + back;
        let mut attributes = vec![
            ("cod_oblig", row.code.to_string()),
            ("cod_bugetar", kind.budget.clone()),
            ("scadenta", due.format("%d.%m.%Y").to_string()),
            (
                "nr_evid",
                payment_reference(&row.code.to_string(), month, due),
            ),
            ("suma_dat", lei(row.due_amount)),
            ("suma_plata", lei(payable)),
        ];
        for (name, amount) in [
            ("suma_ded", row.deductible),
            ("suma_redu", row.bonus),
            ("suma_rest", back),
        ] {
            if !amount.is_zero() {
                attributes.push((name, lei(amount)));
            }
        }
        if let Some(rate) = kind.rate(month, row.rate) {
            attributes.push(("cota", rate));
        }
        lines.push(attributes);
    }
    let mut xml = Writer::new();
    xml.open(
        "declaratie100",
        &[
            ("xmlns", "mfp:anaf:dgti:d100:declaratie:v2".to_owned()),
            ("luna", month.first_day().month().to_string()),
            ("an", month.year().to_string()),
            ("d_anulare", "0".to_owned()),
            ("nume_declar", signer.name.clone()),
            ("prenume_declar", signer.first_name.clone()),
            ("functie_declar", signer.function.clone()),
            ("cui", company.tax_code.clone()),
            ("den", company.name.clone()),
            ("adresa", full_address(company)),
            ("totalPlata_A", lei(total)),
        ],
    );
    for attributes in &lines {
        xml.empty("obligatie", attributes);
    }
    Ok(xml.finish())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn month(text: &str) -> Month {
        text.parse().unwrap()
    }

    #[test]
    fn every_line_of_the_nomenclature_is_read() {
        let lines = NOMENCLATURE.lines().filter(|l| !l.starts_with('#')).count();
        let codes: BTreeSet<u32> = nomenclature().map(|k| k.code).collect();
        assert_eq!((lines, codes.len()), (103, 103));
        assert!(nomenclature().all(|k| k.budget.len() == 10 && !k.name.is_empty()));
    }

    /// The due days that ANAF's document gives and its validator of 14.09.2026 accepts. Only
    /// the micro tax of the last quarter of 2026 follows art. 56 (1) and not the validator.
    #[test]
    fn due_days_follow_the_obligation() {
        for (code, period, due) in [
            (103, "2026-03", "2026-04-25"),
            (103, "2026-12", "2026-12-25"),
            (121, "2025-12", "2026-06-25"),
            (121, "2026-12", "2027-01-25"),
            (150, "2026-12", "2027-01-25"),
            (450, "2026-09", "2026-11-25"),
            (750, "2026-12", "2026-12-25"),
            (780, "2026-03", "2026-07-29"),
            (780, "2028-03", "2028-07-28"),
            (117, "2026-12", "2027-03-25"),
            (116, "2026-12", "2027-06-25"),
            (115, "2026-12", "2027-03-25"),
            (115, "2025-12", "2026-06-25"),
            (706, "2026-12", "2027-06-30"),
            (709, "2025-12", "2026-06-25"),
            (701, "2026-05", "2026-06-30"),
            (714, "2026-01", "2026-03-30"),
        ] {
            let kind = kind_of(code, month(period)).unwrap();
            let expected: NaiveDate = due.parse().unwrap();
            assert_eq!(due_of(&kind, month(period)).unwrap(), expected, "{code}");
        }
        for (code, period) in [
            (103, "2026-02"),
            (702, "2025-12"),
            (704, "2026-07"),
            (999, "2026-03"),
        ] {
            assert!(kind_of(code, month(period)).is_err(), "{code} {period}");
        }
    }
}
