//! Stock from files: the opening stock from a spreadsheet or from another company, the
//! lines of a stock document, and the article list that a stocktaking fills in.

use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::catalog::{GroupCategory, Item, Warehouse, WarehouseKind};
use crate::company::Companies;
use crate::decimal::{Decimal, Price, Quantity, divide};
use crate::import_file::{Fields, FileData, field_name};
use crate::ledger::{Actor, Ledger, log};
use crate::master::List;
use crate::money::Money;
use crate::period::Month;
use crate::sheet::{Cell, write_xlsx};
use crate::stock::{IN_USE, StockKind, unit_price};
use crate::stock_doc::{NewStockLine, StockHeader};
use crate::{Error, Result};

/// The columns of an opening stock file, as the template writes them.
pub const OPENING_FIELDS: [&str; 14] = [
    "cod",
    "denumire",
    "cantitate",
    "um",
    "pret",
    "tip",
    "den_tip",
    "pret_vanz",
    "gestiune",
    "den_gest",
    "grupa",
    "cod_bare",
    "lot",
    "valabilitate",
];
/// The columns of the lines of a stock document.
pub const LINE_FIELDS: [&str; 5] = ["cod", "cod_bare", "denumire", "cantitate", "pret"];

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct OpeningOptions {
    /// The field of each column of the file; a column named like a field needs none.
    pub mapping: BTreeMap<String, String>,
    /// Given to the rows without a type, a warehouse or a group.
    pub item_type: Option<String>,
    pub warehouse: Option<i64>,
    pub group: Option<i64>,
    /// The start month of the stock; the one of the table when empty.
    pub month: Option<Month>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct StockImport {
    pub lines: usize,
    pub items_added: usize,
    pub warehouses_added: usize,
    pub documents: Vec<String>,
    pub value: Money,
    pub warnings: Vec<String>,
}

/// One row of stock to take in.
#[derive(Debug, Clone, Default)]
pub(crate) struct Incoming {
    pub row: usize,
    pub code: String,
    pub name: String,
    pub unit: String,
    pub barcode: String,
    pub quantity: Quantity,
    pub price: Price,
    /// The value of the pieces, when it is known more exactly than quantity by price.
    pub value: Option<Money>,
    pub sale_price: Option<Price>,
    pub item_type: String,
    pub warehouse_code: String,
    pub warehouse_name: String,
    pub group: String,
    pub lot: String,
    pub expiry: Option<NaiveDate>,
}

/// Small letters without diacritics, spaces and punctuation, to compare names.
pub(crate) fn plain(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .filter_map(|c| match c {
            'ă' | 'â' => Some('a'),
            'î' => Some('i'),
            'ș' | 'ş' => Some('s'),
            'ț' | 'ţ' => Some('t'),
            c => c.is_alphanumeric().then_some(c),
        })
        .collect()
}

/// A number of a file with at most six decimals, rounded to `places`.
pub(crate) fn rounded(text: &str, places: u32) -> Option<i64> {
    let exact: Decimal<6> = crate::import::number(text).parse().ok()?;
    let units = divide(i128::from(exact.units()), 10_i128.pow(6 - places));
    i64::try_from(units).ok()
}

pub(crate) fn day_of(text: &str) -> Option<NaiveDate> {
    ["%Y-%m-%d", "%d.%m.%Y", "%d/%m/%Y", "%d-%m-%Y"]
        .iter()
        .find_map(|format| NaiveDate::parse_from_str(text, format).ok())
}

/// The value of one field of a row: of the column mapped to it, or of the one named so.
pub(crate) fn read_field<'a>(
    fields: &'a Fields,
    mapping: &BTreeMap<String, String>,
    field: &str,
) -> &'a str {
    let mapped = mapping
        .iter()
        .find(|(_, to)| *to == field)
        .map(|(column, _)| field_name(column));
    let column = mapped.unwrap_or_else(|| {
        // A column that is mapped to something else is not also this field.
        let own = field_name(field);
        if mapping.keys().any(|c| field_name(c) == own) {
            String::new()
        } else {
            own
        }
    });
    fields.get(&column).map_or("", |v| v.trim())
}

