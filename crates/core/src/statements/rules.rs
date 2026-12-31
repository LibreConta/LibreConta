//! The correlations between the rows of the forms: the ones that ANAF checks in the yearly
//! statements, each with both amounts when it does not hold.

use serde::Serialize;

use super::forms::{self, Formula, Numbers, Operand};
use super::{EntityType, Form, FormCode, Row};
use crate::Result;

const RULES: &str = include_str!("../../data/statements/2025-rules.tsv");

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    /// The rule in short, with the printed numbers of the rows.
    pub rule: String,
    /// What is wrong, in plain words and with both amounts. Empty when the rule holds.
    pub detail: String,
    pub ok: bool,
}

/// `F10.013.2`: a form, a row and, when the rule names one, a column from zero.
#[derive(Debug, Clone, Copy)]
struct Cell<'a> {
    form: FormCode,
    code: &'a str,
    column: Option<usize>,
}

/// One side of a rule: cells with their signs, or nothing for zero.
type Side<'a> = Vec<(i64, Cell<'a>)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Order {
    Equal,
    AtLeast,
    AtMost,
}

fn side(text: &str) -> Option<Side<'_>> {
    let mut sign = 1;
    let mut cells = Vec::new();
    for word in text.split_whitespace() {
        match word {
            "+" => sign = 1,
            "-" => sign = -1,
            "0" => {}
            _ => {
                let mut parts = word.split('.');
                let form = parts.next()?;
                let form = FormCode::ALL.into_iter().find(|f| f.code() == form)?;
                let code = parts.next()?;
                let column = parts.next().map(str::parse::<usize>);
                let column = column.transpose().ok()?.map(|c| c - 1);
                cells.push((sign, Cell { form, code, column }));
            }
        }
    }
    Some(cells)
}

/// The rules of the data file for a size of entity.
fn listed(
    entity: EntityType,
) -> impl Iterator<Item = Option<(Side<'static>, Order, Side<'static>)>> {
    let size = match entity {
        EntityType::Micro => 'M',
        EntityType::Small => 'S',
        EntityType::Large => 'L',
    };
    RULES
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('\t'))
        .filter(move |(sizes, _)| sizes.contains(size))
        .map(|(_, rule)| {
            let (left, order, right) = [
                (" >= ", Order::AtLeast),
                (" <= ", Order::AtMost),
                (" = ", Order::Equal),
            ]
            .into_iter()
            .find_map(|(sign, order)| {
                let (left, right) = rule.split_once(sign)?;
                Some((left, order, right))
            })?;
            Some((side(left)?, order, side(right)?))
        })
}

/// Whole lei with the thousands apart, as the screen shows them.
pub(super) fn lei(value: i64) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut text = if value < 0 { "-" } else { "" }.to_owned();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(' ');
        }
        text.push(digit);
    }
    text
}

struct Rules<'a> {
    forms: &'a [Form],
    checks: Vec<Check>,
}

