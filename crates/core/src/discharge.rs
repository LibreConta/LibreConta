//! "Descărcare manuală": the table of the lots and receipts that a line can take from, what
//! it takes from each, and which lines of a document still need it.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use chrono::NaiveDate;
use serde::Serialize;

use crate::decimal::{Price, Quantity};
use crate::document::Direction;
use crate::ledger::{Ledger, StockMethod};
use crate::lots::Lines;
use crate::money::Money;
use crate::stock::{Book, Movement, Origin, Pick, Share, StockKind, unit_price};
use crate::{Error, Result};

/// One lot of one receipt that still has pieces.
#[derive(Debug, Clone, Serialize)]
pub struct DischargeRow {
    pub number: String,
    pub date: NaiveDate,
    pub explanation: String,
    pub lot: String,
    pub expiry: Option<NaiveDate>,
    pub receipt: String,
    pub price: Price,
    /// What the receipt brought into the warehouse, and what is left of it for the line.
    pub received: Quantity,
    pub left: Quantity,
    /// What the line takes, as chosen before.
    pub taken: Quantity,
    /// What it would take by itself: the lot that expires first, or else by the method.
    pub proposed: Quantity,
}

#[derive(Debug, Clone, Serialize)]
pub struct Discharge {
    /// 0 for the product that a disassembly takes apart.
    pub line: i64,
    pub code: String,
    pub name: String,
    pub unit: String,
    pub warehouse: String,
    pub quantity: Quantity,
    /// The day on which the pieces leave.
    pub date: NaiveDate,
    /// Whether the user has chosen before; `taken` says what.
    pub chosen: bool,
    pub rows: Vec<DischargeRow>,
}

/// A line that still needs the user before its document can be validated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OpenLine {
    /// 0 for the product of a production, or what a disassembly takes apart.
    pub line: i64,
    pub item: i64,
    pub name: String,
    /// It brings pieces in and has to name their lot; the others take pieces out.
    pub incoming: bool,
}

/// A line of a document that takes pieces out of a warehouse.
struct Issue {
    line: i64,
    item: i64,
    warehouse: i64,
    quantity: i64,
    date: NaiveDate,
    shares: Vec<Share>,
}

/// What one lot of one receipt holds.
struct Heap {
    pick: Pick,
    date: NaiveDate,
    price: Price,
    left: i64,
}

impl Heap {
    /// A pick of an earlier day can name less than the heap does, or its receipt can be mixed
    /// by now.
    fn fits(&self, pick: Pick) -> bool {
        pick.lot.is_none_or(|lot| self.pick.lot == Some(lot))
            && match pick.receipt {
                None => true,
                Some(Origin::Loose) => self.pick.lot.is_none(),
                receipt => receipt == self.pick.receipt,
            }
    }
}

/// Shares a quantity among heaps in their order, and says what each of them gives.
fn share_out(
    heaps: &[Heap],
    order: impl Iterator<Item = usize>,
    left: &[i64],
    wanted: i64,
) -> Vec<i64> {
    let mut given = vec![0; heaps.len()];
    let mut wanted = wanted;
    for at in order {
        let part = wanted.min(left[at]).max(0);
        given[at] = part;
        wanted -= part;
    }
    given
}