fn opening_rows(data: &FileData, options: &OpeningOptions) -> Result<Vec<Incoming>> {
    let mut rows = Vec::new();
    let mut problems = Vec::new();
    for (at, record) in data.records.iter().enumerate() {
        // The first line of the file holds the names.
        let row = at + 2;
        let get = |field| read_field(&record.fields, &options.mapping, field).to_owned();
        let name = get("denumire");
        let quantity = rounded(&get("cantitate"), 3);
        let price = rounded(&get("pret"), 4);
        if name.is_empty() {
            problems.push(format!("Rândul {row}: lipsește denumirea"));
        }
        let Some(quantity) = quantity.filter(|q| *q >= 0) else {
            problems.push(format!(
                "Rândul {row}: cantitatea lipsește sau este negativă"
            ));
            continue;
        };
        let Some(price) = price.filter(|p| *p >= 0) else {
            problems.push(format!("Rândul {row}: prețul lipsește sau este negativ"));
            continue;
        };
        let sale = get("pret_vanz");
        let sale_price = rounded(&sale, 4).filter(|p| *p >= 0);
        if !sale.is_empty() && sale_price.is_none() {
            problems.push(format!("Rândul {row}: prețul de vânzare nu este valid"));
        }
        let expires = get("valabilitate");
        let expiry = day_of(&expires);
        if !expires.is_empty() && expiry.is_none() {
            problems.push(format!("Rândul {row}: valabilitatea nu este o dată"));
        }
        let code = get("cod");
        let kind = get("tip");
        rows.push(Incoming {
            row,
            code,
            name,
            unit: get("um"),
            barcode: get("cod_bare"),
            quantity: Quantity::from_units(quantity),
            price: Price::from_units(price),
            value: None,
            sale_price: sale_price.map(Price::from_units),
            item_type: if kind.is_empty() {
                get("den_tip")
            } else {
                kind
            },
            warehouse_code: get("gestiune"),
            warehouse_name: get("den_gest"),
            group: get("grupa"),
            lot: get("lot"),
            expiry,
        });
    }
    if rows.is_empty() && problems.is_empty() {
        problems.push("Fișierul nu are niciun rând cu date".to_owned());
    }
    if problems.is_empty() {
        Ok(rows)
    } else {
        problems.truncate(50);
        Err(Error::Report(problems))
    }
}

impl Ledger {
    /// Adds the rows of a file to the opening stock, all or none.
    pub fn import_opening_stock(
        &mut self,
        actor: &Actor,
        data: &FileData,
        options: &OpeningOptions,
    ) -> Result<StockImport> {
        let rows = opening_rows(data, options)?;
        // Tried on a copy first, so a row that is refused leaves the books as they were.
        self.scratch()?.add_opening(actor, &rows, options)?;
        self.add_opening(actor, &rows, options)
    }

