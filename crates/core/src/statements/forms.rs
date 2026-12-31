//! The rows of forms 10, 20, 30 and 40, read from the data files of the order, and the
//! formulas that fill them.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// The year of the only order whose forms are built in.
pub const ORDER_YEAR: i32 = 2025;
pub const ORDER: &str = "OMF nr. 2036/23.12.2025";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntityType {
    Micro,
    Small,
    /// Medium and large entities.
    Large,
}

impl EntityType {
    pub const fn code(self) -> &'static str {
        match self {
            EntityType::Micro => "micro",
            EntityType::Small => "small",
            EntityType::Large => "large",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "micro" => Some(EntityType::Micro),
            "small" => Some(EntityType::Small),
            "large" => Some(EntityType::Large),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            EntityType::Micro => "Microentitate",
            EntityType::Small => "Entitate mică",
            EntityType::Large => "Entitate mijlocie sau mare",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum FormCode {
    F10,
    F20,
    F30,
    F40,
    /// The tables of the explanatory notes, by the number of the note.
    N1,
    N2,
    N3,
    N4,
    N5,
    N9,
}

impl FormCode {
    /// The forms that go to ANAF.
    pub const ALL: [FormCode; 4] = [FormCode::F10, FormCode::F20, FormCode::F30, FormCode::F40];

    pub const fn code(self) -> &'static str {
        match self {
            FormCode::F10 => "F10",
            FormCode::F20 => "F20",
            FormCode::F30 => "F30",
            FormCode::F40 => "F40",
            FormCode::N1 => "N1",
            FormCode::N2 => "N2",
            FormCode::N3 => "N3",
            FormCode::N4 => "N4",
            FormCode::N5 => "N5",
            FormCode::N9 => "N9",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            FormCode::F10 => "10 Bilanț",
            FormCode::F20 => "20 Cont de profit și pierdere",
            FormCode::F30 => "30 Date informative",
            FormCode::F40 => "40 Situația activelor imobilizate",
            FormCode::N1 => "Nota 1. Active imobilizate",
            FormCode::N2 => "Nota 2. Provizioane și ajustări",
            FormCode::N3 => "Nota 3. Repartizarea profitului",
            FormCode::N4 => "Nota 4. Analiza rezultatului din exploatare",
            FormCode::N5 => "Nota 5. Situația creanțelor și datoriilor",
            FormCode::N9 => "Nota 9. Indicatori financiari",
        }
    }

    pub(crate) fn source(self, entity: EntityType) -> &'static str {
        macro_rules! data {
            ($name:literal) => {
                include_str!(concat!("../../data/statements/", $name, ".tsv"))
            };
        }
        match (self, entity) {
            (FormCode::F10, EntityType::Large) => data!("2025-f10-full"),
            (FormCode::F10, _) => data!("2025-f10-short"),
            (FormCode::F20, EntityType::Micro) => data!("2025-f20-micro"),
            (FormCode::F20, _) => data!("2025-f20-full"),
            (FormCode::F30, EntityType::Micro) => data!("2025-f30-micro"),
            (FormCode::F30, _) => data!("2025-f30-full"),
            (FormCode::F40, _) => data!("2025-f40"),
            // Its rows are the assets of the register.
            (FormCode::N1, _) => "",
            (FormCode::N2, _) => data!("note-2"),
            (FormCode::N3, _) => data!("note-3"),
            (FormCode::N4, _) => data!("note-4"),
            (FormCode::N5, _) => data!("note-5"),
            (FormCode::N9, _) => data!("note-9"),
        }
    }
}

/// How an account enters a formula.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tip {
    /// The debit balances.
    Debit,
    /// The credit balances.
    Credit,
    /// Debit minus credit, for price differences that have either sign.
    Net,
    /// The credit turnover. For income without the closing entries, less its debit.
    Income,
    /// The debit turnover. For expenses without the closing entries, less its credit.
    Expense,
}

