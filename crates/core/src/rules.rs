//! What the master screens cause elsewhere: blocked and warned partners, blocked items,
//! sale price lists, the item codes of customers, a bulk change of the VAT rate and the
//! form of the classification codes.

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::catalog::{check_sale_price, check_vat, sale_prices};
use crate::decimal::{Percent, Price};
use crate::guard::PRICE;
use crate::ledger::{Actor, Ledger, log};
use crate::{Error, Result};

/// A sale price without VAT: for one customer, one customer group, or the second
/// general price when both are empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemPrice {
    #[serde(default)]
    pub partner: Option<i64>,
    #[serde(default)]
    pub group: Option<i64>,
    pub price: Price,
}

/// The code under which a customer knows an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomerCode {
    pub partner: i64,
    pub code: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemExtras {
    pub prices: Vec<ItemPrice>,
    pub codes: Vec<CustomerCode>,
}

/// The price that a new sale line starts with, and the others to choose from.
#[derive(Debug, Clone, Serialize)]
pub struct Offer {
    pub price: Price,
    /// Where the price comes from.
    pub source: &'static str,
    pub others: Vec<Price>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VatChange {
    /// Only the items with this rate, or all of them.
    #[serde(default)]
    pub from: Option<Percent>,
    pub to: Percent,
    /// Keeps the price with VAT; otherwise the price without VAT stays.
    #[serde(default)]
    pub keep_gross: bool,
    #[serde(default)]
    pub item_type: Option<String>,
    #[serde(default)]
    pub group: Option<i64>,
}

/// NC codes have 4 to 8 digits; CPV codes 8 digits, with the check digit after a dash.
pub(crate) fn check_classification(nc: &str, cpv: &str) -> Result<()> {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let nc: String = nc.split_whitespace().collect();
    if !nc.is_empty() && !(digits(&nc) && (4..=8).contains(&nc.len())) {
        return Err(Error::Invalid("Codul NC are între 4 și 8 cifre".to_owned()));
    }
    let cpv = cpv.trim();
    let (main, check) = cpv.split_once('-').unwrap_or((cpv, "0"));
    if !cpv.is_empty() && !(digits(main) && main.len() == 8 && digits(check) && check.len() == 1) {
        return Err(Error::Invalid(
            "Codul CPV are 8 cifre, eventual urmate de cifra de control (ex. 30213100-6)"
                .to_owned(),
        ));
    }
    Ok(())
}

impl Ledger {
    /// Refuses a blocked partner. With an actor, asks about one marked with a warning.
    pub(crate) fn usable_partner(&self, actor: Option<&Actor>, id: i64) -> Result<()> {
        let found: Option<(String, String, String)> = self
            .conn
            .query_row(
                "SELECT status, name, notes FROM partner WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        match found {
            Some((status, name, _)) if status == "blocked" => Err(Error::Invalid(format!(
                "Partenerul {name} este blocat și nu poate fi folosit"
            ))),
            Some((status, name, notes)) if status == "warning" => match actor {
                Some(actor) => actor.confirm(format!(
                    "Partenerul {name} este marcat cu avertizare la operare. {notes}\nContinuați?"
                )),
                None => Ok(()),
            },
            _ => Ok(()),
        }
    }

