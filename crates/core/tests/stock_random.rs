//! Random valid stock documents. After every step the stock report and the current stock
//! must agree; after every stock step both must equal the stock accounts.
//!
//! The normal run takes a few seeds. For more: `SEEDS=200 cargo test --test stock_random`.
//! `FIRST` and `STEPS` choose the first seed and the documents of a month, `SHOW` prints them.
//! Every seed runs twice: with the documents of one month after another, and with a third of
//! them typed for the next month while this one is still open, and changes of the method.
//! What is booked must stay after every step, and a sale keeps its cost when only a receipt is
//! typed or the method changes.
#![allow(clippy::unwrap_used, dead_code)]

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::{books, customer, day, header, supplier, sym, user};
use libreconta_core::catalog::{Item, Warehouse};
use libreconta_core::document::{Deductibility, Direction, NewLine};
use libreconta_core::ledger::{Ledger, Settings, StockMethod};
use libreconta_core::lots::{Chosen, ChosenPart};
use libreconta_core::money::Money;
use libreconta_core::report::SheetOptions;
use libreconta_core::stock::{Source, StockKind, Value};
use libreconta_core::stock_doc::{NewStockLine, RecipeLine, StockHeader};
use libreconta_core::stock_report::StockFilter;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len() as u64) as usize]
    }
}

struct World {
    ledger: Ledger,
    supplier: i64,
    customer: i64,
    depot: i64,
    second: i64,
    shop: i64,
    goods: Vec<i64>,
    material: i64,
    product: i64,
    log: Vec<String>,
    purchases: Vec<i64>,
    sales: Vec<i64>,
    stock_docs: Vec<i64>,
    number: u32,
    /// For the way in which the lines share their quantity among lots and receipts.
    shares: Rng,
    /// Some documents are of the next month, and the method changes.
    ahead: bool,
    /// What moved in the months whose stock step is booked, as it was then.
    booked: Vec<Moved>,
    /// Articles whose sales can still change their cost: some went out before they came in, or
    /// came in at the last price, as what customers give back and what a count finds.
    unsure: BTreeSet<i64>,
}

/// Date, document, line, warehouse, quantity in thousandths and value of a movement.
type Moved = (String, i64, i64, i64, i64, Value);

fn warehouse(ledger: &mut Ledger, name: &str, at_sale_price: bool) -> i64 {
    let new = Warehouse {
        name: name.into(),
        at_sale_price,
        ..Warehouse::default()
    };
    ledger.save_warehouse(&user(), None, &new).unwrap().id
}

fn item(ledger: &mut Ledger, name: &str, item_type: &str, price: &str) -> i64 {
    let new = Item {
        name: name.into(),
        unit: "buc".into(),
        item_type: item_type.into(),
        vat: Some("21".parse().unwrap()),
        price_with_vat: Some(price.parse().unwrap()),
        ..Item::default()
    };
    ledger.save_item(&user(), None, &new).unwrap().id
}

fn world(method: StockMethod, lots: bool, ahead: bool, seed: u64) -> World {
    let mut ledger = books();
    let settings = Settings {
        stock_method: method,
        ..ledger.settings().unwrap()
    };
    ledger.save_settings(&user(), &settings).unwrap();
    let supplier = supplier(&mut ledger);
    let customer = customer(&mut ledger);
    let depot = warehouse(&mut ledger, "DEPOZIT", false);
    let second = warehouse(&mut ledger, "ATELIER", false);
    let shop = warehouse(&mut ledger, "RAFT", true);
    let goods = vec![
        item(&mut ledger, "MARFA A", "01", "24.20"),
        item(&mut ledger, "MARFA B", "01", "36.30"),
    ];
    let material = item(&mut ledger, "FAINA", "02", "0");
    let product = item(&mut ledger, "PAINE", "04", "6.05");
    let recipe = [RecipeLine {
        component: material,
        quantity: "0.5".parse().unwrap(),
    }];
    ledger.save_recipe(&user(), product, &recipe).unwrap();
    if lots {
        common::shop::follow_lots(&mut ledger, goods[0]);
        common::shop::follow_lots(&mut ledger, material);
    }
    World {
        ledger,
        supplier,
        customer,
        depot,
        second,
        shop,
        goods,
        material,
        product,
        log: Vec::new(),
        purchases: Vec::new(),
        sales: Vec::new(),
        stock_docs: Vec::new(),
        number: 0,
        shares: Rng(seed.wrapping_mul(0xA076_1D64_78BD_642F) | 1),
        ahead,
        booked: Vec::new(),
        unsure: BTreeSet::new(),
    }
}

