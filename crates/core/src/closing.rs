use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::account::{Sides, Symbol};
use crate::catalog::WarehouseKind;
use crate::decimal::{Decimal, divide};
use crate::ledger::{
    Actor, Entry, Header, Interval, Ledger, NewEntry, Side, VatMode, insert_entry, log,
};
use crate::money::Money;
use crate::options::VatAccounts;
use crate::period::Month;
use crate::revaluation::TradeStep;
use crate::stock::{Source, StockKind};
use crate::tax::Turnover;
use crate::{Error, Result};

const VAT_PAYABLE: &str = "4423";
const VAT_RECOVERABLE: &str = "4424";
const VAT_DEDUCTIBLE: &str = "4426";
const VAT_COLLECTED: &str = "4427";

type Pair = (Symbol, Symbol, Money);

/// Entries of a closing step: separate ones, or a compound entry with its single
/// account on the given side.
type Group = (Option<Side>, Vec<NewEntry>);

/// An entry of a closing step, on the last day of the month and with no document.
fn closing_entry(month: Month, explanation: String, (debit, credit, amount): Pair) -> NewEntry {
    NewEntry {
        date: month.last_day(),
        document: String::new(),
        debit,
        credit,
        amount,
        explanation,
        kind: "Închidere".to_owned(),
    }
}

fn closing_text(month: Month) -> String {
    format!("Închidere luna {}", month.title())
}

/// What closes the balance of an account, with the side of the result account.
fn closing_pair(account: Symbol, result: Symbol, net: Money) -> (Side, Pair) {
    if net.is_negative() {
        (Side::Credit, (account, result, -net))
    } else {
        (Side::Debit, (result, account, net))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    /// The entries of the stock movements of quantity-value warehouses.
    Stock,
    /// The discharge of the goods sold from global-value warehouses.
    Discharge,
    Vat,
    /// The monthly depreciation of the fixed assets.
    Depreciation,
    /// The profit tax, or the micro income tax, of the quarter.
    Tax,
    Result,
    Month,
}

impl Step {
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Step::Stock => "stock",
            Step::Discharge => "discharge",
            Step::Vat => "vat",
            Step::Depreciation => "depreciation",
            Step::Tax => "tax",
            Step::Result => "result",
            Step::Month => "month",
        }
    }

    pub(crate) fn from_code(code: &str) -> Option<Step> {
        [
            Step::Stock,
            Step::Discharge,
            Step::Vat,
            Step::Depreciation,
            Step::Tax,
            Step::Result,
            Step::Month,
        ]
        .into_iter()
        .find(|step| step.code() == code)
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Step::Stock => "Înregistrare operații contabile aferente stocurilor",
            Step::Discharge => "Descărcare mărfuri vândute (global-valoric)",
            Step::Vat => "Închidere TVA",
            Step::Depreciation => "Înregistrare amortizare imobilizări",
            Step::Tax => "Impozit pe profit / venit",
            Step::Result => "Închidere conturi de cheltuieli și venituri",
            Step::Month => "Închidere lună",
        }
    }
}

/// The K computation of the goods sold from global-value warehouses in a month.
#[derive(Debug, Clone, Serialize)]
pub struct Discharge {
    pub warehouses: String,
    pub initial_378: Money,
    pub credit_378: Money,
    pub initial_371: Money,
    pub debit_371: Money,
    pub initial_4428: Money,
    pub credit_4428: Money,
    pub coefficient: String,
    /// Credit turnover of the income account in the month.
    pub sales: Money,
    pub markup: Money,
    pub vat: Money,
    pub cost: Money,
    /// The first day of the turnovers: of the year when they are cumulated, or of the month.
    pub since: NaiveDate,
    /// Balance of the stock account before the month.
    #[serde(skip)]
    opening: Money,
    /// Its balance before the discharge, and `Sold final 371` after it.
    #[serde(skip)]
    closing: Money,
    pub left_371: Money,
    /// Stock, markup, deferred VAT, cost and income.
    pub accounts: [Symbol; 5],
}

#[derive(Debug, Clone, Serialize)]
pub struct ClosingState {
    /// The first month that is still open.
    pub month: Month,
    pub stock_done: bool,
    pub discharge_done: bool,
    /// There are warehouses of the kind that the step is about.
    pub stock_due: bool,
    pub discharge_due: bool,
    pub vat_done: bool,
    pub depreciation_done: bool,
    pub tax_done: bool,
    pub result_done: bool,
    /// Some fixed asset still has something to depreciate.
    pub depreciation_due: bool,
    /// The settings ask for this step before the month can be closed.
    pub vat_due: bool,
    pub result_due: bool,
    /// Amount of payable VAT that can be offset against recoverable VAT.
    pub vat_offset: Money,
    pub last_closed: Option<Month>,
}

/// A step of a month that is over, with the entries that it made.
#[derive(Debug, Clone, Serialize)]
pub struct ClosedStep {
    pub label: &'static str,
    pub done: bool,
    pub entries: Vec<Entry>,
}