impl Ledger {
    /// The table of a line of a purchase or sale, or of a stock document. Line 0 is the
    /// product of a disassembly.
    pub fn discharge(&self, document: i64, line: i64, stock: bool) -> Result<Discharge> {
        let issues = self.issues(document, stock)?;
        let own = issues
            .iter()
            .find(|i| i.line == line)
            .ok_or(Error::Refused(
                "Linia nu scoate din stoc articole urmărite cantitativ-valoric",
            ))?;
        if !self.sees_warehouse(own.warehouse) {
            return Err(Error::Forbidden("a opera pe această gestiune"));
        }
        let catalog = self.catalog()?;
        let article = catalog.item(own.item)?;
        let day = self.stock_book_until(None, Some(own.date))?;
        let heaps = self.heaps(&day, &self.stock_book(None)?, own)?;
        // What the other lines of the document already take is not there any more.
        let left = free(&heaps, issues.iter().filter(|i| i.line != line), own);
        let mut taken = vec![0; heaps.len()];
        for (at, quantity) in chosen(&heaps, &left, &own.shares) {
            taken[at] += quantity;
        }
        let names = self.lot_names()?;
        let expiry = |heap: &Heap| {
            let lot = heap.pick.lot.and_then(|id| names.get(&id));
            lot.and_then(|l| l.1).unwrap_or(NaiveDate::MAX)
        };
        let mut order: Vec<usize> = (0..heaps.len()).collect();
        if self.stock_method_on(own.date)? == StockMethod::Lifo {
            order.reverse();
        }
        order.sort_by_key(|at| expiry(&heaps[*at]));
        let proposed = share_out(&heaps, order.into_iter(), &left, own.quantity);
        let texts = self.receipt_texts(&day.movements)?;
        let mut rows = Vec::new();
        for (at, heap) in heaps.iter().enumerate() {
            if left[at] <= 0 {
                continue;
            }
            let (lot, expiry) = heap
                .pick
                .lot
                .and_then(|id| names.get(&id).cloned())
                .unwrap_or_default();
            let brought: Vec<&Movement> = day
                .movements
                .iter()
                .filter(|m| (m.warehouse, m.item) == (own.warehouse, own.item))
                .filter(|m| m.brought(heap.pick) > 0)
                .collect();
            let received: i64 = brought.iter().map(|m| m.brought(heap.pick)).sum();
            // The average cost names no receipt, but a lot that came with a single one has it.
            let origin = match (heap.pick.receipt, brought.as_slice()) {
                (Some(Origin::Loose) | None, [only]) => only.receipt,
                (receipt, _) => receipt,
            };
            let text = origin.and_then(|origin| texts.get(&origin));
            rows.push(DischargeRow {
                number: text.map_or_else(String::new, |t| t.0.clone()),
                explanation: text.map_or_else(|| "Cost mediu".to_owned(), |t| t.1.clone()),
                date: heap.date,
                lot,
                expiry,
                receipt: heap.pick.receipt.map(Origin::key).unwrap_or_default(),
                price: heap.price,
                received: Quantity::from_units(received.max(left[at])),
                left: Quantity::from_units(left[at]),
                taken: Quantity::from_units(taken[at]),
                proposed: Quantity::from_units(proposed[at]),
            });
        }
        rows.sort_by_key(|r| r.date);
        Ok(Discharge {
            line,
            code: article.code.clone(),
            name: article.name.clone(),
            unit: article.unit.clone(),
            warehouse: catalog.warehouse(own.warehouse)?.name.clone(),
            quantity: Quantity::from_units(own.quantity),
            date: own.date,
            chosen: !own.shares.is_empty(),
            rows,
        })
    }

    /// The lines of a document whose lots or receipts the user has to choose before the
    /// document can be validated.
    pub fn open_discharges(&self, document: i64, stock: bool) -> Result<Vec<OpenLine>> {
        let followed = self.lot_items()?;
        let methods = self.stock_methods()?;
        if followed.is_empty() && !methods.iter().any(|m| m.1 == StockMethod::Manual) {
            return Ok(Vec::new());
        }
        let catalog = self.catalog()?;
        let open_line = |line, item, incoming| -> Result<OpenLine> {
            Ok(OpenLine {
                line,
                item,
                name: catalog.item(item)?.name.clone(),
                incoming,
            })
        };
        let last = self.stock_book(None)?;
        let mut days: BTreeMap<NaiveDate, Book> = BTreeMap::new();
        let issues = self.issues(document, stock)?;
        let mut open = Vec::new();
        for (line, item) in self.receipts_without_lot(document, stock)? {
            if followed.contains(&item) {
                open.push(open_line(line, item, true)?);
            }
        }
        for (at, issue) in issues.iter().enumerate() {
            let lots = followed.contains(&issue.item);
            if !lots && self.stock_method_on(issue.date)? != StockMethod::Manual {
                continue;
            }
            let day = match days.entry(issue.date) {
                Entry::Occupied(book) => book.into_mut(),
                Entry::Vacant(place) => {
                    place.insert(self.stock_book_until(None, Some(issue.date))?)
                }
            };
            let heaps = self.heaps(day, &last, issue)?;
            let left = free(&heaps, issues[..at].iter(), issue);
            // With a single receipt there is nothing to choose, and with none nothing to show.
            if heaps.is_empty() || !lots && issue.shares.is_empty() && heaps.len() < 2 {
                continue;
            }
            let taken: i64 = chosen(&heaps, &left, &issue.shares)
                .iter()
                .map(|t| t.1)
                .sum();
            let whole: i64 = issue.shares.iter().map(|s| s.quantity).sum();
            if taken != issue.quantity || whole != issue.quantity {
                open.push(open_line(issue.line, issue.item, false)?);
            }
        }
        Ok(open)
    }