fn balance(ledger: &Ledger, account: &str, to: &str) -> Money {
    ledger
        .account_sheet(
            &sym(account),
            day("2026-01-01"),
            day(to),
            &SheetOptions::default(),
        )
        .unwrap()
        .total
        .net()
}

impl World {
    fn type_of(&self, item: i64) -> String {
        self.ledger
            .items()
            .unwrap()
            .into_iter()
            .find(|i| i.id == item)
            .unwrap()
            .item_type
    }

    fn trade_line(&self, item: i64, warehouse: i64, quantity: &str, price: &str) -> NewLine {
        NewLine {
            item_type: Some(self.type_of(item)),
            warehouse: Some(warehouse),
            item: Some(item),
            quantity: quantity.parse().unwrap(),
            price: price.parse().unwrap(),
            ..NewLine::default()
        }
    }

    /// Fills the tables of the lots and receipts that a document needs, as a user would:
    /// a lot for what comes in, and some split of the quantity for what goes out.
    fn choose(&mut self, document: i64, stock: bool) {
        for open in self.ledger.open_discharges(document, stock).unwrap() {
            let mut chosen = Chosen::default();
            if open.incoming {
                chosen.lot = format!("L{}", self.shares.below(3));
            } else {
                let table = self.ledger.discharge(document, open.line, stock).unwrap();
                let mut left = table.quantity.units();
                let mut wanted = vec![0; table.rows.len()];
                // A random part of each row, then whatever is missing in order.
                for (at, row) in table.rows.iter().enumerate() {
                    let most = row.left.units().min(left) / 1_000;
                    wanted[at] = 1_000 * self.shares.below(most as u64 + 1) as i64;
                    left -= wanted[at];
                }
                for (at, row) in table.rows.iter().enumerate() {
                    let more = (row.left.units() - wanted[at]).min(left);
                    wanted[at] += more;
                    left -= more;
                }
                if left > 0 {
                    // Not enough: the validation has to refuse it.
                    continue;
                }
                let parts = table.rows.iter().zip(wanted).filter(|(_, w)| *w > 0);
                chosen.parts = parts
                    .map(|(row, w)| ChosenPart {
                        lot: row.lot.clone(),
                        expiry: None,
                        receipt: row.receipt.clone(),
                        quantity: libreconta_core::decimal::Quantity::from_units(w),
                    })
                    .collect();
            }
            let done = match (stock, open.line) {
                (true, 0) => self.ledger.choose_product_lot(&user(), document, &chosen),
                (true, line) => self
                    .ledger
                    .choose_stock_line(&user(), document, line, &chosen),
                (false, line) => self.ledger.choose_line(&user(), document, line, &chosen),
            };
            done.unwrap();
            self.log.push(format!("  chosen {chosen:?}"));
        }
    }

    fn trade(&mut self, direction: Direction, date: &str, lines: &[NewLine]) -> Option<i64> {
        self.number += 1;
        let partner = match direction {
            Direction::In => self.supplier,
            Direction::Out => self.customer,
        };
        let number = match direction {
            Direction::In => format!("F{}", self.number),
            Direction::Out => String::new(),
        };
        let head = header(direction, &number, partner, date);
        let id = self.ledger.save_document(&user(), None, &head).unwrap().id;
        for line in lines {
            if self.ledger.save_line(&user(), id, None, line).is_err() {
                self.ledger.delete_document(&user(), id).unwrap();
                return None;
            }
        }
        self.choose(id, false);
        match self.ledger.validate_documents(&user(), &[id]) {
            Ok(_) => Some(id),
            Err(error) => {
                self.log.push(format!("  refused: {error}"));
                self.ledger.delete_document(&user(), id).unwrap();
                None
            }
        }
    }