    pub(crate) fn add_opening(
        &mut self,
        actor: &Actor,
        rows: &[Incoming],
        options: &OpeningOptions,
    ) -> Result<StockImport> {
        let start = self.opening_start(options.month)?;
        let existing = self.stock_documents(StockKind::Opening, start, start)?;
        if existing.iter().any(|d| !d.lines_value.is_zero()) {
            actor.confirm(
                "Există deja stocuri inițiale. Cele din fișier se adaugă la ele. Continuați?"
                    .to_owned(),
            )?;
        }
        let mut result = StockImport::default();
        let mut warehouses = self.warehouses()?;
        let types = self.item_types()?;
        let groups = self.groups(GroupCategory::Items)?;
        let items = self.items()?;
        let mut by_code: HashMap<String, i64> = HashMap::new();
        let mut by_barcode: HashMap<String, i64> = HashMap::new();
        let mut by_name: HashMap<String, i64> = HashMap::new();
        let mut known: HashMap<i64, Item> = HashMap::new();
        for item in items {
            by_code.insert(item.code.clone(), item.id);
            if !item.barcode.is_empty() {
                by_barcode.insert(item.barcode.clone(), item.id);
            }
            by_name.entry(item.name.to_lowercase()).or_insert(item.id);
            known.insert(item.id, item);
        }
        let branch = self.branch_index_of(List::Items)?;
        let next = self.next_code(List::Items)?;
        let mut number: u64 = next
            .strip_suffix(&branch)
            .unwrap_or(&next)
            .parse()
            .unwrap_or(1);
        let mut lines: BTreeMap<i64, Vec<(usize, i64)>> = BTreeMap::new();
        for (at, row) in rows.iter().enumerate() {
            let fail = |error: Error| Error::Report(vec![format!("Rândul {}: {error}", row.row)]);
            let warehouse = self
                .warehouse_of(actor, row, options, &mut warehouses, &mut result)
                .map_err(fail)?;
            let found = if row.code.is_empty() {
                by_barcode
                    .get(&row.barcode)
                    .or_else(|| by_name.get(&row.name.to_lowercase()))
            } else {
                by_code.get(&row.code)
            };
            let item = match found.copied() {
                Some(id) => {
                    let item = known.get(&id).ok_or(Error::UnknownRecord("Articolul"))?;
                    if plain(&item.name) != plain(&row.name) {
                        result.warnings.push(format!(
                            "Rândul {}: codul {} are denumirea {}; s-a păstrat aceasta, nu {}",
                            row.row, item.code, item.name, row.name
                        ));
                    }
                    let priced = item.price_with_vat.is_some_and(|p| p != Price::ZERO);
                    if let Some(price) = row.sale_price.filter(|_| !priced) {
                        let mut item = item.clone();
                        (item.price, item.price_with_vat) = (None, Some(price));
                        let saved = self.save_item(actor, Some(id), &item).map_err(fail)?;
                        known.insert(id, saved);
                    }
                    id
                }
                None => {
                    let wanted = if row.item_type.is_empty() {
                        options.item_type.clone().unwrap_or_default()
                    } else {
                        row.item_type.clone()
                    };
                    let item_type = types
                        .iter()
                        .find(|t| t.code == wanted)
                        .or_else(|| types.iter().find(|t| plain(&t.name) == plain(&wanted)))
                        .ok_or_else(|| {
                            fail(Error::Rule(if wanted.is_empty() {
                                "alegeți tipul de articol".to_owned()
                            } else {
                                format!("tipul de articol „{wanted}” nu există")
                            }))
                        })?;
                    let group = if row.group.is_empty() {
                        options.group
                    } else {
                        let found = groups
                            .iter()
                            .find(|g| g.code == row.group || plain(&g.name) == plain(&row.group));
                        Some(
                            found
                                .ok_or_else(|| {
                                    fail(Error::Rule(format!(
                                        "grupa „{}” nu există în nomenclator",
                                        row.group
                                    )))
                                })?
                                .id,
                        )
                    };
                    let code = if row.code.is_empty() {
                        while by_code.contains_key(&format!("{number:08}{branch}")) {
                            number += 1;
                        }
                        format!("{number:08}{branch}")
                    } else {
                        row.code.clone()
                    };
                    let item = Item {
                        code,
                        name: row.name.clone(),
                        unit: if row.unit.is_empty() {
                            "BUC".to_owned()
                        } else {
                            row.unit.to_uppercase()
                        },
                        item_type: item_type.code.clone(),
                        price_with_vat: row.sale_price,
                        barcode: row.barcode.clone(),
                        group,
                        ..Item::default()
                    };
                    let saved = self.save_item(actor, None, &item).map_err(fail)?;
                    result.items_added += 1;
                    by_code.insert(saved.code.clone(), saved.id);
                    if !saved.barcode.is_empty() {
                        by_barcode.insert(saved.barcode.clone(), saved.id);
                    }
                    by_name.insert(saved.name.to_lowercase(), saved.id);
                    let id = saved.id;
                    known.insert(id, saved);
                    id
                }
            };
            lines.entry(warehouse).or_default().push((at, item));
        }
        for (warehouse, taken) in lines {
            let open = existing
                .iter()
                .find(|d| !d.validated && d.header.warehouse == Some(warehouse));
            let (document, number) = match open {
                Some(found) => (found.id, found.header.number.clone()),
                None => {
                    let header = StockHeader {
                        kind: StockKind::Opening,
                        number: String::new(),
                        date: start,
                        warehouse: Some(warehouse),
                        target: None,
                        item: None,
                        quantity: Quantity::ZERO,
                        price: Price::ZERO,
                        notes: "Preluare din fișier".to_owned(),
                    };
                    let made = self.save_stock_document(actor, None, &header)?;
                    (made.id, made.header.number)
                }
            };
            let tx = self.write()?;
            let header = self.stock_document(document)?.0.header;
            let catalog = self.catalog()?;
            for (at, item) in taken {
                let row = &rows[at];
                let fail =
                    |error: Error| Error::Report(vec![format!("Rândul {}: {error}", row.row)]);
                if row.quantity == Quantity::ZERO {
                    continue;
                }
                self.usable_item(item).map_err(fail)?;
                let value = match row.value {
                    Some(value) => value,
                    None => row.quantity.times(row.price)?,
                };
                let new = NewStockLine {
                    item,
                    quantity: row.quantity,
                    price: row.price,
                    value: Some(value),
                    ..NewStockLine::default()
                };
                let new = self
                    .complete_stock_line(&catalog, &header, &new)
                    .map_err(fail)?;
                let line = self.write_stock_line(&tx, document, None, &new)?;
                if !row.lot.is_empty() {
                    self.put_lot_item(&tx, item, true)?;
                    let lot = self.lot_of(&tx, item, &row.lot, row.expiry)?;
                    self.set_stock_lot(&tx, line, Some(lot))?;
                }
                result.lines += 1;
                result.value += value;
            }
            log(&tx, actor, "preluare stocuri inițiale", &number)?;
            tx.commit()?;
            result.documents.push(number);
        }
        Ok(result)
    }