/// What the closing screen shows of a month that is over. Nothing in it can be changed
/// without undoing the closing first.
#[derive(Debug, Clone, Serialize)]
pub struct ClosedMonth {
    pub month: Month,
    pub steps: Vec<ClosedStep>,
    pub turnover: Turnover,
}

impl Ledger {
    /// The steps of a closed month, in the order in which they are made. Those that the
    /// month did not need stand there as not done.
    pub fn closed_month(&self, month: Month) -> Result<ClosedMonth> {
        if month < self.require_start()? || month >= self.current_month()? {
            return Err(Error::InvalidPeriod);
        }
        let own = |step: Step| -> Result<ClosedStep> {
            Ok(ClosedStep {
                label: step.label(),
                done: self.step_id(month, step)?.is_some(),
                entries: self.step_entries_of(month, step)?,
            })
        };
        let trade = |step: TradeStep| -> Result<ClosedStep> {
            Ok(ClosedStep {
                label: step.label(),
                done: self.trade_step_done(month, step)?,
                entries: self.trade_step_entries_of(month, step)?,
            })
        };
        let mut steps = vec![
            own(Step::Stock)?,
            own(Step::Discharge)?,
            own(Step::Vat)?,
            trade(TradeStep::Deferral)?,
            trade(TradeStep::Revaluation)?,
            own(Step::Depreciation)?,
        ];
        if month.is_quarter_end() {
            steps.push(own(Step::Tax)?);
        }
        steps.push(own(Step::Result)?);
        Ok(ClosedMonth {
            month,
            steps,
            turnover: self.closing_turnover_of(month)?,
        })
    }

    pub fn current_month(&self) -> Result<Month> {
        let start = self.require_start()?;
        Ok(self.closed_through()?.map_or(start, Month::next))
    }

    pub fn closing_state(&self) -> Result<ClosingState> {
        let month = self.current_month()?;
        let settings = self.settings()?;
        let warehouses = self.warehouses()?;
        let has = |kind| warehouses.iter().any(|w| w.kind == kind);
        Ok(ClosingState {
            month,
            stock_done: self.step_id(month, Step::Stock)?.is_some(),
            discharge_done: self.step_id(month, Step::Discharge)?.is_some(),
            stock_due: has(WarehouseKind::QuantityValue),
            discharge_due: has(WarehouseKind::GlobalValue),
            vat_done: self.step_id(month, Step::Vat)?.is_some(),
            depreciation_done: self.step_id(month, Step::Depreciation)?.is_some(),
            depreciation_due: self.depreciation_expected(month)?,
            tax_done: self.step_id(month, Step::Tax)?.is_some(),
            result_done: self.step_id(month, Step::Result)?.is_some(),
            vat_due: vat_due(settings.vat, month),
            result_due: result_due(settings.result_closing, month),
            vat_offset: if settings.vat == VatMode::None {
                Money::ZERO
            } else {
                self.vat_offset(month)?
            },
            last_closed: self.closed_through()?,
        })
    }

    /// Settles deductible VAT against collected VAT and books the difference as
    /// payable or recoverable. With `offset`, payable VAT is also set against the
    /// recoverable VAT of earlier months.
    pub fn close_vat(&mut self, actor: &Actor, offset: bool) -> Result<Vec<Entry>> {
        self.close_vat_with(actor, offset, false)
    }

    /// As [`Ledger::close_vat`]. With `adjust`, the deferred VAT accounts are first brought
    /// to what the journals still wait for (`rest_tax_vat.rs`).
    pub fn close_vat_with(
        &mut self,
        actor: &Actor,
        offset: bool,
        adjust: bool,
    ) -> Result<Vec<Entry>> {
        let tx = self.write()?;
        let month = self.current_month()?;
        match self.settings()?.vat {
            VatMode::None => return Err(Error::NotVatPayer),
            mode if !vat_due(mode, month) => return Err(Error::QuarterEndOnly),
            _ => {}
        }
        let end = month.last_day();
        let mut collected = Vec::new();
        let mut deductible = Vec::new();
        for (symbol, net) in self.leaf_balances(end, is_vat_account)? {
            if symbol.belongs_to(VAT_COLLECTED) {
                collected.push((symbol, -net));
            } else {
                deductible.push((symbol, net));
            }
        }
        let adjustments = if adjust {
            self.vat_adjustments()?
        } else {
            Vec::new()
        };
        for a in &adjustments {
            // 4426 counts debit less credit, 4427 credit less debit.
            shift(&mut deductible, &a.debit, VAT_DEDUCTIBLE, a.amount);
            shift(&mut deductible, &a.credit, VAT_DEDUCTIBLE, -a.amount);
            shift(&mut collected, &a.credit, VAT_COLLECTED, a.amount);
            shift(&mut collected, &a.debit, VAT_COLLECTED, -a.amount);
        }
        let vat = self.vat_accounts()?;
        let mut pairs = settle_vat(collected, deductible, &vat);
        let covered = self.vat_offset(month)?;
        if offset && !covered.is_zero() {
            pairs.push((vat.payable.clone(), vat.recoverable.clone(), covered));
        }
        let entries = adjustments
            .into_iter()
            .map(|a| {
                let text = format!("Reglare TVA neexigibilă {}", month.title());
                closing_entry(month, text, (a.debit, a.credit, a.amount))
            })
            .chain(pairs.into_iter().map(|pair| {
                // The offset against recoverable VAT has its own explanation.
                let what = if pair.0 == vat.payable && pair.1 == vat.recoverable {
                    "Compensare TVA".to_owned()
                } else {
                    "Închidere TVA luna".to_owned()
                };
                closing_entry(month, format!("{what} {}", month.title()), pair)
            }))
            .collect();
        self.record(tx, actor, month, Step::Vat, vec![(None, entries)])
    }