/// What `d` and `c` mean. As in the reference program the letters are the same everywhere: a balance for a
/// balance sheet account, the turnover for income and expenses and in the columns of
/// increases and decreases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reading {
    Balance,
    Turnover,
}

impl Tip {
    fn parse(text: &str, account: &str, reading: Reading) -> Option<Self> {
        let turnover = reading == Reading::Turnover || account.starts_with(['6', '7']);
        Some(match (text, turnover) {
            ("d", false) => Tip::Debit,
            ("c", false) => Tip::Credit,
            ("n", false) => Tip::Net,
            ("d" | "ch", true) => Tip::Expense,
            ("c" | "v", true) => Tip::Income,
            _ => return None,
        })
    }

    const fn code(self) -> &'static str {
        match self {
            Tip::Debit => "d",
            Tip::Credit => "c",
            Tip::Net => "n",
            Tip::Income => "v",
            Tip::Expense => "ch",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Operand {
    /// `401,c`. `4428g` is the deferred VAT inside the goods kept at sale price.
    Account(String, Tip),
    /// The code of a row.
    Row(String),
    Number(i64),
}

/// The printed numbers of the rows of a form: row 301 of form 10 is printed as 6a.
#[derive(Debug, Clone, Default)]
pub(crate) struct Numbers(Vec<(String, String)>);

impl Numbers {
    pub(crate) fn of(rows: &[Definition]) -> Self {
        Numbers(
            rows.iter()
                .map(|r| (r.code.clone(), r.number.clone()))
                .collect(),
        )
    }

    pub(crate) fn number<'a>(&'a self, code: &'a str) -> &'a str {
        let found = self.0.iter().find(|(c, _)| c == code);
        found.map_or(code, |(_, number)| number)
    }

    /// A row by its printed number, else by its code: `r9`, `r6a` and `r009`.
    fn code(&self, written: &str) -> Option<&str> {
        let by = |pick: fn(&(String, String)) -> &str| {
            let found = self.0.iter().find(|&row| pick(row) == written);
            found.map(|(code, _)| code.as_str())
        };
        by(|r| &r.1).or_else(|| by(|r| &r.0))
    }
}

/// The name that the reference program gives to the deferred VAT of the goods.
const GOODS_VAT: &str = "4428.M";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Formula {
    /// Only a positive result counts, as for the profit and loss rows.
    pub positive: bool,
    pub terms: Vec<(i64, Operand)>,
}

impl Formula {
    /// Reads `(5112, d) + (512, d) - r9`, `max(r1 - r2, 0)` and the shorter way of the data
    /// files, `5112,d + r009` and `max0 r001 - r002`.
    pub(crate) fn parse(text: &str, numbers: &Numbers, reading: Reading) -> Result<Self> {
        let mut reader = Reader {
            whole: text.trim(),
            rest: text.trim(),
            numbers,
            reading,
        };
        let mut formula = Formula::default();
        if reader.rest.is_empty() {
            return Ok(formula);
        }
        if let Some(rest) = reader.rest.strip_prefix("max0 ") {
            formula.positive = true;
            reader.rest = rest;
            reader.sum(1, &mut formula.terms)?;
        } else if let Some(rest) = word(reader.rest, "max") {
            formula.positive = true;
            reader.rest = rest;
            reader.expect('(')?;
            reader.sum(1, &mut formula.terms)?;
            reader.expect(',')?;
            reader.expect('0')?;
            reader.expect(')')?;
        } else {
            reader.sum(1, &mut formula.terms)?;
        }
        reader.skip();
        if reader.rest.is_empty() {
            Ok(formula)
        } else {
            Err(reader.wrong(&format!("nu înțeleg „{}”", reader.rest)))
        }
    }

    /// As the reference program writes it, with the printed numbers of the rows.
    pub(crate) fn show(&self, numbers: &Numbers) -> String {
        let mut text = String::new();
        let mut add = |sign: i64, operand: &str| {
            text.push_str(match (sign < 0, text.is_empty()) {
                (false, true) => "",
                (true, true) => "- ",
                (false, false) => " + ",
                (true, false) => " - ",
            });
            text.push_str(operand);
        };
        for (sign, operand) in &self.terms {
            match operand {
                Operand::Account(account, tip) => {
                    let account = if account.ends_with('g') {
                        GOODS_VAT
                    } else {
                        account
                    };
                    match tip {
                        Tip::Debit | Tip::Expense => add(*sign, &format!("({account}, d)")),
                        Tip::Credit | Tip::Income => add(*sign, &format!("({account}, c)")),
                        Tip::Net => {
                            add(*sign, &format!("({account}, d)"));
                            add(-sign, &format!("({account}, c)"));
                        }
                    }
                }
                Operand::Row(code) => add(*sign, &format!("r{}", numbers.number(code))),
                Operand::Number(number) => add(*sign, &number.to_string()),
            }
        }
        if self.positive {
            format!("max({text}, 0)")
        } else {
            text
        }
    }

    /// As the books keep it: the codes of the rows stay when their printed numbers change.
    pub(crate) fn kept(&self) -> String {
        let mut text = if self.positive { "max0 " } else { "" }.to_owned();
        for (at, (sign, operand)) in self.terms.iter().enumerate() {
            text.push_str(match (*sign < 0, at) {
                (false, 0) => "",
                (true, 0) => "- ",
                (false, _) => " + ",
                (true, _) => " - ",
            });
            match operand {
                Operand::Account(account, tip) => {
                    text.push_str(&format!("{account},{}", tip.code()));
                }
                Operand::Row(code) => text.push_str(&format!("r{code}")),
                Operand::Number(number) => text.push_str(&number.to_string()),
            }
        }
        text
    }

    /// Whether the formula only adds other rows, as a total does.
    pub(crate) fn is_total(&self) -> bool {
        let row = |(_, operand): &(i64, Operand)| matches!(operand, Operand::Row(_));
        !self.terms.is_empty() && self.terms.iter().all(row)
    }

    /// Accounts are added exactly and rounded once; rows are already whole lei. Empty when
    /// nothing in the formula is known.
    pub(crate) fn evaluate(
        &self,
        figures: Option<&Figures>,
        mut row: impl FnMut(&str) -> Result<Option<i64>>,
    ) -> Result<Option<i64>> {
        let (mut bani, mut whole, mut known) = (0, 0, false);
        for (sign, operand) in &self.terms {
            match operand {
                Operand::Account(account, tip) => {
                    if let Some(figures) = figures {
                        bani += sign * figures.amount(account, *tip);
                        known = true;
                    }
                }
                Operand::Row(code) => {
                    if let Some(value) = row(code)? {
                        whole += sign * value;
                        known = true;
                    }
                }
                Operand::Number(number) => {
                    whole += sign * number;
                    known = true;
                }
            }
        }
        Ok(known.then(|| {
            let sum = lei(bani) + whole;
            if self.positive { sum.max(0) } else { sum }
        }))
    }
}

/// What follows a word at the start of the text, in capitals or not.
fn word<'a>(text: &'a str, wanted: &str) -> Option<&'a str> {
    let (start, rest) = text.split_at_checked(wanted.len())?;
    let ends = !rest.starts_with(|c: char| c.is_ascii_alphanumeric());
    (start.eq_ignore_ascii_case(wanted) && ends).then_some(rest)
}