    /// The quantity-value warehouse of a row, made when the file names a new one.
    fn warehouse_of(
        &mut self,
        actor: &Actor,
        row: &Incoming,
        options: &OpeningOptions,
        warehouses: &mut Vec<Warehouse>,
        result: &mut StockImport,
    ) -> Result<i64> {
        let found = if !row.warehouse_code.is_empty() {
            warehouses.iter().find(|w| w.code == row.warehouse_code)
        } else if !row.warehouse_name.is_empty() {
            warehouses
                .iter()
                .find(|w| plain(&w.name) == plain(&row.warehouse_name))
        } else {
            let only = warehouses
                .iter()
                .filter(|w| w.kind == WarehouseKind::QuantityValue);
            match (options.warehouse, only.clone().count()) {
                (Some(id), _) => warehouses.iter().find(|w| w.id == id),
                (None, 1) => warehouses
                    .iter()
                    .find(|w| w.kind == WarehouseKind::QuantityValue),
                _ => return Err(Error::MissingField("Gestiunea")),
            }
        };
        if let Some(found) = found {
            if found.kind != WarehouseKind::QuantityValue {
                return Err(Error::Refused(
                    "Stocurile se preiau doar în gestiuni cantitativ-valorice",
                ));
            }
            return Ok(found.id);
        }
        if row.warehouse_code.is_empty() && row.warehouse_name.is_empty() {
            return Err(Error::UnknownRecord("Gestiunea"));
        }
        let new = Warehouse {
            code: row.warehouse_code.clone(),
            name: if row.warehouse_name.is_empty() {
                format!("GESTIUNEA {}", row.warehouse_code)
            } else {
                row.warehouse_name.clone()
            },
            ..Warehouse::default()
        };
        let saved = self.save_warehouse(actor, None, &new)?;
        result.warehouses_added += 1;
        let id = saved.id;
        warehouses.push(saved);
        Ok(id)
    }

