//! A discount on an unvalidated document: a line of its own on 767 or 609 (667 or 709 on
//! sales), or a lower value of each line. No part of it is lost to rounding.

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::decimal::{Percent, Price, Quantity, divide};
use crate::document::{Direction, Line, NewLine, is_discount};
use crate::landed::spread;
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::stock::unit_price;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiscountKind {
    /// Account 767 on purchases, 667 on sales.
    #[default]
    Financial,
    /// Account 609 on purchases, 709 on sales.
    Commercial,
    /// The value of each line goes down.
    Lines,
}

/// The discount of one line, as typed in the table of the window.
#[derive(Debug, Clone, Deserialize)]
pub struct LineDiscount {
    pub line: i64,
    pub amount: Money,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Discount {
    pub kind: DiscountKind,
    /// The value without VAT, or else the percent.
    pub value: Option<Money>,
    pub percent: Option<Percent>,
    /// Typed per line. They replace the value and the percent.
    pub lines: Vec<LineDiscount>,
    /// One discount line for each article instead of one for each VAT rate.
    pub per_article: bool,
    /// The names of the discounted lines go to the additional information.
    pub describe: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscountShare {
    pub line: i64,
    pub name: String,
    pub value: Money,
    pub discount: Money,
    /// With five decimals.
    pub percent: String,
    pub remaining: Money,
}

fn percent_text(part: Money, whole: Money) -> String {
    if whole.is_zero() {
        return "0.00000".to_owned();
    }
    let units = divide(
        i128::from(part.bani()) * 10_000_000,
        i128::from(whole.bani()),
    );
    let units = i64::try_from(units).unwrap_or(0);
    crate::decimal::Decimal::<5>::from_units(units).to_string()
}

impl Ledger {
    /// What each line gives up. Only lines with a positive value that are not discounts.
    pub fn discount_shares(
        &self,
        document: i64,
        discount: &Discount,
    ) -> Result<Vec<DiscountShare>> {
        let direction = self.document(document)?.header.direction;
        let currency = self.currency_of(document)?.is_some();
        let mut lines = Vec::new();
        let mut values = Vec::new();
        for line in self.lines(document)? {
            // In currency, the discount is in the currency of the document.
            let value = match self.line_fx(line.id)? {
                Some(fx) if currency => fx.value,
                _ => line.value,
            };
            if value > Money::ZERO && !is_discount(direction, &line.account) {
                values.push(value);
                lines.push(line);
            }
        }
        let total: Money = values.iter().copied().sum();
        // A discount spread by the program is the same percent of every line, as the reference program
        // shows it: of the sum, not of a line's rounded share.
        let mut of_all = None;
        let shares = if discount.lines.is_empty() {
            let amount = match (discount.value, discount.percent) {
                (Some(value), _) => value,
                (None, Some(percent)) => total.scaled(percent.units(), 10_000)?,
                (None, None) => return Err(Error::MissingField("Discount")),
            };
            if amount <= Money::ZERO || amount > total {
                return Err(Error::OutOfRange("Discount"));
            }
            of_all = Some(percent_text(amount, total));
            spread(amount, &values)?
        } else {
            let mut shares = vec![Money::ZERO; lines.len()];
            for typed in &discount.lines {
                let at = lines
                    .iter()
                    .position(|l| l.id == typed.line)
                    .ok_or(Error::UnknownRecord("Linia"))?;
                if typed.amount.is_negative() || typed.amount > values[at] {
                    return Err(Error::OutOfRange("Discount"));
                }
                shares[at] = typed.amount;
            }
            shares
        };
        Ok(lines
            .into_iter()
            .zip(values)
            .zip(shares)
            .map(|((line, value), share)| DiscountShare {
                line: line.id,
                name: line.name,
                value,
                discount: share,
                percent: of_all.clone().unwrap_or_else(|| percent_text(share, value)),
                remaining: value - share,
            })
            .collect())
    }

    pub fn apply_discount(
        &mut self,
        actor: &Actor,
        document: i64,
        discount: &Discount,
    ) -> Result<()> {
        let tx = self.write()?;
        let header = self.document(document)?;
        self.open_document(actor, &header)?;
        if header.header.direction == Direction::Out {
            self.require_price_right()?;
        }
        let shares = self.discount_shares(document, discount)?;
        let total: Money = shares.iter().map(|s| s.discount).sum();
        if total.is_zero() {
            return Err(Error::OutOfRange("Discount"));
        }
        let lines = self.lines(document)?;
        let discounted: Vec<(&Line, &DiscountShare)> = shares
            .iter()
            .filter(|s| !s.discount.is_zero())
            .filter_map(|s| lines.iter().find(|l| l.id == s.line).map(|l| (l, s)))
            .collect();
        if discount.kind == DiscountKind::Lines {
            self.lower_lines(&tx, document, &discounted)?;
            for &(line, share) in &discounted {
                // For the gross price of the e-invoice (BT-147, BT-148).
                // A second discount adds to the first only while the line is as it left it.
                tx.execute(
                    "INSERT INTO line_discount VALUES (?1, NULL, ?2, ?3)
                     ON CONFLICT (line) DO UPDATE
                     SET amount = iif(value = ?4, amount + ?2, ?2), value = ?3",
                    params![
                        line.id,
                        share.discount,
                        share.value - share.discount,
                        share.value
                    ],
                )?;
            }
        } else {
            let direction = header.header.direction;
            let account = match (direction, discount.kind) {
                (Direction::In, DiscountKind::Financial) => "767",
                (Direction::In, _) => "609",
                (Direction::Out, DiscountKind::Financial) => "667",
                (Direction::Out, _) => "709",
            };
            // One line for each VAT rate and deductibility, or for each article.
            let mut groups: Vec<(Vec<&Line>, Money, Money)> = Vec::new();
            for &(line, share) in &discounted {
                let same = groups.iter_mut().find(|(members, _, _)| {
                    !discount.per_article
                        && (members[0].rate, members[0].deductibility)
                            == (line.rate, line.deductibility)
                });
                match same {
                    Some((members, amount, value)) => {
                        members.push(line);
                        *amount += share.discount;
                        *value += share.value;
                    }
                    None => groups.push((vec![line], share.discount, share.value)),
                }
            }
            let whole: Money = shares.iter().map(|s| s.value).sum();
            for (members, amount, _) in groups {
                let target = discount.per_article.then(|| members[0].id);
                let percent = total.scaled(10_000, whole.bani())?.bani();
                let mut name = format!("DISCOUNT {}%", Percent::from_units(percent));
                if discount.per_article {
                    name = format!("{name} {}", members[0].name);
                }
                let notes = if discount.describe && !discount.per_article {
                    let names: Vec<&str> = members.iter().map(|l| l.name.as_str()).collect();
                    names.join(", ")
                } else {
                    String::new()
                };
                let new = NewLine {
                    name,
                    rate: Some(members[0].rate),
                    quantity: Quantity::from_units(-1_000),
                    price: Price::from_units(amount.bani() * 100),
                    deductibility: members[0].deductibility,
                    account: Some(account.parse()?),
                    notes,
                    ..NewLine::default()
                };
                let line = self.add_line(&tx, &header, &new, true)?;
                if target.is_some() {
                    // The e-invoice shows it as the deduction of its article (BG-27).
                    tx.execute(
                        "INSERT INTO line_discount VALUES (?1, ?2, ?3, ?4)",
                        params![line, target, amount, -amount],
                    )?;
                }
            }
        }
        let detail = format!("{} {total}", header.header.number);
        log(&tx, actor, "discount", &detail)?;
        tx.commit()?;
        Ok(())
    }

    /// Lowers each line by its share, and its VAT with it.
    fn lower_lines(
        &self,
        tx: &rusqlite::Transaction<'_>,
        document: i64,
        discounted: &[(&Line, &DiscountShare)],
    ) -> Result<()> {
        if self.currency_of(document)?.is_some() {
            return self.lower_fx_lines(tx, document, discounted);
        }
        // The VAT of each rate goes down once, so no rounding is lost between the lines.
        let mut done: Vec<i64> = Vec::new();
        for &(first, _) in discounted {
            if done.contains(&first.id) {
                continue;
            }
            let group: Vec<_> = discounted
                .iter()
                .filter(|(l, _)| (l.rate, l.deductibility) == (first.rate, first.deductibility))
                .collect();
            let old_value: Money = group.iter().map(|(l, _)| l.value).sum();
            let old_vat: Money = group.iter().map(|(l, _)| l.vat).sum();
            let values: Vec<Money> = group.iter().map(|(l, s)| l.value - s.discount).collect();
            let new_value: Money = values.iter().copied().sum();
            let new_vat = old_vat.scaled(new_value.bani(), old_value.bani())?;
            let vats = spread(new_vat, &values)?;
            for (((line, _), value), vat) in group.iter().zip(&values).zip(vats) {
                tx.execute(
                    "UPDATE document_line SET value = ?2, vat = ?3, total = ?4, price = ?5
                     WHERE id = ?1",
                    params![
                        line.id,
                        value,
                        vat,
                        *value + vat,
                        unit_price(*value, line.quantity)
                    ],
                )?;
                done.push(line.id);
            }
        }
        Ok(())
    }
}