/// Reads a formula from left to right.
struct Reader<'a> {
    whole: &'a str,
    rest: &'a str,
    numbers: &'a Numbers,
    reading: Reading,
}

impl<'a> Reader<'a> {
    fn wrong(&self, why: &str) -> Error {
        Error::Rule(format!("Formula „{}” este greșită: {why}.", self.whole))
    }

    fn skip(&mut self) {
        self.rest = self.rest.trim_start();
    }

    fn take(&mut self, wanted: char) -> bool {
        self.skip();
        match self.rest.strip_prefix(wanted) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn expect(&mut self, wanted: char) -> Result<()> {
        if self.take(wanted) {
            Ok(())
        } else {
            Err(self.wrong(&format!("lipsește „{wanted}”")))
        }
    }

    /// Letters, digits and the dots of an analytic account.
    fn name(&mut self) -> &'a str {
        self.skip();
        let end = self
            .rest
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '.')
            .unwrap_or(self.rest.len());
        let (name, rest) = self.rest.split_at(end);
        self.rest = rest;
        name
    }

    fn sum(&mut self, outer: i64, terms: &mut Vec<(i64, Operand)>) -> Result<()> {
        let mut sign = if self.take('-') { -outer } else { outer };
        loop {
            self.term(sign, terms)?;
            sign = if self.take('+') {
                outer
            } else if self.take('-') {
                -outer
            } else {
                return Ok(());
            };
        }
    }

    fn term(&mut self, sign: i64, terms: &mut Vec<(i64, Operand)>) -> Result<()> {
        if self.take('(') {
            // `(401, c)` is an account, and `(r1 + r2)` a sum.
            let start = self.rest;
            let name = self.name();
            self.skip();
            if self.rest.starts_with(',') {
                self.rest = start;
                let operand = self.account()?;
                self.expect(')')?;
                terms.push((sign, operand));
                return Ok(());
            }
            if is_account(name) && self.rest.starts_with(')') {
                return Err(self.wrong(&format!(
                    "contul {name} are nevoie de litera d sau c, de exemplu ({name}, d)"
                )));
            }
            self.rest = start;
            self.sum(sign, terms)?;
            return self.expect(')');
        }
        let start = self.rest;
        let name = self.name();
        if let Some(row) = name.strip_prefix(['r', 'R']) {
            let row = row.to_ascii_lowercase();
            let code = self.numbers.code(&row).ok_or_else(|| {
                self.wrong(&format!(
                    "rândul {row} nu există. „Actualizare formule” readuce formulele standard"
                ))
            })?;
            terms.push((sign, Operand::Row(code.to_owned())));
            return Ok(());
        }
        self.skip();
        // In `max(r1 + 100, 0)` the comma belongs to the word in front.
        let letter = self.rest.strip_prefix(',').map(str::trim_start);
        if letter.is_some_and(|l| l.starts_with(|c: char| c.is_ascii_alphabetic())) {
            self.rest = start;
            let operand = self.account()?;
            terms.push((sign, operand));
            return Ok(());
        }
        let number = name.parse().ok().filter(|n| (0..=MOST).contains(n));
        let number = number.ok_or_else(|| {
            self.wrong(if name.is_empty() {
                "lipsește un cont, un rând sau o sumă"
            } else {
                "sumele se scriu în lei întregi, iar conturile cu d sau c, de exemplu (401, c)"
            })
        })?;
        terms.push((sign, Operand::Number(number)));
        Ok(())
    }

    /// `401, c`
    fn account(&mut self) -> Result<Operand> {
        let account = self.name();
        self.expect(',')?;
        let tip = self.name().to_ascii_lowercase();
        if account.eq_ignore_ascii_case(GOODS_VAT) {
            return self.tip(&tip, "4428g");
        }
        if !is_account(account.strip_suffix('g').unwrap_or(account)) {
            return Err(self.wrong(&format!("„{account}” nu este un cont")));
        }
        self.tip(&tip, account)
    }

    fn tip(&self, tip: &str, account: &str) -> Result<Operand> {
        let tip = Tip::parse(tip, account, self.reading)
            .ok_or_else(|| self.wrong(&format!("după contul {account} se scrie d sau c")))?;
        Ok(Operand::Account(account.to_owned(), tip))
    }
}

