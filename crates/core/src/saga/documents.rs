//! Purchases and sales in lei and in currency with their lines and entries, the payments
//! that settle them, the invoices made from delivery notes and the month-end revaluations.

use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use rusqlite::params;

use super::Taking;
use super::read::{RATE_PLACES, Record};
use crate::account::Symbol;
use crate::currency::{Rate, in_currency, in_lei};
use crate::decimal::{Percent, Price, Quantity};
use crate::landed::spread;
use crate::money::Money;
use crate::period::Month;
use crate::{Error, Result};

/// The tables of one screen of documents.
struct Screen {
    heads: &'static str,
    lines: &'static str,
    /// The number that ties a line to its head.
    key: &'static str,
    kind: &'static str,
    purchase: bool,
    currency: bool,
}

const SCREENS: [Screen; 4] = [
    Screen {
        heads: "INTRARI",
        lines: "INTR_DET",
        key: "ID_INTRARE",
        kind: "S",
        purchase: true,
        currency: false,
    },
    Screen {
        heads: "INTRD",
        lines: "INTRD_DET",
        key: "ID_INTRARE",
        kind: "S",
        purchase: true,
        currency: true,
    },
    Screen {
        heads: "IESIRI",
        lines: "IES_DET",
        key: "ID_IESIRE",
        kind: "C",
        purchase: false,
        currency: false,
    },
    Screen {
        heads: "EXPORT",
        lines: "EXPORT_DET",
        key: "ID_IESIRE",
        kind: "C",
        purchase: false,
        currency: true,
    },
];

#[derive(Default)]
struct Head {
    old: i64,
    /// The purchase that a transport invoice was typed in.
    goods: Option<i64>,
    screen: usize,
    kind: String,
    internal: Option<i64>,
    number: String,
    partner: String,
    partner_name: String,
    account: String,
    cash_vat: bool,
    date: NaiveDate,
    due: Option<NaiveDate>,
    document_date: Option<NaiveDate>,
    spv: String,
    notes: String,
    agent: String,
    agent_name: String,
    validated: bool,
    /// What nobody paid yet: in lei, or in the currency.
    unpaid: Money,
    total: Money,
    currency: Option<Currency>,
    receipts: i64,
    reference_rate: i64,
    excise: Option<(String, String, Money)>,
}

struct Currency {
    code: String,
    rate: i64,
    reception: i64,
    /// Customs duty, commission, excise and the VAT of an import.
    accounts: [String; 4],
}

#[derive(Default)]
struct Line {
    old: i64,
    position: i64,
    item: String,
    name: String,
    kind: String,
    warehouse: String,
    warehouse_name: String,
    unit: String,
    rate: i64,
    quantity: i64,
    price: i64,
    value: Money,
    vat: Money,
    deductibility: &'static str,
    account: String,
    notes: String,
    sale_price: i64,
    activity: String,
    project: i64,
    lot: String,
    /// The line whose packaging this one charges.
    packaging: i64,
    foreign: Option<Foreign>,
}

struct Foreign {
    price: i64,
    value: Money,
    vat: Money,
    transport: Money,
    duty: Money,
    commission: Money,
    excise: Money,
    base: Money,
    tariff: i64,
}

/// A row that ties a payment or a storno to an invoice.
struct Settled {
    note: i64,
    invoice: i64,
    amount: Money,
    date: NaiveDate,
    position: i64,
}

/// What happened to the documents in currency, in the order of the days.
enum Event {
    Payment(Settled),
    Revaluation(Month, i64, BTreeMap<i64, i64>),
}

fn head(record: &Record, at: usize, screen: &Screen) -> Result<Head> {
    let purchase = screen.purchase;
    let account = if purchase { "CONT_FUR" } else { "CONT_CLI" };
    let number = if purchase { "NR_INTRARE" } else { "NR_IESIRE" };
    let unpaid = match (screen.currency, purchase) {
        (true, true) => "NEACHITAT_VAL",
        _ => "NEACHITAT",
    };
    let excise = record.money("ACCIZE")?;
    Ok(Head {
        old: record.int(screen.key),
        goods: None,
        screen: at,
        kind: record.text("TIP"),
        internal: record.text("NR_NIR").parse().ok(),
        number: record.text(number),
        partner: record.text("COD"),
        partner_name: record.text("DENUMIRE"),
        account: record.text(account),
        cash_vat: record.flag("TVAI"),
        date: record.date("DATA").ok_or(Error::MissingField("DATA"))?,
        due: record.date("SCADENT"),
        document_date: record.date("DATA_DOC"),
        spv: match record.int("ID_SOLICIT") {
            0 => String::new(),
            id => id.to_string(),
        },
        notes: record.text("INF_SUPLM"),
        agent: record.text("AGENT"),
        agent_name: record.text("DEN_AGENT"),
        validated: !record.text("VALIDAT").is_empty(),
        unpaid: record.money(unpaid)?,
        total: record.money("TOTAL")?,
        currency: screen
            .currency
            .then(|| currency(record, purchase))
            .transpose()?,
        receipts: record.int("NR_BONURI"),
        reference_rate: record.scaled("CURS_REF", RATE_PLACES)?,
        excise: (!purchase && !excise.is_zero()).then(|| {
            let accounts = (record.text("CONT_D_A"), record.text("CONT_C_A"));
            (accounts.0, accounts.1, excise)
        }),
    })
}

