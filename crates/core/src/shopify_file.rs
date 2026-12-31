//! The CSV of orders that Shopify exports from its admin, read as orders for the import of
//! invoices. The columns are those that Shopify describes:
//! <https://help.shopify.com/en/manual/fulfillment/managing-orders/exporting-orders>
//! (read 27.12.2026).
//!
//! The file gives the tax of a whole order, not the rate of a line, and does not say whether
//! the prices include it. Both follow from the totals; an order that does not add up to one
//! rate is left to the user.

use chrono::NaiveDate;

use crate::decimal::{Percent, Price, Quantity};
use crate::import::{Outcome, RowResult, optional};
use crate::import_file::{Fields, FileData, Record};
use crate::money::Money;
use crate::shop::{self, Buyer, Order, OrderLine, Source};
use crate::{Error, Result};

/// The Romanian rates, when the name of the tax does not say one.
const RATES: [i64; 5] = [21, 11, 19, 9, 5];

pub(crate) fn is_export(data: &FileData) -> bool {
    let Some(first) = data.records.first() else {
        return false;
    };
    [
        "name",
        "lineitemquantity",
        "lineitemname",
        "lineitemprice",
        "subtotal",
        "shipping",
        "taxes",
        "total",
    ]
    .iter()
    .all(|key| first.fields.contains_key(*key))
}

fn get<'a>(fields: &'a Fields, key: &str) -> &'a str {
    fields.get(key).map_or("", |v| v.trim())
}

fn money(fields: &Fields, key: &str) -> Result<Money> {
    Ok(optional(get(fields, key))?.unwrap_or_default())
}

/// The orders of the file as records of the import of invoices, sales of the company with
/// this tax code, and the rows of the report for the orders that are left out.
pub(crate) fn invoices(data: &FileData, tax_code: &str) -> Result<(FileData, Vec<RowResult>)> {
    if tax_code.is_empty() {
        return Err(Error::MissingField("Codul fiscal al societății"));
    }
    // Further lines of an order stand on rows of their own.
    let mut groups: Vec<(&str, Vec<&Record>)> = Vec::new();
    for row in &data.records {
        let name = get(&row.fields, "name");
        match groups.last_mut() {
            Some((last, rows)) if name.is_empty() || *last == name => rows.push(row),
            _ => groups.push((name, vec![row])),
        }
    }
    let source = Source {
        title: "Shopify",
        prefix: "SH",
        platform: "shopify",
    };
    let mut records = Vec::new();
    let mut left = Vec::new();
    for (name, rows) in groups {
        match order(name, &rows) {
            Ok(order) => {
                let mut record = shop::record(source, [tax_code, ""], &order, false);
                if !order.notes.is_empty() {
                    let kept = record
                        .fields
                        .entry("facturainformatiisuplimentare".to_owned())
                        .or_default();
                    *kept = format!("{kept}. {}", order.notes.join(" "));
                }
                records.push(record);
            }
            Err((reason, outcome)) => left.push(RowResult {
                row: 0,
                label: format!("Shopify {name}"),
                outcome,
                message: reason.to_owned(),
                candidates: Vec::new(),
            }),
        }
    }
    let data = FileData {
        root: "facturi".to_owned(),
        columns: Vec::new(),
        records,
    };
    Ok((data, left))
}