    /// The lines, with their articles, that bring pieces in and name no lot. Line 0 is the
    /// product of a production.
    fn receipts_without_lot(&self, document: i64, stock: bool) -> Result<Vec<(i64, i64)>> {
        let catalog = self.catalog()?;
        let lots = self.chosen_lots(stock)?;
        let shares = self.chosen_shares(if stock { Lines::Stock } else { Lines::Trade })?;
        let mut found = Vec::new();
        let mut add = |line: i64, item: i64, warehouse: i64| {
            let named = lots.contains_key(&line) || shares.contains_key(&line);
            if !named && catalog.tracks(warehouse, item) {
                found.push((line, item));
            }
        };
        if stock {
            let header = self.stock_document(document)?.0.header;
            let place = header.warehouse.unwrap_or_default();
            for line in self.stored_stock_lines(document)? {
                let incoming = match header.kind {
                    StockKind::Opening | StockKind::Disassembly => true,
                    StockKind::Special => line.quantity.units() > 0,
                    StockKind::Production => line.quantity.units() < 0,
                    _ => false,
                };
                if incoming {
                    add(line.id, line.item, line.warehouse.unwrap_or(place));
                }
            }
            if let (StockKind::Production, Some(item)) = (header.kind, header.item)
                && !self.product_lots()?.contains_key(&document)
                && catalog.tracks(place, item)
            {
                found.push((0, item));
            }
        } else {
            let header = self.document(document)?.header;
            for line in self.lines(document)? {
                let incoming = (header.direction == Direction::In) != line.quantity.is_negative();
                if let (Some(item), Some(warehouse), None) =
                    (line.item, line.warehouse, line.note_line)
                    && incoming
                {
                    add(line.id, item, warehouse);
                }
            }
        }
        Ok(found)
    }

    pub(crate) fn stock_method_on(&self, date: NaiveDate) -> Result<StockMethod> {
        let methods = self.stock_methods()?;
        let method = methods.iter().rev().find(|(since, _)| *since <= date);
        Ok(method.map_or_else(StockMethod::default, |(_, m)| *m))
    }

    /// The pieces that a line can take: those of its day that no later document took.
    fn heaps(&self, day: &Book, last: &Book, issue: &Issue) -> Result<Vec<Heap>> {
        let key = (issue.warehouse, issue.item);
        // The average cost mixes the receipts of a lot, so only the lot can be named.
        let average = self.stock_method_on(issue.date)? == StockMethod::Average;
        let pick_of = |lot: &crate::stock::Lot| Pick {
            lot: lot.tag,
            receipt: match lot.origin {
                _ if average => lot.tag.is_none().then_some(Origin::Loose),
                origin => origin.or(Some(Origin::Mixed)),
            },
        };
        let mut still: BTreeMap<(Option<i64>, Option<Origin>), i64> = BTreeMap::new();
        for lot in last.piles.get(&key).into_iter().flat_map(|p| &p.lots) {
            let pick = pick_of(lot);
            *still.entry((pick.lot, pick.receipt)).or_default() += lot.quantity;
        }
        let mut heaps: Vec<(Heap, Money)> = Vec::new();
        for lot in day.piles.get(&key).into_iter().flat_map(|p| &p.lots) {
            let pick = pick_of(lot);
            if let Some((heap, value)) = heaps.iter_mut().find(|h| h.0.pick == pick) {
                heap.left += lot.quantity;
                *value += lot.value.total();
            } else {
                let heap = Heap {
                    pick,
                    date: lot.date,
                    price: Price::ZERO,
                    left: lot.quantity,
                };
                heaps.push((heap, lot.value.total()));
            }
        }
        Ok(heaps
            .into_iter()
            .map(|(mut heap, value)| {
                heap.price = unit_price(value, Quantity::from_units(heap.left));
                let now = still.get(&(heap.pick.lot, heap.pick.receipt));
                heap.left = heap.left.min(now.copied().unwrap_or(0));
                heap
            })
            .filter(|h| h.left > 0)
            .collect())
    }