    fn stock(
        &mut self,
        kind: StockKind,
        date: &str,
        warehouse: i64,
        target: Option<i64>,
        product: Option<(i64, &str, &str)>,
        lines: &[NewStockLine],
    ) -> Option<i64> {
        let header = StockHeader {
            kind,
            number: String::new(),
            date: day(date),
            warehouse: Some(warehouse),
            target,
            item: product.map(|p| p.0),
            quantity: product.map_or_else(Default::default, |p| p.1.parse().unwrap()),
            price: product.map_or_else(Default::default, |p| p.2.parse().unwrap()),
            notes: String::new(),
        };
        let id = match self.ledger.save_stock_document(&user(), None, &header) {
            Ok(document) => document.id,
            Err(error) => {
                self.log.push(format!("  refused header: {error}"));
                return None;
            }
        };
        for line in lines {
            if let Err(error) = self.ledger.save_stock_line(&user(), id, None, line) {
                self.log.push(format!("  refused line: {error}"));
                self.ledger.delete_stock_document(&user(), id).unwrap();
                return None;
            }
        }
        self.choose(id, true);
        match self.ledger.validate_stock_document(&user(), id) {
            Ok(_) => Some(id),
            Err(error) => {
                self.log.push(format!("  refused: {error}"));
                self.ledger.delete_stock_document(&user(), id).unwrap();
                None
            }
        }
    }

    /// The value of the stock by account, from the stock report at the end of a day.
    fn reported(&self, to: &str) -> BTreeMap<String, Money> {
        let filter = StockFilter {
            from: day("2026-01-01"),
            to: day(to),
            ..StockFilter::default()
        };
        let mut sums: BTreeMap<String, Money> = BTreeMap::new();
        for row in self.ledger.stock_report(&filter).unwrap() {
            let account = match self.type_of(row.item).as_str() {
                "01" => "371",
                "02" => "301",
                "04" => "345",
                _ => "?",
            };
            *sums.entry(account.to_owned()).or_default() += row.left_value;
        }
        sums
    }

    /// The same from the current stock.
    fn current(&self) -> BTreeMap<String, Money> {
        let mut sums: BTreeMap<String, Money> = BTreeMap::new();
        for level in self.ledger.current_stock().unwrap() {
            let account = match self.type_of(level.item).as_str() {
                "01" => "371",
                "02" => "301",
                "04" => "345",
                _ => "?",
            };
            *sums.entry(account.to_owned()).or_default() += level.value;
        }
        sums
    }

    /// The stock report by lot adds up to the one by article, and so does the ledger of each
    /// article to its lots.
    fn check_lots(&self) -> Result<(), String> {
        let year = |by_lot| StockFilter {
            from: day("2026-01-01"),
            to: day("2026-12-31"),
            by_lot,
            ..StockFilter::default()
        };
        let sum = |by_lot| {
            let mut sums: BTreeMap<(String, i64), (i64, Money)> = BTreeMap::new();
            for row in self.ledger.stock_report(&year(by_lot)).unwrap() {
                let moved = row.initial_value + row.received_value - row.issued_value;
                assert_eq!(moved, row.left_value, "{row:?}");
                let sum = sums.entry((row.warehouse, row.item)).or_default();
                sum.0 += row.left.units();
                sum.1 += row.left_value;
            }
            sums.retain(|_, s| s.0 != 0 || !s.1.is_zero());
            sums
        };
        if sum(true) != sum(false) {
            return Err(format!("by lot {:?}, whole {:?}", sum(true), sum(false)));
        }
        for item in &self.goods {
            let card = |lot: Option<String>| {
                let filter = libreconta_core::stock_report::CardFilter {
                    item: *item,
                    from: day("2026-01-01"),
                    to: day("2026-12-31"),
                    lot,
                    ..Default::default()
                };
                let card = self.ledger.item_ledger(&filter).unwrap();
                (card.left.units(), card.left_value)
            };
            let names = ["", "L0", "L1", "L2"].map(|l| card(Some(l.to_owned())));
            let lots = names
                .iter()
                .fold((0, Money::ZERO), |sum, c| (sum.0 + c.0, sum.1 + c.1));
            if lots != card(None) {
                return Err(format!("ledger by lot {lots:?}, whole {:?}", card(None)));
            }
        }
        Ok(())
    }