type Refusal = (&'static str, Outcome);

const UNREADABLE: Refusal = (
    "Comanda are o sumă, o cantitate sau o dată greșită.",
    Outcome::Failed,
);

fn order(name: &str, rows: &[&Record]) -> std::result::Result<Order, Refusal> {
    let head = &rows.first().ok_or(UNREADABLE)?.fields;
    if !get(head, "cancelledat").is_empty() || !get(head, "canceledat").is_empty() {
        return Err(("Comandă anulată.", Outcome::Skipped));
    }
    let status = get(head, "financialstatus").to_ascii_lowercase();
    if status == "voided" || status == "refunded" {
        return Err((
            "Comandă anulată sau rambursată integral: verificați dacă trebuie stornată.",
            Outcome::Skipped,
        ));
    }
    let id = name.trim_start_matches('#').trim();
    let date = get(head, "createdat")
        .get(..10)
        .and_then(|day| NaiveDate::parse_from_str(day, "%Y-%m-%d").ok());
    let (Some(date), false) = (date, id.is_empty()) else {
        return Err(UNREADABLE);
    };
    let amount = |key| money(head, key).map_err(|_| UNREADABLE);
    let [subtotal, shipping, taxes, total] = [
        amount("subtotal")?,
        amount("shipping")?,
        amount("taxes")?,
        amount("total")?,
    ];

    // The lines after their own discounts.
    let mut lines = Vec::new();
    for row in rows {
        let row = &row.fields;
        if get(row, "lineitemname").is_empty() {
            continue;
        }
        let quantity: Quantity = optional(get(row, "lineitemquantity"))
            .ok()
            .flatten()
            .ok_or(UNREADABLE)?;
        let price: Price = optional(get(row, "lineitemprice"))
            .ok()
            .flatten()
            .ok_or(UNREADABLE)?;
        let discount = money(row, "lineitemdiscount").map_err(|_| UNREADABLE)?;
        let amount = quantity.times(price).map_err(|_| UNREADABLE)? - discount;
        let taxable = !get(row, "lineitemtaxable").eq_ignore_ascii_case("false");
        lines.push((row, quantity, amount, taxable));
    }
    if lines.is_empty() {
        return Err(("Comanda nu are linii.", Outcome::Failed));
    }

    // A discount of the whole order is shared by the lines, by their amounts.
    let mut sum: Money = lines.iter().map(|l| l.2).sum();
    let mut over = sum - subtotal;
    if over.is_negative() || over > sum {
        return Err((
            "Liniile nu se potrivesc cu subtotalul comenzii.",
            Outcome::Failed,
        ));
    }
    for line in &mut lines {
        if sum.is_zero() {
            break;
        }
        let share = over
            .scaled(line.2.bani(), sum.bani())
            .map_err(|_| UNREADABLE)?;
        sum -= line.2;
        over -= share;
        line.2 -= share;
    }

    let near = |a: Money, b: Money| (a - b).bani().abs() <= 1;
    let included = !taxes.is_zero() && near(subtotal + shipping, total);
    if !included && !near(subtotal + shipping + taxes, total) {
        return Err((
            "Totalul nu este subtotalul plus transportul și taxele (alte taxe sau rambursări).",
            Outcome::Failed,
        ));
    }
    if !get(head, "tax2name").is_empty() && !amount("tax2value")?.is_zero() {
        return Err((
            "Comanda are mai multe taxe, iar fișierul nu arată cota fiecărei linii.",
            Outcome::Failed,
        ));
    }

    let taxable: Money = lines.iter().filter(|l| l.3).map(|l| l.2).sum();
    let (rate, shipping_taxed) = if taxes.is_zero() {
        (0, false)
    } else {
        let tolerance = i64::try_from(lines.len())
            .unwrap_or(i64::MAX)
            .saturating_add(1);
        rate_of(
            get(head, "tax1name"),
            taxes,
            [taxable + shipping, taxable],
            included,
        )
        .filter(|(_, off, _)| *off <= tolerance)
        .map(|(rate, _, with_shipping)| (rate, with_shipping))
        .ok_or((
            "Taxa nu corespunde unei singure cote de TVA: introduceți factura manual.",
            Outcome::Failed,
        ))?
    };

    let percent = Percent::from_units(rate * 100);
    let split = |amount: Money, taxed: bool| -> std::result::Result<(Money, Money), Refusal> {
        if !taxed || rate == 0 {
            return Ok((amount, Money::ZERO));
        }
        Ok(if included {
            let value = amount.scaled(100, 100 + rate).map_err(|_| UNREADABLE)?;
            (value, amount - value)
        } else {
            (amount, amount.scaled(rate, 100).map_err(|_| UNREADABLE)?)
        })
    };
    let line = |code: &str, name: &str, quantity, taxed, (value, vat)| OrderLine {
        code: code.to_owned(),
        name: name.to_owned(),
        quantity,
        value,
        vat,
        rate: Some(if taxed { percent } else { Percent::ZERO }),
    };
    let mut out = Vec::new();
    for (row, quantity, amount, taxed) in lines {
        out.push(line(
            get(row, "lineitemsku"),
            get(row, "lineitemname"),
            quantity,
            taxed,
            split(amount, taxed)?,
        ));
    }
    if !shipping.is_zero() {
        let one = Quantity::from_units(1_000);
        let parts = split(shipping, shipping_taxed)?;
        out.push(line("", "Transport", one, shipping_taxed, parts));
    }
    // The rounding of each line may leave a few bani; the order says the whole tax.
    let off = taxes - out.iter().map(|l| l.vat).sum::<Money>();
    if let Some(largest) = out
        .iter_mut()
        .filter(|l| !l.vat.is_zero())
        .max_by_key(|l| l.value.bani().abs())
    {
        largest.vat += off;
        if included {
            largest.value -= off;
        }
    }

    let either = |first: &str, second: &str| {
        let value = get(head, first);
        if value.is_empty() {
            get(head, second).to_owned()
        } else {
            value.to_owned()
        }
    };
    let company = get(head, "billingcompany");
    let person = either("billingname", "shippingname");
    let buyer = Buyer {
        name: if company.is_empty() {
            person
        } else {
            company.to_owned()
        },
        country: either("billingcountry", "shippingcountry"),
        county: either("billingprovince", "shippingprovince"),
        city: either("billingcity", "shippingcity"),
        address: either("billingstreet", "shippingstreet"),
        email: get(head, "email").to_owned(),
        phone: either("billingphone", "shippingphone"),
        ..Buyer::default()
    };
    let notes = if money(head, "refundedamount")
        .map_err(|_| UNREADABLE)?
        .is_zero()
    {
        Vec::new()
    } else {
        vec!["Comanda are o rambursare parțială: verificați.".to_owned()]
    };
    Ok(Order {
        id: id.to_owned(),
        invoice: String::new(),
        date,
        currency: get(head, "currency").to_owned(),
        total: Some(total),
        buyer,
        lines: out,
        notes,
    })
}

/// The rate that the tax of the order fits best, how many bani it is off, and whether the
/// shipping is taxed with it. The name of the tax, such as `TVA 21%`, decides the rate.
fn rate_of(
    name: &str,
    taxes: Money,
    bases: [Money; 2],
    included: bool,
) -> Option<(i64, i64, bool)> {
    let named: Option<i64> = name.split_once('%').and_then(|(before, _)| {
        let digits: String = before
            .trim_end()
            .chars()
            .rev()
            .take_while(char::is_ascii_digit)
            .collect();
        digits.chars().rev().collect::<String>().parse().ok()
    });
    let rates = named.as_ref().map_or(&RATES[..], std::slice::from_ref);
    let mut best: Option<(i64, i64, bool)> = None;
    for (base, with_shipping) in bases.into_iter().zip([true, false]) {
        for &rate in rates.iter().filter(|r| (1..=100).contains(*r)) {
            let tax = if included {
                base - base.scaled(100, 100 + rate).ok()?
            } else {
                base.scaled(rate, 100).ok()?
            };
            let off = (tax - taxes).bani().abs();
            if best.is_none_or(|(_, least, _)| off < least) {
                best = Some((rate, off, with_shipping));
            }
        }
    }
    best
}