    /// Moves income and expense balances to the result account, in one compound entry
    /// for the debit balances and one for the credit balances.
    pub fn close_result(&mut self, actor: &Actor) -> Result<Vec<Entry>> {
        let tx = self.write()?;
        let month = self.current_month()?;
        let settings = self.settings()?;
        if !result_due(settings.result_closing, month) {
            return Err(Error::QuarterEndOnly);
        }
        let state = self.closing_state()?;
        for (due, done, step) in [
            (state.stock_due, state.stock_done, Step::Stock),
            (state.discharge_due, state.discharge_done, Step::Discharge),
            (
                state.depreciation_due,
                state.depreciation_done,
                Step::Depreciation,
            ),
        ] {
            if due && !done {
                actor.confirm(format!(
                    "Operația „{}” nu este validată. Închideți conturile de cheltuieli și \
                     venituri fără ea?",
                    step.label()
                ))?;
            }
        }
        self.confirm_trade_steps(actor, month)?;
        if month.is_quarter_end() && !state.tax_done {
            actor.confirm(
                "Impozitul trimestrului nu este înregistrat. Continuați fără el?".to_owned(),
            )?;
        }
        let left = self.leaf_balances(month.last_day(), is_result_account)?;
        self.confirm_unassigned_expenses(actor, month, &left)?;
        let mut results: BTreeMap<Symbol, (Vec<Pair>, Vec<Pair>)> = BTreeMap::new();
        for (symbol, net) in left {
            let result = self.result_account(&symbol)?;
            let (debits, credits) = results.entry(result.clone()).or_default();
            match closing_pair(symbol, result, net) {
                (Side::Debit, pair) => debits.push(pair),
                (Side::Credit, pair) => credits.push(pair),
            }
        }
        let entries = |pairs: Vec<Pair>| {
            pairs
                .into_iter()
                .map(|pair| closing_entry(month, closing_text(month), pair))
                .collect()
        };
        let groups = results.into_values().flat_map(|(debits, credits)| {
            [
                (Some(Side::Debit), entries(debits)),
                (Some(Side::Credit), entries(credits)),
            ]
        });
        self.record(tx, actor, month, Step::Result, groups.collect())
    }

    /// Books the cost of what left the quantity-value warehouses: one entry for each
    /// document and pair of accounts, with the date and number of the document.
    pub fn close_stock(&mut self, actor: &Actor) -> Result<Vec<Entry>> {
        let tx = self.write()?;
        let month = self.current_month()?;
        self.require_open_expenses(month)?;
        self.confirm_open_documents(actor, month)?;
        let mut entries: Vec<NewEntry> = Vec::new();
        let mut keys: Vec<(Source, i64)> = Vec::new();
        let options = self.options()?;
        for posting in self.stock_book(None)?.postings {
            if Month::of(posting.date) != month {
                continue;
            }
            if posting.optional && !options.transfer_entries {
                continue;
            }
            // A scrapping taken over from SAGA C has its entry already: its validation books it.
            if posting.from.0 == Source::Stock(StockKind::Scrap)
                && tx
                    .prepare_cached(
                        "SELECT 1 FROM entry WHERE date = ?1 AND document = ?2 AND debit = ?3
                             AND credit = ?4 AND amount = ?5",
                    )?
                    .exists(params![
                        posting.date,
                        posting.document,
                        posting.debit,
                        posting.credit,
                        posting.amount
                    ])?
            {
                continue;
            }
            // A transfer keeps one entry for each line.
            let transfer = posting.from.0 == Source::Stock(StockKind::Transfer);
            let same = entries.iter_mut().zip(&keys).find(|(e, from)| {
                !transfer
                    && **from == posting.from
                    && (&e.debit, &e.credit) == (&posting.debit, &posting.credit)
                    && e.explanation == posting.explanation
            });
            match same {
                Some((entry, _)) => entry.amount += posting.amount,
                None => {
                    keys.push(posting.from);
                    entries.push(NewEntry {
                        date: posting.date,
                        document: posting.document,
                        debit: posting.debit,
                        credit: posting.credit,
                        amount: posting.amount,
                        explanation: posting.explanation,
                        // What the closing step books is of its own type, as in the reference program.
                        kind: "Închidere".to_owned(),
                    });
                }
            }
        }
        // The entries of a sale keep their document.
        let (mut entries, sales): (Vec<NewEntry>, Vec<Option<i64>>) = entries
            .into_iter()
            .zip(keys)
            .filter(|(entry, _)| !entry.amount.is_zero())
            .map(|(entry, (source, id))| (entry, (source == Source::Sale).then_some(id)))
            .unzip();
        if !options.stock_entries_on_operation_date {
            for entry in &mut entries {
                entry.date = month.last_day();
            }
        }
        entries.extend(self.work_in_progress(month)?);
        let groups = vec![(None, entries)];
        self.record_with(tx, actor, month, Step::Stock, groups, |tx, made| {
            self.keep_holds(tx, month)?;
            for (entry, sale) in made.iter().zip(&sales) {
                if let Some(document) = sale {
                    tx.execute(
                        "INSERT INTO stock_entry_sale VALUES (?1, ?2)",
                        [entry, document],
                    )?;
                }
            }
            Ok(())
        })
    }