/// The largest whole number that a formula and a typed cell take.
pub(crate) const MOST: i64 = 999_999_999_999_999;

fn is_account(text: &str) -> bool {
    text.parse::<crate::account::Symbol>().is_ok()
}

/// A title above a row, with the titles of the columns when they change there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Heading {
    pub text: String,
    pub columns: Vec<String>,
}

/// One row of a form as its data file gives it.
#[derive(Debug, Clone)]
pub(crate) struct Definition {
    pub code: String,
    /// The printed row number.
    pub number: String,
    /// The columns that the row has, for example `12`.
    pub columns: String,
    pub formula: String,
    pub label: String,
    pub above: Vec<Heading>,
    /// The page of the form, from zero.
    pub page: usize,
}

impl Definition {
    pub(crate) fn has(&self, column: usize) -> bool {
        self.columns.as_bytes().contains(&(b'1' + column as u8))
    }
}

/// The pages of a form, with the titles of their columns, and its rows.
pub(crate) fn layout(form: FormCode, entity: EntityType) -> (Vec<Heading>, Vec<Definition>) {
    let (mut pages, mut rows, mut above) = (Vec::new(), Vec::new(), Vec::new());
    for line in form.source(entity).lines().filter(|l| !l.starts_with('#')) {
        let mut fields = line.split('\t').map(str::to_owned);
        let first = fields.next().unwrap_or_default();
        if matches!(first.as_str(), "=" | "-") {
            let heading = Heading {
                text: fields.next().unwrap_or_default(),
                columns: fields.collect(),
            };
            if first == "=" {
                pages.push(heading);
            } else {
                above.push(heading);
            }
            continue;
        }
        let mut field = || fields.next().unwrap_or_default();
        rows.push(Definition {
            code: first,
            number: field(),
            columns: field(),
            formula: field(),
            label: field(),
            above: std::mem::take(&mut above),
            page: pages.len().saturating_sub(1),
        });
    }
    (pages, rows)
}