    fn quantities(&self, to: &str) -> BTreeMap<(String, String), String> {
        let filter = StockFilter {
            from: day("2026-01-01"),
            to: day(to),
            ..StockFilter::default()
        };
        self.ledger
            .stock_report(&filter)
            .unwrap()
            .into_iter()
            .map(|r| ((r.warehouse, r.name), r.left.to_string()))
            .collect()
    }

    /// Everything that moved up to the end of a day.
    fn moved(&self, to: &str) -> Vec<Moved> {
        let book = self.ledger.stock_book(None).unwrap();
        let movements = book.movements.into_iter().filter(|m| m.date <= day(to));
        movements
            .map(|m| {
                let date = m.date.to_string();
                let quantity = m.quantity.units();
                (date, m.document, m.line, m.warehouse, quantity, m.value)
            })
            .collect()
    }

    /// The cost of each line of the validated sales, but for the unsure ones.
    fn sale_costs(&mut self) -> BTreeMap<i64, Money> {
        let book = self.ledger.stock_book(None).unwrap();
        for m in &book.movements {
            if m.before.units() + m.quantity.units() < 0 {
                self.unsure.insert(m.item);
            }
        }
        let sales = book.movements.iter().filter(|m| m.source == Source::Sale);
        sales
            .filter(|m| m.quantity.is_negative() && !self.unsure.contains(&m.item))
            .map(|m| (m.line, -m.value.cost))
            .collect()
    }

    /// What a booked month cost stays, whatever is typed after it.
    fn check_booked(&self) -> Result<(), String> {
        let Some(last) = self.booked.last() else {
            return Ok(());
        };
        let now = self.moved(&last.0);
        let changed = self.booked.iter().zip(&now).find(|(was, is)| was != is);
        match changed {
            Some((was, is)) => Err(format!("a booked month changed: {was:?} is now {is:?}")),
            None if now.len() != self.booked.len() => Err("a booked month grew".to_owned()),
            None => Ok(()),
        }
    }

    fn close(&mut self, month_end: &str) -> Result<(), String> {
        self.ledger
            .close_stock(&user())
            .map_err(|e| format!("stock step: {e}"))?;
        self.booked = self.moved(month_end);
        let reported = self.reported(month_end);
        let current = self.current();
        let mut problems = Vec::new();
        for account in ["371", "301", "345"] {
            let books = balance(&self.ledger, account, month_end);
            let stock = reported.get(account).copied().unwrap_or_default();
            let now = current.get(account).copied().unwrap_or_default();
            // The current stock also has what is typed for the next month.
            if books != stock || !self.ahead && stock != now {
                problems.push(format!(
                    "{account}: books {books}, stock report {stock}, current stock {now}"
                ));
            }
        }
        {
            use libreconta_core::saft::{Declaration, SaftCompany, SaftRequest};
            let company = SaftCompany {
                name: "F".into(),
                tax_code: "RO1235".into(),
                county: "CJ".into(),
                city: "Cluj-Napoca".into(),
                address: "Str. A 1".into(),
                iban: "RO49AAAA1B31007593840000".into(),
            };
            let request = SaftRequest {
                declaration: Declaration::Stock,
                month: month_end[..7].parse().unwrap(),
                test: true,
                vat_status: String::new(),
            };
            let data = self.ledger.saft_preview(&company, &request).unwrap();
            let opening: Money = data.stock.iter().map(|s| s.opening_value).sum();
            let moved: Money = data.movements.iter().map(|m| m.change).sum();
            let closing: Money = data.stock.iter().map(|s| s.closing_value).sum();
            if opening + moved != closing {
                problems.push(format!(
                    "SAF-T {month_end}: {opening} + {moved} <> {closing}"
                ));
            }
        }
        // The cost of what is in stock: 371 less markup and VAT not yet due.
        self.ledger
            .close_vat(&user(), false)
            .map_err(|e| format!("vat step: {e}"))?;
        self.ledger
            .close_result(&user())
            .map_err(|e| format!("result step: {e}"))?;
        self.ledger
            .close_month(&user())
            .map_err(|e| format!("month: {e}"))?;
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }
}

