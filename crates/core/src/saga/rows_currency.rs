//! Purchases and sales in currency with their lines and payments, and the transport invoices
//! typed inside a purchase, as SAGA C keeps them.

use std::collections::{HashMap, HashSet};

use super::rows::{Cell, Maker, Own, Row, rounded};
use crate::Result;
use crate::account::Symbol;
use crate::document::{Direction, Document, Line};
use crate::fx::{DocumentFx, LineFx};
use crate::money::Money;

/// What stands in tables of their own there.
#[derive(Default)]
pub(super) struct Apart {
    /// In currency, with a place there.
    pub foreign: HashSet<i64>,
    /// Transport invoices by the purchase that they stand in.
    pub typed: HashMap<i64, Vec<i64>>,
    /// Only their notes go over: no row of SAGA shows how the rest would stand.
    pub foreign_notes: HashSet<i64>,
    pub typed_notes: HashSet<i64>,
}

impl Apart {
    /// The document has its head in another table, or none at all.
    pub fn inside(&self, id: i64) -> bool {
        self.typed.values().any(|all| all.contains(&id))
    }
}

/// A rate there has four decimals.
fn rate(units: i64) -> Cell {
    Cell::number((units + 50) / 100, 4)
}

impl Maker<'_> {
    pub(super) fn apart(&self) -> Result<Apart> {
        let conn = &self.ledger.conn;
        let list = |sql: &str| -> Result<HashSet<i64>> {
            let mut read = conn.prepare(sql)?;
            let rows = read.query_map([], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        let all = list("SELECT document FROM document_fx")?;
        let unseen = list(
            "SELECT document FROM associated_document
             UNION SELECT goods FROM associated_document
             UNION SELECT id FROM document WHERE cash_vat = 1
             UNION SELECT l.document FROM line_fx f JOIN document_line l ON l.id = f.line
                 WHERE f.tariff IS NOT NULL OR f.transport <> 0
             UNION SELECT document FROM tariff_position",
        )?;
        let mut apart = Apart {
            foreign: all.difference(&unseen).copied().collect(),
            foreign_notes: all.intersection(&unseen).copied().collect(),
            ..Apart::default()
        };
        let mut read = conn
            .prepare("SELECT document, goods FROM associated_document ORDER BY goods, document")?;
        for row in read.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (id, goods): (i64, i64) = row?;
            if all.contains(&id) || all.contains(&goods) {
                apart.foreign_notes.remove(&id);
                apart.typed_notes.insert(id);
            } else {
                apart.typed.entry(goods).or_default().push(id);
            }
        }
        Ok(apart)
    }

    /// The head and the lines of a document in currency.
    pub(super) fn foreign(&self, document: &Document, fx: &DocumentFx) -> Result<Vec<Row>> {
        let lines: Vec<(Line, LineFx)> = self
            .ledger
            .lines(document.id)?
            .into_iter()
            .map(|line| {
                let own = self.ledger.line_fx(line.id)?.unwrap_or_default();
                Ok((line, own))
            })
            .collect::<Result<_>>()?;
        let mut rows = vec![self.foreign_head(document, fx, &lines)?];
        let mut beside = self.beside(false, document.id)?;
        for (line, own) in &lines {
            let mut row = self.foreign_line(document, fx, line, own)?;
            row.cells
                .extend(beside.remove(&line.id).unwrap_or_default());
            rows.push(row);
        }
        Ok(rows)
    }

    fn foreign_head(
        &self,
        document: &Document,
        fx: &DocumentFx,
        lines: &[(Line, LineFx)],
    ) -> Result<Row> {
        let purchase = document.header.direction == Direction::In;
        let sum = |of: &dyn Fn(&LineFx) -> Money| -> Money { lines.iter().map(|l| of(&l.1)).sum() };
        // The part that it shares with a document in lei.
        let mut head = self.head(document)?;
        // Nobody corrects a sum in currency by hand, and this one is in lei.
        head.cells.retain(|cell| cell.0 != "DATORAT");
        let own = [
            "BAZA_TVA",
            "TVA",
            "TOTAL",
            "NEACHITAT",
            "NR_BONURI",
            "CURS_REF",
        ];
        head.cells.retain(|(name, _)| !own.contains(name));
        let unpaid = if document.validated {
            Cell::money(self.ledger.unpaid_fx(document.id)?)
        } else {
            Cell::Null
        };
        head.cells.extend([
            ("COD_VALUTA", Cell::text(fx.currency.clone())),
            ("VAL_VAL", Cell::money(sum(&|l| l.value))),
            ("TVA", Cell::money(document.vat)),
        ]);
        if !purchase {
            head.table = "EXPORT";
            head.cells.extend([
                ("CURS", rate(fx.rate.units())),
                ("BAZA_TVA", Cell::money(document.value)),
                ("TVA_VAL", Cell::money(sum(&|l| l.vat))),
                ("NEACHITAT", unpaid),
            ]);
            return Ok(head);
        }
        let symbol = |a: &Option<Symbol>| Cell::text(a.as_ref().map_or("", Symbol::as_str));
        let charges = sum(&|l| l.duty + l.commission + l.excise);
        head.table = "INTRD";
        head.cells.extend([
            // The rate at which it is booked: a revaluation puts its own here.
            ("CURS", rate(self.ledger.booked_rate(document.id)?.units())),
            ("CURS_TVA", rate(fx.rate.units())),
            ("VAL_LEI", Cell::money(document.value)),
            ("BAZA_TVA", Cell::money(sum(&|l| l.vat_base))),
            ("TOTAL", Cell::money(document.total + charges)),
            ("TAXA", Cell::money(sum(&|l| l.duty))),
            ("COMISION", Cell::money(sum(&|l| l.commission))),
            ("ACCIZE", Cell::money(sum(&|l| l.excise))),
            ("C_TAXA", symbol(&fx.duty_account)),
            ("C_COMISION", symbol(&fx.commission_account)),
            ("C_ACCIZE", symbol(&fx.excise_account)),
            ("C_TVA", symbol(&fx.vat_account)),
            ("NEACHITAT_VAL", unpaid),
        ]);
        Ok(head)
    }

    fn foreign_line(
        &self,
        document: &Document,
        fx: &DocumentFx,
        line: &Line,
        own: &LineFx,
    ) -> Result<Row> {
        let purchase = document.header.direction == Direction::In;
        let charges = own.duty + own.commission + own.excise;
        let mut row = self.line_row(document, line, charges)?;
        let shared = [
            "PRET_UNITAR",
            "VALOARE",
            "TVA_DED",
            "TOTAL",
            "TVA_ART",
            "PU_TVA",
        ];
        row.cells.retain(|(name, _)| !shared.contains(name));
        let percent = Cell::number(line.rate.units() / 100, 0);
        row.cells.extend([
            ("PU_VAL", Cell::number(own.price.units(), 4)),
            ("VAL_VAL", Cell::money(own.value)),
        ]);
        if purchase {
            row.table = "INTRD_DET";
            // Ten-thousandths by millionths, to the six decimals that it has there.
            let lei = i128::from(own.price.units()) * i128::from(fx.reception_rate.units());
            row.cells.extend([
                ("PU_LEI", Cell::number(rounded(lei, 10_000), 6)),
                ("VAL_LEI", Cell::money(line.value)),
                ("TAXA", Cell::money(own.duty)),
                ("COMISION", Cell::money(own.commission)),
                ("ACCIZE", Cell::money(own.excise)),
                ("BAZA_TVA", Cell::money(own.vat_base)),
                ("TVA", Cell::money(line.vat)),
                ("TOTAL", Cell::money(line.total + charges)),
                ("TVA_P", percent),
            ]);
        } else {
            row.table = "EXPORT_DET";
            row.cells.extend([
                ("PRET_UNITAR", Cell::number(line.price.units(), 4)),
                ("VALOARE", Cell::money(line.value)),
                ("TVA_DED", Cell::money(line.vat)),
                ("TVA_VAL", Cell::money(own.vat)),
                ("TVA_ART", percent),
            ]);
        }
        Ok(row)
    }

    /// A transport invoice typed inside a purchase.
    pub(super) fn typed_invoice(&self, goods: i64, id: i64) -> Result<Row> {
        let document = self.ledger.document(id)?;
        let mut head = self.head(&document)?;
        let own = [
            "BAZA_TVA",
            "NEACHITAT",
            "SCADENT",
            "NR_NIR",
            "INF_SUPLM",
            "ID_SOLICIT",
        ];
        let unpaid = head.cell("NEACHITAT").clone();
        head.cells.retain(|(name, _)| !own.contains(name));
        let one = Cell::Number(10_000, 4);
        head.cells.extend([
            ("ID_FACT", Cell::Of(Own::of("document", goods))),
            ("VAL_VAL", Cell::money(document.value)),
            ("VAL_LEI", Cell::money(document.value)),
            ("CURS", one.clone()),
            ("CURS_TVA", one),
            ("COD_VALUTA", Cell::text("RON")),
            ("NEACHITAT_VAL", unpaid),
        ]);
        // Left empty there when it is the day of the invoice.
        let due = document
            .header
            .due
            .filter(|due| *due != document.header.date);
        head.cells
            .push(("SCADENT", due.map_or(Cell::Null, Cell::Day)));
        head.table = "INTRARI_ASOC";
        head.first.clear();
        Ok(head)
    }

    /// What the typed invoices put on the lines and on the head of the goods.
    pub(super) fn carry(&self, document: &Document, rows: &mut [Row]) -> Result<()> {
        let lines = self.ledger.lines(document.id)?;
        let shares = self.ledger.typed_allocations(document.id, &lines)?;
        for (line, share) in lines.iter().zip(&shares) {
            let own = Cell::Of(Own::of("line", line.id));
            let row = rows
                .iter_mut()
                .find(|r| r.table == "INTR_DET" && *r.cell("ID_U") == own);
            if let Some(row) = row {
                row.cells.push(("TRANSP_LEI", Cell::money(*share)));
                if !row.first.is_empty() {
                    row.first = self.markup(line, *share)?;
                }
            }
        }
        if let Some(head) = rows.iter_mut().find(|r| r.table == "INTRARI") {
            let whole = shares.into_iter().sum();
            head.cells.push(("TRANSP_LEI", Cell::money(whole)));
        }
        Ok(())
    }

    /// What a payment settles of the documents in currency, in the currency of each.
    pub(super) fn settled_in_currency(&self, entry: i64, note: &Own) -> Result<Vec<Row>> {
        let mut read = self.ledger.conn.prepare_cached(
            "SELECT y.document, f.amount, y.date FROM payment y
             JOIN payment_fx f ON f.payment = y.id JOIN document_fx x ON x.document = y.document
             WHERE y.entry = ?1 ORDER BY y.id",
        )?;
        let rows = read.query_map([entry], |r| Ok((r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?)))?;
        let mut made = Vec::new();
        for row in rows {
            let (document, amount, date) = row?;
            if self.apart.foreign.contains(&document) {
                made.push(Row::new(
                    "NOTE_FACTURI_VAL",
                    vec![
                        ("ID_NOTA", Cell::Of(note.clone())),
                        ("ID_FACTURA", Cell::Of(Own::of("document", document))),
                        ("SUMA", Cell::money(amount)),
                        ("DATA", Cell::Day(date)),
                    ],
                ));
            }
        }
        Ok(made)
    }
}

/// The entries of a sale in currency are marked there with the name of its own screen.
pub(super) fn name_the_screen(rows: &mut [Row]) {
    for row in rows.iter_mut().filter(|r| r.table == "REGISTRU") {
        for (name, cell) in &mut row.cells {
            if *name == "FEL_D" && *cell == Cell::text("Iesiri") {
                *cell = Cell::text("Export");
            }
        }
    }
}