    /// Asks before the costs of a month are booked while some of its documents are not
    /// validated, with their number for each screen.
    fn confirm_open_documents(&self, actor: &Actor, month: Month) -> Result<()> {
        let period = params![month.first_day(), month.last_day()];
        let mut open: Vec<(&str, i64)> = Vec::new();
        for (name, direction) in [("Intrări", "in"), ("Ieșiri", "out")] {
            let count = self.conn.query_row(
                "SELECT count(*) FROM document
                 WHERE account IS NULL AND direction = ?1 AND date BETWEEN ?2 AND ?3",
                params![direction, month.first_day(), month.last_day()],
                |r| r.get(0),
            )?;
            open.push((name, count));
        }
        let mut statement = self.conn.prepare(
            "SELECT kind, count(*) FROM stock_doc
             WHERE NOT validated AND date BETWEEN ?1 AND ?2 GROUP BY kind",
        )?;
        let mut kinds = statement.query(period)?;
        while let Some(row) = kinds.next()? {
            open.push((row.get::<_, StockKind>(0)?.label(), row.get(1)?));
        }
        open.retain(|(_, count)| *count > 0);
        if open.is_empty() {
            return Ok(());
        }
        let list: Vec<String> = open
            .iter()
            .map(|(name, count)| format!("{name}: {count}"))
            .collect();
        actor.confirm(format!(
            "Există documente nevalidate în {}:\n{}\nContinuați?",
            month.title(),
            list.join("\n")
        ))
    }

    /// Books one month of depreciation for each fixed asset. With nothing to book the
    /// step is still recorded.
    pub fn close_depreciation(&mut self, actor: &Actor) -> Result<Vec<Entry>> {
        let tx = self.write()?;
        let month = self.current_month()?;
        self.require_open_expenses(month)?;
        let due = self.depreciation_of(month)?;
        let mut assets = Vec::with_capacity(due.len());
        let mut entries = Vec::with_capacity(due.len());
        for (asset, amount) in due {
            let (Some(expense), Some(depreciation)) =
                (asset.expense_account, asset.depreciation_account)
            else {
                return Err(Error::MissingField("Cont amortizare"));
            };
            entries.push(NewEntry {
                kind: "Amortizare".to_owned(),
                ..closing_entry(
                    month,
                    format!("Amort. {}", asset.name),
                    (expense, depreciation, amount),
                )
            });
            assets.push(asset.id);
        }
        let groups = vec![(None, entries)];
        self.record_with(tx, actor, month, Step::Depreciation, groups, |tx, made| {
            for (asset, entry) in assets.iter().zip(made) {
                tx.execute(
                    "INSERT INTO asset_depreciation VALUES (?1, ?2, ?3)",
                    params![asset, month.to_string(), entry],
                )?;
            }
            Ok(())
        })
    }

    /// The computation of the K coefficient of each set of global-value accounts, for the
    /// warehouses that the user sees.
    pub fn discharge_calculation(&self) -> Result<Vec<Discharge>> {
        self.discharge_of(|id| self.sees_warehouse(id))
    }