/// The standard formulas of a row: one for all its columns, or in form 40 one for the
/// balance at the start, the increases, the decreases and the balance at the end. The last
/// one is empty there, because the form asks for the first three added up.
pub(crate) fn standard(form: FormCode, row: &Definition) -> Vec<(String, Reading)> {
    let kind = row.formula.split_once(' ').unwrap_or_default();
    match form {
        FormCode::F40 | FormCode::N2 => {
            let of = |tip: &str| match kind {
                ("T", rows) => rows.to_owned(),
                (_, accounts) => accounts
                    .split(" + ")
                    .map(|a| format!("{a},{tip}"))
                    .collect::<Vec<_>>()
                    .join(" + "),
            };
            // Gross values grow on the debit, depreciation and provisions on the credit.
            let (up, down) = if kind.0 == "G" {
                ("d", "c")
            } else {
                ("c", "d")
            };
            vec![
                (of(up), Reading::Balance),
                (of(up), Reading::Turnover),
                (of(down), Reading::Turnover),
                (String::new(), Reading::Balance),
            ]
        }
        FormCode::N5 => vec![(kind.1.to_owned(), Reading::Balance)],
        // Overdue payments are typed, and some rows are counted by the program.
        _ if row.formula.starts_with('@') => Vec::new(),
        _ => vec![(row.formula.clone(), Reading::Balance)],
    }
}

/// Account figures of one moment or one period, in bani.
#[derive(Debug, Clone, Default)]
pub(crate) struct Figures {
    /// Debit minus credit per synthetic account, and per analytic for 4428.
    pub net: BTreeMap<String, i64>,
    /// The credit turnover per synthetic account; for income without the closing entries.
    pub income: BTreeMap<String, i64>,
    pub expense: BTreeMap<String, i64>,
    /// The same three of each account as it was booked, for formulas with analytics.
    pub booked: BTreeMap<String, [i64; 3]>,
}