fn currency(record: &Record, purchase: bool) -> Result<Currency> {
    let reception = record.scaled("CURS", RATE_PLACES)?;
    let rate = record.scaled(if purchase { "CURS_TVA" } else { "CURS" }, RATE_PLACES)?;
    let usual = |own: i64, other: i64| if own > 0 { own } else { other.max(1) };
    // A revaluation writes its rate over that of the document, whose lei stay as booked.
    let (foreign, lei) = (record.money("VAL_VAL")?, record.money("VAL_LEI")?);
    let off = |rate: i64| {
        (rate > 0)
            .then(|| in_lei(foreign, Rate::from_units(rate)).ok())
            .flatten()
            .map(|booked| (booked - lei).abs().bani())
    };
    let reception = if purchase && !foreign.is_zero() && !lei.is_zero() {
        let known = [reception, record.scaled("CURS_VECHI", RATE_PLACES)?, rate];
        let within = |bani: i64| {
            known
                .into_iter()
                .find(|rate| off(*rate).is_some_and(|off| off <= bani))
        };
        // Each line is rounded by itself, so the whole can be a few bani off.
        match within(0).or_else(|| within(5)) {
            Some(known) => known,
            None => lei.scaled(1_000_000, foreign.bani())?.bani(),
        }
    } else {
        reception
    };
    // XXX says in the standard of the currencies that there is none.
    let code = record.text("COD_VALUTA").to_uppercase();
    let known = code.len() == 3 && code.bytes().all(|b| b.is_ascii_alphabetic());
    Ok(Currency {
        code: if known { code } else { "XXX".to_owned() },
        rate: usual(rate, reception),
        reception: usual(reception, rate),
        accounts: ["C_TAXA", "C_COMISION", "C_ACCIZE", "C_TVA"].map(|c| record.text(c)),
    })
}

fn line(record: &Record, screen: &Screen) -> Result<Line> {
    let names = match (screen.currency, screen.purchase) {
        (false, _) => ["PRET_UNITAR", "VALOARE", "TVA_DED", "TVA_ART"],
        (true, true) => ["PU_LEI", "VAL_LEI", "TVA", "TVA_P"],
        (true, false) => ["PRET_UNITAR", "VALOARE", "TVA_DED", "TVA_ART"],
    };
    let foreign = if screen.currency {
        Some(Foreign {
            price: record.scaled("PU_VAL", 4)?,
            value: record.money("VAL_VAL")?,
            vat: record.money("TVA_VAL")?,
            transport: record.money("TRANSP_LEI")?,
            duty: record.money("TAXA")?,
            commission: record.money("COMISION")?,
            excise: record.money("ACCIZE")?,
            base: match record.money("BAZA_TVA")? {
                base if base.is_zero() => record.money(names[1])?,
                base => base,
            },
            tariff: record.int("ID_PT"),
        })
    } else {
        None
    };
    Ok(Line {
        old: record.int("ID_U"),
        position: record.int("PK"),
        item: record.text("COD"),
        name: record.text("DENUMIRE"),
        kind: record.text("DEN_TIP"),
        warehouse: record.text("GESTIUNE"),
        warehouse_name: record.text("DEN_GEST"),
        unit: record.text("UM"),
        rate: record.scaled(names[3], 2)?.clamp(0, 10_000),
        quantity: record.scaled("CANTITATE", 3)?,
        price: record.scaled(names[0], 4)?,
        value: record.money(names[1])?,
        vat: record.money(names[2])?,
        deductibility: match record.text("TIP_DED").as_str() {
            "I" => "I",
            half if half.starts_with('N') => "N50",
            _ => "",
        },
        account: record.text("CONT"),
        notes: record.text("TEXT_SUPL"),
        sale_price: if screen.purchase {
            record.scaled("PRET_VANZ", 4)?
        } else {
            0
        },
        activity: record.text("CATEGORIE"),
        project: record.int("plan"),
        lot: record.text("LOT"),
        packaging: record.int("ID_SGR"),
        foreign,
    })
}