    /// The lines of a document that take pieces out of the warehouses followed by quantity.
    fn issues(&self, document: i64, stock: bool) -> Result<Vec<Issue>> {
        let catalog = self.catalog()?;
        let lots = self.chosen_lots(stock)?;
        let picks = self.chosen_receipts(stock)?;
        let shares = self.chosen_shares(if stock { Lines::Stock } else { Lines::Trade })?;
        let shares_of = |line: i64, quantity: i64| {
            let pick = Pick {
                lot: lots.get(&line).copied(),
                receipt: picks.get(&line).copied(),
            };
            match shares.get(&line) {
                Some(shares) => shares.clone(),
                None if pick.lot.is_some() || pick.receipt.is_some() => {
                    vec![Share { pick, quantity }]
                }
                None => Vec::new(),
            }
        };
        let mut issues = Vec::new();
        if stock {
            let header = self.stock_document(document)?.0.header;
            let days = self.consumption_days()?;
            for line in self.stored_stock_lines(document)? {
                let quantity = match header.kind {
                    StockKind::Transfer
                    | StockKind::Consumption
                    | StockKind::Production
                    | StockKind::Use => line.quantity.units(),
                    StockKind::Special => -line.quantity.units(),
                    _ => 0,
                };
                let day = days.get(&line.id).copied();
                // The validated consumption of a long production is in the books already.
                if quantity <= 0 || day.is_some_and(|d| d.1) {
                    continue;
                }
                issues.push(Issue {
                    line: line.id,
                    item: line.item,
                    warehouse: line.warehouse.or(header.warehouse).unwrap_or_default(),
                    quantity,
                    date: day.map_or(header.date, |d| d.0),
                    shares: shares_of(line.id, quantity),
                });
            }
            if let (StockKind::Disassembly, Some(item), Some(warehouse)) =
                (header.kind, header.item, header.warehouse)
            {
                let quantity = header.quantity.units();
                let named = self.chosen_shares(Lines::Product)?.remove(&document);
                let lot = self.product_lots()?.get(&document).copied();
                let one = lot.map(|lot| Share {
                    pick: Pick {
                        lot: Some(lot),
                        receipt: None,
                    },
                    quantity,
                });
                issues.push(Issue {
                    line: 0,
                    item,
                    warehouse,
                    quantity,
                    date: header.date,
                    shares: named.unwrap_or_else(|| one.into_iter().collect()),
                });
            }
        } else {
            let header = self.document(document)?.header;
            for line in self.lines(document)? {
                let (Some(item), Some(warehouse), None) =
                    (line.item, line.warehouse, line.note_line)
                else {
                    continue;
                };
                let quantity = match header.direction {
                    Direction::In => -line.quantity.units(),
                    Direction::Out => line.quantity.units(),
                };
                issues.push(Issue {
                    line: line.id,
                    item,
                    warehouse,
                    quantity,
                    date: header.date,
                    shares: shares_of(line.id, quantity),
                });
            }
        }
        issues.retain(|i| i.quantity > 0 && catalog.tracks(i.warehouse, i.item));
        Ok(issues)
    }
}

/// What the picks of a line take from each heap, by its place.
fn chosen(heaps: &[Heap], left: &[i64], shares: &[Share]) -> Vec<(usize, i64)> {
    let mut left = left.to_vec();
    let mut taken = Vec::new();
    for share in shares {
        let fitting = (0..heaps.len()).filter(|at| heaps[*at].fits(share.pick));
        let given = share_out(heaps, fitting, &left, share.quantity);
        for (at, quantity) in given.into_iter().enumerate().filter(|g| g.1 > 0) {
            left[at] -= quantity;
            taken.push((at, quantity));
        }
    }
    taken
}

/// What the heaps still hold for a line after other lines of the document took their share.
fn free<'a>(heaps: &[Heap], others: impl Iterator<Item = &'a Issue>, own: &Issue) -> Vec<i64> {
    let mut left: Vec<i64> = heaps.iter().map(|h| h.left).collect();
    for other in others.filter(|i| (i.item, i.warehouse) == (own.item, own.warehouse)) {
        for (at, quantity) in chosen(heaps, &left, &other.shares) {
            left[at] -= quantity;
        }
    }
    left
}
