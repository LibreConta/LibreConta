//! Orders from XML files and journal entries from tables, as part of "Import date".

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::account::Symbol;
use crate::catalog::WarehouseKind;
use crate::decimal::{Price, Quantity};
use crate::document::Direction;
use crate::import::{
    Done, ImportOptions, Outcome, bad, date, digits, done, foreign, get, needed, number, optional,
};
use crate::import_file::{Fields, Record};
use crate::ledger::{Actor, Ledger, NewEntry};
use crate::money::Money;
use crate::order::{OrderHeader, OrderLineInput, OrderLineTag};
use crate::treasury::NewPayment;
use crate::{Error, Result};

/// The line numbers give the order, when every line has one.
fn in_order(lines: &[Fields]) -> Vec<&Fields> {
    let mut list: Vec<&Fields> = lines.iter().collect();
    if list
        .iter()
        .all(|l| get(l, "linienrcrt").parse::<u32>().is_ok())
    {
        list.sort_by_key(|l| get(l, "linienrcrt").parse::<u32>().unwrap_or_default());
    }
    list
}

/// What an order line says and an order has no field for.
fn line_extras(line: &Fields) -> String {
    let mut extras = Vec::new();
    for (tag, label) in [
        ("gestiune", "gestiune"),
        ("activitate", "activitate"),
        ("pretvanzare", "preț de vânzare"),
        ("informatiisuplimentare", "informații"),
    ] {
        let value = get(line, tag);
        if !value.is_empty() {
            extras.push(format!("{label} {value}"));
        }
    }
    extras.join(", ")
}

impl Ledger {
    /// The number after that of the last order, such as `CMD-5` after `CMD-4`, and after
    /// those that are taken. Empty when the last one does not end in a number.
    fn number_after_last(&self, direction: Direction) -> Result<String> {
        let last: Option<String> = self
            .conn
            .query_row(
                "SELECT number FROM trade_order WHERE direction = ?1 ORDER BY id DESC LIMIT 1",
                [direction.code()],
                |r| r.get(0),
            )
            .optional()?;
        let last = last.unwrap_or_default();
        let digits = last.len() - last.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let (stem, end) = last.split_at(last.len() - digits);
        let Ok(mut next) = end.parse::<u64>() else {
            return Ok(String::new());
        };
        let taken = "SELECT 1 FROM trade_order WHERE direction = ?1 AND number = ?2";
        let mut statement = self.conn.prepare(taken)?;
        loop {
            next = next.checked_add(1).ok_or(Error::TooLarge)?;
            let number = format!("{stem}{next:0digits$}");
            if !statement.exists(params![direction.code(), number])? {
                return Ok(number);
            }
        }
    }

    /// The article that a line of an order or invoice file means, if the file says enough.
    fn file_article(
        &self,
        direction: Direction,
        partner: i64,
        line: &Fields,
    ) -> Result<Option<i64>> {
        let one = |sql: &str, values: &[&dyn rusqlite::ToSql]| -> Result<Option<i64>> {
            Ok(self.conn.query_row(sql, values, |r| r.get(0)).optional()?)
        };
        // The own code wins over the barcode, and a name alone says nothing, as in the reference program.
        if let Some(id) = self.article_by_codes(direction, partner, line)? {
            return Ok(Some(id));
        }
        match get(line, "codbare") {
            "" => Ok(None),
            barcode => one("SELECT id FROM item WHERE barcode = ?1", &[&barcode]),
        }
    }

    fn order_line_of(
        &self,
        direction: Direction,
        partner: i64,
        line: &Fields,
        notes: &mut Vec<String>,
    ) -> Result<OrderLineInput> {
        let item = self.file_article(direction, partner, line)?;
        let quantity: Quantity = optional(needed(line, "cantitate", "Cantitate")?)?
            .ok_or(Error::MissingField("Cantitate"))?;
        let price: Price = optional(get(line, "pret"))?.unwrap_or_default();
        let value: Option<Money> = optional(get(line, "valoare"))?;
        let computed = quantity.times(price)?;
        let name = get(line, "descriere");
        if let Some(value) = value
            && value != computed
        {
            notes.push(format!(
                "{name}: valoarea din fișier ({value}) diferă de cantitate × preț ({computed})."
            ));
        }
        if let Some(item) = item {
            let unit: String =
                self.conn
                    .query_row("SELECT unit FROM item WHERE id = ?1", [item], |r| r.get(0))?;
            let given = get(line, "um");
            if !given.is_empty() && !given.eq_ignore_ascii_case(&unit) {
                notes.push(format!(
                    "{name}: UM din fișier ({given}) diferă de UM a articolului ({unit})."
                ));
            }
        }
        let warehouse = get(line, "gestiune");
        if !warehouse.is_empty() && !self.warehouses()?.iter().any(|w| w.code == warehouse) {
            notes.push(format!("Gestiunea „{warehouse}” nu există."));
        }
        Ok(OrderLineInput {
            item_type: None,
            item,
            name: name.to_owned(),
            unit: get(line, "um").to_owned(),
            rate: optional(get(line, "proctva"))?,
            quantity,
            price,
            delivery: None,
            closed: None,
        })
    }