    fn discharge_of(&self, wanted: impl Fn(i64) -> bool) -> Result<Vec<Discharge>> {
        let month = self.current_month()?;
        let cumulated = self.settings()?.cumulated_markup;
        let sums = self.sums(month.first_day(), month.last_day())?;
        let mut shops: Vec<Discharge> = Vec::new();
        for shop in self.warehouses()? {
            if shop.kind != WarehouseKind::GlobalValue || !wanted(shop.id) {
                continue;
            }
            let own = |symbol: &str| Ok::<_, Error>(shop.analytic(&symbol.parse()?));
            let rate = match shop.vat {
                Some(rate) => rate,
                None => self.default_vat()?,
            };
            let accounts = [
                own("371")?,
                own("378")?,
                own("4428")?,
                own("607")?,
                own("707")?,
            ];
            if let Some(same) = shops.iter_mut().find(|s| s.accounts == accounts) {
                same.warehouses = format!("{}, {}", same.warehouses, shop.name);
                continue;
            }
            // Opening balance and turnover: of the year when cumulated, or else of the month.
            let side = |at: usize| {
                sums.get(&accounts[at]).map_or_else(Default::default, |s| {
                    if cumulated {
                        let year = s.prior + s.current;
                        let turnover = Sides::new(
                            year.debit - s.initial.debit,
                            year.credit - s.initial.credit,
                        );
                        (s.initial.net(), turnover)
                    } else {
                        (s.prior.net(), s.current)
                    }
                })
            };
            let (stock, markup, vat) = (side(0), side(1), side(2));
            let sales = sums
                .get(&accounts[4])
                .map_or(Money::ZERO, |s| s.current.credit);
            let initial_markup = -markup.0;
            let initial_vat = -vat.0;
            let numerator = initial_markup + markup.1.credit;
            let denominator = stock.0 + stock.1.debit - initial_vat - vat.1.credit;
            // The rounded coefficient is what the reference program multiplies by, and what the report shows.
            let coefficient = if denominator.is_zero() {
                Decimal::<6>::from_units(0)
            } else {
                sales_ratio(numerator, denominator)?
            };
            let share = sales.scaled(coefficient.units(), 1_000_000)?;
            let closing = sums
                .get(&accounts[0])
                .map_or(Money::ZERO, |s| (s.prior + s.current).net());
            let opening = sums
                .get(&accounts[0])
                .map_or(Money::ZERO, |s| s.prior.net());
            shops.push(Discharge {
                warehouses: shop.name,
                initial_378: initial_markup,
                credit_378: markup.1.credit,
                initial_371: stock.0,
                debit_371: stock.1.debit,
                initial_4428: initial_vat,
                credit_4428: vat.1.credit,
                coefficient: coefficient.to_string(),
                sales,
                markup: share,
                vat: sales.scaled(rate.units(), 10_000)?,
                cost: sales - share,
                since: if cumulated {
                    NaiveDate::from_ymd_opt(month.year(), 1, 1).ok_or(Error::InvalidPeriod)?
                } else {
                    month.first_day()
                },
                left_371: closing - sales - sales.scaled(rate.units(), 10_000)?,
                opening,
                closing,
                accounts,
            });
        }
        Ok(shops)
    }

    /// Discharges what was sold from global-value warehouses, at the end of the month.
    pub fn close_discharge(&mut self, actor: &Actor) -> Result<Vec<Entry>> {
        let tx = self.write()?;
        let state = self.closing_state()?;
        if state.stock_due && !state.stock_done {
            return Err(Error::StepMissing(Step::Stock.label()));
        }
        let month = state.month;
        self.require_open_expenses(month)?;
        let mut entries = Vec::new();
        // The month is closed for the whole company.
        for shop in self.discharge_of(|_| true)? {
            let [stock, markup, vat, cost, income] = shop.accounts;
            // Shared accounts would bring in the goods of the quantity-value warehouses.
            if state.stock_due && (stock.as_str() == "371" || income.as_str() == "707") {
                return Err(Error::Refused(
                    "Gestiunile global-valorice au nevoie de analitice 371 și 707 proprii când \
                     există și gestiuni cantitativ-valorice",
                ));
            }
            let out = shop.cost + shop.markup + shop.vat;
            if shop.opening.is_negative() || (shop.closing - out).is_negative() {
                return Err(Error::NegativeStockAccount(stock.to_string()));
            }
            for (what, debit, amount) in [
                ("Descărcare mărfuri", cost, shop.cost),
                ("Adaos aferent", markup, shop.markup),
                ("TVA neexigibilă", vat, shop.vat),
            ] {
                if !amount.is_zero() {
                    let text = format!("{what} {} {}", month.title(), shop.warehouses);
                    entries.push(closing_entry(month, text, (debit, stock.clone(), amount)));
                }
            }
        }
        self.record(tx, actor, month, Step::Discharge, vec![(None, entries)])
    }

