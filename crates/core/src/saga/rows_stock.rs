//! Changes of the sale prices and the scrapping of objects in use, as the rows of SAGA.

use std::collections::{HashMap, VecDeque};

use super::{
    Cell, Entry, Maker, Own, Place, Posted, Result, Row, StockHead, StockLine, Unit, per_piece,
    rounded,
};
use crate::decimal::Quantity;
use crate::money::Money;
use crate::stock::{Book, IN_USE, Source, StockKind};

/// What the stock says of these documents.
#[derive(Default)]
pub(super) struct Facts {
    /// The pieces at sale price that a price change found, by its document.
    repriced: HashMap<i64, i64>,
    /// The cost of a scrapped line, and the lines that had put its objects in use.
    scrapped: HashMap<i64, (Money, Vec<i64>)>,
    /// The entries of the scrapping documents: SAGA puts them under the document itself.
    notes: HashMap<i64, (Vec<Row>, Vec<i64>)>,
}

impl Facts {
    pub fn of(book: &Book) -> Facts {
        let mut facts = Facts::default();
        let mut in_use: HashMap<i64, VecDeque<(i64, i64)>> = HashMap::new();
        for m in &book.movements {
            if m.source == Source::Stock(StockKind::Price) {
                *facts.repriced.entry(m.document).or_default() += m.before.units();
            }
            if m.warehouse != IN_USE {
                continue;
            }
            let queue = in_use.entry(m.item).or_default();
            let mut wanted = -m.quantity.units();
            if wanted < 0 {
                queue.push_back((m.line, -wanted));
                continue;
            }
            // The oldest first, as SAGA proposes them.
            let line = facts.scrapped.entry(m.line).or_default();
            line.0 -= m.value.cost;
            while wanted > 0
                && let Some((given, left)) = queue.front_mut()
            {
                let taken = wanted.min(*left);
                (wanted, *left) = (wanted - taken, *left - taken);
                line.1.push(*given);
                if *left == 0 {
                    queue.pop_front();
                }
            }
        }
        facts
    }
}