    /// The warehouse, activity, sale price and notes of an order line, as far as they fit.
    fn order_line_tag(
        &self,
        direction: Direction,
        item: Option<i64>,
        line: &Fields,
        notes: &mut Vec<String>,
    ) -> Result<OrderLineTag> {
        let code = get(line, "gestiune");
        // Only an article goes into a warehouse that keeps quantities.
        let warehouse = self
            .warehouses()?
            .into_iter()
            .find(|w| item.is_some() && w.code == code && w.kind == WarehouseKind::QuantityValue)
            .map(|w| w.id);
        let wanted = get(line, "activitate");
        let activity = if wanted.is_empty() {
            None
        } else {
            let found = self.activity(wanted)?;
            if found.is_none() {
                notes.push(format!("Activitatea „{wanted}” nu există."));
            }
            found
        };
        let sale_price: Option<Price> = match direction {
            Direction::In => optional(get(line, "pretvanzare"))?,
            Direction::Out => None,
        };
        if sale_price.is_some_and(Price::is_negative) {
            return Err(bad("Prețul de vânzare nu poate fi negativ"));
        }
        Ok(OrderLineTag {
            warehouse,
            activity,
            notes: get(line, "informatiisuplimentare").to_owned(),
            sale_price,
        })
    }

    pub(crate) fn import_order(
        &mut self,
        actor: &Actor,
        batch: i64,
        record: &Record,
        options: &ImportOptions,
    ) -> Result<Done> {
        let head = &record.fields;
        let company = digits(&options.company_tax_code);
        let direction = if !company.is_empty() && digits(get(head, "furnizorcif")) == company {
            Direction::Out
        } else {
            Direction::In
        };
        let currency = foreign(get(head, "comandamoneda"))?;
        let day = date(needed(head, "comandadata", "ComandaData")?)?;
        if record.lines.is_empty() {
            return Err(bad("Comanda nu are linii"));
        }
        let mut messages = Vec::new();
        let partner =
            self.imported_partner(actor, batch, head, direction, options, &mut messages)?;
        let mut number_ = get(head, "comandanumar").to_owned();
        let dated = (options.sync != "number").then_some(day);
        let there = "SELECT 1 FROM trade_order WHERE direction = ?1 AND partner = ?2
                     AND number = ?3 AND (?4 IS NULL OR date = ?4)";
        if options.sync != "none"
            && !number_.is_empty()
            && self.conn.prepare(there)?.exists(params![
                direction.code(),
                partner,
                number_,
                dated
            ])?
        {
            return done(Outcome::Skipped, "Există deja o comandă cu acest număr.");
        }
        if number_.is_empty() {
            number_ = self.number_after_last(direction)?;
        }
        let mut notes = vec![get(head, "comandainformatiisuplimentare").to_owned()];
        let delivery_text = get(head, "comandalivrare");
        let delivery: Option<NaiveDate> = date(delivery_text).ok();
        if delivery.is_none() && !delivery_text.is_empty() {
            notes.push(format!("Livrare: {delivery_text}"));
        }
        // Without a date of delivery it is that of the order, as in the reference program.
        let delivery = Some(delivery.unwrap_or(day));
        let weight = get(head, "comandagreutate");
        if !weight.is_empty() {
            notes.push(format!("Greutate: {}", number(weight)));
        }
        let mut header = OrderHeader {
            direction,
            number: number_,
            date: day,
            delivery,
            closed: None,
            partner,
            currency: currency.unwrap_or_default(),
            notes: String::new(),
        };
        let join = |notes: &[String]| {
            notes
                .iter()
                .filter(|n| !n.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join("; ")
        };
        header.notes = join(&notes);
        let id = self.save_order(actor, None, &header)?;
        self.track(batch, "order", id, None)?;
        let mut free = 0;
        for (at, line) in in_order(&record.lines).into_iter().enumerate() {
            let saved = self
                .order_line_of(direction, partner, line, &mut messages)
                .and_then(|new| {
                    let new = OrderLineInput { delivery, ..new };
                    free += usize::from(new.item.is_none());
                    let item = new.item;
                    let tag = self.order_line_tag(direction, item, line, &mut messages)?;
                    let saved = self.save_order_line(actor, id, None, &new)?;
                    // The unit of the file stays, also beside an article with another one.
                    let unit = get(line, "um").to_uppercase();
                    if item.is_some() && !unit.is_empty() {
                        self.conn.execute(
                            "UPDATE order_line SET unit = ?2 WHERE id = ?1",
                            params![saved, unit],
                        )?;
                    }
                    self.tag_order_line(saved, &tag)?;
                    if let Some(item) = item {
                        self.remember("item", get(line, "guidcodarticol"), item)?;
                    }
                    Ok(())
                });
            if let Err(error) = saved {
                return Err(match error {
                    error @ (Error::Database(_) | Error::Io(_) | Error::Confirm(_)) => error,
                    other => bad(format!("Linia {}: {other}", at + 1)),
                });
            }
            let extras = line_extras(line);
            if !extras.is_empty() {
                notes.push(format!("Linia {}: {extras}", at + 1));
            }
        }
        // The notes name the lines, so they are complete only now.
        header.number =
            self.conn
                .query_row("SELECT number FROM trade_order WHERE id = ?1", [id], |r| {
                    r.get(0)
                })?;
        header.notes = join(&notes);
        self.save_order(actor, Some(id), &header)?;
        if free > 0 {
            messages.push(format!("{free} linii fără articol."));
        }
        let what = match direction {
            Direction::In => "Comandă la furnizor",
            Direction::Out => "Comandă de la client",
        };
        done(
            Outcome::Added,
            format!("{what} {}. {}", header.number, messages.join(" ")),
        )
    }

    /// One journal entry of a table. With `NR. DOC`, a payment or collection settles the
    /// invoice of that number on the partner account of the row, when enough of it is unpaid.
    pub(crate) fn import_entry(
        &mut self,
        actor: &Actor,
        batch: i64,
        fields: &Fields,
        options: &ImportOptions,
    ) -> Result<Done> {
        let day = date(needed(fields, "data", "Data")?)?;
        let amount: Money =
            optional(needed(fields, "suma", "Suma")?)?.ok_or(Error::MissingField("Suma"))?;
        let debit: Symbol = needed(fields, "debit", "Cont debit")?.parse()?;
        let credit: Symbol = needed(fields, "credit", "Cont credit")?.parse()?;
        let reference = get(fields, "numar");
        let there = "SELECT 1 FROM entry WHERE date = ?1 AND document = ?2 AND debit = ?3
                     AND credit = ?4 AND amount = ?5";
        if options.sync != "none"
            && !reference.is_empty()
            && self
                .conn
                .prepare(there)?
                .exists(params![day, reference, debit, credit, amount])?
        {
            return done(Outcome::Skipped, "Există deja în registrul jurnal.");
        }
        let invoice = get(fields, "nrdoc");
        let mut warning = String::new();
        if !invoice.is_empty() {
            let treasury = self.settings()?.treasury;
            let money = |a: &Symbol| treasury.iter().any(|t| a.belongs_to(t.as_str()));
            // Money in settles a sale; money out settles a purchase.
            let sides = match (money(&debit), money(&credit)) {
                (true, false) => Some((Direction::Out, &debit, &credit)),
                (false, true) => Some((Direction::In, &credit, &debit)),
                _ => None,
            };
            if let Some((direction, account, partner)) = sides {
                let mut statement = self.conn.prepare(
                    "SELECT id FROM document WHERE direction = ?1 AND number = ?2 AND account = ?3",
                )?;
                let ids: Vec<i64> = statement
                    .query_map(params![direction.code(), invoice, partner], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                drop(statement);
                let mut fits = Vec::new();
                for id in ids {
                    let unpaid = self.document(id)?.unpaid;
                    if amount.abs() <= unpaid.abs() && amount.is_negative() == unpaid.is_negative()
                    {
                        fits.push(id);
                    }
                }
                if let [id] = fits[..] {
                    if options.closed_screens.contains(&"pay") {
                        return Err(bad("Nu aveți dreptul de plată / încasare"));
                    }
                    let payment = NewPayment {
                        date: day,
                        account: account.clone(),
                        amount,
                        number: reference.to_owned(),
                    };
                    self.pay(actor, id, &payment)?;
                    let entry: i64 = self.conn.query_row(
                        "SELECT entry FROM payment WHERE document = ?1 ORDER BY id DESC LIMIT 1",
                        [id],
                        |r| r.get(0),
                    )?;
                    self.track(batch, "cash", entry, None)?;
                    return done(Outcome::Added, format!("Stinge documentul {invoice}."));
                }
            }
            warning = format!(
                " Documentul {invoice} nu are pe contul din fișier o sumă neachitată suficientă: \
                 înregistrare fără legătură."
            );
        }
        let entry = NewEntry {
            date: day,
            document: reference.to_owned(),
            debit,
            credit,
            amount,
            explanation: get(fields, "explicatie").to_owned(),
            kind: get(fields, "tip").to_owned(),
        };
        let id = self.post(actor, &entry)?;
        self.track(batch, "entry", id, None)?;
        done(Outcome::Added, format!("Articol contabil.{warning}"))
    }
}