impl Rules<'_> {
    fn form(&self, code: FormCode) -> &Form {
        &self.forms[code as usize]
    }

    fn row(&self, form: FormCode, code: &str) -> Option<&Row> {
        self.form(form).rows.iter().find(|r| r.code == code)
    }

    /// The column of a cell when the rule is checked for the start (0) or the end (1).
    fn column(cell: &Cell<'_>, when: usize) -> usize {
        cell.column.unwrap_or(match (cell.form, when) {
            // The balance at the end stands in the fifth column of form 40.
            (FormCode::F40, 1) => 4,
            _ => when,
        })
    }

    fn sum(&self, side: &Side<'_>, when: usize) -> i64 {
        side.iter()
            .map(|(sign, cell)| {
                let column = Self::column(cell, when);
                sign * self.form(cell.form).value(cell.code, column)
            })
            .sum()
    }

    /// `F10 rd. 1 = F40 rd. 7 - 26 - 40`: the form is named when it changes.
    fn written(&self, side: &Side<'_>, before: Option<FormCode>) -> String {
        if side.is_empty() {
            return "0".to_owned();
        }
        let mut last = before;
        let mut text = String::new();
        for (at, (sign, cell)) in side.iter().enumerate() {
            text.push_str(match (at, *sign < 0) {
                (0, false) => "",
                (0, true) => "-",
                (_, false) => " + ",
                (_, true) => " - ",
            });
            if last != Some(cell.form) {
                text.push_str(&format!("{} rd. ", cell.form.code()));
            } else if at == 0 {
                text.push_str("rd. ");
            }
            last = Some(cell.form);
            text.push_str(
                self.row(cell.form, cell.code)
                    .map_or(cell.code, |r| &r.number),
            );
            if let Some(column) = cell.column {
                text.push_str(&format!(" (col. {})", column + 1));
            }
        }
        text
    }

    /// The name of a row without its lists of accounts and rows.
    fn named(&self, form: FormCode, code: &str) -> String {
        let Some(row) = self.row(form, code) else {
            return format!("{} rd. {code}", form.code());
        };
        let label = row.label.split(" (").next().unwrap_or(&row.label);
        let label = label.trim_start_matches("- ").trim_end_matches(':');
        format!("„{label}” ({} rd. {})", form.code(), row.number)
    }

    /// The title of a column as the screen has it.
    fn titled(&self, form: FormCode, code: &str, column: usize) -> String {
        let of = self.form(form);
        let page = self
            .row(form, code)
            .and_then(|row| of.pages.get(row.page))
            .map_or(&of.columns, |page| &page.columns);
        page.get(column)
            .map_or_else(|| format!("col. {}", column + 1), Clone::clone)
    }

    /// A side of a rule as the subject of a sentence, with its verb.
    fn told(&self, side: &Side<'_>) -> (String, &'static str) {
        match side[..] {
            [] => ("limita".to_owned(), "este"),
            [(1, cell)] => (self.named(cell.form, cell.code), "este"),
            _ => (self.written(side, None), "dă"),
        }
    }

    fn push(&mut self, rule: String, faults: &[String]) {
        self.checks.push(Check {
            rule,
            ok: faults.is_empty(),
            detail: faults.join(" "),
        });
    }

    fn compare(
        &self,
        left: &Side<'_>,
        order: Order,
        right: &Side<'_>,
        when: usize,
    ) -> Option<String> {
        let (l, r) = (self.sum(left, when), self.sum(right, when));
        let holds = match order {
            Order::Equal => l == r,
            Order::AtLeast => l >= r,
            Order::AtMost => l <= r,
        };
        if holds {
            return None;
        }
        let (_, first) = left.first()?;
        let title = self.titled(first.form, first.code, Self::column(first, when));
        let ((what, is), (other, gives)) = (self.told(left), self.told(right));
        let (l, r, apart) = (lei(l), lei(r), lei((l - r).abs()));
        Some(match order {
            Order::Equal => format!(
                "{title}: {what} {is} {l} lei, iar {other} {gives} {r} lei. Diferența este de \
                 {apart} lei."
            ),
            Order::AtLeast => format!(
                "{title}: {what} {is} {l} lei. Trebuie să fie cel puțin cât {other}, adică {r} lei."
            ),
            Order::AtMost => format!(
                "{title}: {what} {is} {l} lei. Trebuie să fie cel mult cât {other}, adică {r} lei."
            ),
        })
    }

    fn rule(&mut self, left: &Side<'_>, order: Order, right: &Side<'_>) {
        let sign = match order {
            Order::Equal => "=",
            Order::AtLeast => ">=",
            Order::AtMost => "<=",
        };
        let last = left.last().map(|(_, cell)| cell.form);
        let rule = format!(
            "{} {sign} {}",
            self.written(left, None),
            self.written(right, last)
        );
        let fixed = left.iter().chain(right).all(|(_, c)| c.column.is_some());
        let times = if fixed { 0..1 } else { 0..2 };
        let faults: Vec<String> = times
            .filter_map(|when| self.compare(left, order, right, when))
            .collect();
        self.push(rule, &faults);
    }

    /// The totals inside a form, by the standard formulas of their rows, on the amounts that
    /// the form shows: a typed total or a changed formula does not get by.
    fn totals(&mut self, form: FormCode, entity: EntityType) -> Result<()> {
        let (_, rows) = forms::layout(form, entity);
        let numbers = Numbers::of(&rows);
        for row in &rows {
            let Some((text, reading)) = forms::standard(form, row).into_iter().next() else {
                continue;
            };
            let formula = Formula::parse(&text, &numbers, reading)?;
            if !formula.is_total() {
                continue;
            }
            let shown = formula.show(&numbers);
            let mut faults = Vec::new();
            for column in 0..row.columns.len().max(5) {
                // Shares of the capital are no amounts, and the last balance has its own rule.
                let share = row.columns == "1234" && column % 2 == 1;
                if !row.has(column) || share || form == FormCode::F40 && column == 4 {
                    continue;
                }
                let own = self.form(form).value(&row.code, column);
                let sum: i64 = formula
                    .terms
                    .iter()
                    .map(|(sign, operand)| match operand {
                        Operand::Row(code) => sign * self.form(form).value(code, column),
                        _ => 0,
                    })
                    .sum();
                let sum = if formula.positive { sum.max(0) } else { sum };
                if own != sum {
                    faults.push(format!(
                        "{}: {} este {} lei, iar rândurile dau {} lei. Diferența este de {} lei.",
                        self.titled(form, &row.code, column),
                        self.named(form, &row.code),
                        lei(own),
                        lei(sum),
                        lei((own - sum).abs())
                    ));
                }
            }
            let shown = shown.replace('r', "").replacen("max(", "", 1);
            let rule = match shown.strip_suffix(", 0)") {
                Some(shown) => format!(
                    "{} rd. {} = {shown}, dacă e peste 0",
                    form.code(),
                    row.number
                ),
                None => format!("{} rd. {} = {shown}", form.code(), row.number),
            };
            self.push(rule, &faults);
        }
        Ok(())
    }

    /// Rows of the capital are never below zero, and a balance stands on one side only.
    fn capital(&mut self, entity: EntityType) {
        let (rows, sides) = if entity == EntityType::Large {
            ("080"..="102", [("095", "096"), ("097", "098")])
        } else {
            ("030"..="045", [("041", "042"), ("043", "044")])
        };
        let form = self.form(FormCode::F10);
        let own = form
            .rows
            .iter()
            .filter(|r| rows.contains(&r.code.as_str()) && !r.total);
        let (mut numbers, mut faults) = (Vec::new(), Vec::new());
        for row in own {
            numbers.push(row.number.clone());
            for (column, value) in row.values.iter().enumerate() {
                if let Some(value) = value.filter(|v| *v < 0) {
                    faults.push(format!(
                        "{}: {} este {} lei și nu poate fi negativ.",
                        self.titled(FormCode::F10, &row.code, column),
                        self.named(FormCode::F10, &row.code),
                        lei(value)
                    ));
                }
            }
        }
        let first = numbers.first().cloned().unwrap_or_default();
        let last = numbers.last().cloned().unwrap_or_default();
        self.push(format!("F10 rd. {first} - {last} >= 0"), &faults);
        for (credit, debit) in sides {
            let faults: Vec<String> = (0..2)
                .filter_map(|column| {
                    let form = self.form(FormCode::F10);
                    let [c, d] = [credit, debit].map(|code| form.value(code, column));
                    (c > 0 && d > 0).then(|| {
                        format!(
                            "{}: soldul creditor este {} lei, iar cel debitor {} lei. Numai unul \
                             poate avea sumă.",
                            self.titled(FormCode::F10, credit, column),
                            lei(c),
                            lei(d)
                        )
                    })
                })
                .collect();
            let number = |code| self.row(FormCode::F10, code).map_or("", |r| &r.number);
            let rule = format!(
                "F10 rd. {} sau {}, nu amândouă",
                number(credit),
                number(debit)
            );
            self.push(rule, &faults);
        }
    }

    /// Rows 1 to 3 of form 30: one unit with a profit, a loss, or neither.
    fn outcome(&mut self, entity: EntityType) {
        let (gain, loss) = super::profit_rows(entity);
        let year = self.form(FormCode::F20);
        let (gain, loss) = (year.value(gain, 1), year.value(loss, 1));
        let expected = [
            ("001", i64::from(gain > 0), gain.max(0)),
            ("002", i64::from(loss > 0), loss.max(0)),
            ("003", i64::from(gain <= 0 && loss <= 0), 0),
        ];
        let mut faults = Vec::new();
        for (code, units, amount) in expected {
            for (column, wanted) in [units, amount].into_iter().enumerate() {
                let shown = self.form(FormCode::F30).value(code, column);
                if shown != wanted {
                    faults.push(format!(
                        "{}, {}: în formular este {}, iar după contul de profit și pierdere {}.",
                        self.named(FormCode::F30, code),
                        self.titled(FormCode::F30, code, column),
                        lei(shown),
                        lei(wanted)
                    ));
                }
            }
        }
        let rows = super::profit_rows(entity);
        let number = |code| self.row(FormCode::F20, code).map_or("", |r| &r.number);
        let rule = format!(
            "F30 rd. 1, 2, 3 = F20 rd. {}, {}",
            number(rows.0),
            number(rows.1)
        );
        self.push(rule, &faults);
    }

    /// The rules that hold for each row of a form on its own.
    fn across(&mut self) {
        let data = self.form(FormCode::F30);
        let amount = |row: &Row, at: usize| row.values.get(at).copied().flatten().unwrap_or(0);
        let mut arrears = Vec::new();
        for row in data.rows.iter().filter(|r| r.page == 1) {
            let (all, parts) = (amount(row, 0), amount(row, 1) + amount(row, 2));
            if all != parts {
                arrears.push(format!(
                    "{}: totalul este {} lei, iar activitatea curentă și investițiile dau {} lei.",
                    self.named(FormCode::F30, &row.code),
                    lei(all),
                    lei(parts)
                ));
            }
        }
        let mut shares = Vec::new();
        for row in data.rows.iter().filter(|r| r.open == [true; 4]) {
            for share in [amount(row, 1), amount(row, 3)] {
                if !(0..=100).contains(&share) {
                    shares.push(format!(
                        "{}: procentul este {share}. Trebuie să fie între 0 și 100.",
                        self.named(FormCode::F30, &row.code)
                    ));
                }
            }
        }
        let mut ends = Vec::new();
        for row in &self.form(FormCode::F40).rows {
            let wanted = amount(row, 0) + amount(row, 1) - amount(row, 2);
            if amount(row, 4) != wanted {
                ends.push(format!(
                    "{}: soldul final este {} lei, iar soldul inițial cu creșterile și fără \
                     reduceri dă {} lei.",
                    self.named(FormCode::F40, &row.code),
                    lei(amount(row, 4)),
                    lei(wanted)
                ));
            }
        }
        self.push("F30 rd. 4 - 18: col. 1 = col. 2 + 3".to_owned(), &arrears);
        self.push(
            "F30 capital social vărsat: procente între 0 și 100".to_owned(),
            &shares,
        );
        self.push(
            "F40, toate rândurile: sold final = sold inițial + creșteri - reduceri".to_owned(),
            &ends,
        );
    }
}