    pub(crate) fn usable_item(&self, id: i64) -> Result<()> {
        let blocked: Option<String> = self
            .conn
            .query_row(
                "SELECT name FROM item WHERE id = ?1 AND blocked",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        match blocked {
            Some(name) => Err(Error::Invalid(format!(
                "Articolul {name} este blocat și nu poate fi folosit"
            ))),
            None => Ok(()),
        }
    }

    /// The second sale price for everybody: the price of the list without a customer and
    /// without a group.
    pub(crate) fn second_price(&self, item: i64) -> Result<Option<Price>> {
        let prices = self.item_extras(item)?.prices.into_iter();
        Ok(prices
            .filter(|p| p.partner.is_none() && p.group.is_none())
            .map(|p| p.price)
            .next())
    }

    pub(crate) fn set_second_price(
        &mut self,
        actor: &Actor,
        item: i64,
        price: Option<Price>,
    ) -> Result<()> {
        let mut extras = self.item_extras(item)?;
        extras
            .prices
            .retain(|p| p.partner.is_some() || p.group.is_some());
        extras.prices.extend(price.map(|price| ItemPrice {
            partner: None,
            group: None,
            price,
        }));
        self.save_item_extras(actor, item, &extras)
    }

    pub fn item_extras(&self, item: i64) -> Result<ItemExtras> {
        let mut prices = self.conn.prepare(
            "SELECT partner, grp, price FROM item_price WHERE item = ?1 ORDER BY partner, grp",
        )?;
        let prices = prices
            .query_map([item], |r| {
                Ok(ItemPrice {
                    partner: r.get(0)?,
                    group: r.get(1)?,
                    price: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut codes = self
            .conn
            .prepare("SELECT partner, code FROM item_code WHERE item = ?1 ORDER BY partner")?;
        let codes = codes
            .query_map([item], |r| {
                Ok(CustomerCode {
                    partner: r.get(0)?,
                    code: r.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ItemExtras { prices, codes })
    }

    pub fn save_item_extras(
        &mut self,
        actor: &Actor,
        item: i64,
        extras: &ItemExtras,
    ) -> Result<()> {
        let tx = self.write()?;
        let (code, name) = self.find(
            "SELECT code, name FROM item WHERE id = ?1",
            [item],
            "Articolul",
        )?;
        let customer = "SELECT code, name FROM partner WHERE id = ?1 AND kind = 'C'";
        tx.execute("DELETE FROM item_price WHERE item = ?1", [item])?;
        tx.execute("DELETE FROM item_code WHERE item = ?1", [item])?;
        let mut seen = Vec::new();
        for price in &extras.prices {
            if price.price.is_negative() || (price.partner.is_some() && price.group.is_some()) {
                return Err(Error::OutOfRange("Preț vânzare"));
            }
            check_sale_price(price.price)?;
            if seen.contains(&(price.partner, price.group)) {
                return Err(Error::Refused("Există două prețuri pentru același client"));
            }
            seen.push((price.partner, price.group));
            if let Some(partner) = price.partner {
                self.find(customer, [partner], "Clientul")?;
            }
            self.require_group(crate::catalog::GroupCategory::Customers, price.group)?;
            tx.execute(
                "INSERT INTO item_price VALUES (?1, ?2, ?3, ?4)",
                params![item, price.partner, price.group, price.price],
            )?;
        }
        for own in &extras.codes {
            let text = own.code.trim();
            if text.is_empty() || text.chars().count() > 64 {
                return Err(Error::InvalidCode(text.to_owned()));
            }
            self.find(customer, [own.partner], "Clientul")?;
            tx.execute(
                "INSERT INTO item_code VALUES (?1, ?2, ?3)
                 ON CONFLICT (item, partner) DO UPDATE SET code = ?3",
                params![item, own.partner, text],
            )?;
        }
        log(
            &tx,
            actor,
            "prețuri și coduri de articol",
            &format!("{code} {name}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The price of an item for a customer: the customer's own, then the one of the
    /// customer group, then the last one charged up to `on` (if the company wants it), then
    /// the list price.
    pub fn offer(&self, item: i64, partner: Option<i64>, on: Option<NaiveDate>) -> Result<Offer> {
        let list: Price = self
            .conn
            .query_row("SELECT price FROM item WHERE id = ?1", [item], |r| r.get(0))
            .optional()?
            .ok_or(Error::UnknownRecord("Articolul"))?;
        let extras = self.item_extras(item)?;
        let group: Option<i64> = match partner {
            Some(partner) => self
                .conn
                .query_row("SELECT grp FROM partner WHERE id = ?1", [partner], |r| {
                    r.get(0)
                })
                .optional()?
                .flatten(),
            None => None,
        };
        let others: Vec<Price> = std::iter::once(list)
            .chain(
                extras
                    .prices
                    .iter()
                    .filter(|p| p.partner.is_none() && p.group.is_none())
                    .map(|p| p.price),
            )
            .collect();
        let own = extras
            .prices
            .iter()
            .find(|p| partner.is_some() && p.partner == partner)
            .map(|p| (p.price, "client"));
        let grouped = || {
            extras
                .prices
                .iter()
                .find(|p| group.is_some() && p.group == group)
                .map(|p| (p.price, "grupă de clienți"))
        };
        let (price, source) = match own.or_else(grouped) {
            Some(found) => found,
            None => match self.last_sale_price(item, partner, on)? {
                Some(price) => (price, "ultima vânzare"),
                None => (list, "articole"),
            },
        };
        // The discount of the customer comes off the proposed price.
        let discount: Percent = match partner {
            Some(partner) => self
                .conn
                .query_row(
                    "SELECT discount FROM partner WHERE id = ?1",
                    [partner],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or_default(),
            None => Percent::ZERO,
        };
        let price = if discount == Percent::ZERO || source == "ultima vânzare" {
            price
        } else {
            price.scaled(10_000 - discount.units(), 10_000)?
        };
        Ok(Offer {
            price,
            source,
            others,
        })
    }

    /// Refuses a user who may not change sale prices.
    pub(crate) fn require_price_right(&self) -> Result<()> {
        if self.restriction.borrow().no_price_change {
            Err(Error::Forbidden(PRICE))
        } else {
            Ok(())
        }
    }

    /// For such a user an article is sold at a price that the program proposes. An article
    /// without any price is not sold by that user: the price would be theirs.
    pub(crate) fn require_proposed_price(
        &self,
        item: i64,
        partner: i64,
        price: Price,
        on: NaiveDate,
    ) -> Result<()> {
        if !self.restriction.borrow().no_price_change {
            return Ok(());
        }
        let offer = self.offer(item, Some(partner), Some(on))?;
        if price != Price::ZERO && (price == offer.price || offer.others.contains(&price)) {
            Ok(())
        } else {
            Err(Error::Forbidden(PRICE))
        }
    }

    /// A sale or a customer order that moves to another customer keeps its prices, so for a
    /// user who keeps the prices they must be proposed for the new one too.
    pub(crate) fn require_prices_of<'a>(
        &self,
        partner: i64,
        on: NaiveDate,
        lines: impl IntoIterator<Item = (Option<i64>, Price)> + 'a,
    ) -> Result<()> {
        if !self.restriction.borrow().no_price_change {
            return Ok(());
        }
        for (item, price) in lines {
            if let Some(item) = item {
                self.require_proposed_price(item, partner, price, on)?;
            }
        }
        Ok(())
    }

    fn last_sale_price(
        &self,
        item: i64,
        partner: Option<i64>,
        on: Option<NaiveDate>,
    ) -> Result<Option<Price>> {
        let Some(partner) = partner else {
            return Ok(None);
        };
        if !self.options()?.last_sale_price {
            return Ok(None);
        }
        Ok(self
            .conn
            .query_row(
                "SELECT l.price FROM document_line l JOIN document d ON d.id = l.document
                 WHERE d.direction = 'out' AND d.partner = ?1 AND l.item = ?2 AND l.quantity > 0
                     AND (?3 IS NULL OR d.date <= ?3)
                 ORDER BY d.date DESC, l.id DESC LIMIT 1",
                params![partner, item, on],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Changes the VAT rate of many items and computes the other sale price again.
    pub fn change_item_vat(&mut self, actor: &Actor, change: &VatChange) -> Result<usize> {
        check_vat(change.to)?;
        let tx = self.write()?;
        let items: Vec<_> = self
            .items()?
            .into_iter()
            .filter(|i| change.from.is_none_or(|rate| i.vat == Some(rate)))
            .filter(|i| change.item_type.as_ref().is_none_or(|t| i.item_type == *t))
            .filter(|i| change.group.is_none_or(|g| i.group == Some(g)))
            .filter(|i| i.vat != Some(change.to))
            .collect();
        if items.is_empty() {
            return Err(Error::Refused("Niciun articol nu se potrivește"));
        }
        actor.confirm(format!(
            "Cota de TVA se schimbă la {} articole. Continuați?",
            items.len()
        ))?;
        for item in &items {
            let (net, gross) = if change.keep_gross {
                (None, item.price_with_vat)
            } else {
                (item.price, None)
            };
            let (net, gross) = sale_prices(net, gross, change.to)?;
            tx.execute(
                "UPDATE item SET vat = ?2, price = ?3, price_with_vat = ?4 WHERE id = ?1",
                params![item.id, change.to, net, gross],
            )?;
        }
        let detail = format!("{} articole la {}%", items.len(), change.to);
        log(&tx, actor, "schimbare cotă TVA", &detail)?;
        tx.commit()?;
        Ok(items.len())
    }
}