    /// Locks the current month and moves on to the next one. Entries added after the
    /// closing steps leave open balances, so the user is asked about them.
    pub fn close_month(&mut self, actor: &Actor) -> Result<Month> {
        let tx = self.write()?;
        let state = self.closing_state()?;
        if state.stock_due && !state.stock_done {
            return Err(Error::StepMissing(Step::Stock.label()));
        }
        if state.discharge_due && !state.discharge_done {
            return Err(Error::StepMissing(Step::Discharge.label()));
        }
        if state.vat_due && !state.vat_done {
            return Err(Error::StepMissing(Step::Vat.label()));
        }
        if state.result_due && !state.result_done {
            return Err(Error::StepMissing(Step::Result.label()));
        }
        if state.depreciation_due && !state.depreciation_done {
            return Err(Error::StepMissing(Step::Depreciation.label()));
        }
        if !state.result_due {
            self.confirm_trade_steps(actor, state.month)?;
        }
        let should_be_zero = |s: &Symbol| {
            (state.vat_due && is_vat_account(s)) || (state.result_due && is_result_account(s))
        };
        let left = self.leaf_balances(state.month.last_day(), should_be_zero)?;
        if !left.is_empty() {
            let accounts: Vec<&str> = left.iter().map(|(s, _)| s.as_str()).collect();
            actor.confirm(format!(
                "Au rămas solduri pe conturile {}, înregistrate după validarea operațiilor de \
                 închidere. Închideți luna așa?",
                accounts.join(", ")
            ))?;
        }
        self.record(tx, actor, state.month, Step::Month, Vec::new())?;
        Ok(state.month)
    }

    /// Undoes a step of the current month, or the closing of the last closed month.
    pub fn undo_step(&mut self, actor: &Actor, step: Step) -> Result<Month> {
        let tx = self.write()?;
        let month = if step == Step::Month {
            if !actor.admin {
                return Err(Error::AdminOnly);
            }
            let closed = self.closed_through()?.ok_or(Error::NothingToUndo)?;
            for later in [
                Step::Stock,
                Step::Discharge,
                Step::Vat,
                Step::Depreciation,
                Step::Tax,
                Step::Result,
            ] {
                if self.step_id(closed.next(), later)?.is_some() {
                    return Err(Error::LaterSteps(closed.next().title()));
                }
            }
            let next = closed.next().to_string();
            let mut own = self
                .conn
                .prepare("SELECT 1 FROM trade_step WHERE month = ?1")?;
            if own.exists([&next])? {
                return Err(Error::LaterSteps(closed.next().title()));
            }
            if self.has_trade_step(closed.next())? {
                return Err(Error::LaterSteps(closed.next().title()));
            }
            closed
        } else {
            self.current_month()?
        };
        let id = self.step_id(month, step)?.ok_or(Error::NothingToUndo)?;
        // The stock entries are behind the result, and the discharge behind the stock.
        let after: &[Step] = match step {
            Step::Stock => &[Step::Result, Step::Tax, Step::Discharge],
            Step::Discharge | Step::Depreciation => &[Step::Result, Step::Tax],
            _ => &[],
        };
        for &later in after {
            if self.step_id(month, later)?.is_some() {
                return Err(Error::UndoFirst(later.label()));
            }
        }
        self.confirm_edits_lost(
            actor,
            "SELECT entry FROM closing_entry WHERE step = ?1",
            id,
            step.label(),
        )?;
        // The tax is undone alone, also with the accounts closed.
        let taxes: BTreeSet<Symbol> = match step {
            Step::Tax => {
                let entries = self.step_entries_of(month, step)?;
                entries.into_iter().map(|e| e.debit).collect()
            }
            _ => BTreeSet::new(),
        };
        tx.execute(
            "DELETE FROM entry WHERE id IN (SELECT entry FROM closing_entry WHERE step = ?1)",
            [id],
        )?;
        tx.execute("DELETE FROM closing_step WHERE id = ?1", [id])?;
        for account in &taxes {
            self.close_again(&tx, actor, month, account)?;
        }
        log(
            &tx,
            actor,
            "devalidare",
            &format!("{} {month}", step.label()),
        )?;
        tx.commit()?;
        Ok(month)
    }

    /// Closes one account of expense anew after its tax was booked or taken out, when the
    /// accounts of the month are closed already. The reference program leaves the difference on 691.
    pub(crate) fn close_again(
        &self,
        tx: &Transaction<'_>,
        actor: &Actor,
        month: Month,
        account: &Symbol,
    ) -> Result<()> {
        let Some(step) = self.step_id(month, Step::Result)? else {
            return Ok(());
        };
        let old = self
            .step_entries_of(month, Step::Result)?
            .into_iter()
            .filter(|e| e.debit == *account || e.credit == *account);
        for entry in old {
            self.confirm_edits_lost(
                actor,
                "SELECT id FROM entry WHERE id = ?1",
                entry.id,
                Step::Result.label(),
            )?;
            tx.execute("DELETE FROM entry WHERE id = ?1", [entry.id])?;
        }
        let left = self.leaf_balances(month.last_day(), |s| s == account)?;
        for (symbol, net) in left {
            let result = self.result_account(account)?;
            let (side, pair) = closing_pair(symbol, result.clone(), net);
            // The line goes back into the compound entry of its side.
            let compound = self
                .step_entries_of(month, Step::Result)?
                .into_iter()
                .find(|e| e.header_side == Some(side) && [&e.debit, &e.credit].contains(&&result))
                .and_then(|e| e.compound);
            let entry = closing_entry(month, closing_text(month), pair);
            let header = Header {
                compound,
                side,
                explanation: &entry.explanation,
            };
            let id = insert_entry(tx, &entry, Some(header))?;
            tx.execute("INSERT INTO closing_entry VALUES (?1, ?2)", [step, id])?;
        }
        Ok(())
    }