/// Checks the forms 10, 20, 30 and 40 of an entity against each other.
pub(super) fn check(entity: EntityType, forms: &[Form]) -> Result<Vec<Check>> {
    let mut rules = Rules {
        forms,
        checks: Vec::new(),
    };
    rules.totals(FormCode::F10, entity)?;
    for (left, order, right) in listed(entity).flatten() {
        rules.rule(&left, order, &right);
    }
    rules.capital(entity);
    rules.outcome(entity);
    for form in [FormCode::F20, FormCode::F30, FormCode::F40] {
        rules.totals(form, entity)?;
    }
    rules.across();
    Ok(rules.checks)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn every_rule_names_cells_that_the_forms_have() {
        for entity in [EntityType::Micro, EntityType::Small, EntityType::Large] {
            let mut count = 0;
            for rule in listed(entity) {
                let (left, _, right) = rule.expect("a rule that reads");
                count += 1;
                for (_, cell) in left.iter().chain(&right) {
                    let rows = forms::layout(cell.form, entity).1;
                    let row = rows.iter().find(|r| r.code == cell.code);
                    let row = row.unwrap_or_else(|| panic!("{entity:?} {cell:?}"));
                    assert!(row.has(cell.column.unwrap_or(1)), "{entity:?} {cell:?}");
                }
            }
            assert!(count >= 15, "{entity:?}: {count}");
        }
    }

    #[test]
    fn thousands_stand_apart() {
        assert_eq!(
            [0, 999, 1501, -1_234_567].map(lei),
            ["0", "999", "1 501", "-1 234 567"]
        );
    }
}
