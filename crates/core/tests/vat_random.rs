//! Random documents of every type, payments and devalidations. Each month the VAT journals,
//! return 300 and the balances of 4426, 4427 and 4428 must agree.
//!
//! The normal run takes a few seeds. For more: `SEEDS=200 cargo test --test vat_random`.
//! `FIRST` and `STEPS` choose the first seed and the documents of a month, `SHOW` prints them.
#![allow(clippy::unwrap_used, dead_code)]

mod common;

use common::fiscal::partner;
use common::{books, day, header, sym, user};
use libreconta_core::document::{Deductibility, Direction, DocumentHeader, NewLine};
use libreconta_core::ledger::Ledger;
use libreconta_core::money::Money;
use libreconta_core::partner::PartnerKind;
use libreconta_core::treasury::NewPayment;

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

fn turnover(ledger: &Ledger, account: &str, from: &str, to: &str, debit_side: bool) -> Money {
    let mut sum = Money::ZERO;
    for e in ledger.entries(day(from), day(to)).unwrap() {
        if e.debit.belongs_to(account) {
            sum += if debit_side { e.amount } else { -e.amount };
        }
        if e.credit.belongs_to(account) {
            sum += if debit_side { -e.amount } else { e.amount };
        }
    }
    sum
}

fn bani(text: &str) -> Money {
    text.parse().unwrap()
}