    /// Adds the rows of a file to the lines of an unvalidated document. In a stocktaking
    /// the counted quantity of a listed article is set; the other lines stay.
    pub fn import_stock_lines(
        &mut self,
        actor: &Actor,
        document: i64,
        data: &FileData,
        mapping: &BTreeMap<String, String>,
    ) -> Result<usize> {
        let tx = self.write()?;
        let header = self.stock_document(document)?.0;
        if header.validated {
            return Err(Error::Validated(header.header.number));
        }
        let header = header.header;
        self.check_date(actor, header.date)?;
        let catalog = self.catalog()?;
        let mut by_code = HashMap::new();
        let mut by_barcode = HashMap::new();
        let mut by_name = HashMap::new();
        for item in catalog.items.values() {
            by_code.insert(item.code.clone(), item.id);
            if !item.barcode.is_empty() {
                by_barcode.insert(item.barcode.clone(), item.id);
            }
            by_name.insert(item.name.to_lowercase(), item.id);
        }
        let present: HashMap<i64, i64> = self
            .stored_stock_lines(document)?
            .iter()
            .map(|l| (l.item, l.id))
            .collect();
        let mut problems = Vec::new();
        // Counted articles that are not known, which a stocktaking can leave out.
        let mut unknown = Vec::new();
        let mut added = 0;
        for (at, record) in data.records.iter().enumerate() {
            let row = at + 2;
            let get = |field| read_field(&record.fields, mapping, field);
            let (code, barcode, name) = (get("cod"), get("cod_bare"), get("denumire"));
            let typed = get("cantitate");
            // A stocktaking list can come back with rows that were not counted.
            if typed.is_empty() && header.kind == StockKind::Count {
                continue;
            }
            let item = if !code.is_empty() {
                by_code.get(code)
            } else if !barcode.is_empty() {
                by_barcode.get(barcode)
            } else {
                by_name.get(&name.to_lowercase())
            };
            let Some(&item) = item else {
                let shown = [code, barcode, name].into_iter().find(|t| !t.is_empty());
                let shown = shown.unwrap_or_default();
                if header.kind == StockKind::Count {
                    unknown.push(shown.to_owned());
                } else {
                    problems.push(format!(
                        "Rândul {row}: articolul „{shown}” nu există în Articole"
                    ));
                }
                continue;
            };
            let Some(quantity) = rounded(typed, 3) else {
                problems.push(format!("Rândul {row}: cantitatea nu este validă"));
                continue;
            };
            let price = get("pret");
            let price = match rounded(price, 4) {
                Some(price) => Price::from_units(price),
                None if price.is_empty() => Price::ZERO,
                None => {
                    problems.push(format!("Rândul {row}: prețul nu este valid"));
                    continue;
                }
            };
            let new = NewStockLine {
                item,
                quantity: Quantity::from_units(quantity),
                price,
                ..NewStockLine::default()
            };
            let id = present
                .get(&item)
                .copied()
                .filter(|_| header.kind == StockKind::Count);
            // What a stocktaking already lists is counted also when it is blocked.
            if id.is_none()
                && let Err(error) = self.usable_item(item)
            {
                problems.push(format!("Rândul {row}: {error}"));
                continue;
            }
            match self.complete_stock_line(&catalog, &header, &new) {
                Ok(mut new) => {
                    // The listed price of a counted article stays when the file has none.
                    if let Some(id) = id
                        && price == Price::ZERO
                    {
                        new.price = self
                            .stored_stock_lines(document)?
                            .iter()
                            .find(|l| l.id == id)
                            .map_or(Price::ZERO, |l| l.price);
                    }
                    self.write_stock_line(&tx, document, id, &new)?;
                    added += 1;
                }
                Err(error) => problems.push(format!("Rândul {row}: {error}")),
            }
        }
        if !problems.is_empty() {
            problems.truncate(50);
            return Err(Error::Report(problems));
        }
        if !unknown.is_empty() {
            let count = unknown.len();
            unknown.truncate(20);
            actor.confirm(format!(
                "Coduri care nu există în Articole ({count}): {}. Importați numai rândurile recunoscute?",
                unknown.join(", ")
            ))?;
        }
        let detail = format!("{} {}: {added} linii", header.kind.label(), header.number);
        log(&tx, actor, "import linii", &detail)?;
        tx.commit()?;
        Ok(added)
    }