impl Maker<'_> {
    /// Finds the entry of each scrapping. SAGA books it when the document is validated; here
    /// it comes with the stock step of the month.
    pub(super) fn place_scrapped(
        &mut self,
        book: &Book,
        entries: &[Entry],
        places: &mut HashMap<i64, Place>,
    ) -> Result<()> {
        let documents: HashMap<Posted, i64> = book
            .postings
            .iter()
            .filter(|p| p.from.0 == Source::Stock(StockKind::Scrap))
            .map(|p| {
                let posted = (
                    p.document.clone(),
                    p.debit.to_string(),
                    p.credit.to_string(),
                    crate::saga::script::letters(&p.explanation).to_lowercase(),
                    p.date.format("%Y-%m").to_string(),
                );
                (posted, p.from.1)
            })
            .collect();
        if documents.is_empty() {
            return Ok(());
        }
        let mut found: HashMap<i64, Vec<&Entry>> = HashMap::new();
        for entry in entries {
            let posted = (
                entry.document.clone(),
                entry.debit.clone(),
                entry.credit.clone(),
                crate::saga::script::letters(&entry.explanation).to_lowercase(),
                entry.date.format("%Y-%m").to_string(),
            );
            if places.get(&entry.id).is_none_or(|p| p.origin == "S")
                && let Some(document) = documents.get(&posted)
            {
                let place = Place {
                    note: Own::of("stock", *document),
                    origin: "A",
                    partner: String::new(),
                };
                places.insert(entry.id, place);
                found.entry(*document).or_default().push(entry);
            }
        }
        for (document, entries) in found {
            let place = places.get(&entries[0].id);
            let mut rows = self.entry_rows(&entries, &Own::of("stock", document), place)?;
            for (name, cell) in rows.iter_mut().flat_map(|r| &mut r.cells) {
                if *name == "FEL_D" {
                    *cell = Cell::text("Diverse");
                }
            }
            let ids = entries.iter().map(|e| e.id).collect();
            self.facts.notes.insert(document, (rows, ids));
        }
        Ok(())
    }

    /// SAGA has a row for one article there, without a warehouse: it counts in all those at
    /// sale price.
    pub(super) fn price(&self, head: &StockHead) -> Result<Unit> {
        let lines = self.stock_lines(head)?;
        let [line] = lines.as_slice() else {
            return self.stays(head, "mai multe articole pe un document");
        };
        if head.warehouse.is_some() {
            return self.stays(head, "numai pentru o gestiune");
        }
        let (new, old): (i64, i64) = self.ledger.conn.query_row(
            "SELECT l.price, coalesce(l.previous_price, i.price_with_vat, 0)
             FROM stock_line l JOIN item i ON i.id = l.item WHERE l.id = ?1",
            [line.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let pieces = if head.validated {
            self.facts.repriced.get(&head.id).copied()
        } else {
            let book = self.ledger.stock_book(Some(head.id))?;
            Facts::of(&book).repriced.get(&head.id).copied()
        };
        let pieces = pieces.unwrap_or(0);
        let own = Own::of("stock", head.id);
        let (code, name, _) = self.items.get(&line.item).cloned().unwrap_or_default();
        let difference = rounded(i128::from(pieces) * i128::from(new - old), 100_000);
        Ok(Unit {
            title: format!(
                "Modificarea de preț {} din {}, {name}",
                head.number,
                head.date.format("%d.%m.%Y")
            ),
            rows: vec![Row::new(
                "PV_PV",
                vec![
                    ("ID", Cell::Of(own.clone())),
                    ("STOC", Cell::number(pieces, 3)),
                    ("PV_VECHI", Cell::number(old, 4)),
                    ("PV_NOU", Cell::number(new, 4)),
                    ("DIFERENTE", Cell::number(difference, 2)),
                    ("DATA", Cell::Day(head.date)),
                    ("NR_INT", Cell::text(head.number.clone())),
                    ("COD", Cell::text(code)),
                    ("DENUMIRE", Cell::text(name)),
                    ("VALIDAT", Cell::text(if head.validated { "V" } else { "" })),
                ],
            )],
            own,
            entries: Vec::new(),
        })
    }

    /// Objects in use that are thrown away. Nothing yet while the entry of a validated one
    /// waits for the stock step: in SAGA the two are never apart.
    pub(super) fn scrap(&mut self, head: &StockHead) -> Result<Option<Unit>> {
        let lines = self.stock_lines(head)?;
        let own = Own::of("stock", head.id);
        let (mut rows, mut whole) = (Vec::new(), Money::ZERO);
        let preview;
        let facts = if head.validated {
            &self.facts
        } else {
            preview = Facts::of(&self.ledger.stock_book(Some(head.id))?);
            &preview
        };
        for StockLine {
            id,
            item,
            quantity,
            beside,
            ..
        } in lines
        {
            let (cost, given) = facts.scrapped.get(&id).cloned().unwrap_or_default();
            let used = match given.as_slice() {
                [] => Cell::Null,
                [only] => Cell::Of(Own::of("stock line", *only)),
                _ => {
                    return self
                        .stays(head, "obiecte din mai multe dări în folosință pe o linie")
                        .map(Some);
                }
            };
            whole += cost;
            let (code, name, _) = self.items.get(&item).cloned().unwrap_or_default();
            let price = per_piece(cost, Quantity::from_units(quantity));
            let cells = vec![
                ("ID", Cell::Of(own.clone())),
                ("ID_U", Cell::Of(Own::of("stock line", id))),
                ("CANTITATE", Cell::number(quantity, 3)),
                ("PRET", Cell::number(price, 4)),
                ("VALOARE", Cell::money(cost)),
                ("COD", Cell::text(code)),
                ("DENUMIRE", Cell::text(name)),
                ("UM", Cell::text(self.unit(item))),
            ];
            rows.push(Row {
                // The user of SAGA picks from which one.
                first: vec![("ID_U_DF", used)],
                ..Row::new("CASARE_DET", cells.into_iter().chain(beside).collect())
            });
        }
        let note = self.facts.notes.get(&head.id).cloned();
        if head.validated && note.is_none() && !whole.is_zero() {
            *self
                .left
                .entry("casări care trec după descărcarea stocului din luna lor")
                .or_default() += 1;
            return Ok(None);
        }
        let (place, place_name) = self.place(head.warehouse);
        let (holder, holder_name) = self.holder(head)?;
        rows.insert(
            0,
            Row::new(
                "CASARE",
                vec![
                    ("ID", Cell::Of(own.clone())),
                    ("VALOARE", Cell::money(whole)),
                    ("DATA", Cell::Day(head.date)),
                    ("NR", Cell::text(head.number.clone())),
                    ("GESTIUNE", place),
                    ("DEN_GEST", place_name),
                    ("EXPLICATIE", Cell::text(head.notes.clone())),
                    ("COD_SAL", Cell::text(holder)),
                    ("DEN_SAL", Cell::text(holder_name)),
                    ("VALIDAT", Cell::text(if head.validated { "V" } else { "" })),
                ],
            ),
        );
        let (notes, entries) = note.unwrap_or_default();
        rows.extend(notes);
        Ok(Some(Unit {
            own,
            title: format!(
                "Casarea {} din {}",
                head.number,
                head.date.format("%d.%m.%Y")
            ),
            rows,
            entries,
        }))
    }

    /// Only here, with the reason beside its name.
    fn stays(&self, head: &StockHead, why: &str) -> Result<Unit> {
        let mut unit = self.only_here(head)?;
        unit.title.push_str(&format!(" ({why})"));
        Ok(unit)
    }
}