impl Taking<'_> {
    pub(super) fn trade(&mut self) -> Result<()> {
        let source = self.source;
        let mut heads: Vec<Head> = Vec::new();
        let mut lines: HashMap<(usize, i64), Vec<Line>> = HashMap::new();
        for (at, screen) in SCREENS.iter().enumerate() {
            source.read(screen.heads, |r| {
                heads.push(head(r, at, screen)?);
                Ok(())
            })?;
            source.read(screen.lines, |r| {
                let key = (at, r.int(screen.key));
                lines.entry(key).or_default().push(line(r, screen)?);
                Ok(())
            })?;
        }
        let whole = heads.len();
        self.associated(&mut heads, &mut lines)?;
        self.count("facturi asociate", heads.len() - whole);
        let links = self.settled("NOTE_FACTURI")?;
        let foreign = self.settled("NOTE_FACTURI_VAL")?;
        let mut paid: HashMap<i64, Money> = HashMap::new();
        for link in links.iter().chain(&foreign) {
            *paid.entry(link.invoice).or_default() += link.amount;
        }
        self.tariffs()?;
        // The numbers of the old program grow with time, so a later document has a larger one.
        heads.sort_by_key(|h| (h.goods.unwrap_or(h.old), h.goods.is_some(), h.old));
        let mut unmatched = Vec::new();
        for head in &heads {
            let own = lines.remove(&(head.screen, head.old)).unwrap_or_default();
            let paid = paid.get(&head.old).copied().unwrap_or_default();
            self.document(head, own, paid)?;
        }
        for ((at, id), left) in lines {
            unmatched.push(format!("{} {id} ({} linii)", SCREENS[at].heads, left.len()));
        }
        if !unmatched.is_empty() {
            unmatched.sort();
            self.note(format!(
                "Linii fără document în baza veche, nepreluate: {}",
                unmatched.join(", ")
            ));
        }
        self.packaging()?;
        self.note_lines()?;
        for link in links {
            self.payment(&link)?;
        }
        self.foreign_events(foreign)?;
        self.count("documente", whole);
        self.count("linii de documente", self.lines.len());
        self.count("plăți legate de documente", self.payments);
        Ok(())
    }

    /// The transport invoices that stand inside a purchase are documents of their own here.
    fn associated(
        &mut self,
        heads: &mut Vec<Head>,
        lines: &mut HashMap<(usize, i64), Vec<Line>>,
    ) -> Result<()> {
        let source = self.source;
        let goods: HashMap<i64, (NaiveDate, bool)> = heads
            .iter()
            .map(|h| (h.old, (h.date, h.validated)))
            .collect();
        source.read("INTRARI_ASOC", |r| {
            let of = r.int("ID_FACT");
            let Some((date, validated)) = goods.get(&of).copied() else {
                return Ok(());
            };
            let code = r.text("COD_VALUTA");
            let foreign = !code.is_empty() && code != "RON" && code != "LEI";
            let screen = usize::from(foreign);
            let old = r.int("ID_INTRARE");
            let mut new = head(r, screen, &SCREENS[screen])?;
            new.date = r.date("DATA").unwrap_or(date);
            new.goods = Some(of);
            new.internal = None;
            new.validated = validated;
            new.unpaid = r.money("NEACHITAT_VAL")?;
            let value = r.money("VAL_LEI")?;
            let vat = r.money("TVA")?;
            let rate = if value.is_zero() {
                0
            } else {
                vat.scaled(100, value.bani())?.bani() * 100
            };
            let shares = self.own_entries(of, old, &new, value)?;
            let vats = spread(vat, &shares.iter().map(|s| s.1).collect::<Vec<_>>())?;
            for ((account, value), vat) in shares.into_iter().zip(vats) {
                let line = Line {
                    old: 0,
                    name: "Cost asociat".to_owned(),
                    unit: "BUC".to_owned(),
                    rate: rate.clamp(0, 10_000),
                    quantity: 1_000,
                    price: value.bani() * 100,
                    value,
                    vat,
                    account,
                    foreign: foreign
                        .then(|| -> Result<Foreign> {
                            Ok(Foreign {
                                price: r.money("VAL_VAL")?.bani() * 100,
                                value: r.money("VAL_VAL")?,
                                vat: Money::ZERO,
                                transport: Money::ZERO,
                                duty: Money::ZERO,
                                commission: Money::ZERO,
                                excise: Money::ZERO,
                                base: value,
                                tariff: 0,
                            })
                        })
                        .transpose()?,
                    ..Line::default()
                };
                lines.entry((screen, old)).or_default().push(line);
            }
            heads.push(new);
            Ok(())
        })?;
        Ok(())
    }

    /// Moves the entries of a transport invoice from the note of the goods to its own, and
    /// gives the accounts and values that they booked.
    fn own_entries(
        &mut self,
        goods: i64,
        own: i64,
        head: &Head,
        value: Money,
    ) -> Result<Vec<(String, Money)>> {
        let vat = format!("TVA {}", head.partner_name);
        let ours = |m: &super::Made| {
            m.document == head.number && (m.text.starts_with("Intrare asoc.") || m.text == vat)
        };
        let Some(made) = self.notes.get_mut(&goods) else {
            return Ok(vec![("371".to_owned(), value)]);
        };
        let (moved, kept): (Vec<_>, Vec<_>) = std::mem::take(made).into_iter().partition(ours);
        *made = kept;
        let mut shares: Vec<(String, Money)> = moved
            .iter()
            .filter(|m| m.text != vat)
            .map(|m| (m.debit.to_string(), m.amount))
            .collect();
        if shares.is_empty() {
            shares.push(("371".to_owned(), value));
        }
        self.notes.entry(own).or_default().extend(moved);
        Ok(shares)
    }

    /// The account on the partner's side of the entries of a document, and what they owe it.
    fn partner_side(&self, head: &Head) -> (Option<Symbol>, Money) {
        let made = self.notes.get(&head.old).into_iter().flatten();
        let made: Vec<_> = made.filter(|m| m.origin != "S").collect();
        let note = if SCREENS[head.screen].purchase {
            "408"
        } else {
            "418"
        };
        let account = if head.kind == "A" {
            made.iter()
                .flat_map(|m| [&m.debit, &m.credit])
                .find(|a| a.as_str().starts_with(note))
                .cloned()
        } else {
            None
        };
        let account = account.or_else(|| head.account.parse().ok());
        let mut owed = Money::ZERO;
        for made in made {
            if account.as_ref() == Some(&made.credit) {
                owed += made.amount;
            }
            if account.as_ref() == Some(&made.debit) {
                owed -= made.amount;
            }
        }
        if !SCREENS[head.screen].purchase {
            owed = -owed;
        }
        (account, owed)
    }

    fn document(&mut self, head: &Head, mut lines: Vec<Line>, paid: Money) -> Result<()> {
        let screen = &SCREENS[head.screen];
        let direction = if screen.purchase { "in" } else { "out" };
        let partner = self.partner(
            screen.kind,
            &head.partner,
            &head.partner_name,
            &head.account,
        )?;
        let agent = self.agent(&head.agent, &head.agent_name)?;
        let (account, booked) = self.partner_side(head);
        let (account, owed) = if head.validated {
            let account = match account {
                Some(account) => account,
                None => self.account(if screen.purchase { "401" } else { "4111" })?,
            };
            self.account(account.as_str())?;
            let owed = match &head.currency {
                None => head.unpaid + paid,
                // From before the program there are no entries to tell the lei.
                Some(c) if booked.is_zero() => {
                    let rate = if screen.purchase { c.reception } else { c.rate };
                    in_lei(head.unpaid + paid, Rate::from_units(rate))?
                }
                Some(_) => booked,
            };
            let direct = head.kind == "A" || account.as_str().starts_with('5');
            (Some(account), Some(if direct { Money::ZERO } else { owed }))
        } else {
            (None, None)
        };
        self.tx
            .prepare_cached(
                "INSERT INTO document (direction, type, internal, number, partner, cash_vat, date,
                     due, spv_id, document_date, notes, agent, account, owed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            )?
            .execute(params![
                direction,
                head.kind,
                head.internal,
                head.number,
                partner,
                head.cash_vat,
                head.date,
                head.due.unwrap_or(head.date),
                head.spv,
                head.document_date,
                head.notes,
                agent,
                account,
                owed,
            ])?;
        let id = self.tx.last_insert_rowid();
        self.documents.insert(head.old, id);
        if let Some(currency) = &head.currency {
            if currency.code == "XXX" {
                self.note(format!(
                    "Documentul în valută {} nu are moneda completată în SAGA C",
                    head.number
                ));
            }
            let mut accounts = Vec::new();
            for symbol in &currency.accounts {
                accounts.push(self.account_of(symbol)?);
            }
            let direct = head.kind == "A"
                || account
                    .as_ref()
                    .is_some_and(|a| a.as_str().starts_with('5'));
            self.tx.execute(
                "INSERT INTO document_fx VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    id,
                    currency.code,
                    currency.rate,
                    currency.reception,
                    accounts[0],
                    accounts[1],
                    accounts[2],
                    accounts[3],
                    head.validated.then_some(if direct {
                        Money::ZERO
                    } else {
                        head.unpaid + paid
                    }),
                ],
            )?;
        }
        if let Some(goods) = head.goods.and_then(|g| self.documents.get(&g)) {
            self.tx.execute(
                "INSERT INTO associated_document VALUES (?1, ?2)",
                [id, *goods],
            )?;
        }
        if head.receipts > 0 || head.reference_rate > 0 {
            self.tx.execute(
                "INSERT INTO sale_extra (document, receipts, ref_rate) VALUES (?1, ?2, ?3)",
                params![
                    id,
                    head.receipts.max(0),
                    (head.reference_rate > 0).then_some(head.reference_rate)
                ],
            )?;
        }
        if let Some((debit, credit, amount)) = &head.excise {
            self.tx.execute(
                "INSERT INTO sale_excise VALUES (?1, ?2, ?3, ?4)",
                params![id, debit, credit, amount],
            )?;
        }
        for made in self.notes.get(&head.old).into_iter().flatten() {
            let table = match made.origin.as_str() {
                "S" if screen.purchase => continue,
                "S" => "INSERT INTO stock_entry_sale (document, entry) VALUES (?1, ?2)",
                _ => "INSERT INTO document_entry (document, entry) VALUES (?1, ?2)",
            };
            self.tx.prepare_cached(table)?.execute([id, made.id])?;
        }
        lines.sort_by_key(|l| (l.position, l.old));
        let whole: Money = lines.iter().map(|l| l.value + l.vat).sum();
        if head.validated && head.currency.is_none() && head.goods.is_none() && whole != head.total
        {
            self.note(format!(
                "Documentul {} din {}: liniile dau {whole}, antetul {}",
                head.number,
                head.date.format("%d.%m.%Y"),
                head.total
            ));
        }
        for line in &lines {
            self.document_line(id, head, line)?;
        }
        Ok(())
    }

    fn document_line(&mut self, document: i64, head: &Head, line: &Line) -> Result<()> {
        let screen = &SCREENS[head.screen];
        let item = self.item(&line.item);
        let mut kind = self.item_type(&line.kind);
        if kind.is_none() && item.is_some() {
            kind = self
                .tx
                .prepare_cached("SELECT item_type FROM item WHERE id = ?1")?
                .query_row([item], |r| r.get(0))?;
        }
        let warehouse = self.warehouse(&line.warehouse, &line.warehouse_name)?;
        let usual = if screen.purchase { "371" } else { "707" };
        let account = match line.account.as_str() {
            "" => self.account(usual)?,
            symbol => self.account(symbol)?,
        };
        // A text without a quantity is a line here too.
        let (quantity, price) = match line.quantity {
            0 => (1_000, line.value.bani().saturating_mul(100)),
            quantity => (quantity, line.price),
        };
        let shop = match warehouse {
            Some(id) => self.at_sale_price(id)?,
            None => false,
        };
        let sale_price = (shop && line.sale_price > 0).then_some(line.sale_price);
        self.tx
            .prepare_cached(
                "INSERT INTO document_line (document, item_type, warehouse, item, name, unit, rate,
                     quantity, price, value, vat, total, deductibility, account, notes, sale_price)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            )?
            .execute(params![
                document,
                kind,
                warehouse,
                item,
                line.name,
                line.unit,
                line.rate,
                quantity,
                price,
                line.value,
                line.vat,
                line.value + line.vat,
                line.deductibility,
                account,
                line.notes,
                sale_price,
            ])?;
        let id = self.tx.last_insert_rowid();
        if line.old != 0 {
            self.lines.insert(line.old, id);
            if line.packaging != 0 {
                self.packages
                    .push((line.old, line.packaging, line.kind.contains("SGR")));
            }
        }
        // A purchase put goods in a shop at their sale value.
        if head.validated && screen.purchase && shop && !account.as_str().starts_with('6') {
            let rate = self.shop_rate(warehouse, item, line.rate)?;
            let price = match sale_price {
                Some(price) => Some(Price::from_units(price)),
                None => self.sale_price(item)?,
            };
            if let Some(price) = price {
                let retail = Quantity::from_units(quantity).times(price)?;
                let vat = retail.scaled(rate.units(), 10_000 + rate.units())?;
                self.tx
                    .prepare_cached(
                        "UPDATE document_line SET retail = ?2, retail_vat = ?3 WHERE id = ?1",
                    )?
                    .execute(params![id, retail, vat])?;
            }
        }
        if let Some(fx) = &line.foreign {
            // SAGA keeps the VAT of a purchase only in lei. A supplier from here is owed it.
            let vat = match &head.currency {
                Some(c)
                    if screen.purchase && !matches!(head.kind.as_str(), "T" | "A" | "N" | "E") =>
                {
                    let home: bool = self
                        .tx
                        .prepare_cached(
                            "SELECT p.country = 'RO' FROM document d
                             JOIN partner p ON p.id = d.partner WHERE d.id = ?1",
                        )?
                        .query_row([document], |r| r.get(0))?;
                    if home {
                        in_currency(line.vat, Rate::from_units(c.rate))?
                    } else {
                        fx.vat
                    }
                }
                _ => fx.vat,
            };
            let tariff = self.positions.get(&fx.tariff).cloned();
            self.tx
                .prepare_cached(
                    "INSERT INTO line_fx (line, price, value, vat, transport, duty, commission,
                         excise, vat_base, tariff)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                )?
                .execute(params![
                    id,
                    fx.price,
                    fx.value,
                    vat,
                    fx.transport,
                    fx.duty,
                    fx.commission,
                    fx.excise,
                    fx.base,
                    None::<i64>,
                ])?;
            if let Some((code, amounts)) = tariff {
                self.tariff_line(document, id, &code, amounts)?;
            }
        }
        if let Some(activity) = self.group("activities", &line.activity)? {
            self.tx
                .prepare_cached("INSERT INTO line_activity VALUES (?1, ?2)")?
                .execute([id, activity])?;
        }
        if let Some(project) = self.projects.get(&line.project) {
            self.tx
                .prepare_cached("INSERT INTO line_project VALUES (?1, ?2)")?
                .execute([id, *project])?;
        }
        if let Some(item) = item
            && let Some(lot) = self.lot(item, &line.lot)?
        {
            self.tx
                .prepare_cached("INSERT INTO line_lot VALUES (?1, ?2)")?
                .execute([id, lot])?;
        }
        Ok(())
    }

    pub(super) fn at_sale_price(&self, warehouse: i64) -> Result<bool> {
        Ok(self
            .tx
            .prepare_cached(
                "SELECT at_sale_price = 1 OR kind = 'value' FROM warehouse WHERE id = ?1",
            )?
            .query_row([warehouse], |r| r.get(0))?)
    }

    pub(super) fn sale_price(&self, item: Option<i64>) -> Result<Option<Price>> {
        let Some(item) = item else { return Ok(None) };
        let price: Price = self
            .tx
            .prepare_cached("SELECT price_with_vat FROM item WHERE id = ?1")?
            .query_row([item], |r| r.get(0))?;
        Ok((price != Price::ZERO).then_some(price))
    }

    /// The VAT rate inside the sale price of a place, an article or a line.
    pub(super) fn shop_rate(
        &self,
        warehouse: Option<i64>,
        item: Option<i64>,
        line: i64,
    ) -> Result<Percent> {
        let found: Option<Percent> = self
            .tx
            .prepare_cached(
                "SELECT coalesce((SELECT vat FROM warehouse WHERE id = ?1),
                                 (SELECT vat FROM item WHERE id = ?2))",
            )?
            .query_row(params![warehouse, item], |r| r.get(0))?;
        Ok(found.unwrap_or(Percent::from_units(line)))
    }

    /// The tariff positions of the imports, by their old number.
    fn tariffs(&mut self) -> Result<()> {
        let source = self.source;
        source.read("INTRD_PT", |r| {
            let amounts = [
                r.money("VAL_TRANSP")?,
                r.money("TAXE")?,
                r.money("COMISION")?,
                r.money("ACCIZE")?,
                r.money("TVA")?,
            ];
            self.positions
                .insert(r.int("ID"), (r.text("DENUMIRE"), amounts));
            Ok(())
        })?;
        Ok(())
    }

    fn tariff_line(&self, document: i64, line: i64, code: &str, amounts: [Money; 5]) -> Result<()> {
        let [transport, duty, commission, excise, vat] = amounts.map(|m| m.bani().max(0));
        self.tx.execute(
            "INSERT OR IGNORE INTO tariff_position (document, code, transport, duty, commission,
                 excise)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![document, code, transport, duty, commission, excise],
        )?;
        let position: i64 = self.tx.query_row(
            "SELECT id FROM tariff_position WHERE document = ?1 AND code = ?2",
            params![document, code],
            |r| r.get(0),
        )?;
        if vat > 0 {
            self.tx.execute(
                "INSERT OR IGNORE INTO tariff_vat VALUES (?1, ?2)",
                [position, vat],
            )?;
        }
        self.tx.execute(
            "UPDATE line_fx SET tariff = ?2 WHERE line = ?1",
            [line, position],
        )?;
        Ok(())
    }

    /// Which line charges the returnable packaging of which.
    fn packaging(&mut self) -> Result<()> {
        for (line, other, charges) in std::mem::take(&mut self.packages) {
            let pair = (self.lines.get(&line), self.lines.get(&other));
            if let (Some(line), Some(other)) = pair {
                let (own, source) = if charges {
                    (line, other)
                } else {
                    (other, line)
                };
                if own != source {
                    self.tx.execute(
                        "INSERT OR IGNORE INTO sgr_line VALUES (?1, ?2)",
                        [own, source],
                    )?;
                }
            }
        }
        Ok(())
    }

    /// The invoice lines that were taken from delivery notes.
    fn note_lines(&mut self) -> Result<()> {
        let source = self.source;
        let mut missing = 0;
        let count = source.read("FACT_AVIZ", |r| {
            let line = self.lines.get(&r.int("ID_FACTURA"));
            let note = self.lines.get(&r.int("ID_AVIZ"));
            let (Some(line), Some(note)) = (line, note) else {
                missing += 1;
                return Ok(());
            };
            let booked: bool = self.tx.query_row(
                "SELECT d.account IS NOT NULL FROM document d
                 JOIN document_line l ON l.document = d.id WHERE l.id = ?1",
                [line],
                |r| r.get(0),
            )?;
            let amounts = [r.money("VALOARE")?, r.money("TVA")?];
            self.tx.execute(
                "INSERT OR IGNORE INTO note_link VALUES (?1, ?2, ?3, ?4)",
                params![
                    line,
                    note,
                    booked.then_some(amounts[0]),
                    booked.then_some(amounts[1])
                ],
            )?;
            // The note set the sale value of these goods.
            self.tx.execute(
                "UPDATE document_line SET retail = NULL, retail_vat = NULL WHERE id = ?1",
                [line],
            )?;
            Ok(())
        })?;
        if missing > 0 {
            self.note(format!(
                "{missing} legături cu avize arată spre linii care nu mai există"
            ));
        }
        self.count("linii din avize", count - missing);
        Ok(())
    }

    /// The links of a table, one for each payment and invoice, in the order of the days.
    fn settled(&mut self, table: &str) -> Result<Vec<Settled>> {
        let source = self.source;
        let mut links: BTreeMap<(i64, i64), Settled> = BTreeMap::new();
        source.read(table, |r| {
            let key = (r.int("ID_NOTA"), r.int("ID_FACTURA"));
            let amount = r.money("SUMA")?;
            let date = r.date("DATA").unwrap_or_default();
            links
                .entry(key)
                // An invoice with two VAT rates has a row for each.
                .and_modify(|l| l.amount += amount)
                .or_insert(Settled {
                    note: key.0,
                    invoice: key.1,
                    amount,
                    date,
                    position: r.int("PK"),
                });
            Ok(())
        })?;
        let mut links: Vec<Settled> = links.into_values().collect();
        links.sort_by_key(|l| (l.date, l.position));
        Ok(links)
    }

    /// The entry of a payment on the account of the invoice, with the account on the other side.
    fn payment_entry(&self, note: i64, account: &Symbol) -> Option<(i64, Symbol, Money)> {
        // A document that settles another one: its entries are its own, not a payment.
        if self.documents.contains_key(&note) {
            return None;
        }
        self.notes
            .get(&note)?
            .iter()
            .filter(|m| m.origin != "S" && m.kind != "TVA - plată" && m.kind != "TVA - încasare")
            .find_map(|m| {
                if m.debit == *account {
                    Some((m.id, m.credit.clone(), m.amount))
                } else if m.credit == *account {
                    Some((m.id, m.debit.clone(), m.amount))
                } else {
                    None
                }
            })
    }

    /// Writes one payment, with the entry it stands on, or else as a settlement between two
    /// documents or a correction of what is unpaid.
    fn payment(&mut self, link: &Settled) -> Result<Option<i64>> {
        let Some(&document) = self.documents.get(&link.invoice) else {
            self.note(format!(
                "O plată de {} din {} arată spre un document care nu mai există",
                link.amount,
                link.date.format("%d.%m.%Y")
            ));
            return Ok(None);
        };
        if link.amount.is_zero() {
            return Ok(None);
        }
        let found = self.ledger.document(document)?;
        let entry = found
            .account
            .as_ref()
            .and_then(|account| self.payment_entry(link.note, account));
        let other = self
            .documents
            .get(&link.note)
            .copied()
            .filter(|_| entry.is_none())
            .unwrap_or(document);
        let date = match &entry {
            Some((id, ..)) => {
                self.tx
                    .query_row("SELECT date FROM entry WHERE id = ?1", [id], |r| r.get(0))?
            }
            None if link.date == NaiveDate::default() => found.header.date,
            None => link.date,
        };
        self.tx
            .prepare_cached(
                "INSERT INTO payment (document, other, date, amount, account, entry)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?
            .execute(params![
                document,
                entry.is_none().then_some(other),
                date,
                link.amount,
                entry.as_ref().map(|e| &e.1),
                entry.as_ref().map(|e| e.0),
            ])?;
        let payment = self.tx.last_insert_rowid();
        self.payments += 1;
        if found.cash_vat() {
            self.ledger.split_payment_vat(self.tx, &found, payment)?;
            let vat = self.notes.get(&link.note).into_iter().flatten().find(|m| {
                (m.kind == "TVA - plată" || m.kind == "TVA - încasare")
                    && !self.used.contains(&m.id)
            });
            if let Some(id) = vat.map(|m| m.id) {
                self.used.insert(id);
                self.tx.execute(
                    "UPDATE payment SET vat_entry = ?2 WHERE id = ?1",
                    [payment, id],
                )?;
            }
        }
        Ok(Some(payment))
    }

    /// Payments in currency and revaluations, day by day: what a payment settles depends on
    /// the revaluations before it.
    fn foreign_events(&mut self, payments: Vec<Settled>) -> Result<()> {
        let source = self.source;
        let mut events: Vec<(NaiveDate, u8, Event)> = payments
            .into_iter()
            .map(|p| (p.date, 0, Event::Payment(p)))
            .collect();
        let mut months: BTreeMap<Month, (i64, BTreeMap<i64, i64>)> = BTreeMap::new();
        source.read("DC", |r| {
            if let Some(month) = super::books::month_of(r, "LUNA", "an") {
                months.entry(month).or_default().0 = r.int("ID");
            }
            Ok(())
        })?;
        source.read("DC_DET", |r| {
            let document = r.int("ID_DOC");
            if let Some(month) = super::books::month_of(r, "LUNA", "an").filter(|_| document != 0) {
                let rate = r.scaled("CURS_AN", RATE_PLACES)?;
                months.entry(month).or_default().1.insert(document, rate);
            }
            Ok(())
        })?;
        for (month, (note, rates)) in months {
            // Without entries the step was only looked at, not booked.
            if self.notes.contains_key(&note) {
                events.push((month.last_day(), 1, Event::Revaluation(month, note, rates)));
            }
        }
        events.sort_by_key(|e| (e.0, e.1));
        for (_, _, event) in events {
            match event {
                Event::Payment(link) => self.foreign_payment(&link)?,
                Event::Revaluation(month, note, rates) => self.revaluation(month, note, &rates)?,
            }
        }
        Ok(())
    }

    fn foreign_payment(&mut self, link: &Settled) -> Result<()> {
        let Some(&document) = self.documents.get(&link.invoice) else {
            self.payment(link)?;
            return Ok(());
        };
        let found = self.ledger.document(document)?;
        if self.ledger.document_fx(document)?.is_none() {
            self.payment(link)?;
            return Ok(());
        }
        if found.account.is_none() {
            // Nothing is owed on a document that is not validated: the entry stays by itself.
            self.note(format!(
                "Plata documentului nevalidat {} a rămas numai ca articol contabil",
                found.header.number
            ));
            return Ok(());
        }
        let (mut historic, revalued) = self.ledger.booked_share(&found, link.amount)?;
        let entry = found
            .account
            .as_ref()
            .and_then(|account| self.payment_entry(link.note, account));
        let mut cash = historic + revalued;
        let mut difference = None;
        if let Some((_, money, amount)) = &entry {
            // What the old program booked on the partner is what was settled.
            historic = *amount - revalued;
            cash = *amount;
            difference = self.exchange_difference(link.note, money);
            if let Some((_, loss, change)) = difference {
                let paying = found.header.direction == crate::document::Direction::In;
                cash = if loss == paying {
                    cash + change
                } else {
                    cash - change
                };
            }
        }
        let whole = Settled {
            amount: historic,
            ..*link
        };
        if let Some(payment) = self.payment(&whole)? {
            self.tx.execute(
                "INSERT INTO payment_fx VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    payment,
                    link.amount,
                    revalued,
                    cash,
                    difference.map(|d| d.0)
                ],
            )?;
        }
        Ok(())
    }

    /// The exchange difference of a payment stands under the next number.
    fn exchange_difference(&mut self, note: i64, money: &Symbol) -> Option<(i64, bool, Money)> {
        let made = self.notes.get(&(note + 1))?;
        let found = made.iter().find(|m| {
            m.text.starts_with("Dif. curs")
                && (m.debit == *money || m.credit == *money)
                && !self.used.contains(&m.id)
        })?;
        let (id, loss, amount) = (found.id, found.debit != *money, found.amount);
        self.used.insert(id);
        Some((id, loss, amount))
    }

    fn revaluation(&mut self, month: Month, note: i64, rates: &BTreeMap<i64, i64>) -> Result<()> {
        self.tx.execute(
            "INSERT OR IGNORE INTO trade_step VALUES (?1, 'revaluation')",
            [month.to_string()],
        )?;
        for made in self.notes.get(&note).into_iter().flatten() {
            self.tx.execute(
                "INSERT INTO trade_step_entry VALUES (?1, 'revaluation', ?2)",
                params![month.to_string(), made.id],
            )?;
        }
        for (old, rate) in rates {
            let Some(&document) = self.documents.get(old) else {
                continue;
            };
            let found = self.ledger.document(document)?;
            if self.ledger.document_fx(document)?.is_none() || *rate <= 0 {
                continue;
            }
            let rate = Rate::from_units(*rate);
            let unpaid = self.ledger.unpaid_fx(document)?;
            let (historic, revalued) = if unpaid.is_zero() {
                (Money::ZERO, Money::ZERO)
            } else {
                self.ledger.booked_share(&found, unpaid)?
            };
            let difference = in_lei(unpaid, rate)? - historic - revalued;
            self.tx.execute(
                "INSERT INTO revalued_document (month, document, difference, rate)
                 VALUES (?1, ?2, ?3, ?4)",
                params![month.to_string(), document, difference, rate],
            )?;
        }
        Ok(())
    }

    /// Serial numbers of the lines, and of what the productions made. Runs after the stock,
    /// whose lines carry them too.
    pub(super) fn serials(&mut self) -> Result<()> {
        let source = self.source;
        let mut lost = 0;
        let count = source.read("SERII", |r| {
            let serial = r.text("SERIE");
            let explanation = r.text("EXPLICATIE");
            let item = self.item(&r.text("COD_ART"));
            for column in ["ID_INTRARE", "ID_IESIRE"] {
                let old = r.int(column);
                if serial.is_empty() || old == 0 {
                    continue;
                }
                let first = |sql: &str, document: i64| -> Result<Option<i64>> {
                    Ok(self
                        .tx
                        .query_row(sql, params![document, item], |r| r.get(0))?)
                };
                let place = if let Some(line) = self.lines.get(&old) {
                    Some(("line_serial", *line))
                } else if let Some(line) = self.stock_lines.get(&old) {
                    Some(("stock_serial", *line))
                } else if let Some(document) = self.documents.get(&old) {
                    let sql = "SELECT min(id) FROM document_line WHERE document = ?1 AND item = ?2";
                    first(sql, *document)?.map(|line| ("line_serial", line))
                } else if let Some(document) = self.stock_documents.get(&old) {
                    let made = "SELECT min(id) FROM stock_doc
                                WHERE id = ?1 AND item = ?2 AND kind = 'production'";
                    let sql = "SELECT min(id) FROM stock_line WHERE doc = ?1 AND item = ?2";
                    match first(made, *document)? {
                        Some(product) => Some(("stock_doc_serial", product)),
                        None => first(sql, *document)?.map(|line| ("stock_serial", line)),
                    }
                } else {
                    None
                };
                let Some((table, id)) = place else {
                    lost += 1;
                    continue;
                };
                self.tx.execute(
                    &format!("INSERT OR IGNORE INTO {table} VALUES (?1, ?2, ?3)"),
                    params![id, serial, explanation],
                )?;
            }
            Ok(())
        })?;
        self.count("serii", count);
        if lost > 0 {
            self.note(format!(
                "Serii ale căror documente nu mai sunt în baza veche, nepreluate: {lost}"
            ));
        }
        Ok(())
    }
}