    /// The articles of a stocktaking as a workbook to fill in and import back.
    pub fn count_sheet(&self, document: i64) -> Result<Vec<u8>> {
        let (header, lines) = self.stock_document(document)?;
        if header.header.kind != StockKind::Count {
            return Err(Error::UnknownRecord("Inventarul"));
        }
        let text = |t: &str| Cell::Text(t.to_owned());
        let head = [
            "cod",
            "denumire",
            "cod_bare",
            "um",
            "tip_articol",
            "pret_lista",
            "stoc_scriptic",
            "cantitate",
            "stoc_faptic",
            "diferenta",
            "valoare_diferenta",
        ];
        let mut rows = vec![head.map(text).to_vec()];
        let catalog = self.catalog()?;
        for line in lines {
            let article = catalog.item(line.item)?;
            let listed = if line.price == Price::ZERO {
                line.listed.unwrap_or_default()
            } else {
                line.price
            };
            rows.push(vec![
                text(&line.code),
                text(&line.name),
                text(&article.barcode),
                text(&line.unit),
                text(&line.kind_name),
                Cell::Number(listed.to_string()),
                line.book
                    .map_or_else(|| text(""), |q| Cell::Number(q.to_string())),
                // The column to fill in; what was counted already stands beside it.
                text(""),
                Cell::Number(line.quantity.to_string()),
                line.book.map_or_else(
                    || text(""),
                    |q| {
                        Cell::Number(
                            Quantity::from_units(line.quantity.units() - q.units()).to_string(),
                        )
                    },
                ),
                Cell::Number(line.value.to_string()),
            ]);
        }
        write_xlsx("Inventar", &rows)
    }
}

/// An empty workbook with the columns of the opening stock.
pub fn opening_template() -> Result<Vec<u8>> {
    let names = OPENING_FIELDS.map(|f| Cell::Text(f.to_owned()));
    write_xlsx("Stocuri initiale", &[names.to_vec()])
}

impl Companies {
    /// Adds to the opening stock of `code` what `source` holds on the day before the first
    /// month of `code`, at cost. Items and warehouses are matched by their codes.
    pub fn take_over_stock(
        &self,
        actor: &Actor,
        code: &str,
        source: &str,
        month: Option<Month>,
    ) -> Result<StockImport> {
        if code == source {
            return Err(Error::Refused("Alegeți altă societate decât cea curentă"));
        }
        let from = self.ledger(source)?;
        let mut into = self.ledger(code)?;
        let start = into.opening_start(month)?;
        let end = start.pred_opt().ok_or(Error::InvalidPeriod)?;
        let catalog = from.catalog()?;
        let groups = from.groups(GroupCategory::Items)?;
        // A group is kept only when this company has one of the same name.
        let own = into.groups(GroupCategory::Items)?;
        let book = from.stock_book_until(None, Some(end))?;
        let mut rows = Vec::new();
        for (&(warehouse, item), pile) in &book.piles {
            if warehouse == IN_USE {
                continue;
            }
            let article = catalog.item(item)?;
            let place = catalog.warehouse(warehouse)?;
            for (lot, quantity, value) in from.lots_of(pile)? {
                let cost = value.cost;
                if quantity.units() <= 0 {
                    continue;
                }
                let (lot, expiry) = lot.unwrap_or_default();
                rows.push(Incoming {
                    row: rows.len() + 1,
                    code: article.code.clone(),
                    name: article.name.clone(),
                    unit: article.unit.clone(),
                    barcode: article.barcode.clone(),
                    quantity,
                    price: unit_price(cost, quantity),
                    value: Some(cost),
                    sale_price: article.price_with_vat,
                    item_type: article.item_type.clone(),
                    warehouse_code: place.code.clone(),
                    warehouse_name: place.name.clone(),
                    group: groups
                        .iter()
                        .find(|g| Some(g.id) == article.group)
                        .filter(|g| own.iter().any(|o| plain(&o.name) == plain(&g.name)))
                        .map_or_else(String::new, |g| g.name.clone()),
                    lot,
                    expiry,
                });
            }
        }
        if rows.is_empty() {
            return Err(Error::Refused(
                "Societatea sursă nu are stoc la data preluării",
            ));
        }
        let options = OpeningOptions {
            month,
            ..OpeningOptions::default()
        };
        into.scratch()?.add_opening(actor, &rows, &options)?;
        into.add_opening(actor, &rows, &options)
    }
}
