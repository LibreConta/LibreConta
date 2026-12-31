//! Transfers, consumption, production, stocktakings and the other stock documents, and the
//! method by which the goods left the stock in each month.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use super::read::Record;
use super::{Rows, Taking};
use crate::account::Symbol;
use crate::decimal::{Price, Quantity};
use crate::ledger::put_setting;
use crate::money::Money;
use crate::period::Month;
use crate::stock::{Book, Origin, Source};
use crate::{Error, Result};

pub(super) const METHODS: [&str; 5] = ["fifo", "lifo", "average", "manual", "intermittent"];
/// Before every document.
const EVER: &str = "1900-01-01";

#[derive(Debug, Clone, Default)]
struct Head {
    old: i64,
    kind: &'static str,
    number: String,
    date: NaiveDate,
    warehouse: Option<i64>,
    target: Option<i64>,
    item: Option<i64>,
    quantity: i64,
    price: i64,
    notes: String,
    validated: bool,
    employee: String,
    lot: String,
    /// A note of a production order, whose consumption is validated apart.
    ordered: bool,
}

#[derive(Debug, Clone, Default)]
struct Line {
    old: i64,
    position: i64,
    warehouse: Option<i64>,
    item: i64,
    target: Option<i64>,
    quantity: i64,
    price: i64,
    value: Money,
    account: String,
    notes: String,
    sale_price: i64,
    previous: i64,
    /// The price and value at which the target takes a transfer.
    revalued: Option<(i64, Money)>,
    date: Option<NaiveDate>,
    validated: bool,
    activity: String,
    project: i64,
    lot: String,
}

/// A production order of the old program.
#[derive(Debug, Clone, Default)]
struct Plan {
    old: i64,
    number: String,
    date: NaiveDate,
    item: i64,
    quantity: i64,
    price: i64,
    notes: String,
    closed: Option<NaiveDate>,
}

/// What the old program says that left a warehouse, by document, article and place.
type Costs = BTreeMap<(i64, i64, i64), (NaiveDate, Money)>;

fn day(record: &Record) -> Result<NaiveDate> {
    record.date("DATA").ok_or(Error::MissingField("DATA"))
}

/// The number that a production note goes by.
fn own_note(record: &Record) -> i64 {
    match record.int("ID_UNIC") {
        0 => record.int("ID"),
        own => own,
    }
}

fn validated(record: &Record) -> bool {
    !record.text("VALIDAT").is_empty()
}