/// The key under which the deferred VAT of goods at sale price is kept apart.
pub(crate) const RETAIL_VAT: &str = "!4428";

impl Figures {
    pub(crate) fn amount(&self, account: &str, tip: Tip) -> i64 {
        let side = |value: i64| match tip {
            Tip::Debit => value.max(0),
            Tip::Credit => (-value).max(0),
            _ => value,
        };
        if account.contains('.') {
            let at = match tip {
                Tip::Income => 1,
                Tip::Expense => 2,
                _ => 0,
            };
            let below = |symbol: &str| {
                let rest = symbol.strip_prefix(account);
                rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
            };
            return self
                .booked
                .range(account.to_owned()..)
                .take_while(|(symbol, _)| symbol.starts_with(account))
                .filter(|(symbol, _)| below(symbol))
                .map(|(_, values)| side(values[at]))
                .sum();
        }
        let (map, key) = match (tip, account.strip_suffix('g')) {
            (_, Some(_)) => (&self.net, RETAIL_VAT),
            (Tip::Income, None) => (&self.income, account),
            (Tip::Expense, None) => (&self.expense, account),
            (_, None) => (&self.net, account),
        };
        map.range(key.to_owned()..)
            .take_while(|(symbol, _)| symbol.starts_with(key))
            .map(|(_, &value)| side(value))
            .sum()
    }
}

/// Whole lei, half away from zero.
pub(crate) fn lei(bani: i64) -> i64 {
    (bani + bani.signum() * 50) / 100
}

/// The values of one column of a form. Typed values replace computed ones, and the rows
/// that add them up follow.
pub(crate) struct Column<'a> {
    pub formulas: HashMap<&'a str, &'a Formula>,
    pub figures: Option<&'a Figures>,
    pub typed: HashMap<&'a str, i64>,
    values: HashMap<&'a str, Option<i64>>,
    open: Vec<&'a str>,
}

impl<'a> Column<'a> {
    pub(crate) fn new(
        formulas: HashMap<&'a str, &'a Formula>,
        figures: Option<&'a Figures>,
        typed: HashMap<&'a str, i64>,
    ) -> Self {
        Column {
            formulas,
            figures,
            typed,
            values: HashMap::new(),
            open: Vec::new(),
        }
    }

    /// Empty when the row has no formula, or its accounts have no figures.
    pub(crate) fn value(&mut self, code: &'a str) -> Result<Option<i64>> {
        if let Some(&value) = self.typed.get(code) {
            return Ok(Some(value));
        }
        if let Some(&value) = self.values.get(code) {
            return Ok(value);
        }
        let Some(&formula) = self.formulas.get(code).filter(|f| !f.terms.is_empty()) else {
            return Ok(None);
        };
        if self.open.contains(&code) {
            return Err(needs_itself(code));
        }
        self.open.push(code);
        // The formula lives as long as the column, so its rows can be followed.
        let mut below = HashMap::new();
        for (_, operand) in &formula.terms {
            if let Operand::Row(row) = operand {
                below.insert(row.as_str(), self.value(row)?);
            }
        }
        let value = formula.evaluate(self.figures, |row| Ok(below.get(row).copied().flatten()))?;
        self.open.pop();
        self.values.insert(code, value);
        Ok(value)
    }
}