    /// OMFP 3103/2017 pct. 334: a non-profit person keeps its expenses apart by the kinds of its
    /// activities. Those without a result account of their own close to the one of the settings,
    /// which is asked about once there is more than one kind.
    fn confirm_unassigned_expenses(
        &self,
        actor: &Actor,
        month: Month,
        left: &[(Symbol, Money)],
    ) -> Result<()> {
        if self.options()?.accounting_type != "nonprofit" {
            return Ok(());
        }
        let common = self.settings()?.result_account;
        let mut several = self
            .leaf_balances(month.last_day(), |s| s.synthetic().starts_with("121"))?
            .iter()
            .any(|(symbol, _)| !symbol.belongs_to(common.as_str()));
        let mut unassigned = Vec::new();
        for (symbol, _) in left {
            match self.account(symbol)?.closing_account {
                Some(own) => several |= own != common,
                None if symbol.as_str().starts_with('6') => unassigned.push(symbol.as_str()),
                None => {}
            }
        }
        if several && !unassigned.is_empty() {
            actor.confirm(format!(
                "Cheltuielile {} nu au ales un cont de rezultat și se închid pe {common}. \
                 Repartizați-le pe analitice, pe feluri de activități (OMFP 3103/2017 pct. 334), \
                 și alegeți „Cont închidere c/v” în Plan conturi: 1211 fără scop patrimonial, \
                 1212 cu destinație specială, 1213 economice. Închideți fără repartizare?",
                unassigned.join(", ")
            ))?;
        }
        Ok(())
    }

    /// The account that an account of income or expense is closed to.
    fn result_account(&self, account: &Symbol) -> Result<Symbol> {
        Ok(match self.account(account)?.closing_account {
            Some(own) => own,
            None => self.settings()?.result_account,
        })
    }

    /// The entries that a step generated in the current month.
    pub fn step_entries(&self, step: Step) -> Result<Vec<Entry>> {
        self.step_entries_of(self.current_month()?, step)
    }

    /// The entries that a step generated in a month.
    pub fn step_entries_of(&self, month: Month, step: Step) -> Result<Vec<Entry>> {
        let id = self.step_id(month, step)?;
        let mut statement = self.conn.prepare(
            "SELECT entry.* FROM entry JOIN closing_entry ON entry = entry.id
             WHERE step = ?1 ORDER BY entry.date, entry.id",
        )?;
        let rows = statement.query_map([id], Entry::from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Books a step in the transaction in which its amounts were computed.
    pub(crate) fn record(
        &self,
        tx: Transaction<'_>,
        actor: &Actor,
        month: Month,
        step: Step,
        groups: Vec<Group>,
    ) -> Result<Vec<Entry>> {
        self.record_with(tx, actor, month, step, groups, |_, _| Ok(()))
    }

    /// `link` ties the new entries, in the order given, to what they were made from.
    pub(crate) fn record_with(
        &self,
        tx: Transaction<'_>,
        actor: &Actor,
        month: Month,
        step: Step,
        groups: Vec<Group>,
        link: impl FnOnce(&Transaction<'_>, &[i64]) -> Result<()>,
    ) -> Result<Vec<Entry>> {
        if self.step_id(month, step)?.is_some() {
            return Err(Error::AlreadyValidated(month.title()));
        }
        for entry in groups.iter().flat_map(|(_, entries)| entries) {
            // Only a transfer of articles names one account twice.
            if step == Step::Stock && entry.debit == entry.credit {
                self.account(&entry.debit)?;
            } else {
                self.check_pair(&entry.debit, &entry.credit)?;
            }
        }
        tx.execute(
            "INSERT INTO closing_step (month, step) VALUES (?1, ?2)",
            params![month.to_string(), step.code()],
        )?;
        let step_id = tx.last_insert_rowid();
        let mut made = Vec::new();
        for (side, entries) in groups {
            let mut compound = None;
            for entry in entries {
                let header = side.map(|side| Header {
                    compound,
                    side,
                    explanation: &entry.explanation,
                });
                let id = insert_entry(&tx, &entry, header)?;
                compound.get_or_insert(id);
                tx.execute("INSERT INTO closing_entry VALUES (?1, ?2)", [step_id, id])?;
                made.push(id);
            }
        }
        link(&tx, &made)?;
        log(&tx, actor, "validare", &format!("{} {month}", step.label()))?;
        tx.commit()?;
        self.step_entries(step)
    }

    /// What books expenses comes before the result, so the result is undone first.
    pub(crate) fn require_open_result(&self, month: Month) -> Result<()> {
        match self.step_id(month, Step::Result)? {
            Some(_) => Err(Error::UndoFirst(Step::Result.label())),
            None => Ok(()),
        }
    }

    /// The tax of the quarter counts the expenses, so it is undone before they change too.
    pub(crate) fn require_open_expenses(&self, month: Month) -> Result<()> {
        self.require_open_result(month)?;
        match self.step_id(month, Step::Tax)? {
            Some(_) => Err(Error::UndoFirst(Step::Tax.label())),
            None => Ok(()),
        }
    }

    pub(crate) fn step_id(&self, month: Month, step: Step) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM closing_step WHERE month = ?1 AND step = ?2",
                params![month.to_string(), step.code()],
                |r| r.get(0),
            )
            .optional()?)
    }