impl Taking<'_> {
    pub(super) fn stock(&mut self) -> Result<()> {
        let source = self.source;
        self.price_changes()?;
        let mut heads: Vec<Head> = Vec::new();
        let mut lines: HashMap<i64, Vec<Line>> = HashMap::new();
        let mut lost = BTreeSet::new();
        let handed = self.handovers()?;
        let plans = self.production_plans(&handed)?;
        self.productions(&mut heads, &mut lines, &mut lost, &plans)?;
        self.warehouse_documents(&mut heads, &mut lines, &mut lost)?;
        self.other_movements(&mut heads, &mut lines, &mut lost)?;
        self.openings(&mut heads, &mut lines, &mut lost)?;
        // The old numbers grow with time.
        heads.sort_by_key(|h| h.old);
        let count = heads.len();
        for head in heads {
            let own = lines.remove(&head.old).unwrap_or_default();
            self.stock_document(&head, own)?;
        }
        if !lost.is_empty() {
            let lost: Vec<String> = lost.into_iter().collect();
            self.note(format!(
                "Mișcări ale unor articole care nu mai sunt în listă, nepreluate: {}",
                lost.join(", ")
            ));
        }
        source.read("SOCIET", |r| {
            let method = usize::try_from(r.int("TIP_DESC") - 1).ok();
            let method = method.and_then(|m| METHODS.get(m)).unwrap_or(&METHODS[0]);
            self.method = method;
            Ok(())
        })?;
        self.tx.execute(
            "INSERT INTO stock_method VALUES (?1, ?2)",
            [EVER, self.method],
        )?;
        self.count("documente de stoc", count);
        self.write_plans(&handed, &plans)?;
        self.picks()?;
        self.methods()
    }

    /// A line of the old document for a known article.
    fn stock_line(&self, r: &Record, lost: &mut BTreeSet<String>) -> Result<Option<Line>> {
        let code = r.text("COD");
        let Some(item) = self.item(&code) else {
            lost.insert(format!("{code} {}", r.text("DENUMIRE")));
            return Ok(None);
        };
        Ok(Some(Line {
            old: r.int("ID_U"),
            position: r.int("PK"),
            warehouse: self.warehouse(&r.text("GESTIUNE"), &r.text("DEN_GEST"))?,
            item,
            quantity: r.scaled("CANTITATE", 3)?,
            price: r.scaled("PRET", 4)?.max(0),
            value: r.money("VALOARE")?,
            notes: r.text("EXPLICATIE"),
            validated: true,
            activity: r.text("CATEGORIE"),
            project: r.int("plan"),
            lot: r.text("LOT"),
            ..Line::default()
        }))
    }

    /// What a price change found, by article: the days with the price before and after.
    fn price_changes(&mut self) -> Result<()> {
        let source = self.source;
        source.read("PV_PV", |r| {
            if validated(r)
                && let Some(item) = self.item(&r.text("COD"))
            {
                let change = (day(r)?, r.scaled("PV_VECHI", 4)?, r.scaled("PV_NOU", 4)?);
                self.changes.entry(item).or_default().push(change);
            }
            Ok(())
        })?;
        for changes in self.changes.values_mut() {
            changes.sort_by_key(|c| c.0);
        }
        Ok(())
    }

    /// The sale price with VAT that an article had on a day.
    fn price_on(&self, item: i64, date: NaiveDate) -> Result<i64> {
        let changes = self.changes.get(&item).map_or(&[][..], Vec::as_slice);
        // The first change after the day says what the price was before it.
        if let Some(next) = changes.iter().find(|c| c.0 > date) {
            return Ok(next.1);
        }
        if let Some(last) = changes.last() {
            return Ok(last.2);
        }
        Ok(self.sale_price(Some(item))?.map_or(0, Price::units))
    }

    fn productions(
        &mut self,
        heads: &mut Vec<Head>,
        lines: &mut HashMap<i64, Vec<Line>>,
        lost: &mut BTreeSet<String>,
        plans: &BTreeMap<i64, Plan>,
    ) -> Result<()> {
        let source = self.source;
        let mut used: HashMap<i64, Vec<Line>> = HashMap::new();
        source.read("BON_DET", |r| {
            if r.flag("IS_PROD")
                && let Some(mut line) = self.stock_line(r, lost)?
            {
                line.date = r.date("DATA");
                line.validated = validated(r);
                used.entry(r.int("ID")).or_default().push(line);
            }
            Ok(())
        })?;
        let mut apart: BTreeMap<i64, (Head, Vec<Line>)> = BTreeMap::new();
        source.read("PRED_DET", |r| {
            let Some(mut line) = self.stock_line(r, lost)? else {
                return Ok(());
            };
            if line.warehouse.is_none() {
                line.warehouse = self.place(&r.text("GESTIUNE"), &r.text("DEN_GEST"))?;
            }
            let whole = r.int("ID");
            let own = own_note(r);
            // An order that stands among its own notes hands over nothing.
            if r.int("ID_CP") == 0 && plans.contains_key(&own) {
                return Ok(());
            }
            let head = Head {
                old: own,
                kind: "production",
                number: r.text("NR"),
                date: day(r)?,
                warehouse: line.warehouse,
                item: Some(line.item),
                quantity: line.quantity,
                price: line.price,
                notes: line.notes.clone(),
                validated: validated(r),
                lot: line.lot.clone(),
                ordered: r.int("ID_CP") != 0,
                ..Head::default()
            };
            if r.flag("IS_DEZMEB") {
                // Several parts come out of one article.
                let entry = apart
                    .entry(whole)
                    .or_insert_with(|| (Head { old: whole, ..head }, Vec::new()));
                entry.1.push(Line { old: own, ..line });
                return Ok(());
            }
            let sale = r.int("ID_FACTURA");
            if sale != 0 {
                self.sale_productions.push((own, sale));
            }
            heads.push(head);
            Ok(())
        })?;
        for head in heads.iter() {
            if let Some(used) = used.remove(&head.old) {
                lines.insert(head.old, used);
            }
        }
        for (whole, (mut head, parts)) in apart {
            let Some(taken) = used.remove(&whole).and_then(|l| l.into_iter().next()) else {
                self.note(format!(
                    "Dezmembrarea {} nu spune ce articol s-a dezmembrat și nu a fost preluată",
                    head.number
                ));
                continue;
            };
            head.kind = "disassembly";
            head.warehouse = taken.warehouse;
            head.item = Some(taken.item);
            head.quantity = taken.quantity;
            head.price = 0;
            lines.insert(whole, parts);
            heads.push(head);
        }
        if !used.is_empty() {
            let rows = used.values().map(Vec::len).sum();
            self.report.left.push(Rows {
                what: "consumuri fără produs".to_owned(),
                table: "BON_DET".to_owned(),
                rows,
            });
        }
        Ok(())
    }

    /// The notes of the variable production: the article of each and the order it names.
    fn handovers(&self) -> Result<BTreeMap<i64, (i64, i64)>> {
        let mut handed = BTreeMap::new();
        self.source.read("PRED_DET", |r| {
            let order = r.int("ID_CP");
            if order != 0
                && !r.flag("IS_DEZMEB")
                && let Some(item) = self.item(&r.text("COD"))
            {
                handed.insert(own_note(r), (item, order));
            }
            Ok(())
        })?;
        Ok(handed)
    }

    /// The orders that the notes name. The tables do not say where the old program keeps
    /// them: an order is looked for among the orders without a customer, then among the notes
    /// themselves, and counts only when it is for the article of its notes.
    fn production_plans(&self, handed: &BTreeMap<i64, (i64, i64)>) -> Result<BTreeMap<i64, Plan>> {
        let mut plans = BTreeMap::new();
        if handed.is_empty() {
            return Ok(plans);
        }
        for (table, link) in [("COMENZI", "ID_COM"), ("PRED_DET", "ID_CP")] {
            self.source.read(table, |r| {
                let old = match table {
                    "PRED_DET" => own_note(r),
                    _ => r.int("ID"),
                };
                let quantity = r.scaled("CANTITATE", 3)?;
                let (Some(item), Some(date)) = (self.item(&r.text("COD")), r.date("DATA")) else {
                    return Ok(());
                };
                let named = handed.values().any(|h| *h == (item, old));
                if named && r.int(link) == 0 && quantity > 0 && !plans.contains_key(&old) {
                    let plan = Plan {
                        old,
                        number: r.text("NR"),
                        date,
                        item,
                        quantity,
                        price: r.scaled("PRET", 4)?.max(0),
                        notes: r.text("EXPLICATIE"),
                        closed: r.date("DATA_INCH"),
                    };
                    plans.insert(old, plan);
                }
                Ok(())
            })?;
        }
        Ok(plans)
    }

    fn write_plans(
        &mut self,
        handed: &BTreeMap<i64, (i64, i64)>,
        plans: &BTreeMap<i64, Plan>,
    ) -> Result<()> {
        let mut written = HashMap::new();
        for plan in plans.values() {
            self.tx.execute(
                "INSERT INTO production_order (number, date, item, quantity, price, notes, closed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    plan.number,
                    plan.date,
                    plan.item,
                    plan.quantity,
                    plan.price,
                    plan.notes,
                    plan.closed
                ],
            )?;
            written.insert(plan.old, self.tx.last_insert_rowid());
        }
        let mut alone = 0;
        for (note, (item, order)) in handed {
            let Some(document) = self.stock_documents.get(note) else {
                continue;
            };
            match plans.get(order).filter(|plan| plan.item == *item) {
                Some(plan) => {
                    self.tx.execute(
                        "INSERT INTO production_handover VALUES (?1, ?2)",
                        [*document, written[&plan.old]],
                    )?;
                }
                None => alone += 1,
            }
        }
        if !plans.is_empty() {
            put_setting(self.tx, "option.variable_production", "1")?;
        }
        self.count("comenzi de producție", plans.len());
        if alone > 0 {
            self.note(format!(
                "Bonuri de producție ale căror comenzi nu s-au găsit în baza veche: {alone}. \
                 Bonurile au fost preluate; comenzile se pot scrie din nou în Producție"
            ));
        }
        Ok(())
    }

    fn warehouse_documents(
        &mut self,
        heads: &mut Vec<Head>,
        lines: &mut HashMap<i64, Vec<Line>>,
        lost: &mut BTreeSet<String>,
    ) -> Result<()> {
        let source = self.source;
        let mut by_value = 0;
        source.read("TRANSFERURI", |r| {
            if r.flag("IS_GV") {
                by_value += 1;
            }
            heads.push(Head {
                old: r.int("ID"),
                kind: "transfer",
                number: r.text("NR"),
                date: day(r)?,
                warehouse: self.place(&r.text("GESTIUNE1"), &r.text("DEN_GEST1"))?,
                target: self.place(&r.text("GESTIUNE2"), &r.text("DEN_GEST2"))?,
                notes: r.text("EXPLICATIE"),
                validated: validated(r),
                ..Head::default()
            });
            Ok(())
        })?;
        source.read("TRAN_DET", |r| {
            if let Some(mut line) = self.stock_line(r, lost)? {
                line.target = self
                    .item(&r.text("COD_ART2"))
                    .filter(|target| *target != line.item);
                // The price of a transfer is the sale price in the place that takes it.
                line.price = r.scaled("PRET_VANZ", 4)?.max(0);
                line.value = Money::ZERO;
                line.warehouse = None;
                let new = (r.scaled("PRETNOU", 4)?, r.money("VALNOU")?);
                line.revalued = (new.0 > 0).then_some(new);
                lines.entry(r.int("ID")).or_default().push(line);
            }
            Ok(())
        })?;
        for (table, details, kind) in [
            ("BONURI", "BON_DET", "consumption"),
            ("CASARE", "CASARE_DET", "scrap"),
        ] {
            source.read(table, |r| {
                heads.push(Head {
                    old: r.int("ID"),
                    kind: if r.flag("IS_OI") { "use" } else { kind },
                    number: r.text("NR"),
                    date: day(r)?,
                    warehouse: self.place(&r.text("GESTIUNE"), &r.text("DEN_GEST"))?,
                    notes: r.text("EXPLICATIE"),
                    validated: validated(r),
                    employee: r.text("COD_SAL"),
                    ..Head::default()
                });
                Ok(())
            })?;
            source.read(details, |r| {
                if !r.flag("IS_PROD")
                    && let Some(mut line) = self.stock_line(r, lost)?
                {
                    (line.price, line.value, line.warehouse) = (0, Money::ZERO, None);
                    lines.entry(r.int("ID")).or_default().push(line);
                }
                Ok(())
            })?;
        }
        source.read("INVENTAR", |r| {
            let old = r.int("ID");
            let kind = r.text("TIP_INV").to_lowercase();
            let kind = if kind.contains("intermit") {
                Some("intermittent")
            } else if kind.contains("neplat") {
                Some("to_non_payer")
            } else if kind.contains("plat") {
                Some("to_payer")
            } else {
                None
            };
            if let Some(kind) = kind {
                self.count_kinds.insert(old, kind);
            }
            heads.push(Head {
                old,
                kind: "count",
                number: r.text("NR"),
                date: day(r)?,
                warehouse: self.place(&r.text("GESTIUNE"), &r.text("DEN_GEST"))?,
                notes: r.text("EXPLICATIE"),
                validated: validated(r),
                ..Head::default()
            });
            Ok(())
        })?;
        source.read("INV_DET", |r| {
            if let Some(mut line) = self.stock_line(r, lost)? {
                line.quantity = r.scaled("STOC_FINAL", 3)?.max(0);
                line.value = Money::ZERO;
                line.warehouse = None;
                lines.entry(r.int("ID")).or_default().push(line);
            }
            Ok(())
        })?;
        if by_value > 0 {
            self.note(format!(
                "{by_value} transferuri între gestiuni valorice: articolele contabile au fost \
                 preluate, liniile lor pe articole pot lipsi"
            ));
        }
        Ok(())
    }

    /// Special entries and issues, value adjustments and price changes.
    fn other_movements(
        &mut self,
        heads: &mut Vec<Head>,
        lines: &mut HashMap<i64, Vec<Line>>,
        lost: &mut BTreeSet<String>,
    ) -> Result<()> {
        let source = self.source;
        let mut known: HashSet<i64> = heads.iter().map(|h| h.old).collect();
        let head = |r: &Record, kind, warehouse| -> Result<Head> {
            Ok(Head {
                old: r.int("ID"),
                kind,
                number: r.text("NR"),
                date: day(r)?,
                warehouse,
                validated: validated(r),
                ..Head::default()
            })
        };
        source.read("SPECIAL", |r| {
            let Some(mut line) = self.stock_line(r, lost)? else {
                return Ok(());
            };
            line.account = r.text("CONT");
            let old = r.int("ID");
            if known.insert(old) {
                let mut new = head(r, "special", line.warehouse)?;
                new.notes.clone_from(&line.notes);
                heads.push(new);
            }
            line.warehouse = None;
            lines.entry(old).or_default().push(line);
            Ok(())
        })?;
        source.read("REGLARI", |r| {
            let code = r.text("COD_ART");
            let Some(item) = self.item(&code) else {
                lost.insert(format!("{code} {}", r.text("DENUMIRE")));
                return Ok(());
            };
            let place = self.warehouse(&r.text("GESTIUNE"), &r.text("DEN_GEST"))?;
            let old = r.int("ID");
            if known.insert(old) {
                heads.push(head(r, "adjustment", place)?);
            }
            lines.entry(old).or_default().push(Line {
                item,
                value: r.money("VALOARE")?,
                ..Line::default()
            });
            Ok(())
        })?;
        source.read("PV_PV", |r| {
            let code = r.text("COD");
            let Some(item) = self.item(&code) else {
                lost.insert(format!("{code} {}", r.text("DENUMIRE")));
                return Ok(());
            };
            let place = self.warehouse(&r.text("GESTIUNE"), &r.text("DEN_GEST"))?;
            let old = r.int("ID");
            if known.insert(old) {
                let mut new = head(r, "price", place)?;
                new.number = r.text("NR_INT");
                heads.push(new);
            }
            lines.entry(old).or_default().push(Line {
                position: r.int("PK"),
                item,
                price: r.scaled("PV_NOU", 4)?.max(0),
                previous: r.scaled("PV_VECHI", 4)?.max(0),
                ..Line::default()
            });
            Ok(())
        })?;
        Ok(())
    }

    /// The stock of before the program: receipts that no document explains.
    fn openings(
        &mut self,
        heads: &mut Vec<Head>,
        lines: &mut HashMap<i64, Vec<Line>>,
        lost: &mut BTreeSet<String>,
    ) -> Result<()> {
        let source = self.source;
        let known: HashSet<i64> = heads.iter().map(|h| h.old).collect();
        let mut sale_prices: HashMap<i64, i64> = HashMap::new();
        source.read("V_MISCPREL", |r| {
            sale_prices.insert(r.int("ID_U"), r.scaled("PRET_VANZ", 4)?);
            Ok(())
        })?;
        let mut found: BTreeMap<(NaiveDate, i64, i64), Vec<Line>> = BTreeMap::new();
        let mut unexplained = 0;
        source.read("MISCARI", |r| {
            let old = r.int("ID");
            if known.contains(&old) || self.documents.contains_key(&old) {
                return Ok(());
            }
            let quantity = r.scaled("CANTITATE", 3)?;
            let code = r.text("COD_ART");
            let Some(item) = self.item(&code) else {
                lost.insert(code);
                return Ok(());
            };
            let place = self.warehouse(&r.text("GESTIUNE"), "")?;
            let Some(place) = place.filter(|_| quantity > 0) else {
                unexplained += 1;
                return Ok(());
            };
            let price = r.scaled("PRET", 4)?.max(0);
            let own = r.int("ID_U");
            let sale = sale_prices.get(&own).copied().unwrap_or_default().max(0);
            let value = Quantity::from_units(quantity).times(Price::from_units(price))?;
            found.entry((day(r)?, place, old)).or_default().push(Line {
                old: own,
                position: r.int("PK"),
                item,
                quantity,
                price,
                value,
                sale_price: sale,
                lot: r.text("LOT"),
                ..Line::default()
            });
            Ok(())
        })?;
        let mut free = -1;
        for ((date, place, _), own) in found {
            heads.push(Head {
                old: free,
                kind: "opening",
                number: (-free).to_string(),
                date,
                warehouse: Some(place),
                validated: true,
                ..Head::default()
            });
            lines.insert(free, own);
            free -= 1;
        }
        if unexplained > 0 {
            self.note(format!(
                "{unexplained} ieșiri din stoc nu au document în baza veche și nu au fost preluate"
            ));
        }
        Ok(())
    }

    fn stock_document(&mut self, head: &Head, mut lines: Vec<Line>) -> Result<()> {
        let shop = match head.warehouse {
            Some(place) => self.at_sale_price(place)?,
            None => false,
        };
        let terms = match head.item.filter(|_| shop && head.kind == "production") {
            Some(item) => {
                let rate = self.shop_rate(head.warehouse, Some(item), 0)?;
                Some((self.price_on(item, head.date)?, rate.units()))
            }
            None => None,
        };
        let terms = terms.filter(|_| head.validated);
        self.tx
            .prepare_cached(
                "INSERT INTO stock_doc (kind, number, date, warehouse, target, item, quantity,
                     price, notes, sale_price, sale_rate, validated)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            )?
            .execute(params![
                head.kind,
                head.number,
                head.date,
                head.warehouse,
                head.target,
                head.item,
                head.quantity,
                head.price,
                head.notes,
                terms.map(|t| t.0),
                terms.map(|t| t.1),
                head.validated,
            ])?;
        let id = self.tx.last_insert_rowid();
        self.stock_documents.insert(head.old, id);
        if !head.employee.is_empty() {
            self.holders.push((id, head.employee.clone()));
        }
        if let Some(kind) = self.count_kinds.get(&head.old) {
            self.tx
                .execute("INSERT INTO count_type VALUES (?1, ?2)", params![id, kind])?;
        }
        if let Some(item) = head.item
            && let Some(lot) = self.lot(item, &head.lot)?
        {
            self.tx
                .execute("INSERT INTO stock_doc_lot VALUES (?1, ?2)", [id, lot])?;
        }
        lines.sort_by_key(|l| (l.position, l.old));
        // The consumption has days or a validation of its own.
        let apart = |l: &Line| {
            l.date.is_some_and(|date| date != head.date) || l.validated != head.validated
        };
        let long = head.kind == "production" && (head.ordered || lines.iter().any(apart));
        if long {
            self.tx
                .execute("INSERT INTO production_long VALUES (?1)", [id])?;
        }
        for line in &lines {
            let written = self.write_line(id, head, line, long)?;
            if line.old != 0 {
                self.stock_lines.insert(line.old, written);
            }
        }
        Ok(())
    }

    fn write_line(&mut self, doc: i64, head: &Head, line: &Line, long: bool) -> Result<i64> {
        let account: Option<Symbol> = self.account_of(&line.account)?;
        let own_place = line
            .warehouse
            .filter(|w| Some(*w) != head.warehouse || long);
        // The sale value that a validated document put on the goods.
        let mut retail = None;
        let mut terms = None;
        if head.validated {
            match head.kind {
                "opening" | "transfer" => {
                    let (place, item) = match head.kind {
                        "transfer" => (head.target, line.target.unwrap_or(line.item)),
                        _ => (own_place.or(head.warehouse), line.item),
                    };
                    let typed = if head.kind == "transfer" {
                        line.price
                    } else {
                        line.sale_price
                    };
                    if let Some(place) = place
                        && self.at_sale_price(place)?
                    {
                        let price = if typed > 0 {
                            typed
                        } else {
                            self.price_on(item, head.date)?
                        };
                        let rate = self.shop_rate(Some(place), Some(item), 0)?.units();
                        let value =
                            Quantity::from_units(line.quantity).times(Price::from_units(price))?;
                        retail = Some((value, value.scaled(rate, 10_000 + rate)?));
                    }
                }
                "special" | "disassembly" | "count" => {
                    if let Some(place) = own_place.or(head.warehouse)
                        && self.at_sale_price(place)?
                    {
                        let rate = self.shop_rate(Some(place), Some(line.item), 0)?;
                        terms = Some((self.price_on(line.item, head.date)?, rate.units()));
                    }
                }
                "price" => {
                    let rate = self.shop_rate(head.warehouse, Some(line.item), 0)?;
                    terms = Some((0, rate.units()));
                }
                _ => {}
            }
        }
        let priced = head.kind == "price";
        self.tx
            .prepare_cached(
                "INSERT INTO stock_line (doc, warehouse, item, target, quantity, price, value,
                     account, notes, retail, retail_vat, sale_price, sale_rate, previous_price)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            )?
            .execute(params![
                doc,
                own_place,
                line.item,
                line.target,
                line.quantity,
                line.price,
                line.value,
                account,
                line.notes,
                retail.map(|r| r.0),
                retail.map(|r| r.1),
                terms.map(|t| t.0).filter(|_| !priced),
                terms.map(|t| t.1),
                (priced && head.validated).then_some(line.previous),
            ])?;
        let id = self.tx.last_insert_rowid();
        if long {
            self.tx.execute(
                "INSERT INTO production_line VALUES (?1, ?2, ?3)",
                params![id, line.date.unwrap_or(head.date), line.validated],
            )?;
        }
        if let Some((price, value)) = line.revalued {
            self.tx.execute(
                "INSERT INTO transfer_price VALUES (?1, ?2, ?3)",
                params![id, price, value],
            )?;
        }
        if let Some(activity) = self.group("activities", &line.activity)? {
            self.tx.execute(
                "INSERT INTO stock_line_activity VALUES (?1, ?2)",
                [id, activity],
            )?;
        }
        if let Some(project) = self.projects.get(&line.project) {
            self.tx.execute(
                "INSERT INTO stock_line_project VALUES (?1, ?2)",
                [id, *project],
            )?;
        }
        if let Some(lot) = self.lot(line.item, &line.lot)? {
            self.tx
                .execute("INSERT INTO stock_line_lot VALUES (?1, ?2)", [id, lot])?;
        }
        Ok(id)
    }

    /// The old program keeps the receipts of every issue in pairs. They say what the user
    /// picked with manual discharge, and the lots of an article followed by lot.
    fn picks(&mut self) -> Result<()> {
        let source = self.source;
        for (own, sale) in std::mem::take(&mut self.sale_productions) {
            let pair = (self.stock_documents.get(&own), self.documents.get(&sale));
            if let (Some(own), Some(sale)) = pair {
                self.tx.execute(
                    "INSERT OR IGNORE INTO sale_production VALUES (?1, ?2)",
                    [own, sale],
                )?;
            }
        }
        let manual = self.method == "manual";
        let mut statement = self.tx.prepare("SELECT item FROM item_flag WHERE lots")?;
        let followed: HashSet<i64> = statement
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut pairs: BTreeMap<i64, Vec<(Origin, i64)>> = BTreeMap::new();
        for table in ["HISTDOWN", "HD_T"] {
            source.read(table, |r| {
                let receipt = r.int("ID_U_DESC");
                let from = if let Some(line) = self.lines.get(&receipt) {
                    Origin::Trade(*line)
                } else if let Some(line) = self.stock_lines.get(&receipt) {
                    Origin::Stock(*line)
                } else if let Some(doc) = self.stock_documents.get(&r.int("ID_DESC")) {
                    Origin::Product(*doc)
                } else {
                    return Ok(());
                };
                // Nothing when the table has no such column.
                let quantity = r.scaled("CANTITATE", 3)?.abs();
                let issue = pairs.entry(r.int("ID_U_NEW")).or_default();
                issue.push((from, quantity));
                Ok(())
            })?;
        }
        if !manual && followed.is_empty() {
            return Ok(());
        }
        let mut unshared = 0;
        for (issue, taken) in &pairs {
            let (table, line) = match (self.lines.get(issue), self.stock_lines.get(issue)) {
                (Some(line), _) => ("document_line", *line),
                (None, Some(line)) => ("stock_line", *line),
                (None, None) => continue,
            };
            let (item, quantity): (Option<i64>, i64) = self.tx.query_row(
                &format!("SELECT item, quantity FROM {table} WHERE id = ?1"),
                [line],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let lots = item.is_some_and(|item| followed.contains(&item));
            if !manual && !lots {
                continue;
            }
            let mut shares: Vec<(Option<i64>, String, i64)> = Vec::new();
            for (origin, quantity) in taken {
                let origin = self.first_receipt(*origin, &pairs)?;
                let lot = if lots {
                    self.lot_of_receipt(origin)?
                } else {
                    None
                };
                let receipt = match (manual, lot) {
                    (true, _) => origin.key(),
                    (false, Some(_)) => String::new(),
                    (false, None) => Origin::Loose.key(),
                };
                match shares.iter_mut().find(|s| s.0 == lot && s.1 == receipt) {
                    Some(same) => same.2 += quantity,
                    None => shares.push((lot, receipt, *quantity)),
                }
            }
            let known = shares.iter().all(|s| s.2 > 0)
                && shares.iter().map(|s| s.2).sum::<i64>() == quantity.abs();
            if shares.len() > 1 && !known {
                unshared += 1;
            }
            self.write_shares(table == "stock_line", line, &shares, known)?;
        }
        if unshared > 0 {
            self.note(format!(
                "Linii descărcate din mai multe loturi sau intrări, la care nu se știe cât s-a \
                 luat din fiecare: {unshared}. Costul lor de aici poate fi altul; verificați-le în \
                 Fișe articole, cu „Descărcări”"
            ));
        }
        Ok(())
    }

    /// Writes from where an issue took its pieces. Without the quantities, only what is
    /// certain, or as before the first receipt of a manual discharge.
    fn write_shares(
        &self,
        stock: bool,
        line: i64,
        shares: &[(Option<i64>, String, i64)],
        known: bool,
    ) -> Result<()> {
        let prefix = if stock { "stock_" } else { "" };
        if shares.len() > 1 && known {
            self.tx.execute(
                &format!("DELETE FROM {prefix}line_lot WHERE line = ?1"),
                [line],
            )?;
            for (place, (lot, receipt, quantity)) in (1_i64..).zip(shares) {
                self.tx.execute(
                    &format!("INSERT INTO {prefix}line_part VALUES (?1, ?2, ?3, ?4, ?5)"),
                    params![line, place, lot, receipt, quantity],
                )?;
            }
            return Ok(());
        }
        let Some((lot, receipt, _)) = shares.first() else {
            return Ok(());
        };
        if let Some(lot) = lot.filter(|_| shares.len() == 1) {
            self.tx.execute(
                &format!("INSERT OR IGNORE INTO {prefix}line_lot VALUES (?1, ?2)"),
                [line, lot],
            )?;
        }
        if !receipt.is_empty() {
            self.tx.execute(
                &format!("INSERT OR IGNORE INTO {prefix}line_pick VALUES (?1, ?2)"),
                params![line, receipt],
            )?;
        }
        Ok(())
    }

    /// The document that brought the pieces into the company, when a transfer moved them
    /// from one receipt: that is what they are known by here.
    fn first_receipt(
        &self,
        mut origin: Origin,
        pairs: &BTreeMap<i64, Vec<(Origin, i64)>>,
    ) -> Result<Origin> {
        let moved = "SELECT 1 FROM stock_line l JOIN stock_doc d ON d.id = l.doc
                     WHERE l.id = ?1 AND d.kind = 'transfer'";
        // No chain of transfers is longer than their number.
        for _ in 0..pairs.len() {
            let Origin::Stock(line) = origin else { break };
            if !self.tx.prepare_cached(moved)?.exists([line])? {
                break;
            }
            let old = self.stock_lines.iter().find(|(_, new)| **new == line);
            match old.and_then(|(old, _)| pairs.get(old)).map(Vec::as_slice) {
                Some([(first, _)]) => origin = *first,
                _ => break,
            }
        }
        Ok(origin)
    }

    fn lot_of_receipt(&self, origin: Origin) -> Result<Option<i64>> {
        let (sql, id) = match origin {
            Origin::Trade(id) => ("SELECT lot FROM line_lot WHERE line = ?1", id),
            Origin::Stock(id) => ("SELECT lot FROM stock_line_lot WHERE line = ?1", id),
            Origin::Product(id) => ("SELECT lot FROM stock_doc_lot WHERE doc = ?1", id),
            Origin::Mixed | Origin::Loose => return Ok(None),
        };
        Ok(self
            .tx
            .prepare_cached(sql)?
            .query_row([id], |r| r.get(0))
            .optional()?)
    }

    /// What left the stock in the old program, by document, article and place.
    fn old_costs(&self) -> Result<Costs> {
        let mut costs = Costs::new();
        self.source.read("MISCARI", |r| {
            if r.scaled("CANTITATE", 3)? >= 0 {
                return Ok(());
            }
            let place = self.warehouse(&r.text("GESTIUNE"), "")?;
            if let (Some(item), Some(place)) = (self.item(&r.text("COD_ART")), place) {
                let cost = Money::from_bani(r.scaled("SUMA_DESC", 2)?);
                let key = (r.int("ID"), item, place);
                costs.entry(key).or_insert((day(r)?, Money::ZERO)).1 += cost;
            }
            Ok(())
        })?;
        Ok(costs)
    }

    /// The costs that differ from those of the old program, by month.
    fn differing(&self, book: &Book, old: &Costs) -> BTreeMap<Month, usize> {
        let mut new: HashMap<(bool, i64, i64, i64), Money> = HashMap::new();
        for movement in &book.movements {
            if movement.quantity.units() < 0 {
                let stock = matches!(movement.source, Source::Stock(_));
                let key = (stock, movement.document, movement.item, movement.warehouse);
                *new.entry(key).or_default() -= movement.value.cost;
            }
        }
        let mut differing = BTreeMap::new();
        for ((id, item, place), (date, cost)) in old {
            let key = match (self.documents.get(id), self.stock_documents.get(id)) {
                (Some(own), _) => (false, *own, *item, *place),
                (_, Some(own)) => (true, *own, *item, *place),
                _ => continue,
            };
            let own = new.get(&key).copied().unwrap_or_default();
            if own != *cost {
                *differing.entry(Month::of(*date)).or_default() += 1;
            }
        }
        differing
    }

    /// The old program keeps only the method of today. The one of each month shows in the
    /// costs that it booked.
    fn methods(&mut self) -> Result<()> {
        let mut closed: Vec<Month> = Vec::new();
        self.source.read("INCHIDERI", |r| {
            if r.flag("INCH_GEST")
                && let Some(month) = super::books::month_of(r, "LUNA_I", "AN_I")
            {
                closed.push(month);
            }
            Ok(())
        })?;
        closed.sort_unstable();
        let (Some(&first), Some(&last)) = (closed.first(), closed.last()) else {
            return Ok(());
        };
        let old = self.old_costs()?;
        // The closed months whose costs differ, as the methods stand now.
        let wrong = |taking: &Self| -> Result<BTreeMap<Month, usize>> {
            let book = taking
                .ledger
                .stock_book_until(None, Some(last.last_day()))?;
            let mut wrong = taking.differing(&book, &old);
            wrong.retain(|month, _| *month <= last);
            Ok(wrong)
        };
        let set = "INSERT INTO stock_method VALUES (?1, ?2)
                   ON CONFLICT (since) DO UPDATE SET method = ?2";
        let mut left = wrong(self)?;
        let mut start = first;
        let mut current = self.method;
        // Months where no method gives the costs of the old program.
        let mut hopeless = 0;
        while left.range(start..).next().is_some() && hopeless < 2 {
            let since = if start == first {
                EVER.to_owned()
            } else {
                start.first_day().to_string()
            };
            // The method that fits the longest, then the one that fits the next month better.
            let mut best: Option<(&'static str, BTreeMap<Month, usize>)> = None;
            let others = ["fifo", "average", "lifo"]
                .into_iter()
                .filter(|m| *m != current);
            for method in std::iter::once(current).chain(others) {
                self.tx.execute(set, [since.as_str(), method])?;
                let now = wrong(self)?;
                let next = |map: &BTreeMap<Month, usize>| {
                    map.range(start..)
                        .next()
                        .map(|(month, count)| (*month, *count))
                };
                let better = match (&best, next(&now)) {
                    (None, _) | (_, None) => true,
                    (Some((_, kept)), Some((month, count))) => {
                        next(kept).is_some_and(|(m, c)| month > m || month == m && count < c)
                    }
                };
                let fits = next(&now).is_none();
                if better {
                    best = Some((method, now));
                }
                if fits {
                    break;
                }
            }
            let Some((method, now)) = best else { break };
            self.tx.execute(set, [since.as_str(), method])?;
            current = method;
            let Some(month) = now.range(start..).next().map(|(month, _)| *month) else {
                left = now;
                break;
            };
            left = now;
            start = if month == start {
                hopeless += 1;
                month.next()
            } else {
                month
            };
        }
        // The open months go on with the method of today.
        if current != self.method {
            let open = last.next().first_day().to_string();
            self.tx.execute(set, [open.as_str(), self.method])?;
        }
        // Months that keep the method of the one before need no row.
        self.tx.execute(
            "DELETE FROM stock_method WHERE method = (SELECT p.method FROM stock_method p
                 WHERE p.since < stock_method.since ORDER BY p.since DESC LIMIT 1)",
            [],
        )?;
        let differing: usize = left.values().sum();
        if differing > 0 {
            self.note(format!(
                "Costul a {differing} ieșiri din stoc din lunile închise diferă de cel din SAGA C. \
                 Articolele contabile au rămas cele din SAGA C; nu redeschideți acele luni"
            ));
        }
        Ok(())
    }
}