pub(crate) fn needs_itself(code: &str) -> Error {
    Error::Rule(format!(
        "Formula rândului {} depinde de ea însăși",
        code.trim_start_matches('0')
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const SIZES: [EntityType; 3] = [EntityType::Micro, EntityType::Small, EntityType::Large];

    fn formulas(form: FormCode, entity: EntityType) -> Vec<(Definition, Vec<Formula>)> {
        let (_, rows) = layout(form, entity);
        let numbers = Numbers::of(&rows);
        rows.into_iter()
            .map(|row| {
                let read = |(text, reading): (String, Reading)| {
                    Formula::parse(&text, &numbers, reading)
                        .unwrap_or_else(|e| panic!("{form:?} {} {e}", row.code))
                };
                let formulas = standard(form, &row).into_iter().map(read).collect();
                (row, formulas)
            })
            .collect()
    }

    #[test]
    fn every_data_file_parses_and_its_row_references_exist() {
        for entity in SIZES {
            for form in FormCode::ALL.into_iter().chain([
                FormCode::N2,
                FormCode::N3,
                FormCode::N4,
                FormCode::N5,
            ]) {
                let rows = formulas(form, entity);
                assert!(rows.len() > 5, "{form:?} {entity:?}");
                for (row, _) in &rows {
                    assert!(!row.label.is_empty() && !row.columns.is_empty());
                }
            }
        }
        let count = |form, entity| layout(form, entity).1.len();
        assert_eq!(count(FormCode::F10, EntityType::Micro), 51);
        assert_eq!(count(FormCode::F10, EntityType::Large), 104);
        assert_eq!(count(FormCode::F20, EntityType::Micro), 13);
        assert_eq!(count(FormCode::F20, EntityType::Small), 84);
        assert_eq!(count(FormCode::F30, EntityType::Micro), 266);
        assert_eq!(count(FormCode::F30, EntityType::Large), 195);
        assert_eq!(count(FormCode::F40, EntityType::Micro), 53);
        assert_eq!(layout(FormCode::F30, EntityType::Micro).0.len(), 5);
    }

    /// The names of the rows list the accounts, so they must not say less than the formula.
    #[test]
    fn the_name_of_a_row_has_the_accounts_of_its_formula() {
        for entity in SIZES {
            for form in FormCode::ALL {
                let mut above = String::new();
                for (row, formulas) in formulas(form, entity) {
                    if let Some(heading) = row.above.last() {
                        above.clone_from(&heading.text);
                    }
                    for (_, operand) in formulas.iter().flat_map(|f| &f.terms) {
                        let Operand::Account(account, _) = operand else {
                            continue;
                        };
                        let account = account.trim_end_matches('g');
                        // A list may name the group of the account.
                        let named = (3..=account.len()).any(|n| {
                            row.label.contains(&account[..n]) || above.contains(&account[..n])
                        });
                        // An overdraft, and parts whose accounts the row above them names.
                        let said = account == "512"
                            || row.label.starts_with("- în ")
                            || row.label == "- deținut de persoane fizice";
                        assert!(
                            named || said,
                            "{form:?} {entity:?} rd. {}: {account} nu este în „{}”",
                            row.number,
                            row.label
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn no_account_side_is_counted_twice_in_a_balance_sheet() {
        for (form, entity) in [
            (FormCode::F10, EntityType::Micro),
            (FormCode::F10, EntityType::Large),
            (FormCode::N5, EntityType::Large),
        ] {
            let mut seen: Vec<(String, Tip)> = Vec::new();
            for (_, formulas) in formulas(form, entity) {
                for (_, operand) in formulas.into_iter().flat_map(|f| f.terms) {
                    let Operand::Account(account, tip) = operand else {
                        continue;
                    };
                    // `4428g` is a part of the warehouses, kept apart from account 4428.
                    let clash = seen.iter().any(|(other, side)| {
                        *side == tip
                            && other.ends_with('g') == account.ends_with('g')
                            && (other.starts_with(&account) || account.starts_with(other.as_str()))
                    });
                    assert!(
                        !clash,
                        "{form:?} {entity:?}: {account} {tip:?} appears twice"
                    );
                    seen.push((account, tip));
                }
            }
        }
    }

    fn sheet() -> Numbers {
        Numbers::of(&layout(FormCode::F10, EntityType::Micro).1)
    }

    #[test]
    fn the_syntax_of_saga_and_the_shorter_one_read_the_same() {
        let numbers = sheet();
        let read = |text: &str| Formula::parse(text, &numbers, Reading::Balance).unwrap();
        // Rows 14 and 8 of the balance sheet as the reference program shows them, and a profit row.
        for (reference, kept) in [
            (
                "r9 + r11 - r13 - r20 - r23 - r26",
                "r009 + r011 - r013 - r020 - r023 - r026",
            ),
            (
                "(5112,d)+(512,d)-(512, c)+(531,d)",
                "5112,d + 512,d - 512,c + 531,d",
            ),
            ("max(r1 + r2 - r6a, 0)", "max0 r001 + r002 - r301"),
            ("max(r1 + 100, 0)", "max0 r001 + 100"),
            ("(701, c) - (709, d)", "701,v - 709,ch"),
            ("- (4428.M,c) - (491, C)", "- 4428g,c - 491,c"),
            ("(4111.00001, d) + 150", "4111.00001,d + 150"),
        ] {
            let formula = read(reference);
            assert_eq!(formula.kept(), kept, "{reference}");
            assert_eq!(read(kept), formula, "{kept}");
            assert_eq!(read(&formula.show(&numbers)), formula, "{reference}");
        }
        assert_eq!(
            read("r009 + 5112,d").show(&numbers),
            "r9 + (5112, d)",
            "the printed number, without zeros in front"
        );
        // A difference of either sign is written with both of its sides.
        assert_eq!(read("308,n").show(&numbers), "(308, d) - (308, c)");
        assert_eq!(read("r4 - (r5 - r6)").kept(), "r004 - r005 + r006");
        // In the columns of increases and decreases the letters mean turnover.
        let moved = Formula::parse("(2131, d)", &numbers, Reading::Turnover).unwrap();
        assert_eq!(moved.kept(), "2131,ch");
        assert_eq!(moved.show(&numbers), "(2131, d)");
        assert_eq!(read(""), Formula::default());
    }

    #[test]
    fn a_wrong_formula_says_what_is_wrong() {
        let numbers = sheet();
        for (text, why) in [
            ("(401)", "contul 401 are nevoie de litera d sau c"),
            ("401", ""),
            ("401,x", "se scrie d sau c"),
            ("(401, v)", "se scrie d sau c"),
            ("r999", "rândul 999 nu există"),
            ("(401, c) +", "lipsește un cont, un rând sau o sumă"),
            ("+ (401, c)", "lipsește un cont, un rând sau o sumă"),
            ("(401, c) (404, c)", "nu înțeleg „(404, c)”"),
            ("(401, c", "lipsește „)”"),
            ("max(r1, 1)", "lipsește „0”"),
            ("(40, c)", "„40” nu este un cont"),
            ("12.5", "lei întregi"),
        ] {
            let read = Formula::parse(text, &numbers, Reading::Balance);
            match read {
                // A number alone is an amount in lei.
                Ok(formula) => assert_eq!((text, formula.kept().as_str()), ("401", "401")),
                Err(error) => {
                    let said = error.to_string();
                    assert!(said.contains(why) && said.contains(text), "{text}: {said}");
                }
            }
        }
    }

    #[test]
    fn rounding_is_half_away_from_zero() {
        assert_eq!([lei(149), lei(150), lei(-150), lei(-49)], [1, 2, -2, 0]);
    }

    #[test]
    fn an_analytic_is_read_from_what_was_booked() {
        let figures = Figures {
            net: BTreeMap::from([("401".to_owned(), -500)]),
            booked: BTreeMap::from([
                ("401.00001".to_owned(), [300, 0, 0]),
                ("401.00002".to_owned(), [-800, 0, 0]),
                ("401.000021".to_owned(), [-5, 0, 0]),
            ]),
            ..Figures::default()
        };
        assert_eq!(figures.amount("401", Tip::Credit), 500);
        assert_eq!(figures.amount("401.00001", Tip::Debit), 300);
        assert_eq!(figures.amount("401.00002", Tip::Credit), 800);
    }
}
