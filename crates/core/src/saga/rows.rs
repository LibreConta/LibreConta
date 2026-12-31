//! What stands in these books, as the rows that SAGA C 3.0 keeps of it. How SAGA writes a
//! record was seen in its own databases: every kind of row made here is held against the rows
//! of the same record that SAGA itself wrote (see the tests).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use chrono::NaiveDate;
use rusqlite::params;

use super::rows_currency::Apart;
use crate::decimal::Quantity;
use crate::document::{Direction, Document, DocumentFilter};
use crate::ledger::Ledger;
use crate::money::Money;
use crate::period::Month;
use crate::stock::{Book, Source, StockKind};
use crate::{Error, Result};

// Kinds of records in files of their own.
#[path = "rows_assets.rs"]
mod rows_assets;
#[path = "rows_books.rs"]
pub(super) mod rows_books;
#[path = "rows_stock.rs"]
mod rows_stock;

/// A number that SAGA gives to a record of ours: the kind of the record and its number here.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Own(pub &'static str, pub String);

impl Own {
    pub fn of(kind: &'static str, id: i64) -> Own {
        Own(kind, id.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Cell {
    Null,
    Text(String),
    /// A whole number and its decimals.
    Number(i64, u8),
    Day(NaiveDate),
    /// The number that SAGA has, or will get, for this record.
    Of(Own),
}

impl Cell {
    pub(super) fn text(value: impl Into<String>) -> Cell {
        let value: String = value.into();
        // An empty text is nothing there.
        if value.trim().is_empty() {
            Cell::Null
        } else {
            Cell::Text(value)
        }
    }

    pub(super) fn money(value: Money) -> Cell {
        match value.bani() {
            0 => Cell::Null,
            bani => Cell::Number(bani, 2),
        }
    }

    pub(super) fn number(units: i64, places: u8) -> Cell {
        if units == 0 {
            Cell::Null
        } else {
            Cell::Number(units, places)
        }
    }

    pub(super) fn flag(on: bool) -> Cell {
        if on { Cell::Number(1, 0) } else { Cell::Null }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Row {
    pub table: &'static str,
    pub cells: Vec<(&'static str, Cell)>,
    /// What only a new row gets: SAGA or its user may have changed it since.
    pub first: Vec<(&'static str, Cell)>,
}

impl Row {
    pub(super) fn new(table: &'static str, cells: Vec<(&'static str, Cell)>) -> Row {
        Row {
            table,
            cells,
            first: Vec::new(),
        }
    }

    pub fn cell(&self, column: &str) -> &Cell {
        let found = self.cells.iter().find(|(name, _)| *name == column);
        found.map_or(&Cell::Null, |(_, cell)| cell)
    }
}

/// One record with everything that belongs to it. It goes over whole or not at all.
#[derive(Debug, Clone)]
pub(super) struct Unit {
    pub own: Own,
    /// In the words of a person.
    pub title: String,
    pub rows: Vec<Row>,
    /// The entries here that stand in its note.
    pub entries: Vec<i64>,
}

impl Unit {
    /// The transport invoices that stand inside this purchase.
    pub fn typed(&self) -> Vec<Own> {
        self.rows
            .iter()
            .filter(|r| r.table == "INTRARI_ASOC")
            .filter_map(|r| match r.cell("ID_INTRARE") {
                Cell::Of(own) => Some(own.clone()),
                _ => None,
            })
            .collect()
    }
}

/// The table of what SAGA would keep in tables that are not written. It is there only so that
/// a change in it is seen.
pub(super) const ONLY_HERE: &str = "";

/// What stays only here, with how many: SAGA has no place for it, or it is not written yet.
pub(super) type Left = BTreeMap<&'static str, usize>;

/// The kind of an entry in the words of SAGA.
fn kind(own: &str) -> &str {
    match own {
        "Intrări" => "Intrari",
        "Ieșiri" => "Iesiri",
        "Închidere" => "Inchidere",
        "Casa - valută" => "Casa - valuta",
        "Banca - valută" => "Banca - valuta",
        "Deconturi - valută" => "Deconturi - valuta",
        "TVA - plată" => "TVA - plata",
        "TVA - încasare" => "TVA - incasare",
        other => other,
    }
}

struct Entry {
    id: i64,
    compound: Option<i64>,
    side: Option<String>,
    head: Option<String>,
    date: NaiveDate,
    document: String,
    debit: String,
    credit: String,
    amount: Money,
    explanation: String,
    kind: String,
}

/// The note that an entry stands in, and how SAGA marks where it came from.
#[derive(Clone)]
struct Place {
    note: Own,
    /// `A` a document or a payment, `S` the stock, `I` a closing, `X` what is spread over months.
    origin: &'static str,
    partner: String,
}

pub(super) struct Maker<'a> {
    pub(super) ledger: &'a Ledger,
    partners: HashMap<i64, (String, String, String)>,
    items: HashMap<i64, (String, String, String)>,
    warehouses: HashMap<i64, (String, String)>,
    types: HashMap<String, String>,
    makers: HashMap<Posted, i64>,
    facts: rows_stock::Facts,
    /// The asset of each entry of depreciation.
    depreciated: HashMap<i64, i64>,
    pub(super) apart: Apart,
    pub left: Left,
}

/// An entry of a stock step: its document, accounts, explanation and month.
type Posted = (String, String, String, String, String);

type Units = Vec<Unit>;

impl<'a> Maker<'a> {
    pub fn new(ledger: &'a Ledger) -> Result<Self> {
        let conn = &ledger.conn;
        let mut partners = HashMap::new();
        let mut read = conn.prepare("SELECT id, code, name, account FROM partner")?;
        for row in read.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?))))? {
            let (id, facts) = row?;
            partners.insert(id, facts);
        }
        let mut items = HashMap::new();
        let mut read = conn.prepare("SELECT id, code, name, item_type FROM item")?;
        for row in read.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?))))? {
            let (id, facts) = row?;
            items.insert(id, facts);
        }
        let mut warehouses = HashMap::new();
        let mut read = conn.prepare("SELECT id, code, name FROM warehouse")?;
        for row in read.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))? {
            let (id, facts) = row?;
            warehouses.insert(id, facts);
        }
        let mut types = HashMap::new();
        let mut read = conn.prepare("SELECT code, name FROM item_type")?;
        for row in read.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (code, name) = row?;
            types.insert(code, name);
        }
        Ok(Maker {
            ledger,
            partners,
            items,
            warehouses,
            types,
            makers: HashMap::new(),
            facts: rows_stock::Facts::default(),
            depreciated: HashMap::new(),
            apart: Apart::default(),
            left: Left::new(),
        })
    }

    /// Everything that can be written, in the order in which it must exist.
    pub fn units(&mut self) -> Result<Units> {
        let mut units = self.accounts()?;
        units.extend(self.partner_units()?);
        units.extend(self.warehouse_units()?);
        units.extend(self.item_units()?);
        self.recipes(&mut units)?;
        units.extend(self.opening()?);
        self.apart = self.apart()?;
        self.depreciated = self.depreciated()?;
        let (entries, mut places) = self.journal()?;
        let book = self.ledger.stock_book(None)?;
        self.makers = self.makers(&book);
        self.facts = rows_stock::Facts::of(&book);
        self.place_scrapped(&book, &entries, &mut places)?;
        let moves = self.moves(&book);
        let mut documents = self.documents(&entries, &places, &moves)?;
        for (other, row) in self.settlements()? {
            // It stands under the number of the document that pays.
            if let Some(unit) = documents
                .iter_mut()
                .find(|u| u.own == other || u.typed().contains(&other))
            {
                unit.rows.push(row);
            }
        }
        units.extend(documents);
        units.extend(self.stock_documents(&moves)?);
        units.extend(self.assets(&entries)?);
        units.extend(self.deferrals()?);
        units.extend(self.notes(&entries, &places)?);
        units.extend(self.closings()?);
        units.extend(rows_books::returns(&self.ledger.conn)?);
        self.count_left()?;
        Ok(units)
    }

    fn accounts(&self) -> Result<Units> {
        let mut read = self.ledger.conn.prepare(
            "SELECT a.symbol, a.name, a.function, a.blocked, a.closing_account,
                 coalesce(o.debit_initial, 0), coalesce(o.credit_initial, 0),
                 coalesce(o.debit_prior, 0), coalesce(o.credit_prior, 0)
             FROM account a LEFT JOIN opening o ON o.account = a.symbol ORDER BY a.symbol",
        )?;
        let rows = read.query_map([], |r| {
            let symbol: String = r.get(0)?;
            let name: String = r.get(1)?;
            Ok(Unit {
                own: Own("account", symbol.clone()),
                title: format!("Contul {symbol} {name}"),
                rows: vec![Row::new(
                    "CONTURI",
                    vec![
                        ("CONT", Cell::text(symbol)),
                        ("DENUMIRE", Cell::text(name)),
                        ("TIP", Cell::text(r.get::<_, String>(2)?)),
                        ("BLOCAT", Cell::flag(r.get(3)?)),
                        (
                            "CONT_INCH",
                            Cell::text(r.get::<_, Option<String>>(4)?.unwrap_or_default()),
                        ),
                        ("DEB_INIT", Cell::number(r.get(5)?, 2)),
                        ("CRED_INIT", Cell::number(r.get(6)?, 2)),
                        ("DEB_PREC", Cell::number(r.get(7)?, 2)),
                        ("CRED_PREC", Cell::number(r.get(8)?, 2)),
                    ],
                )],
                entries: Vec::new(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn partner_units(&self) -> Result<Units> {
        let mut read = self.ledger.conn.prepare(
            "SELECT p.*, a.code AS agent_code, a.name AS agent_name, g.code AS group_code,
                 EXISTS (SELECT 1 FROM cash_vat_partner c WHERE c.partner = p.id) AS cash_vat
             FROM partner p LEFT JOIN agent a ON a.id = p.agent LEFT JOIN grp g ON g.id = p.grp
             ORDER BY p.id",
        )?;
        let rows = read.query_map([], |r| {
            let text = |column: &str| -> rusqlite::Result<Cell> {
                Ok(Cell::text(
                    r.get::<_, Option<String>>(column)?.unwrap_or_default(),
                ))
            };
            let supplier = r.get::<_, String>("kind")? == "S";
            let (id, name): (i64, String) = (r.get("id")?, r.get("name")?);
            let status: String = r.get("status")?;
            let mut cells = vec![
                ("COD", text("code")?),
                ("DENUMIRE", text("name")?),
                ("COD_FISCAL", text("tax_code")?),
                ("REG_COM", text("trade_register")?),
                ("ANALITIC", text("account")?),
                ("ZS", Cell::number(r.get("due_days")?, 0)),
                ("JUDET", text("county")?),
                ("LOCALITATE", text("city")?),
                ("ADRESA", text("address")?),
                ("BANCA", text("bank")?),
                ("CONT_BANCA", text("iban")?),
                ("GRUPA", text("group_code")?),
                ("TARA", text("country")?),
                ("TEL", text("phone")?),
                ("EMAIL", text("email")?),
                ("AGENT", text("agent_code")?),
                ("DEN_AGENT", text("agent_name")?),
                (
                    "BLOCAT",
                    match status.as_str() {
                        "blocked" => Cell::Number(1, 0),
                        "warning" => Cell::Number(2, 0),
                        _ => Cell::Null,
                    },
                ),
                ("INF_SUPL", text("notes")?),
                ("A_UNIC", Cell::flag(status == "affiliate")),
                (
                    "IS_TVA",
                    Cell::flag(r.get::<_, String>("tax_code")?.starts_with("RO")),
                ),
            ];
            if supplier {
                cells.push(("TIP_IMP", text("tax_kind")?));
                cells.push(("D_TVAI_SF", Cell::flag(r.get("cash_vat")?)));
            }
            let country: String = r.get("country")?;
            if supplier && country != "RO" {
                let near = crate::vat::EU.contains(&country.as_str());
                cells.push(("TIP_TERT", Cell::text(if near { "I" } else { "E" })));
            }
            if !supplier {
                cells.extend([
                    ("DISCOUNT", Cell::number(r.get("discount")?, 2)),
                    ("C_LIMIT", Cell::number(r.get("balance_limit")?, 2)),
                    ("DELEGAT", text("delegate")?),
                    ("BI_SERIE", text("id_series")?),
                    ("BI_NUMAR", text("id_number")?),
                    ("BI_POL", text("id_issuer")?),
                    ("MASINA", text("vehicle")?),
                ]);
            }
            Ok(Unit {
                own: Own::of("partner", id),
                title: format!(
                    "{} {name}",
                    if supplier { "Furnizorul" } else { "Clientul" }
                ),
                rows: vec![Row::new(
                    if supplier { "FURNIZORI" } else { "CLIENTI" },
                    cells,
                )],
                entries: Vec::new(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn warehouse_units(&self) -> Result<Units> {
        let mut read = self.ledger.conn.prepare(
            "SELECT w.*, g.code AS activity_code FROM warehouse w
                 LEFT JOIN grp g ON g.id = w.activity ORDER BY w.id",
        )?;
        let rows = read.query_map([], |r| {
            let text = |column: &str| -> rusqlite::Result<Cell> {
                Ok(Cell::text(
                    r.get::<_, Option<String>>(column)?.unwrap_or_default(),
                ))
            };
            let by_value = r.get::<_, String>("kind")? == "value";
            let (id, name): (i64, String) = (r.get("id")?, r.get("name")?);
            let mut cells = vec![
                ("COD", text("code")?),
                ("DENUMIRE", text("name")?),
                ("GESTIONAR", text("keeper")?),
                ("GLOB_371", text("analytic_371")?),
                ("GLOB_378", text("analytic_378")?),
                ("GLOB_4428", text("analytic_4428")?),
                ("GLOB_607", text("analytic_607")?),
                ("GLOB_707", text("analytic_707")?),
                (
                    "PROCTVA",
                    r.get::<_, Option<i64>>("vat")?
                        .map_or(Cell::Null, |vat| Cell::number(vat, 2)),
                ),
                ("CATEGORIE", text("activity_code")?),
            ];
            if !by_value {
                cells.push(("TIP_EVAL", Cell::flag(r.get("at_sale_price")?)));
            }
            Ok(Unit {
                own: Own::of("warehouse", id),
                title: format!("Gestiunea {name}"),
                rows: vec![Row::new(
                    if by_value { "GESTIUNI_GV" } else { "GESTIUNI" },
                    cells,
                )],
                entries: Vec::new(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn item_units(&self) -> Result<Units> {
        let mut read = self.ledger.conn.prepare(
            "SELECT i.*, t.name AS type_name, g.code AS group_code, a.code AS activity_code,
                 coalesce(f.lots, 0) AS lots, coalesce(f.d394_code, '') AS d394_code
             FROM item i JOIN item_type t ON t.code = i.item_type
             LEFT JOIN item_flag f ON f.item = i.id
             LEFT JOIN grp g ON g.id = i.grp LEFT JOIN grp a ON a.id = i.activity ORDER BY i.id",
        )?;
        let rows = read.query_map([], |r| {
            let text = |column: &str| -> rusqlite::Result<Cell> {
                Ok(Cell::text(
                    r.get::<_, Option<String>>(column)?.unwrap_or_default(),
                ))
            };
            let (id, name): (i64, String) = (r.get("id")?, r.get("name")?);
            Ok(Unit {
                own: Own::of("item", id),
                title: format!("Articolul {name}"),
                rows: vec![Row::new(
                    "ARTICOLE",
                    vec![
                        ("COD", text("code")?),
                        ("DENUMIRE", text("name")?),
                        ("UM", text("unit")?),
                        ("TVA", Cell::number(r.get("vat")?, 2)),
                        ("TIP", text("item_type")?),
                        ("DEN_TIP", text("type_name")?),
                        ("PRET_VANZ", Cell::number(r.get("price")?, 4)),
                        ("PRET_V_TVA", Cell::number(r.get("price_with_vat")?, 4)),
                        ("IS_VALUTA", Cell::flag(r.get("in_currency")?)),
                        ("COD_BARE", text("barcode")?),
                        ("GRUPA", text("group_code")?),
                        ("CATEGORIE", text("activity_code")?),
                        ("CANT_MIN", Cell::number(r.get("min_stock")?, 3)),
                        ("GREUTATE", Cell::number(r.get("weight")?, 3)),
                        ("BLOCAT", Cell::flag(r.get("blocked")?)),
                        ("TEXT_SUPL", text("notes")?),
                        ("COD_FE", text("nc_code")?),
                        ("COD_CER", text("d394_code")?),
                        ("IS_LOT", Cell::flag(r.get("lots")?)),
                        ("COD_CPV", text("cpv_code")?),
                        ("PLU", Cell::number(r.get("plu")?, 0)),
                        ("GREUTATE_B", Cell::number(r.get("gross_weight")?, 3)),
                    ],
                )],
                entries: Vec::new(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every entry, and for each the note that it stands in.
    fn journal(&self) -> Result<(Vec<Entry>, HashMap<i64, Place>)> {
        let conn = &self.ledger.conn;
        let mut read = conn.prepare(
            "SELECT id, compound, header_side, header_explanation, date, document, debit, credit,
                 amount, explanation, kind
             FROM entry ORDER BY date, coalesce(compound, id), id",
        )?;
        let rows = read.query_map([], |r| {
            Ok(Entry {
                id: r.get(0)?,
                compound: r.get(1)?,
                side: r.get(2)?,
                head: r.get(3)?,
                date: r.get(4)?,
                document: r.get(5)?,
                debit: r.get(6)?,
                credit: r.get(7)?,
                amount: r.get(8)?,
                explanation: r.get(9)?,
                kind: r.get(10)?,
            })
        })?;
        let entries: Vec<Entry> = rows.collect::<rusqlite::Result<_>>()?;
        let mut places: HashMap<i64, Place> = HashMap::new();
        let mut put = |sql: &str, origin: &'static str, note: &'static str| -> Result<()> {
            let mut read = conn.prepare(sql)?;
            let rows = read.query_map([], |r| {
                let of: rusqlite::types::Value = r.get(1)?;
                let of = match of {
                    rusqlite::types::Value::Integer(n) => n.to_string(),
                    rusqlite::types::Value::Text(t) => t,
                    _ => String::new(),
                };
                Ok((r.get::<_, i64>(0)?, of, r.get::<_, Option<String>>(2)?))
            })?;
            for row in rows {
                let (entry, of, partner) = row?;
                let place = Place {
                    note: Own(note, of),
                    origin,
                    partner: partner.unwrap_or_default(),
                };
                places.entry(entry).or_insert(place);
            }
            Ok(())
        };
        put(
            "SELECT entry, document, NULL FROM document_entry",
            "A",
            "document",
        )?;
        put(
            "SELECT entry, document, NULL FROM stock_entry_sale",
            "S",
            "document",
        )?;
        // One note for a payment, with the VAT that it makes due.
        put(
            "SELECT y.entry, y.entry, p.code FROM payment y JOIN document d ON d.id = y.document
             JOIN partner p ON p.id = d.partner WHERE y.entry IS NOT NULL
             UNION SELECT y.vat_entry, coalesce(y.entry, y.vat_entry), p.code FROM payment y
             JOIN document d ON d.id = y.document JOIN partner p ON p.id = d.partner
             WHERE y.vat_entry IS NOT NULL",
            "A",
            "note",
        )?;
        put(
            "SELECT difference, difference, NULL FROM payment_fx WHERE difference IS NOT NULL",
            "A",
            "note",
        )?;
        put(
            "SELECT entry, payroll, NULL FROM payroll_entry",
            "A",
            "payroll",
        )?;
        // A note of depreciation is marked like a document, and names the asset.
        put(
            "SELECT entry, month || ' depreciation', NULL FROM asset_depreciation",
            "A",
            "step",
        )?;
        put(
            "SELECT entry, event, NULL FROM asset_event_entry",
            "A",
            "asset event",
        )?;
        put(
            "SELECT e.entry, s.month || ' stock', NULL FROM closing_entry e
             JOIN closing_step s ON s.id = e.step WHERE s.step = 'stock'",
            "S",
            "step",
        )?;
        put(
            "SELECT e.entry, s.month || ' ' || s.step, NULL FROM closing_entry e
             JOIN closing_step s ON s.id = e.step WHERE s.step <> 'stock'",
            "I",
            "step",
        )?;
        put(
            "SELECT entry, month || ' ' || step, NULL FROM trade_step_entry WHERE step = 'deferral'",
            "X",
            "step",
        )?;
        put(
            "SELECT entry, month || ' ' || step, NULL FROM trade_step_entry WHERE step <> 'deferral'",
            "I",
            "step",
        )?;
        Ok((entries, places))
    }

    /// The stock documents that made the entries of the stock steps: SAGA puts each under the
    /// number of its document.
    fn makers(&self, book: &Book) -> HashMap<Posted, i64> {
        book.postings
            .iter()
            .filter(|p| matches!(p.from.0, Source::Stock(_)))
            .map(|p| {
                let posted = (
                    p.document.clone(),
                    p.debit.to_string(),
                    p.credit.to_string(),
                    super::script::letters(&p.explanation).to_lowercase(),
                    p.date.format("%Y-%m").to_string(),
                );
                (posted, p.from.1)
            })
            .collect()
    }

    fn entry_rows(
        &self,
        entries: &[&Entry],
        note: &Own,
        place: Option<&Place>,
    ) -> Result<Vec<Row>> {
        let origin = place.map_or(Cell::Null, |p| Cell::text(p.origin));
        let partner = place.map_or(Cell::Null, |p| Cell::text(p.partner.clone()));
        let mut rows = Vec::new();
        let mut headed: HashSet<i64> = HashSet::new();
        for entry in entries {
            let shared = entry.side.as_deref();
            if let (Some(compound), Some(side)) = (entry.compound, shared)
                && headed.insert(compound)
            {
                let whole: Money = entries
                    .iter()
                    .filter(|e| e.compound == Some(compound))
                    .map(|e| e.amount)
                    .sum();
                let (debit, credit) = if side == "C" {
                    ("%", entry.credit.as_str())
                } else {
                    (entry.debit.as_str(), "%")
                };
                rows.push(Row::new(
                    "REGISTRU",
                    vec![
                        ("ID_NOTA", Cell::Of(note.clone())),
                        ("SUMA", Cell::money(whole)),
                        (
                            "EXPLICATIE",
                            Cell::text(entry.head.clone().unwrap_or_default()),
                        ),
                        ("DATA", Cell::Day(entry.date)),
                        ("NDP", Cell::text(entry.document.clone())),
                        ("CONT_D", Cell::text(debit)),
                        ("CONT_C", Cell::text(credit)),
                        ("FEL_D", Cell::text(kind(&entry.kind))),
                        ("VALIDAT", Cell::text("l")),
                        ("TIP", origin.clone()),
                    ],
                ));
            }
            let made = place.filter(|p| p.origin == "S").and_then(|_| {
                self.makers.get(&(
                    entry.document.clone(),
                    entry.debit.clone(),
                    entry.credit.clone(),
                    super::script::letters(&entry.explanation).to_lowercase(),
                    entry.date.format("%Y-%m").to_string(),
                ))
            });
            let note = &made.map_or_else(|| note.clone(), |id| Own::of("stock", *id));
            let mut cells = vec![
                ("ID_NOTA", Cell::Of(note.clone())),
                ("SUMA", Cell::money(entry.amount)),
                ("EXPLICATIE", Cell::text(entry.explanation.clone())),
                ("DATA", Cell::Day(entry.date)),
                ("NDP", Cell::text(entry.document.clone())),
                (
                    "CONT_D",
                    Cell::text(if shared == Some("D") {
                        ""
                    } else {
                        &entry.debit
                    }),
                ),
                (
                    "CONT_C",
                    Cell::text(if shared == Some("C") {
                        ""
                    } else {
                        &entry.credit
                    }),
                ),
                ("ID_CONT_D", Cell::text(entry.debit.clone())),
                ("ID_CONT_C", Cell::text(entry.credit.clone())),
                ("FEL_D", Cell::text(kind(&entry.kind))),
                (
                    "VALIDAT",
                    Cell::text(if shared.is_some() { "" } else { "l" }),
                ),
                ("TIP", origin.clone()),
                (
                    "COD",
                    self.depreciated
                        .get(&entry.id)
                        .map_or(partner.clone(), |a| Cell::Of(Own::of("asset", *a))),
                ),
            ];
            cells.extend(self.currency_of(entry.id)?);
            if origin == Cell::text("A") {
                cells.push(("TVA", Cell::number(self.vat_of_payment(entry.id)?, 2)));
            }
            rows.push(Row::new("REGISTRU", cells));
        }
        Ok(rows)
    }

    /// The VAT that becomes due with a payment, which stands beside its amount.
    fn vat_of_payment(&self, entry: i64) -> Result<i64> {
        let mut read = self.ledger.conn.prepare_cached(
            "SELECT coalesce(sum(v.vat), 0) FROM payment y JOIN payment_vat v ON v.payment = y.id
             WHERE y.entry = ?1",
        )?;
        Ok(read.query_row([entry], |r| r.get(0))?)
    }

    fn currency_of(&self, entry: i64) -> Result<Vec<(&'static str, Cell)>> {
        let mut read = self.ledger.conn.prepare_cached(
            "SELECT currency, abs(amount), rate FROM entry_fx WHERE entry = ?1 LIMIT 1",
        )?;
        let mut rows = read.query([entry])?;
        Ok(match rows.next()? {
            Some(r) => vec![
                ("COD_VALUTA", Cell::text(r.get::<_, String>(0)?)),
                ("SUMA_VAL", Cell::number(r.get(1)?, 2)),
                // SAGA keeps four decimals of a rate.
                ("CURS", Cell::number((r.get::<_, i64>(2)? + 50) / 100, 4)),
            ],
            None => Vec::new(),
        })
    }

    /// The moves of the stock by the document that made them.
    fn moves(&self, book: &Book) -> HashMap<(bool, i64), Vec<Move>> {
        // SAGA counts what is left of each receipt by quantity alone, the oldest first, whatever
        // the method of the costs is, and keeps from which receipts each issue took.
        let mut receipts: HashMap<(i64, i64), VecDeque<(usize, i64)>> = HashMap::new();
        let mut all: Vec<((bool, i64), Option<Move>)> = Vec::new();
        for m in &book.movements {
            if m.warehouse == crate::stock::IN_USE {
                continue;
            }
            let trade = matches!(m.source, Source::Purchase | Source::Sale);
            let label = match m.source {
                Source::Purchase => Some("IN"),
                Source::Sale => Some("FI"),
                Source::Stock(StockKind::Transfer) => Some("NT"),
                Source::Stock(StockKind::Production) if m.quantity.units() > 0 => Some("BP"),
                Source::Stock(StockKind::Production | StockKind::Consumption) => Some("BC"),
                Source::Stock(StockKind::Use) => Some("CO"),
                Source::Stock(StockKind::Count) => Some("DI"),
                // Not written, but it takes from the receipts too.
                Source::Stock(_) => None,
            };
            let units = m.quantity.units();
            let place = (m.warehouse, m.item);
            if units > 0 {
                let queue = receipts.entry(place).or_default();
                queue.push_back((all.len(), units));
            }
            let made = label.map(|label| Move {
                label,
                line: m.line,
                item: m.item,
                warehouse: m.warehouse,
                quantity: m.quantity,
                cost: m.value.cost,
                date: m.date,
                number: m.number.clone(),
                left: units,
                takes: Vec::new(),
            });
            all.push(((trade, m.document), made));
        }
        let places: Vec<(usize, (i64, i64), i64)> = book
            .movements
            .iter()
            .filter(|m| m.warehouse != crate::stock::IN_USE)
            .enumerate()
            .filter(|(_, m)| m.quantity.units() < 0)
            .map(|(at, m)| (at, (m.warehouse, m.item), -m.quantity.units()))
            .collect();
        for (at, place, mut wanted) in places {
            let Some(queue) = receipts.get_mut(&place) else {
                continue;
            };
            while wanted > 0
                && let Some((receipt, left)) = queue.front_mut()
            {
                let taken = wanted.min(*left);
                let receipt = *receipt;
                wanted -= taken;
                *left -= taken;
                if *left == 0 {
                    queue.pop_front();
                }
                let ((trade, document), Some(from)) = &mut all[receipt] else {
                    continue;
                };
                from.left -= taken;
                let own = Own::of(if *trade { "document" } else { "stock" }, *document);
                let line = if *trade { "line" } else { "stock line" };
                let take = Take {
                    line: from.number_in(&own, line),
                    document: own,
                    quantity: taken,
                    price: per_piece(from.cost, from.quantity),
                };
                if let (_, Some(issue)) = &mut all[at] {
                    issue.takes.push(take);
                }
            }
        }
        let mut moves: HashMap<(bool, i64), Vec<Move>> = HashMap::new();
        for (document, made) in all {
            if let Some(made) = made {
                moves.entry(document).or_default().push(made);
            }
        }
        moves
    }

    fn move_rows(&self, document: &Own, line: &'static str, moves: &[Move]) -> Vec<Row> {
        let mut rows = Vec::new();
        for m in moves {
            let units = m.quantity.units();
            let number = Cell::Of(m.number_in(document, line));
            let item = Cell::text(self.item_code(m.item));
            let place = Cell::text(self.warehouse_code(m.warehouse));
            let mut cells = vec![
                ("ID_U", number.clone()),
                ("ID", Cell::Of(document.clone())),
                ("CANTITATE", Cell::number(units, 3)),
                ("DATA", Cell::Day(m.date)),
                ("TIP_DOC", Cell::text(m.label)),
                ("NR_DOC", Cell::text(m.number.clone())),
                ("COD_ART", item.clone()),
                ("GESTIUNE", place.clone()),
            ];
            if units > 0 {
                cells.push(("PRET", Cell::number(per_piece(m.cost, m.quantity), 4)));
                cells.push(("CANT_NESTI", Cell::number(m.left, 3)));
            } else {
                cells.push(("SUMA_DESC", Cell::number(-m.cost.bani() * 100, 4)));
            }
            rows.push(Row::new("MISCARI", cells));
            for take in &m.takes {
                let value = rounded(i128::from(take.quantity) * i128::from(take.price), 1000);
                rows.push(Row::new(
                    "HISTDOWN",
                    vec![
                        ("ID_NEW", Cell::Of(document.clone())),
                        ("ID_U_NEW", number.clone()),
                        ("ID_DESC", Cell::Of(take.document.clone())),
                        ("ID_U_DESC", Cell::Of(take.line.clone())),
                        ("CANTITATE", Cell::number(take.quantity, 3)),
                        ("VALOARE", Cell::number(value, 4)),
                        ("GESTIUNE", place.clone()),
                        ("COD_ART", item.clone()),
                    ],
                ));
            }
        }
        rows
    }

    fn item_code(&self, id: i64) -> String {
        self.items.get(&id).map(|i| i.0.clone()).unwrap_or_default()
    }

    fn warehouse_code(&self, id: i64) -> String {
        self.warehouses
            .get(&id)
            .map(|w| w.0.clone())
            .unwrap_or_default()
    }

    fn documents(
        &mut self,
        entries: &[Entry],
        places: &HashMap<i64, Place>,
        moves: &HashMap<(bool, i64), Vec<Move>>,
    ) -> Result<Units> {
        let mut by_document: HashMap<i64, Vec<&Entry>> = HashMap::new();
        for entry in entries {
            if let Some(place) = places.get(&entry.id)
                && place.note.0 == "document"
                && let Ok(id) = place.note.1.parse()
            {
                by_document.entry(id).or_default().push(entry);
            }
        }
        let mut units = Vec::new();
        let mut left = (0, 0);
        for direction in [Direction::In, Direction::Out] {
            for document in self
                .ledger
                .documents(direction, &DocumentFilter::default())?
            {
                if self.apart.inside(document.id) {
                    // It goes with its purchase.
                    continue;
                }
                let own = Own::of("document", document.id);
                let typed = self.apart.typed.get(&document.id);
                let mut own_entries = by_document.remove(&document.id).unwrap_or_default();
                for id in typed.into_iter().flatten() {
                    own_entries.extend(by_document.remove(id).unwrap_or_default());
                }
                let purchase = direction == Direction::In;
                let title = format!(
                    "{} {} din {}, {}",
                    if purchase { "Intrarea" } else { "Ieșirea" },
                    document.header.number,
                    document.header.date.format("%d.%m.%Y"),
                    document.partner_name
                );
                let mut rows = Vec::new();
                let foreign = self.apart.foreign_notes.contains(&document.id);
                let associated = self.apart.typed_notes.contains(&document.id);
                if foreign || associated {
                    // Only what it did in the journal goes over, as a note.
                    left.0 += usize::from(foreign);
                    left.1 += usize::from(associated);
                    if own_entries.is_empty() {
                        continue;
                    }
                } else if let Some(fx) = self.ledger.document_fx(document.id)? {
                    rows.extend(self.foreign(&document, &fx)?);
                } else {
                    rows.push(self.head(&document)?);
                    rows.extend(self.lines(&document)?);
                    if let Some(typed) = typed {
                        self.carry(&document, &mut rows)?;
                        for id in typed {
                            rows.push(self.typed_invoice(document.id, *id)?);
                        }
                    }
                }
                for origin in ["A", "S"] {
                    let of: Vec<&Entry> = own_entries
                        .iter()
                        .filter(|e| places.get(&e.id).is_some_and(|p| p.origin == origin))
                        .copied()
                        .collect();
                    let place = of.first().and_then(|e| places.get(&e.id));
                    rows.extend(self.entry_rows(&of, &own, place)?);
                }
                if rows.first().is_some_and(|r| r.table == "EXPORT") {
                    super::rows_currency::name_the_screen(&mut rows);
                }
                if rows.first().is_some_and(|r| r.table != "REGISTRU") {
                    let own_moves = moves
                        .get(&(true, document.id))
                        .map_or(&[][..], Vec::as_slice);
                    if !purchase {
                        markup_of_sale(&mut rows, own_moves);
                    }
                    rows.extend(self.move_rows(&own, "line", own_moves));
                }
                units.push(Unit {
                    own,
                    title,
                    rows,
                    entries: own_entries.iter().map(|e| e.id).collect(),
                });
            }
        }
        for (what, count) in [
            (
                "documente în valută (au trecut numai notele lor contabile)",
                left.0,
            ),
            (
                "facturi de cheltuieli asociate (au trecut numai notele lor contabile)",
                left.1,
            ),
        ] {
            if count > 0 {
                self.left.insert(what, count);
            }
        }
        Ok(units)
    }

    pub(super) fn head(&self, document: &Document) -> Result<Row> {
        let head = &document.header;
        let purchase = head.direction == Direction::In;
        let (code, name, account) = self
            .partners
            .get(&head.partner)
            .cloned()
            .unwrap_or_default();
        let id = Cell::Of(Own::of("document", document.id));
        let (agent, agent_name): (String, String) = match head.agent {
            Some(agent) => self.ledger.conn.query_row(
                "SELECT code, name FROM agent WHERE id = ?1",
                [agent],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?,
            None => Default::default(),
        };
        let day = |d: Option<NaiveDate>| d.map_or(Cell::Null, Cell::Day);
        let corrected: Money = self
            .ledger
            .conn
            .prepare_cached(
                "SELECT coalesce(sum(amount), 0) FROM payment
                 WHERE document = ?1 AND entry IS NULL AND other = ?1",
            )?
            .query_row([document.id], |r| r.get(0))?;
        let mut cells = vec![
            (if purchase { "ID_INTRARE" } else { "ID_IESIRE" }, id),
            // No column of SAGA: a payment changes what is unpaid, and only a correction by
            // hand changes this too.
            (
                "DATORAT",
                if document.validated {
                    Cell::money(document.owed - corrected)
                } else {
                    Cell::Null
                },
            ),
            (
                if purchase { "NR_INTRARE" } else { "NR_IESIRE" },
                Cell::text(head.number.clone()),
            ),
            ("BAZA_TVA", Cell::money(document.value)),
            ("TVA", Cell::money(document.vat)),
            ("TOTAL", Cell::money(document.total)),
            (
                "NEACHITAT",
                if document.validated {
                    Cell::money(document.unpaid)
                } else {
                    Cell::Null
                },
            ),
            ("DATA", Cell::Day(head.date)),
            ("SCADENT", day(head.due)),
            ("DATA_DOC", day(head.document_date)),
            ("INF_SUPLM", Cell::text(head.notes.clone())),
            ("COD", Cell::text(code)),
            ("DENUMIRE", Cell::text(name)),
            ("TVAI", Cell::flag(head.cash_vat)),
            (
                if purchase { "CONT_FUR" } else { "CONT_CLI" },
                // The one it was booked on, which the partner can have changed since. A delivery
                // note is booked on another one, and names that of the partner there.
                Cell::text(match &document.account {
                    Some(booked) if head.kind != "A" => booked.as_str().to_owned(),
                    _ => account,
                }),
            ),
            ("AGENT", Cell::text(agent)),
            ("DEN_AGENT", Cell::text(agent_name)),
            (
                "VALIDAT",
                Cell::text(if document.validated { "V" } else { "" }),
            ),
            ("TIP", Cell::text(head.kind.clone())),
            (
                "ID_SOLICIT",
                head.spv_id
                    .parse::<i64>()
                    .map_or(Cell::Null, |id| Cell::number(id, 0)),
            ),
        ];
        if purchase {
            let internal = document.internal.map(|n| n.to_string()).unwrap_or_default();
            cells.push(("NR_NIR", Cell::text(internal)));
        } else {
            let extra: Option<(i64, Option<i64>)> = {
                let mut read = self.ledger.conn.prepare_cached(
                    "SELECT receipts, ref_rate FROM sale_extra WHERE document = ?1",
                )?;
                let mut rows = read.query([document.id])?;
                match rows.next()? {
                    Some(r) => Some((r.get(0)?, r.get(1)?)),
                    None => None,
                }
            };
            let (receipts, rate) = extra.unwrap_or_default();
            let excise: Option<(String, String, i64)> = {
                let mut read = self.ledger.conn.prepare_cached(
                    "SELECT debit, credit, amount FROM sale_excise WHERE document = ?1",
                )?;
                let mut rows = read.query([document.id])?;
                match rows.next()? {
                    Some(r) => Some((r.get(0)?, r.get(1)?, r.get(2)?)),
                    None => None,
                }
            };
            let (debit, credit, amount) = excise.unwrap_or_default();
            cells.push(("ACCIZE", Cell::number(amount, 2)));
            cells.push(("CONT_D_A", Cell::text(debit)));
            cells.push(("CONT_C_A", Cell::text(credit)));
            cells.push(("NR_BONURI", Cell::number(receipts, 0)));
            cells.push(("CURS_REF", Cell::number((rate.unwrap_or(0) + 50) / 100, 4)));
        }
        Ok(Row {
            first: vec![("TIP_O", Cell::text("001"))],
            ..Row::new(if purchase { "INTRARI" } else { "IESIRI" }, cells)
        })
    }

    /// What stands beside the lines of a document: activity, project, lot and packaging.
    pub(super) fn beside(
        &self,
        stock: bool,
        document: i64,
    ) -> Result<HashMap<i64, Vec<(&'static str, Cell)>>> {
        let sql = if stock {
            "SELECT l.id,
                 (SELECT g.code FROM stock_line_activity x JOIN grp g ON g.id = x.activity WHERE x.line = l.id),
                 (SELECT g.code FROM stock_line_project x JOIN grp g ON g.id = x.project WHERE x.line = l.id),
                 (SELECT t.code FROM stock_line_lot x JOIN lot t ON t.id = x.lot WHERE x.line = l.id),
                 NULL
             FROM stock_line l WHERE l.doc = ?1"
        } else {
            "SELECT l.id,
                 (SELECT g.code FROM line_activity x JOIN grp g ON g.id = x.activity WHERE x.line = l.id),
                 (SELECT g.code FROM line_project x JOIN grp g ON g.id = x.project WHERE x.line = l.id),
                 (SELECT t.code FROM line_lot x JOIN lot t ON t.id = x.lot WHERE x.line = l.id),
                 (SELECT s.source FROM sgr_line s WHERE s.line = l.id)
             FROM document_line l WHERE l.document = ?1"
        };
        let mut read = self.ledger.conn.prepare_cached(sql)?;
        let rows = read.query_map([document], |r| {
            let text = |at: usize| -> rusqlite::Result<Cell> {
                Ok(Cell::text(
                    r.get::<_, Option<String>>(at)?.unwrap_or_default(),
                ))
            };
            let mut cells = vec![("CATEGORIE", text(1)?), ("LOT", text(3)?)];
            // A project has its number in the list of SAGA, by its code.
            let project: Option<String> = r.get(2)?;
            let project = project.map_or(Cell::Null, |code| Cell::Of(Own("project", code)));
            cells.push(("plan", project));
            if !stock {
                let source: Option<i64> = r.get(4)?;
                let source = source.map_or(Cell::Null, |id| Cell::Of(Own::of("line", id)));
                cells.push(("ID_SGR", source));
            }
            Ok((r.get(0)?, cells))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn lines(&self, document: &Document) -> Result<Vec<Row>> {
        let mut rows = Vec::new();
        let mut beside = self.beside(false, document.id)?;
        for line in self.ledger.lines(document.id)? {
            let mut row = self.line_row(document, &line, Money::ZERO)?;
            row.cells
                .extend(beside.remove(&line.id).unwrap_or_default());
            rows.push(row);
        }
        // The lines of an invoice that were taken from a delivery note.
        let mut read = self.ledger.conn.prepare_cached(
            "SELECT k.line, k.note_line, l.quantity, coalesce(k.value, l.value), coalesce(k.vat, l.vat)
             FROM note_link k JOIN document_line l ON l.id = k.line WHERE l.document = ?1",
        )?;
        let links = read.query_map([document.id], |r| {
            Ok(Row::new(
                "FACT_AVIZ",
                vec![
                    ("ID_FACTURA", Cell::Of(Own::of("line", r.get(0)?))),
                    ("ID_AVIZ", Cell::Of(Own::of("line", r.get(1)?))),
                    ("CANTITATE", Cell::number(r.get(2)?, 3)),
                    ("VALOARE", Cell::number(r.get(3)?, 2)),
                    ("TVA", Cell::number(r.get(4)?, 2)),
                ],
            ))
        })?;
        for link in links {
            rows.push(link?);
        }
        Ok(rows)
    }

    /// One line. `extra` is what the goods cost on top of its value.
    pub(super) fn line_row(
        &self,
        document: &Document,
        line: &crate::document::Line,
        extra: Money,
    ) -> Result<Row> {
        let purchase = document.header.direction == Direction::In;
        let (code, _, _) = line
            .item
            .and_then(|i| self.items.get(&i))
            .cloned()
            .unwrap_or_default();
        let (place, place_name) = line
            .warehouse
            .and_then(|w| self.warehouses.get(&w))
            .cloned()
            .unwrap_or_default();
        let kind = line
            .item_type
            .as_ref()
            .and_then(|t| self.types.get(t))
            .cloned()
            .unwrap_or_else(|| "Nedefinit".to_owned());
        let mut first = Vec::new();
        let mut cells = vec![
            ("ID_U", Cell::Of(Own::of("line", line.id))),
            (
                if purchase { "ID_INTRARE" } else { "ID_IESIRE" },
                Cell::Of(Own::of("document", document.id)),
            ),
            ("CANTITATE", Cell::number(line.quantity.units(), 3)),
            ("PRET_UNITAR", Cell::number(line.price.units(), 4)),
            ("VALOARE", Cell::money(line.value)),
            ("TVA_DED", Cell::money(line.vat)),
            ("TOTAL", Cell::money(line.total)),
            ("COD", Cell::text(code)),
            ("DENUMIRE", Cell::text(line.name.clone())),
            ("GESTIUNE", Cell::text(place)),
            ("DEN_GEST", Cell::text(place_name)),
            ("DEN_TIP", Cell::text(kind)),
            ("TVA_ART", Cell::number(line.rate.units() / 100, 0)),
            ("CONT", Cell::text(line.account.as_str())),
            ("UM", Cell::text(line.unit.clone())),
            ("TEXT_SUPL", Cell::text(line.notes.clone())),
        ];
        if purchase {
            let half = line.deductibility.code();
            cells.push(("TIP_DED", Cell::text(half)));
            if let Some(price) = line.sale_price {
                cells.push(("PRET_VANZ", Cell::number(price.units(), 4)));
            } else if line.item.is_some() && line.warehouse.is_some() {
                first = self.markup(line, extra)?;
            }
        } else {
            // The price of one piece with VAT, which SAGA shows beside the other.
            let units = line.quantity.units();
            let with = if units == 0 {
                0
            } else {
                rounded(i128::from(line.total.bani()) * 100_000, i128::from(units))
            };
            cells.push(("PU_TVA", Cell::number(with, 4)));
        }
        Ok(Row {
            first,
            ..Row::new(if purchase { "INTR_DET" } else { "IES_DET" }, cells)
        })
    }

    /// What SAGA shows beside a line of goods: the sale price of the article and the markup.
    pub(super) fn markup(
        &self,
        line: &crate::document::Line,
        extra: Money,
    ) -> Result<Vec<(&'static str, Cell)>> {
        let (price, with_vat): (i64, i64) = self.ledger.conn.query_row(
            "SELECT price, price_with_vat FROM item WHERE id = ?1",
            [line.item],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if price == 0 {
            return Ok(Vec::new());
        }
        let cost = per_piece(line.value + extra, line.quantity);
        let markup = price - cost;
        let percent = rounded(i128::from(markup) * 100, i128::from(cost));
        Ok(vec![
            ("PRET_VANZ", Cell::number(with_vat, 4)),
            ("ADAOS", Cell::number(markup, 4)),
            (
                "ADAOS_PROC",
                Cell::number(percent.clamp(-99_999, 99_999) * 10_000, 4),
            ),
            ("ID_BC", Cell::Number(-10, 0)),
        ])
    }

    /// The stock documents with their lines. Those of which SAGA showed no example stay here,
    /// and so does what they moved.
    fn stock_documents(&mut self, moves: &HashMap<(bool, i64), Vec<Move>>) -> Result<Units> {
        let mut units = Vec::new();
        let mut left: BTreeMap<&'static str, usize> = BTreeMap::new();
        let documents: Vec<StockHead> = self
            .ledger
            .conn
            .prepare(
                "SELECT id, kind, number, date, warehouse, target, notes, validated FROM stock_doc
                 ORDER BY id",
            )?
            .query_map([], |r| {
                Ok(StockHead {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    number: r.get(2)?,
                    date: r.get(3)?,
                    warehouse: r.get(4)?,
                    target: r.get(5)?,
                    notes: r.get(6)?,
                    validated: r.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        for head in documents {
            let of = moves.get(&(false, head.id)).map_or(&[][..], Vec::as_slice);
            match head.kind.as_str() {
                "transfer" => units.push(self.transfer(&head, of)?),
                "consumption" | "use" => units.push(self.consumption(&head, of)?),
                "production" => units.push(self.production(&head, of)?),
                "count" => units.push(self.count(&head, of)?),
                "price" => units.push(self.price(&head)?),
                "scrap" => units.extend(self.scrap(&head)?),
                "opening" => *left.entry("stocuri inițiale").or_default() += 1,
                "disassembly" => *left.entry("dezmembrări").or_default() += 1,
                "special" => *left.entry("operații speciale").or_default() += 1,
                _ => *left.entry("reglări").or_default() += 1,
            }
            let stay = ["opening", "disassembly", "special", "adjustment"];
            if stay.contains(&head.kind.as_str()) {
                units.push(self.only_here(&head)?);
            }
        }
        self.left.extend(left);
        Ok(units)
    }

    fn place(&self, id: Option<i64>) -> (Cell, Cell) {
        let found = id.and_then(|w| self.warehouses.get(&w)).cloned();
        let (code, name) = found.unwrap_or_default();
        (Cell::text(code), Cell::text(name))
    }

    fn stock_lines(&self, head: &StockHead) -> Result<Vec<StockLine>> {
        let mut read = self.ledger.conn.prepare_cached(
            "SELECT l.id, l.item, l.quantity, l.warehouse, l.target, l.price, l.notes, p.price, p.value
             FROM stock_line l LEFT JOIN transfer_price p ON p.line = l.id
             WHERE l.doc = ?1 ORDER BY l.id",
        )?;
        let mut beside = self.beside(true, head.id)?;
        let rows = read.query_map([head.id], |r| {
            Ok(StockLine {
                id: r.get(0)?,
                item: r.get(1)?,
                quantity: r.get(2)?,
                warehouse: r.get(3)?,
                target: r.get(4)?,
                price: r.get(5)?,
                notes: r.get(6)?,
                revalued: r.get::<_, Option<i64>>(7)?.zip(r.get::<_, Option<i64>>(8)?),
                beside: Vec::new(),
            })
        })?;
        let mut lines: Vec<StockLine> = rows.collect::<rusqlite::Result<_>>()?;
        for line in &mut lines {
            line.beside = beside.remove(&line.id).unwrap_or_default();
        }
        Ok(lines)
    }

    /// The columns of a line that transfers and consumption share, and its value.
    fn stock_cells(&self, line: &StockLine, moves: &[Move]) -> (Vec<(&'static str, Cell)>, Money) {
        let cost: Money = moves
            .iter()
            .filter(|m| m.line == line.id && m.quantity.units() < 0)
            .map(|m| Money::ZERO - m.cost)
            .sum();
        let (code, name, kind) = self.items.get(&line.item).cloned().unwrap_or_default();
        let price = per_piece(cost, Quantity::from_units(line.quantity));
        let cells = vec![
            ("CANTITATE", Cell::number(line.quantity, 3)),
            ("PRET", Cell::number(price, 4)),
            ("VALOARE", Cell::money(cost)),
            ("COD", Cell::text(code)),
            ("DENUMIRE", Cell::text(name)),
            (
                "DEN_TIP",
                Cell::text(self.types.get(&kind).cloned().unwrap_or_default()),
            ),
            ("UM", Cell::text(self.unit(line.item))),
        ];
        (cells, cost)
    }

    fn unit(&self, item: i64) -> String {
        self.ledger
            .conn
            .prepare_cached("SELECT unit FROM item WHERE id = ?1")
            .and_then(|mut s| s.query_row([item], |r| r.get(0)))
            .unwrap_or_default()
    }

    fn transfer(&self, head: &StockHead, moves: &[Move]) -> Result<Unit> {
        let own = Own::of("stock", head.id);
        let mut lines = Vec::new();
        let mut whole = Money::ZERO;
        for line in self.stock_lines(head)? {
            let (mut cells, cost) = self.stock_cells(&line, moves);
            whole += cost;
            cells.insert(0, ("ID", Cell::Of(own.clone())));
            cells.insert(1, ("ID_U", Cell::Of(Own::of("stock line", line.id))));
            let (code, name, _) = line
                .target
                .and_then(|i| self.items.get(&i))
                .cloned()
                .unwrap_or_default();
            let (price, value) = line.revalued.unwrap_or_default();
            cells.extend([
                ("COD_ART2", Cell::text(code)),
                ("DENUMIRE2", Cell::text(name)),
                ("PRET_VANZ", Cell::number(line.price, 4)),
                ("PRETNOU", Cell::number(price, 4)),
                ("VALNOU", Cell::number(value, 2)),
            ]);
            cells.extend(line.beside);
            lines.push(Row::new("TRAN_DET", cells));
        }
        let ((from, from_name), (to, to_name)) =
            (self.place(head.warehouse), self.place(head.target));
        let mut rows = vec![Row::new(
            "TRANSFERURI",
            vec![
                ("ID", Cell::Of(own.clone())),
                ("VALOARE", Cell::money(whole)),
                ("DATA", Cell::Day(head.date)),
                ("NR", Cell::text(head.number.clone())),
                ("GESTIUNE1", from),
                ("DEN_GEST1", from_name),
                ("GESTIUNE2", to),
                ("DEN_GEST2", to_name),
                ("EXPLICATIE", Cell::text(head.notes.clone())),
                ("VALIDAT", Cell::text(if head.validated { "V" } else { "" })),
            ],
        )];
        rows.extend(lines);
        rows.extend(self.move_rows(&own, "stock line", moves));
        Ok(Unit {
            own,
            title: format!(
                "Transferul {} din {}",
                head.number,
                head.date.format("%d.%m.%Y")
            ),
            rows,
            entries: Vec::new(),
        })
    }

    /// A stocktaking: what was found beside what should have been there.
    fn count(&self, head: &StockHead, moves: &[Move]) -> Result<Unit> {
        let own = Own::of("stock", head.id);
        let kind: Option<String> = {
            let mut read = self
                .ledger
                .conn
                .prepare_cached("SELECT kind FROM count_type WHERE doc = ?1")?;
            let mut rows = read.query([head.id])?;
            rows.next()?.map(|r| r.get(0)).transpose()?
        };
        let (mut over, mut under) = (Money::ZERO, Money::ZERO);
        let mut lines = Vec::new();
        for line in self.stock_lines(head)? {
            let own_moves = moves.iter().filter(|m| m.line == line.id);
            let (mut quantity, mut cost) = (0, Money::ZERO);
            for m in own_moves {
                quantity += m.quantity.units();
                cost += m.cost;
            }
            if quantity > 0 {
                over += cost;
            } else {
                under += Money::ZERO - cost;
            }
            let (code, name, kind) = self.items.get(&line.item).cloned().unwrap_or_default();
            let price = if quantity == 0 {
                0
            } else {
                per_piece(cost, Quantity::from_units(quantity))
            };
            let before = line.quantity - quantity;
            let rate: i64 = self.ledger.conn.query_row(
                "SELECT vat FROM item WHERE id = ?1",
                [line.item],
                |r| r.get(0),
            )?;
            lines.push(Row::new(
                "INV_DET",
                vec![
                    ("ID", Cell::Of(own.clone())),
                    ("STOC_INIT", Cell::number(before, 3)),
                    (
                        "SOLD",
                        Cell::number(rounded(i128::from(before) * i128::from(price), 100_000), 2),
                    ),
                    ("STOC_FINAL", Cell::number(line.quantity, 3)),
                    ("CANTITATE", Cell::number(quantity, 3)),
                    ("PRET", Cell::number(price, 4)),
                    ("VALOARE", Cell::money(cost)),
                    ("COD", Cell::text(code)),
                    ("DENUMIRE", Cell::text(name)),
                    ("TVA_ART", Cell::number(rate / 100, 0)),
                    ("TIP", Cell::text(kind.clone())),
                    (
                        "DEN_TIP",
                        Cell::text(self.types.get(&kind).cloned().unwrap_or_default()),
                    ),
                    ("INDICATOR", Cell::Number(1, 0)),
                    ("UM", Cell::text(self.unit(line.item))),
                ]
                .into_iter()
                .chain(line.beside)
                .collect(),
            ));
        }
        let (place, place_name) = self.place(head.warehouse);
        let mut rows = vec![Row::new(
            "INVENTAR",
            vec![
                ("ID", Cell::Of(own.clone())),
                ("PLUSURI", Cell::money(over)),
                ("MINUSURI", Cell::money(under)),
                ("DIFERENTA", Cell::money(over - under)),
                ("DATA", Cell::Day(head.date)),
                ("NR", Cell::text(head.number.clone())),
                ("GESTIUNE", place),
                ("DEN_GEST", place_name),
                ("EXPLICATIE", Cell::text(head.notes.clone())),
                (
                    "TIP_INV",
                    Cell::text(match kind.as_deref() {
                        Some("intermittent") => "Inventar intermitent",
                        Some("to_non_payer") => "Trecere la neplatitor",
                        Some(_) => "Trecere la platitor",
                        None => "Standard",
                    }),
                ),
                ("VALIDAT", Cell::text(if head.validated { "V" } else { "" })),
            ],
        )];
        rows.extend(lines);
        rows.extend(self.move_rows(&own, "stock line", moves));
        Ok(Unit {
            own,
            title: format!(
                "Inventarul {} din {}",
                head.number,
                head.date.format("%d.%m.%Y")
            ),
            rows,
            entries: Vec::new(),
        })
    }

    /// A document that SAGA would keep in tables that are not written.
    fn only_here(&self, head: &StockHead) -> Result<Unit> {
        let mut cells = vec![
            ("NR", Cell::text(head.number.clone())),
            ("DATA", Cell::Day(head.date)),
            ("VALIDAT", Cell::text(if head.validated { "V" } else { "" })),
        ];
        let mut read = self.ledger.conn.prepare_cached(
            "SELECT item, quantity, price, value FROM stock_line WHERE doc = ?1 ORDER BY id",
        )?;
        let mut rows = read.query([head.id])?;
        while let Some(r) = rows.next()? {
            for column in 0..4 {
                cells.push(("", Cell::Number(r.get(column)?, 0)));
            }
        }
        let what = match head.kind.as_str() {
            "opening" => "Stocul inițial",
            "scrap" => "Casarea",
            "disassembly" => "Dezmembrarea",
            "special" => "Operația specială",
            "adjustment" => "Reglarea",
            _ => "Modificarea de preț",
        };
        Ok(Unit {
            own: Own::of("stock", head.id),
            title: format!(
                "{what} {} din {}",
                head.number,
                head.date.format("%d.%m.%Y")
            ),
            rows: vec![Row::new(ONLY_HERE, cells)],
            entries: Vec::new(),
        })
    }

    /// What was made, and under it what it took.
    fn production(&self, head: &StockHead, moves: &[Move]) -> Result<Unit> {
        let own = Own::of("stock", head.id);
        let (item, quantity, price): (Option<i64>, i64, i64) = self.ledger.conn.query_row(
            "SELECT item, quantity, price FROM stock_doc WHERE id = ?1",
            [head.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let (place, place_name) = self.place(head.warehouse);
        let validated = Cell::text(if head.validated { "V" } else { "" });
        let mut lines = Vec::new();
        let mut consumed = Money::ZERO;
        for line in self.stock_lines(head)? {
            let (mut cells, cost) = self.stock_cells(&line, moves);
            consumed += cost;
            let from = line.warehouse.or(head.warehouse);
            let (place, place_name) = self.place(from);
            cells.insert(0, ("ID", Cell::Of(own.clone())));
            cells.insert(1, ("ID_U", Cell::Of(Own::of("stock line", line.id))));
            cells.extend([
                ("DATA", Cell::Day(head.date)),
                ("GESTIUNE", place),
                ("DEN_GEST", place_name),
                ("IS_PROD", Cell::Number(1, 0)),
                ("VALIDAT", validated.clone()),
                ("EXPLICATIE", Cell::text(line.notes.clone())),
            ]);
            cells.extend(line.beside);
            lines.push(Row::new("BON_DET", cells));
        }
        let made = moves.iter().find(|m| m.quantity.units() > 0);
        let whole = made.map_or(Money::ZERO, |m| m.cost);
        let (code, name, kind) = item
            .and_then(|i| self.items.get(&i))
            .cloned()
            .unwrap_or_default();
        let unit = item.map(|i| self.unit(i)).unwrap_or_default();
        let (lot, sale): (String, Option<i64>) = self.ledger.conn.query_row(
            "SELECT coalesce((SELECT t.code FROM stock_doc_lot x JOIN lot t ON t.id = x.lot
                 WHERE x.doc = ?1), ''),
                 (SELECT document FROM sale_production WHERE doc = ?1)",
            [head.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let mut rows = vec![Row::new(
            "PRED_DET",
            vec![
                ("ID", Cell::Of(own.clone())),
                ("ID_UNIC", Cell::Of(own.clone())),
                ("CANTITATE", Cell::number(quantity, 3)),
                ("PRET", Cell::number(price, 4)),
                ("VALOARE", Cell::money(whole)),
                ("CONSUMURI", Cell::money(consumed)),
                ("DATA", Cell::Day(head.date)),
                ("NR", Cell::text(head.number.clone())),
                ("COD", Cell::text(code)),
                ("DENUMIRE", Cell::text(name)),
                ("GESTIUNE", place),
                ("DEN_GEST", place_name),
                (
                    "DEN_TIP",
                    Cell::text(self.types.get(&kind).cloned().unwrap_or_default()),
                ),
                ("EXPLICATIE", Cell::text(head.notes.clone())),
                ("VALIDAT", validated),
                ("UM", Cell::text(unit)),
                ("LOT", Cell::text(lot)),
                (
                    "ID_FACTURA",
                    sale.map_or(Cell::Null, |id| Cell::Of(Own::of("document", id))),
                ),
            ],
        )];
        rows.extend(lines);
        rows.extend(self.move_rows(&own, "stock line", moves));
        Ok(Unit {
            own,
            title: format!(
                "Producția {} din {}",
                head.number,
                head.date.format("%d.%m.%Y")
            ),
            rows,
            entries: Vec::new(),
        })
    }

    /// The code and the name of the employee who holds the objects.
    fn holder(&self, head: &StockHead) -> Result<(String, String)> {
        let holder = {
            let mut read = self.ledger.conn.prepare_cached(
                "SELECT e.code, trim(e.name || ' ' || e.first_name) FROM stock_doc_employee x
                 JOIN employee e ON e.id = x.employee WHERE x.doc = ?1",
            )?;
            let mut rows = read.query([head.id])?;
            match rows.next()? {
                Some(r) => Some((r.get(0)?, r.get(1)?)),
                None => None,
            }
        };
        Ok(holder.unwrap_or_default())
    }

    fn consumption(&self, head: &StockHead, moves: &[Move]) -> Result<Unit> {
        let own = Own::of("stock", head.id);
        let mut lines = Vec::new();
        let mut whole = Money::ZERO;
        for line in self.stock_lines(head)? {
            let (mut cells, cost) = self.stock_cells(&line, moves);
            whole += cost;
            cells.insert(0, ("ID", Cell::Of(own.clone())));
            cells.insert(1, ("ID_U", Cell::Of(Own::of("stock line", line.id))));
            cells.push(("EXPLICATIE", Cell::text(line.notes.clone())));
            cells.extend(line.beside);
            lines.push(Row::new("BON_DET", cells));
        }
        let (place, place_name) = self.place(head.warehouse);
        let (holder, holder_name) = self.holder(head)?;
        let mut rows = vec![Row::new(
            "BONURI",
            vec![
                ("ID", Cell::Of(own.clone())),
                ("VALOARE", Cell::money(whole)),
                ("DATA", Cell::Day(head.date)),
                ("NR", Cell::text(head.number.clone())),
                ("GESTIUNE", place),
                ("DEN_GEST", place_name),
                ("EXPLICATIE", Cell::text(head.notes.clone())),
                ("IS_OI", Cell::flag(head.kind == "use")),
                ("COD_SAL", Cell::text(holder)),
                ("DEN_SAL", Cell::text(holder_name)),
                ("VALIDAT", Cell::text(if head.validated { "V" } else { "" })),
            ],
        )];
        rows.extend(lines);
        rows.extend(self.move_rows(&own, "stock line", moves));
        Ok(Unit {
            own,
            title: format!(
                "Bonul de consum {} din {}",
                head.number,
                head.date.format("%d.%m.%Y")
            ),
            rows,
            entries: Vec::new(),
        })
    }

    /// The entries that stand on no document: typed by hand, payments, payrolls and closings.
    fn notes(&self, entries: &[Entry], places: &HashMap<i64, Place>) -> Result<Units> {
        // A payment with a compound entry, or a closing with several, is one note.
        let mut order: Vec<Own> = Vec::new();
        let mut groups: HashMap<Own, Vec<&Entry>> = HashMap::new();
        for entry in entries {
            let place = places.get(&entry.id);
            let apart = ["document", "stock", "asset event"];
            if place.is_some_and(|p| apart.contains(&p.note.0)) {
                continue;
            }
            let own = place.map_or_else(
                || Own::of("note", entry.compound.unwrap_or(entry.id)),
                |p| p.note.clone(),
            );
            let group = groups.entry(own.clone()).or_default();
            if group.is_empty() {
                order.push(own);
            }
            group.push(entry);
        }
        let mut units = Vec::new();
        for own in order {
            let group = &groups[&own];
            let place = places.get(&group[0].id);
            let mut rows = Vec::new();
            // In one note, the entries of the stock and those of the closing keep their marks.
            for part in group.chunk_by(|a, b| {
                let mark = |e: &Entry| places.get(&e.id).map(|p| (p.origin, p.partner.clone()));
                mark(a) == mark(b)
            }) {
                rows.extend(self.entry_rows(part, &own, places.get(&part[0].id))?);
            }
            if place.is_some_and(|p| p.origin == "A") {
                for entry in group {
                    rows.extend(self.settled(entry.id, &own)?);
                    rows.extend(self.settled_in_currency(entry.id, &own)?);
                }
            }
            let first = group[0];
            units.push(Unit {
                title: format!(
                    "Articolul contabil {} din {}, {}",
                    first.document,
                    first.date.format("%d.%m.%Y"),
                    first.explanation
                ),
                own,
                rows,
                entries: group.iter().map(|e| e.id).collect(),
            });
        }
        Ok(units)
    }

    /// Documents that settle each other without an entry, by the one that pays.
    fn settlements(&self) -> Result<Vec<(Own, Row)>> {
        let mut read = self.ledger.conn.prepare(
            "SELECT y.document, y.other, coalesce(f.amount, y.amount), y.date, x.document
             FROM payment y LEFT JOIN document_fx x ON x.document = y.document
             LEFT JOIN payment_fx f ON f.payment = y.id AND x.document IS NOT NULL
             WHERE y.entry IS NULL AND y.other <> y.document ORDER BY y.id",
        )?;
        let mut pairs = Vec::new();
        let mut rows = read.query([])?;
        while let Some(r) = rows.next()? {
            let foreign: Option<i64> = r.get(4)?;
            if foreign.is_some_and(|id| !self.apart.foreign.contains(&id)) {
                continue;
            }
            let other = Own::of("document", r.get(1)?);
            let row = Row::new(
                if foreign.is_some() {
                    "NOTE_FACTURI_VAL"
                } else {
                    "NOTE_FACTURI"
                },
                vec![
                    ("ID_NOTA", Cell::Of(other.clone())),
                    ("ID_FACTURA", Cell::Of(Own::of("document", r.get(0)?))),
                    ("SUMA", Cell::number(r.get(2)?, 2)),
                    ("DATA", Cell::Day(r.get(3)?)),
                ],
            );
            pairs.push((other, row));
        }
        Ok(pairs)
    }

    /// What a payment settles, a row for each document.
    fn settled(&self, entry: i64, note: &Own) -> Result<Vec<Row>> {
        let mut read = self.ledger.conn.prepare_cached(
            "SELECT y.document, y.amount, y.date,
                 (SELECT sum(v.vat) FROM payment_vat v WHERE v.payment = y.id),
                 (SELECT max(v.rate) FROM payment_vat v WHERE v.payment = y.id)
             FROM payment y WHERE y.entry = ?1
                 AND NOT EXISTS (SELECT 1 FROM document_fx x WHERE x.document = y.document)
             ORDER BY y.id",
        )?;
        let rows = read.query_map(params![entry], |r| {
            Ok(Row::new(
                "NOTE_FACTURI",
                vec![
                    ("ID_NOTA", Cell::Of(note.clone())),
                    ("ID_FACTURA", Cell::Of(Own::of("document", r.get(0)?))),
                    ("SUMA", Cell::number(r.get(1)?, 2)),
                    ("DATA", Cell::Day(r.get(2)?)),
                    (
                        "TVAINC",
                        Cell::number(r.get::<_, Option<i64>>(3)?.unwrap_or(0), 2),
                    ),
                    (
                        "TVA_P",
                        Cell::number(r.get::<_, Option<i64>>(4)?.unwrap_or(0), 2),
                    ),
                ],
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The steps of each month that are done, with the notes that they made.
    fn closings(&mut self) -> Result<Units> {
        const STEPS: [(&str, &str, &str); 6] = [
            ("stock", "INCH_GEST", "ID_GEST"),
            ("discharge", "INCH_371", "ID_371"),
            ("vat", "INCH_TVA", "ID_TVA"),
            ("depreciation", "INCH_MF", "ID_MF"),
            ("tax", "INCH_IMP", "ID_IMP"),
            ("result", "INCH_CV", "ID_CV"),
        ];
        let mut months: BTreeMap<String, HashSet<String>> = BTreeMap::new();
        let mut read = self.ledger.conn.prepare(
            "SELECT month, step FROM closing_step UNION SELECT month, step FROM trade_step",
        )?;
        for row in read.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (month, step) = row?;
            months.entry(month).or_default().insert(step);
        }
        let mut units = Vec::new();
        let locked: Option<Month> = months
            .iter()
            .filter(|(_, steps)| steps.contains("month"))
            .filter_map(|(month, _)| month.parse().ok())
            .max();
        // With no closed month SAGA has the last day before the start there.
        let locked = match (locked, self.ledger.start_month()?) {
            (Some(month), _) => Some(month.last_day()),
            (None, start) => start.and_then(|m| m.first_day().pred_opt()),
        };
        units.push(Unit {
            own: Own("lock", String::new()),
            title: "Blocarea lunilor închise".to_owned(),
            rows: vec![Row::new(
                "SOCIET",
                vec![("DATA_INCH", locked.map_or(Cell::Null, Cell::Day))],
            )],
            entries: Vec::new(),
        });
        for (month, done) in months {
            let (since, tax) = if done.contains("tax") {
                self.tax_rows(month.parse()?)?
            } else {
                (None, Vec::new())
            };
            let number = |from: usize, to: usize| -> Result<i64> {
                month
                    .get(from..to)
                    .and_then(|t| t.parse().ok())
                    .ok_or_else(|| Error::Invalid(format!("Luna {month}")))
            };
            let mut cells = vec![
                ("LUNA_I", Cell::Number(number(5, 7)?, 0)),
                ("AN_I", Cell::Number(number(0, 4)?, 0)),
            ];
            for (step, flag, note) in STEPS {
                let on = done.contains(step);
                cells.push((flag, Cell::flag(on)));
                if on {
                    cells.push((note, Cell::Of(Own("step", format!("{month} {step}")))));
                }
            }
            let spread = done.contains("deferral");
            cells.push(("INCH_AVANS", Cell::flag(spread)));
            if spread {
                cells.push((
                    "ID_AVANS",
                    Cell::Of(Own("step", format!("{month} deferral"))),
                ));
            }
            cells.extend(since.map(|day| ("DATA_IMP", day)));
            let mut rows = vec![Row::new("INCHIDERI", cells)];
            rows.extend(tax);
            units.push(Unit {
                own: Own("month", month.clone()),
                title: format!("Închiderea lunii {month}"),
                rows,
                entries: Vec::new(),
            });
        }
        Ok(units)
    }

    /// The parts of the program whose records SAGA would keep in tables that are not written.
    fn count_left(&mut self) -> Result<()> {
        for (what, sql) in [
            (
                "state de salarii (au trecut numai notele lor contabile)",
                "SELECT count(*) FROM payroll",
            ),
            (
                "articole alternative în rețete",
                "SELECT count(*) FROM recipe_alternative",
            ),
            ("contracte", "SELECT count(*) FROM contract"),
            ("comenzi", "SELECT count(*) FROM trade_order"),
            ("fișiere atașate", "SELECT count(*) FROM attachment"),
        ] {
            let count: i64 = self.ledger.conn.query_row(sql, [], |r| r.get(0))?;
            let count = usize::try_from(count).unwrap_or(0);
            if count > 0 {
                self.left.insert(what, count);
            }
        }
        Ok(())
    }
}

struct StockHead {
    id: i64,
    kind: String,
    number: String,
    date: NaiveDate,
    warehouse: Option<i64>,
    target: Option<i64>,
    notes: String,
    validated: bool,
}

struct StockLine {
    id: i64,
    item: i64,
    quantity: i64,
    warehouse: Option<i64>,
    /// The other article that a transfer brings.
    target: Option<i64>,
    price: i64,
    notes: String,
    /// The price and the value that a transfer gives to the goods.
    revalued: Option<(i64, i64)>,
    beside: Vec<(&'static str, Cell)>,
}

pub(super) struct Move {
    label: &'static str,
    line: i64,
    item: i64,
    warehouse: i64,
    quantity: Quantity,
    cost: Money,
    date: NaiveDate,
    number: String,
    /// What is left of a receipt after the issues.
    left: i64,
    /// The receipts that an issue took from.
    takes: Vec<Take>,
}

/// A part of an issue that came from one receipt.
struct Take {
    document: Own,
    line: Own,
    quantity: i64,
    /// Of one piece, in ten-thousandths.
    price: i64,
}

impl Move {
    /// The number of its row. What a line takes and what it brings are two rows with numbers
    /// of their own, and what a production makes stands under the number of the document.
    fn number_in(&self, document: &Own, line: &'static str) -> Own {
        match self.label {
            "BP" => document.clone(),
            "NT" if self.quantity.units() < 0 => Own::of("stock line out", self.line),
            _ => Own::of(line, self.line),
        }
    }
}

/// What a sale of goods brings over their cost, on each line and on the whole.
fn markup_of_sale(rows: &mut [Row], moves: &[Move]) {
    let mut whole = 0;
    for m in moves {
        let own = Cell::Of(Own::of("line", m.line));
        let line = rows
            .iter_mut()
            .find(|r| matches!(r.table, "IES_DET" | "EXPORT_DET") && *r.cell("ID_U") == own);
        if let Some(line) = line {
            let value = match line.cell("VALOARE") {
                Cell::Number(value, _) => *value,
                _ => 0,
            };
            // The cost of what goes out is negative.
            let markup = value + m.cost.bani();
            whole += markup;
            line.cells.push(("ADAOS", Cell::number(markup, 2)));
        }
    }
    if let Some(head) = rows
        .iter_mut()
        .find(|r| matches!(r.table, "IESIRI" | "EXPORT"))
    {
        head.cells.push(("ADAOS", Cell::number(whole, 2)));
    }
}

pub(super) fn rounded(over: i128, under: i128) -> i64 {
    if under == 0 {
        return 0;
    }
    let sign = if (over < 0) == (under < 0) { 1 } else { -1 };
    let (over, under) = (over.abs(), under.abs());
    i64::try_from(sign * ((2 * over + under) / (2 * under))).unwrap_or(0)
}

/// The cost of one piece, with four decimals.
pub(super) fn per_piece(cost: Money, quantity: Quantity) -> i64 {
    // Bani to ten-thousandths of a leu, thousandths of a piece to pieces.
    rounded(
        i128::from(cost.bani()) * 100_000,
        i128::from(quantity.units()),
    )
}