    fn net(&self, synthetic: &str, month: Month) -> Result<Money> {
        let balances = self.leaf_balances(month.last_day(), |s| s.belongs_to(synthetic))?;
        Ok(balances.into_iter().map(|(_, net)| net).sum())
    }

    /// Payable VAT that recoverable VAT can cover once this month is settled.
    fn vat_offset(&self, month: Month) -> Result<Money> {
        let unsettled = self.leaf_balances(month.last_day(), is_vat_account)?;
        let due: Money = unsettled.into_iter().map(|(_, net)| -net).sum();
        let payable = -self.net(VAT_PAYABLE, month)? + due.max(Money::ZERO);
        let recoverable = self.net(VAT_RECOVERABLE, month)? + (-due).max(Money::ZERO);
        Ok(payable.min(recoverable).max(Money::ZERO))
    }
}

/// The K coefficient with six decimals.
fn sales_ratio(numerator: Money, denominator: Money) -> Result<Decimal<6>> {
    let sign: i128 = if denominator.is_negative() { -1 } else { 1 };
    let millionths = divide(
        i128::from(numerator.bani()) * 1_000_000 * sign,
        i128::from(denominator.bani()) * sign,
    );
    let millionths = i64::try_from(millionths).map_err(|_| Error::TooLarge)?;
    Ok(Decimal::from_units(millionths))
}

/// Adds to the balance of one account of the list, when it is of the given synthetic.
fn shift(list: &mut Vec<(Symbol, Money)>, symbol: &Symbol, root: &str, amount: Money) {
    if !symbol.belongs_to(root) {
        return;
    }
    match list.iter_mut().find(|(s, _)| s == symbol) {
        Some((_, sum)) => *sum += amount,
        None => list.push((symbol.clone(), amount)),
    }
}

pub(crate) fn is_vat_account(symbol: &Symbol) -> bool {
    symbol.belongs_to(VAT_COLLECTED) || symbol.belongs_to(VAT_DEDUCTIBLE)
}

pub(crate) fn is_result_account(symbol: &Symbol) -> bool {
    symbol.as_str().starts_with(['6', '7'])
}

fn vat_due(mode: VatMode, month: Month) -> bool {
    match mode {
        VatMode::Monthly => true,
        VatMode::Quarterly => month.is_quarter_end(),
        VatMode::None => false,
    }
}

fn result_due(mode: Interval, month: Month) -> bool {
    mode == Interval::Monthly || month.is_quarter_end()
}

/// Pairs collected with deductible VAT. When storno documents leave a contrary
/// balance, every account is settled through the payable account instead.
fn settle_vat(
    mut collected: Vec<(Symbol, Money)>,
    mut deductible: Vec<(Symbol, Money)>,
    vat: &VatAccounts,
) -> Vec<(Symbol, Symbol, Money)> {
    let (payable, recoverable) = (vat.payable.clone(), vat.recoverable.clone());
    let mut pairs = Vec::new();
    let contrary = |list: &[(Symbol, Money)]| list.iter().any(|(_, m)| m.is_negative());
    if contrary(&collected) || contrary(&deductible) {
        let mut due = Money::ZERO;
        for (symbol, amount) in collected {
            due += amount;
            pairs.push((symbol, payable.clone(), amount));
        }
        for (symbol, amount) in deductible {
            due -= amount;
            pairs.push((payable.clone(), symbol, amount));
        }
        if due.is_negative() {
            pairs.push((recoverable, payable, -due));
        }
        return pairs;
    }
    while let (Some((c, c_left)), Some((d, d_left))) = (collected.last_mut(), deductible.last_mut())
    {
        let amount = (*c_left).min(*d_left);
        pairs.push((c.clone(), d.clone(), amount));
        *c_left -= amount;
        *d_left -= amount;
        if c_left.is_zero() {
            collected.pop();
        }
        if d_left.is_zero() {
            deductible.pop();
        }
    }
    pairs.extend(collected.into_iter().map(|(c, m)| (c, payable.clone(), m)));
    pairs.extend(
        deductible
            .into_iter()
            .map(|(d, m)| (recoverable.clone(), d, m)),
    );
    pairs
}