fn same_costs(was: &BTreeMap<i64, Money>, now: &BTreeMap<i64, Money>) -> Result<(), String> {
    let mut sales = was
        .iter()
        .filter_map(|(line, was)| Some((line, was, now.get(line)?)));
    match sales.find(|(_, was, now)| was != now) {
        Some((line, was, now)) => Err(format!("the sale line {line} did cost {was}, now {now}")),
        None => Ok(()),
    }
}

fn last_day(month: u32) -> u64 {
    match month {
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn run(
    seed: u64,
    method: StockMethod,
    lots: bool,
    ahead: bool,
    steps: usize,
    months: u32,
) -> Result<(), String> {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut w = world(method, lots, ahead, seed);
    let mut early = Rng(seed.wrapping_mul(0xD6E8_FEB8_6659_FD93) | 1);
    let mut costs = w.sale_costs();
    for month in 1..=months {
        let last = last_day(month);
        for _ in 0..steps {
            // Whether the step only adds a receipt.
            let mut more = false;
            if ahead && early.below(12) == 0 {
                let method = early.pick(&[
                    StockMethod::Fifo,
                    StockMethod::Lifo,
                    StockMethod::Average,
                    StockMethod::Manual,
                ]);
                let settings = Settings {
                    stock_method: method,
                    ..w.ledger.settings().unwrap()
                };
                w.ledger.save_settings(&user(), &settings).unwrap();
                w.log.push(format!("method {method:?}"));
                same_costs(&costs, &w.sale_costs())
                    .map_err(|e| format!("seed {seed}: {e}\n{}", w.log.join("\n")))?;
            }
            let date = if ahead && month < months && early.below(3) == 0 {
                let next = month + 1;
                format!("2026-{next:02}-{:02}", 1 + rng.below(last_day(next)))
            } else {
                format!("2026-{month:02}-{:02}", 1 + rng.below(last))
            };
            let good = rng.pick(&w.goods.clone());
            let place = rng.pick(&[w.depot, w.second, w.shop]);
            let quantity = format!("{}", 1 + rng.below(12));
            let price = format!("{}.{:02}", 5 + rng.below(10), rng.below(100));
            let op = rng.below(100);
            let what;
            match op {
                0..=24 => {
                    what = format!("buy {date} item {good} wh {place} {quantity} x {price}");
                    more = true;
                    let mut line = w.trade_line(good, place, &quantity, &price);
                    if rng.below(6) == 0 {
                        line.deductibility = Deductibility::Half;
                    }
                    let id = w.trade(Direction::In, &date, &[line]);
                    w.purchases.extend(id);
                }
                25..=29 => {
                    what = format!(
                        "return to supplier {date} item {good} wh {place} {quantity} x {price}"
                    );
                    let line = w.trade_line(good, place, &format!("-{quantity}"), &price);
                    let id = w.trade(Direction::In, &date, &[line]);
                    w.purchases.extend(id);
                }
                30..=49 => {
                    what = format!("sell {date} item {good} wh {place} {quantity} x 30");
                    let line = w.trade_line(good, place, &quantity, "30");
                    let id = w.trade(Direction::Out, &date, &[line]);
                    w.sales.extend(id);
                }
                50..=54 => {
                    what = format!("customer return {date} item {good} wh {place} {quantity} x 30");
                    w.unsure.insert(good);
                    let line = w.trade_line(good, place, &format!("-{quantity}"), "30");
                    let id = w.trade(Direction::Out, &date, &[line]);
                    w.sales.extend(id);
                }
                55..=64 => {
                    let target = rng.pick(&[w.depot, w.second, w.shop]);
                    what = format!("transfer {date} item {good} {place}->{target} {quantity}");
                    if target != place {
                        let line = NewStockLine {
                            item: good,
                            quantity: quantity.parse().unwrap(),
                            ..NewStockLine::default()
                        };
                        let id = w.stock(
                            StockKind::Transfer,
                            &date,
                            place,
                            Some(target),
                            None,
                            &[line],
                        );
                        w.stock_docs.extend(id);
                    }
                }
                65..=69 => {
                    what = format!("count {date} item {good} wh {place} -> {quantity} at {price}");
                    w.unsure.insert(good);
                    let line = NewStockLine {
                        item: good,
                        quantity: quantity.parse().unwrap(),
                        price: if rng.below(2) == 0 {
                            price.parse().unwrap()
                        } else {
                            Default::default()
                        },
                        ..NewStockLine::default()
                    };
                    let header = StockHeader {
                        kind: StockKind::Count,
                        number: String::new(),
                        date: day(&date),
                        warehouse: Some(place),
                        target: None,
                        item: None,
                        quantity: Default::default(),
                        price: Default::default(),
                        notes: String::new(),
                    };
                    // The document fills itself from the books; change one line.
                    if let Ok(document) = w.ledger.save_stock_document(&user(), None, &header) {
                        let lines = w.ledger.stock_document(document.id).unwrap().1;
                        if let Some(old) = lines.iter().find(|l| l.item == good) {
                            let _ =
                                w.ledger
                                    .save_stock_line(&user(), document.id, Some(old.id), &line);
                        } else {
                            let _ = w.ledger.save_stock_line(&user(), document.id, None, &line);
                        }
                        match w.ledger.validate_stock_document(&user(), document.id) {
                            Ok(_) => w.stock_docs.push(document.id),
                            Err(error) => {
                                w.log.push(format!("  refused: {error}"));
                                w.ledger
                                    .delete_stock_document(&user(), document.id)
                                    .unwrap();
                            }
                        }
                    }
                }
                70..=74 => {
                    let sign = if rng.below(2) == 0 { "" } else { "-" };
                    more = sign.is_empty();
                    what = format!(
                        "special {date} item {good} wh {place} {sign}{quantity} at {price}"
                    );
                    let line = NewStockLine {
                        item: good,
                        quantity: format!("{sign}{quantity}").parse().unwrap(),
                        price: price.parse().unwrap(),
                        account: Some(sym(if sign.is_empty() { "7588" } else { "6588" })),
                        ..NewStockLine::default()
                    };
                    let id = w.stock(StockKind::Special, &date, place, None, None, &[line]);
                    w.stock_docs.extend(id);
                }
                75..=79 => {
                    what = format!("buy material {date} {quantity}0 x {price}");
                    more = true;
                    let line = w.trade_line(w.material, w.depot, &format!("{quantity}0"), &price);
                    let id = w.trade(Direction::In, &date, &[line]);
                    w.purchases.extend(id);
                }
                80..=84 => {
                    what = format!("production {date} {quantity} in {place}");
                    let product = w.product;
                    let id = w.stock(
                        StockKind::Production,
                        &date,
                        w.depot,
                        None,
                        Some((product, &quantity, "3")),
                        &[],
                    );
                    w.stock_docs.extend(id);
                }
                85..=87 => {
                    what = format!("sell product {date} {quantity}");
                    let line = w.trade_line(w.product, w.depot, &quantity, "5");
                    let id = w.trade(Direction::Out, &date, &[line]);
                    w.sales.extend(id);
                }
                88..=90 => {
                    what = format!("price change {date} item {good} to {price}");
                    let line = NewStockLine {
                        item: good,
                        price: format!("{}", 20 + rng.below(30)).parse().unwrap(),
                        ..NewStockLine::default()
                    };
                    let id = w.stock(StockKind::Price, &date, w.shop, None, None, &[line]);
                    w.stock_docs.extend(id);
                }
                91..=93 => {
                    what = format!("disassembly {date} item {good} wh {place}");
                    let other = *w.goods.iter().find(|g| **g != good).unwrap();
                    let line = NewStockLine {
                        item: other,
                        quantity: "2".parse().unwrap(),
                        price: price.parse().unwrap(),
                        ..NewStockLine::default()
                    };
                    let id = w.stock(
                        StockKind::Disassembly,
                        &date,
                        place,
                        None,
                        Some((good, "1", "0")),
                        &[line],
                    );
                    w.stock_docs.extend(id);
                }
                94..=96 => {
                    // Devalidate a document of this month, in the middle of the chain.
                    let pool = rng.below(3);
                    let list = match pool {
                        0 => &w.purchases,
                        1 => &w.sales,
                        _ => &w.stock_docs,
                    };
                    if list.is_empty() {
                        continue;
                    }
                    let id = list[rng.below(list.len() as u64) as usize];
                    what = format!("devalidate pool {pool} id {id}");
                    let done = if pool == 2 {
                        w.ledger.devalidate_stock_document(&user(), id).is_ok()
                    } else {
                        w.ledger.devalidate_document(&user(), id, true).is_ok()
                    };
                    if done && rng.below(2) == 0 {
                        // And validate it again.
                        w.choose(id, pool == 2);
                        if pool == 2 {
                            let _ = w.ledger.validate_stock_document(&user(), id);
                        } else {
                            let _ = w.ledger.validate_documents(&user(), &[id]);
                        }
                    }
                }
                _ => {
                    what = format!("consumption {date} material {quantity}");
                    let line = NewStockLine {
                        item: w.material,
                        quantity: quantity.parse().unwrap(),
                        ..NewStockLine::default()
                    };
                    let id = w.stock(StockKind::Consumption, &date, w.depot, None, None, &[line]);
                    w.stock_docs.extend(id);
                }
            }
            w.log.push(what);
            // Two reports of the same stock must agree at any time.
            let reported = w.reported("2026-12-31");
            let current = w.current();
            for account in ["371", "301", "345"] {
                let a = reported.get(account).copied().unwrap_or_default();
                let b = current.get(account).copied().unwrap_or_default();
                if a != b {
                    return Err(format!(
                        "seed {seed}: report {a} vs current {b} on {account}\n{}",
                        w.log.join("\n")
                    ));
                }
            }
            let now = w.sale_costs();
            if more {
                same_costs(&costs, &now)
                    .map_err(|e| format!("seed {seed}: {e}\n{}", w.log.join("\n")))?;
            }
            costs = now;
            w.check_booked()
                .map_err(|e| format!("seed {seed}: {e}\n{}", w.log.join("\n")))?;
        }
        w.check_lots()
            .map_err(|e| format!("seed {seed}: {e}\n{}", w.log.join("\n")))?;
        let end = format!("2026-{month:02}-{last:02}");
        if let Err(problem) = w.close(&end) {
            return Err(format!(
                "seed {seed} month {month}: {problem}\n{}",
                w.log.join("\n")
            ));
        }
        w.log.push(format!("--- closed month {month}"));
    }
    if std::env::var("SHOW").is_ok() {
        eprintln!("{}", w.log.join("\n"));
    }
    Ok(())
}

/// Seeds that found a defect once: method, articles by lot, documents typed ahead, steps.
const CAUGHT: [(u64, StockMethod, bool, bool, usize); 4] = [
    // Later sales held pieces back from what went out in a booked month.
    (10_632, StockMethod::Fifo, false, false, 12),
    (20_010, StockMethod::Manual, true, false, 30),
    (20_014, StockMethod::Manual, false, false, 30),
    // The report of a month did not know what later sales held when it was booked.
    (50_056, StockMethod::Fifo, false, true, 12),
];

#[test]
fn seeds_that_found_a_defect_pass() {
    for (seed, method, lots, ahead, steps) in CAUGHT {
        if let Err(problem) = run(seed, method, lots, ahead, steps, 3) {
            panic!("{method:?} lots {lots} ahead {ahead}: {problem}");
        }
    }
}

#[test]
fn stock_books_equal_stock_reports() {
    let seeds: u64 = std::env::var("SEEDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(2);
    let steps: usize = std::env::var("STEPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(12);
    let first: u64 = std::env::var("FIRST")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let mut failures = Vec::new();
    for seed in first..first + seeds {
        for (method, lots) in [
            (StockMethod::Fifo, false),
            (StockMethod::Average, false),
            (StockMethod::Lifo, false),
            (StockMethod::Fifo, true),
            (StockMethod::Average, true),
            (StockMethod::Lifo, true),
            (StockMethod::Manual, false),
            (StockMethod::Manual, true),
        ] {
            for ahead in [false, true] {
                if let Err(problem) = run(seed, method, lots, ahead, steps, 3) {
                    let head: String = problem.lines().next().unwrap_or("").to_owned();
                    eprintln!("{method:?} lots {lots} ahead {ahead}: {head}");
                    failures.push((seed, method, problem));
                }
            }
        }
    }
    if let Some((_, method, problem)) = failures.iter().min_by_key(|f| f.2.lines().count()) {
        panic!(
            "{} failures; shortest ({method:?}):\n{problem}",
            failures.len()
        );
    }
}