fn run(seed: u64, steps: usize) -> Result<(), String> {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut ledger = books();
    let suppliers = [
        partner(
            &mut ledger,
            PartnerKind::Supplier,
            "FURNIZOR RO",
            "RO1235",
            "RO",
        ),
        partner(
            &mut ledger,
            PartnerKind::Supplier,
            "NEPLATITOR",
            "1243",
            "RO",
        ),
        partner(
            &mut ledger,
            PartnerKind::Supplier,
            "LIEFERANT",
            "DE136695976",
            "DE",
        ),
        partner(&mut ledger, PartnerKind::Supplier, "US INC", "", "US"),
    ];
    let customers = [
        partner(
            &mut ledger,
            PartnerKind::Customer,
            "CLIENT RO",
            "RO1243",
            "RO",
        ),
        partner(&mut ledger, PartnerKind::Customer, "POPESCU", "", "RO"),
        partner(
            &mut ledger,
            PartnerKind::Customer,
            "CLIENT SARL",
            "FR40303265045",
            "FR",
        ),
        partner(&mut ledger, PartnerKind::Customer, "US LLC", "", "US"),
    ];
    let mut log: Vec<String> = Vec::new();
    let mut open: Vec<(i64, Direction, String)> = Vec::new();
    let mut number = 0;
    for month in 1..=3u32 {
        let last = if month == 2 { 28 } else { 31 };
        let from = format!("2026-{month:02}-01");
        let to = format!("2026-{month:02}-{last:02}");
        for _ in 0..steps {
            let date = format!("2026-{month:02}-{:02}", 1 + rng.below(last));
            match rng.below(10) {
                0..=6 => {
                    let direction = rng.pick(&[Direction::In, Direction::Out]);
                    let kinds: &[&str] = match direction {
                        Direction::In => &[
                            "", "", "", "B", "C", "T", "e", "U", "H", "O", "Z", "R", "M", "L", "P",
                            "I", "A", "n",
                        ],
                        Direction::Out => &[
                            "", "", "", "B", "C", "f", "T", "e", "S", "D", "d", "U", "H", "n", "M",
                            "L", "A",
                        ],
                    };
                    let kind = rng.pick(kinds);
                    let at = rng.below(4) as usize;
                    let who = match direction {
                        Direction::In => suppliers[at],
                        Direction::Out => customers[at],
                    };
                    let cash_vat = kind != "T" && rng.below(4) == 0;
                    number += 1;
                    let head = DocumentHeader {
                        kind: kind.into(),
                        cash_vat,
                        ..header(direction, &format!("{number}"), who, &date)
                    };
                    let id = match ledger.save_document(&user(), None, &head) {
                        Ok(d) => d.id,
                        Err(e) => {
                            log.push(format!("refused header {direction:?} {kind} {e}"));
                            continue;
                        }
                    };
                    let mut text = format!(
                        "{direction:?} id {id} type '{kind}' partner#{at} {date} cash_vat {cash_vat}:"
                    );
                    let lines = 1 + rng.below(3);
                    let storno = rng.below(8) == 0;
                    for _ in 0..lines {
                        let rate = rng.pick(&["21", "21", "11", "9", "0", "19", "5"]);
                        let account = match direction {
                            Direction::In => rng.pick(&["371", "628", "6022", "302"]),
                            Direction::Out => rng.pick(&["707", "704"]),
                        };
                        let quantity = if storno { "-1" } else { "1" };
                        let price = format!("{}.{:02}", 10 + rng.below(900), rng.below(100));
                        let deductibility = if direction == Direction::In {
                            rng.pick(&[
                                Deductibility::Full,
                                Deductibility::Full,
                                Deductibility::Half,
                                Deductibility::NonDeductible,
                            ])
                        } else {
                            Deductibility::Full
                        };
                        let line = NewLine {
                            name: "X".into(),
                            rate: Some(rate.parse().unwrap()),
                            quantity: quantity.parse().unwrap(),
                            price: price.parse().unwrap(),
                            account: Some(sym(account)),
                            deductibility,
                            ..NewLine::default()
                        };
                        text += &format!(
                            " [{quantity} x {price} @{rate}% {account} {deductibility:?}]"
                        );
                        if let Err(e) = ledger.save_line(&user(), id, None, &line) {
                            text += &format!(" LINE REFUSED {e}");
                        }
                    }
                    match ledger.validate_documents(&user(), &[id]) {
                        Ok(_) => {
                            open.push((id, direction, date.clone()));
                        }
                        Err(e) => {
                            text += &format!(" REFUSED {}", e.to_string().replace('\n', " "));
                            ledger.delete_document(&user(), id).unwrap();
                        }
                    }
                    log.push(text);
                }
                7..=8 => {
                    // Pay a part or all of an open document.
                    if open.is_empty() {
                        continue;
                    }
                    let (id, _direction, issued) =
                        open[rng.below(open.len() as u64) as usize].clone();
                    let document = ledger.document(id).unwrap();
                    if document.unpaid.bani() <= 0 {
                        continue;
                    }
                    let whole = rng.below(2) == 0;
                    let amount = if whole {
                        document.unpaid
                    } else {
                        Money::from_bani(document.unpaid.bani() * (1 + rng.below(8) as i64) / 10)
                    };
                    if amount.is_zero() {
                        continue;
                    }
                    let date = if issued.as_str() > date.as_str() {
                        issued.clone()
                    } else {
                        date.clone()
                    };
                    let pay = NewPayment {
                        date: day(&date),
                        account: sym("5121"),
                        amount,
                        number: "OP".into(),
                    };
                    match ledger.pay(&user(), id, &pay) {
                        Ok(()) => log.push(format!("pay id {id} {amount} on {date}")),
                        Err(e) => log.push(format!("pay id {id} {amount} on {date} REFUSED {e}")),
                    }
                }
                _ => {
                    // Devalidate a document of the open month and validate it again or not.
                    let this: Vec<&(i64, Direction, String)> = open
                        .iter()
                        .filter(|o| o.2.as_str() >= from.as_str())
                        .collect();
                    if this.is_empty() {
                        continue;
                    }
                    let id = this[rng.below(this.len() as u64) as usize].0;
                    let keep = rng.below(2) == 0;
                    match ledger.devalidate_document(&user(), id, keep) {
                        Ok(()) => {
                            let again = rng.below(3) != 0;
                            let mut done = String::new();
                            if again {
                                if let Err(e) = ledger.validate_documents(&user(), &[id]) {
                                    done = format!(
                                        " revalidation REFUSED {}",
                                        e.to_string().replace('\n', " ")
                                    );
                                    open.retain(|o| o.0 != id);
                                }
                            } else {
                                open.retain(|o| o.0 != id);
                            }
                            log.push(format!(
                                "devalidate id {id} delete payments {keep} again {again}{done}"
                            ));
                        }
                        Err(e) => log.push(format!("devalidate id {id} REFUSED {e}")),
                    }
                }
            }
        }
        // The journals against the books of the month.
        let purchases = ledger
            .vat_journal(Direction::In, day(&from), day(&to))
            .map_err(|e| e.to_string())?;
        let sales = ledger
            .vat_journal(Direction::Out, day(&from), day(&to))
            .map_err(|e| e.to_string())?;
        let mut deducted = Money::ZERO;
        let mut reverse = Money::ZERO;
        let mut unpaid_in = Money::ZERO;
        for row in &purchases.rows {
            let counted = row.paid.unwrap_or(row.amounts);
            deducted += counted.vat - row.nondeductible;
            // A self-billed purchase from the Union is reverse charged too.
            if row.kind == "T"
                || row.kind == "L" && ["11-12", "AIC servicii"].contains(&row.reference)
            {
                reverse += row.amounts.vat;
            }
            if let Some(unpaid) = row.unpaid {
                unpaid_in += match row.deductibility {
                    Deductibility::Full => unpaid.vat,
                    Deductibility::Half => Money::from_bani(unpaid.vat.bani() / 2),
                    Deductibility::NonDeductible => Money::ZERO,
                };
            }
        }
        let mut collected = reverse;
        let mut unpaid_out = Money::ZERO;
        for row in &sales.rows {
            let counted = row.paid.unwrap_or(row.amounts);
            collected += counted.vat;
            if let Some(unpaid) = row.unpaid {
                unpaid_out += unpaid.vat;
            }
        }
        let book_deducted = turnover(&ledger, "4426", &from, &to, true);
        let book_collected = turnover(&ledger, "4427", &from, &to, false);
        let tp = turnover(&ledger, "4428.TP", "2026-01-01", &to, true);
        let ti = turnover(&ledger, "4428.TI", "2026-01-01", &to, false);
        let mut problems = Vec::new();
        if deducted != book_deducted {
            problems.push(format!(
                "purchase journal deductible VAT {deducted}, 4426 {book_deducted}"
            ));
        }
        if collected != book_collected {
            problems.push(format!(
                "sales journal VAT {collected}, 4427 {book_collected}"
            ));
        }
        if (unpaid_in - tp).abs().bani() > 3 {
            problems.push(format!(
                "purchase journal unpaid cash VAT {unpaid_in}, 4428.TP {tp}"
            ));
        }
        if unpaid_out != ti {
            problems.push(format!(
                "sales journal uncollected cash VAT {unpaid_out}, 4428.TI {ti}"
            ));
        }
        match ledger.vat_return(day(&from), day(&to)) {
            Ok(vat_return) => {
                let cell = |name: &str| {
                    vat_return
                        .rows
                        .iter()
                        .find(|r| r.row == name)
                        .map_or(0, |r| r.vat.unwrap_or(0))
                };
                let lei = |m: Money| m.bani() as f64 / 100.0;
                if (cell("19") as f64 - lei(book_collected)).abs() > 4.0 {
                    problems.push(format!(
                        "D300 row 19 VAT {}, 4427 {book_collected}",
                        cell("19")
                    ));
                }
                if (cell("35") as f64 - lei(book_deducted)).abs() > 4.0 {
                    problems.push(format!(
                        "D300 row 35 VAT {}, 4426 {book_deducted}",
                        cell("35")
                    ));
                }
            }
            Err(e) => log.push(format!("D300 of month {month}: {e}")),
        }
        if !problems.is_empty() {
            return Err(format!(
                "seed {seed} month {month}: {}\n{}",
                problems.join("; "),
                log.join("\n")
            ));
        }
        ledger
            .close_vat(&user(), false)
            .map_err(|e| format!("seed {seed} close vat {e}"))?;
        ledger
            .close_result(&user())
            .map_err(|e| format!("seed {seed} close result {e}"))?;
        ledger
            .close_month(&user())
            .map_err(|e| format!("seed {seed} close month {e}"))?;
        log.push(format!("--- closed month {month}"));
    }
    if std::env::var("SHOW").is_ok() {
        eprintln!("{}", log.join("\n"));
    }
    Ok(())
}

#[test]
fn vat_journals_return_and_books_agree() {
    let seeds: u64 = std::env::var("SEEDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8);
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
        if let Err(problem) = run(seed, steps) {
            eprintln!("{}", problem.lines().next().unwrap_or(""));
            failures.push(problem);
        }
    }
    if let Some(problem) = failures.iter().min_by_key(|f| f.lines().count()) {
        panic!("{} failures; shortest:\n{problem}", failures.len());
    }
}
