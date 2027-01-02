//! Declarația 101, the yearly profit tax. Each row has a formula over the turnover of the
//! accounts, the calculation of the last quarter and the tax of declaration 100, which the
//! user can change; he can also write over the amount itself. Schema `mfp:anaf:dgti:d101:declaratie:v10` (structure of
//! 26.01.2026, instructions of OPANAF 206/2025).

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use serde::Serialize;

use crate::company::Company;
use crate::d205::declarant;
use crate::declaration::full_address;
use crate::employee::PAY_LIMIT;
use crate::ledger::{Actor, Ledger, log, put_setting};
use crate::money::Money;
use crate::options::AutoAccounts;
use crate::payroll_setup::Representative;
use crate::period::Month;
use crate::salary::share;
use crate::tax::{Regime, TaxStatement, rate};
use crate::xml::Writer;
use crate::{Error, Result};

/// What fills a row of the form.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fill {
    /// A formula that the user can change, or an amount typed over it.
    Formula,
    /// A part of the row named here, typed by the user (`din care`).
    Part(&'static str),
    /// A sum of other rows, as the form gives it.
    Sum(&'static str),
}
use Fill::{Formula, Part, Sum};

/// The rows of the form: attribute, number, label and what fills it. Parts have standard
/// formulas too, most of them empty.
const ROWS: [(&str, &str, &str, Fill); 83] = [
    ("P1", "1", "Venituri din exploatare", Formula),
    ("P2", "2", "Cheltuieli de exploatare", Formula),
    ("P3", "3", "Rezultat din exploatare", Sum("rd.1 - rd.2")),
    ("P4", "4", "Venituri financiare", Formula),
    ("P5", "5", "Cheltuieli financiare", Formula),
    ("P6", "6", "Rezultat financiar", Sum("rd.4 - rd.5")),
    ("P7", "7", "Rezultat brut", Sum("rd.3 + rd.6")),
    (
        "P8",
        "8",
        "Elemente similare veniturilor, din care:",
        Formula,
    ),
    (
        "P081",
        "8.1",
        "- potrivit art. 46 din Codul fiscal",
        Part("P8"),
    ),
    ("P082", "8.2", "- din alte retratări", Part("P8")),
    (
        "P083",
        "8.3",
        "- din reducerea sau anularea filtrelor prudențiale",
        Part("P8"),
    ),
    (
        "P084",
        "8.4",
        "- potrivit art. 25 alin. (10) din Codul fiscal",
        Part("P8"),
    ),
    (
        "P9",
        "9",
        "Elemente similare cheltuielilor, din care:",
        Formula,
    ),
    ("P091", "9.1", "- din alte retratări", Part("P9")),
    (
        "P10",
        "10",
        "Rezultat după includerea elementelor similare",
        Sum("rd.7 + rd.8 - rd.9"),
    ),
    ("P11", "11", "Amortizare fiscală, din care:", Formula),
    (
        "P111",
        "11.1",
        "- integrală, prevenirea accidentelor de muncă și a bolilor profesionale",
        Part("P11"),
    ),
    (
        "P112",
        "11.2",
        "- integrală, cabinete medicale",
        Part("P11"),
    ),
    (
        "P113",
        "11.3",
        "- integrală, mijloace fixe sub limita stabilită prin hotărâre a Guvernului",
        Part("P11"),
    ),
    (
        "P12",
        "12",
        "Dobânzi și alte costuri echivalente dobânzii, din care:",
        Formula,
    ),
    (
        "P121",
        "12.1",
        "- reportate din anii precedenți (art. 40^2)",
        Part("P12"),
    ),
    (
        "P122",
        "12.2",
        "- incluse în costul unui mijloc fix, deductibile în an",
        Part("P12"),
    ),
    ("P13", "13", "Rezerva legală deductibilă", Formula),
    ("P14", "14", "Provizioane fiscale", Formula),
    ("P15", "15", "Alte sume deductibile, din care:", Formula),
    (
        "P151",
        "15.1",
        "- deduceri suplimentare pentru cercetare-dezvoltare",
        Part("P15"),
    ),
    (
        "P16",
        "16",
        "Total deduceri",
        Sum("rd.11 + rd.12 + rd.13 + rd.14 + rd.15"),
    ),
    (
        "P171",
        "17.1",
        "Dividende de la persoane juridice române",
        Formula,
    ),
    (
        "P172",
        "17.2",
        "Dividende de la persoane juridice din state terțe",
        Formula,
    ),
    (
        "P173",
        "17.3",
        "Dividende de la filiale din Uniunea Europeană",
        Formula,
    ),
    (
        "P17",
        "17",
        "Venituri neimpozabile din dividende",
        Sum("rd.17.1 + rd.17.2 + rd.17.3"),
    ),
    ("P18", "18", "Venituri din titluri de participare", Formula),
    (
        "P19",
        "19",
        "Venituri din lichidarea altor persoane juridice",
        Formula,
    ),
    ("P20", "20", "Alte venituri neimpozabile", Formula),
    (
        "P21",
        "21",
        "Total venituri neimpozabile",
        Sum("rd.17 + rd.18 + rd.19 + rd.20"),
    ),
    (
        "P22",
        "22",
        "Profit / pierdere",
        Sum("rd.10 - rd.16 - rd.21"),
    ),
    ("P23", "23", "Cheltuieli cu impozitul pe profit", Formula),
    (
        "P24",
        "24",
        "Impozit pe profitul sau venitul realizat în străinătate",
        Formula,
    ),
    (
        "P25",
        "25",
        "Dobânzi de întârziere, amenzi, confiscări și penalități",
        Formula,
    ),
    (
        "P26",
        "26",
        "Cheltuieli de protocol peste limita legii",
        Formula,
    ),
    (
        "P27",
        "27",
        "Sponsorizare, mecenat și burse private",
        Formula,
    ),
    ("P28", "28", "Amortizare contabilă", Formula),
    (
        "P29",
        "29",
        "Provizioane, ajustări și rezerve peste limite",
        Formula,
    ),
    (
        "P30",
        "30",
        "Cheltuieli nedeductibile potrivit art. 25 alin. (10)",
        Formula,
    ),
    (
        "P31",
        "31",
        "Dobânzi reportate pentru perioada următoare",
        Formula,
    ),
    (
        "P32",
        "32",
        "Cheltuieli aferente veniturilor neimpozabile",
        Formula,
    ),
    ("P33", "33", "Alte cheltuieli nedeductibile", Formula),
    (
        "P34",
        "34",
        "Total cheltuieli nedeductibile",
        Sum("rd.23 + ... + rd.33"),
    ),
    (
        "P35",
        "35",
        "Total profit impozabil / pierdere fiscală",
        Sum("rd.22 + rd.34"),
    ),
    (
        "P36",
        "36",
        "Pierdere fiscală de reportat pentru perioada următoare",
        Formula,
    ),
    (
        "P37",
        "37",
        "Pierdere fiscală transferată (art. 31 alin. (2))",
        Formula,
    ),
    (
        "P38",
        "38",
        "Pierdere fiscală primită (art. 31 alin. (2))",
        Formula,
    ),
    (
        "P38a",
        "38.1",
        "Profit / pierdere înainte de recuperarea pierderii",
        Sum("rd.35 + rd.36 + rd.37 - rd.38"),
    ),
    (
        "P39",
        "39",
        "Pierdere fiscală de recuperat din anii precedenți",
        Formula,
    ),
    (
        "P39a",
        "39.1",
        "Pierdere fiscală de recuperat în anul curent",
        Sum("cel mult 70% din rd.38.1, în limita rd.39"),
    ),
    (
        "P40",
        "40",
        "Profit impozabil al anului",
        Sum("rd.38.1 - rd.39.1, dacă este pozitiv"),
    ),
    (
        "P40a",
        "40.1",
        "Pierdere fiscală a anului",
        Sum("- rd.38.1, dacă este negativ"),
    ),
    ("P411", "41.1", "Impozit cu cota de 16%", Sum("16% x rd.40")),
    (
        "P412",
        "41.2",
        "Impozit de 5% pe veniturile barurilor de noapte și ale cazinourilor",
        Formula,
    ),
    (
        "P41",
        "41",
        "Total impozit pe profit",
        Sum("rd.41.1 + rd.41.2"),
    ),
    ("P421", "42.1", "Credit fiscal extern", Formula),
    (
        "P422",
        "42.2",
        "Impozit pe profit scutit, din care:",
        Formula,
    ),
    (
        "P4221",
        "42.2.1",
        "- potrivit art. 22 din Codul fiscal",
        Part("P422"),
    ),
    (
        "P4222",
        "42.2.2",
        "- potrivit art. 22^1 din Codul fiscal",
        Part("P422"),
    ),
    (
        "P423",
        "42.3",
        "Scutiri și reduceri de impozit, din care:",
        Formula,
    ),
    (
        "P4231",
        "42.3.1",
        "- potrivit Legii cooperației agricole nr. 566/2004",
        Part("P423"),
    ),
    (
        "P42",
        "42",
        "Total credit fiscal",
        Sum("rd.42.1 + rd.42.2 + rd.42.3"),
    ),
    ("P431", "43.1", "Sponsorizare din anul curent", Formula),
    (
        "P432",
        "43.2",
        "Sponsorizare reportată din perioada precedentă",
        Formula,
    ),
    (
        "P43",
        "43",
        "Sponsorizare, mecenat și burse private în limita legii",
        Sum("rd.43.1 + rd.43.2"),
    ),
    (
        "P43a",
        "43^1",
        "16% din deducerea suplimentară pentru cercetare (OUG 115/2024)",
        Formula,
    ),
    ("P44", "44", "Alte sume care se scad din impozit", Formula),
    ("P45", "45", "Reducere potrivit OUG 153/2020", Formula),
    (
        "P46",
        "46",
        "Impozit pentru comparația cu impozitul minim (art. 18^1 alin. (5))",
        Formula,
    ),
    (
        "P47",
        "47",
        "Impozit minim pe cifra de afaceri (art. 18^1 alin. (5))",
        Formula,
    ),
    (
        "P481",
        "48.1",
        "Impozit pe profit anual datorat",
        Sum("rd.41 - rd.42 - rd.43 - rd.44 - rd.45"),
    ),
    (
        "P482",
        "48.2",
        "Impozit minim anual datorat",
        Sum("rd.47 - rd.42.1 - rd.43.1 - rd.43^1, dacă rd.47 > rd.46"),
    ),
    (
        "P48",
        "48",
        "Impozit anual datorat",
        Sum("rd.48.1 sau rd.48.2"),
    ),
    (
        "P49",
        "49",
        "Impozit stabilit la inspecția fiscală",
        Formula,
    ),
    (
        "P50",
        "50",
        "Impozit declarat prin formularul 100 sau reținut la sursă",
        Formula,
    ),
    (
        "P51",
        "51",
        "Diferență din restituirea sponsorizării",
        Formula,
    ),
    (
        "P52",
        "52",
        "Diferență de impozit datorată",
        Sum("(rd.48 + rd.51) - (rd.49 + rd.50)"),
    ),
    (
        "P53",
        "53",
        "Diferență de impozit de recuperat",
        Sum("(rd.49 + rd.50) - (rd.48 + rd.51)"),
    ),
];

/// Rows that are a part of another one, so the control sum leaves them out.
const PARTS: [&str; 16] = [
    "P171", "P172", "P173", "P38a", "P39a", "P40a", "P411", "P412", "P421", "P422", "P423", "P431",
    "P432", "P43a", "P481", "P482",
];

/// Who pays the tax: the obligation, and what the list on the screen says.
pub const PAYERS: [(u32, &str); 4] = [
    (102, "Instituții de credit"),
    (103, "Persoane juridice române"),
    (104, "Impozit anual (agricultură, organizații nonprofit)"),
    (105, "Persoane juridice străine"),
];

/// Amounts of the tax page that a formula names in brackets.
const NAMED: [&str; 8] = [
    "venituri adaugate",
    "cheltuieli adaugate",
    "rezerva legala",
    "pierdere",
    "sponsorizare",
    "suma dedusa",
    "bonificatie",
    "declaratia 100",
];

#[derive(Debug, Clone, Serialize)]
pub struct D101Row {
    pub key: &'static str,
    pub number: &'static str,
    pub label: &'static str,
    pub value: Money,
    /// Computed from the other rows.
    pub computed: bool,
    /// Written over by the user.
    pub typed: bool,
    /// How the amount is made, and whether the user changed it.
    pub formula: String,
    pub changed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct D101 {
    pub year: i32,
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub due: NaiveDate,
    /// The obligation of the payer, one of [`PAYERS`].
    pub payer: u32,
    pub rows: Vec<D101Row>,
    /// What the user should check by hand.
    pub warnings: Vec<String>,
    /// `Declarație rectificativă`, ticked when the file is made.
    pub rectifying: bool,
}

impl D101 {
    pub fn value(&self, key: &str) -> Money {
        self.rows
            .iter()
            .find(|r| r.key == key)
            .map_or(Money::ZERO, |r| r.value)
    }
}

/// What the formulas are computed from.
struct Sources {
    /// Debit less credit: the turnover of the year for classes 6 and 7, without the entries
    /// that close them, and the last balance for the others.
    net: BTreeMap<String, Money>,
    /// What the tax page takes as non-deductible or non-taxable.
    excluded: BTreeMap<String, Money>,
    named: BTreeMap<&'static str, Money>,
}

/// A term of a formula.
#[derive(Debug, PartialEq, Eq)]
enum Term {
    /// An account with its analytics, and `d`, `c` or `n`.
    Account(String, char),
    Row(&'static str),
    Named(&'static str),
    Number(Money),
}

/// The row that a number names, with or without the points of the form: `17.1` or `171`.
fn row_of(number: &str) -> Option<&'static str> {
    let plain = |n: &str| n.replace('.', "");
    ROWS.iter()
        .find(|r| r.1 == number)
        .or_else(|| ROWS.iter().find(|r| plain(r.1) == plain(number)))
        .map(|r| r.0)
}

fn parse(formula: &str) -> std::result::Result<Vec<(bool, Term)>, String> {
    let mut rest = formula.trim().to_lowercase();
    let mut terms = Vec::new();
    while !rest.is_empty() {
        let negative = rest.starts_with('-');
        if let Some(signed) = rest.strip_prefix(['+', '-']) {
            rest = signed.trim_start().to_owned();
        } else if !terms.is_empty() {
            return Err(format!("lipsește + sau - înainte de „{rest}”"));
        }
        let (term, length) = if let Some(inside) = rest.strip_prefix('(') {
            let end = inside.find(')').ok_or("lipsește paranteza închisă")?;
            let text = &inside[..end];
            let (account, kind) = text
                .split_once(',')
                .map(|(a, k)| (a.trim(), k.trim()))
                .ok_or_else(|| format!("„({text})” se scrie (cont, d), (cont, c) sau (cont, n)"))?;
            let right = account.starts_with(|c: char| ('1'..='7').contains(&c))
                && account
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.');
            let kind = match kind {
                "d" => 'd',
                "c" => 'c',
                "n" if account.starts_with(['6', '7']) => 'n',
                _ => {
                    return Err(format!(
                        "„({text})” se scrie (cont, d), (cont, c) sau (cont, n)"
                    ));
                }
            };
            if !right {
                return Err(format!("„{account}” nu este un cont"));
            }
            (Term::Account(account.to_uppercase(), kind), end + 2)
        } else if let Some(inside) = rest.strip_prefix('[') {
            let end = inside.find(']').ok_or("lipsește paranteza închisă")?;
            let name = inside[..end].trim();
            let known = NAMED.iter().find(|n| **n == name);
            let known = known.ok_or_else(|| format!("„[{name}]” nu este cunoscut"))?;
            (Term::Named(known), end + 2)
        } else {
            let end = rest.find([' ', '+', '-', '(', '[']).unwrap_or(rest.len());
            let word = &rest[..end];
            let number = word
                .strip_prefix("rd.")
                .or_else(|| word.strip_prefix("rd"))
                .or_else(|| word.strip_prefix('r'));
            let term = match number {
                Some(number) => {
                    let key = row_of(number).ok_or_else(|| format!("nu există rândul {number}"))?;
                    let sum = ROWS.iter().any(|r| r.0 == key && matches!(r.3, Sum(_)));
                    if sum {
                        return Err(format!("rândul {number} este un total"));
                    }
                    Term::Row(key)
                }
                None => Term::Number(
                    word.parse()
                        .map_err(|_| format!("„{word}” nu este un cont, un rând sau o sumă"))?,
                ),
            };
            (term, end)
        };
        terms.push((negative, term));
        rest = rest[length..].trim_start().to_owned();
    }
    Ok(terms)
}

impl Sources {
    /// The amount of a formula, before it is rounded. `rows` gives the other rows.
    fn compute(
        &self,
        formula: &str,
        rows: &mut dyn FnMut(&'static str) -> Result<Money>,
    ) -> Result<Money> {
        let mut sum = Money::ZERO;
        for (negative, term) in parse(formula).map_err(Error::Rule)? {
            let amount = match term {
                Term::Number(amount) => amount,
                Term::Row(key) => rows(key)?,
                Term::Named(name) => self.named.get(name).copied().unwrap_or_default(),
                Term::Account(account, 'n') => begun(&self.excluded, &account),
                Term::Account(account, side) => {
                    let net = begun(&self.net, &account);
                    let own = if side == 'd' { net } else { -net };
                    // A balance counts only on its side.
                    if account.starts_with(['6', '7']) {
                        own
                    } else {
                        own.max(Money::ZERO)
                    }
                }
            };
            sum += if negative { -amount } else { amount };
        }
        Ok(sum)
    }
}

fn begun(amounts: &BTreeMap<String, Money>, account: &str) -> Money {
    amounts
        .iter()
        .filter(|(a, _)| a.starts_with(account))
        .map(|(_, m)| *m)
        .sum()
}

/// The standard formulas, from the automatic accounts of the company. What the tax page
/// takes as non-deductible goes to the first row that names its account.
fn standard_formulas(auto: &AutoAccounts) -> BTreeMap<&'static str, String> {
    let mut taken: Vec<String> = vec!["6811".to_owned()];
    let mut row = |accounts: &[&str]| -> String {
        let mut terms = String::new();
        let before = taken.clone();
        for account in accounts.iter().filter(|a| !a.is_empty()) {
            if taken.iter().any(|t| account.starts_with(t.as_str())) {
                continue;
            }
            if !terms.is_empty() {
                terms.push_str(" + ");
            }
            terms.push_str(&format!("({account}, n)"));
            for inner in before.iter().filter(|t| t.starts_with(account)) {
                terms.push_str(&format!(" - ({inner}, n)"));
            }
            taken.push((*account).to_owned());
        }
        terms
    };
    let penalties = row(&["6581"]);
    let protocol = row(&["623", &auto.protocol]);
    let donations = row(&[&auto.donations]);
    let provisions = row(&["6812", "6813", "6814", "686"]);
    // An account that stands inside another one of the list is in it already.
    let mut other = "(6, n)".to_owned();
    for account in &taken {
        if !taken
            .iter()
            .any(|t| t != account && account.starts_with(t.as_str()))
        {
            other.push_str(&format!(" - ({account}, n)"));
        }
    }
    [
        ("P1", "(7, c) - (76, c) - (786, c)".to_owned()),
        ("P2", "(6, d) - (66, d) - (686, d)".to_owned()),
        ("P4", "(76, c) + (786, c)".to_owned()),
        ("P5", "(66, d) + (686, d)".to_owned()),
        ("P8", "[venituri adaugate]".to_owned()),
        ("P9", "[cheltuieli adaugate]".to_owned()),
        ("P11", "(6811, d) - (6811, n)".to_owned()),
        ("P13", "[rezerva legala]".to_owned()),
        ("P171", "(761, n)".to_owned()),
        ("P20", "(7, n) - (761, n)".to_owned()),
        (
            "P23",
            format!("({}, d) + ({}, d)", auto.profit_tax, auto.income_tax),
        ),
        ("P25", penalties),
        ("P26", protocol),
        ("P27", donations),
        ("P28", "(6811, d)".to_owned()),
        ("P29", provisions),
        ("P33", other),
        ("P39", "[pierdere]".to_owned()),
        ("P431", "[sponsorizare]".to_owned()),
        ("P44", "[suma dedusa]".to_owned()),
        ("P45", "[bonificatie]".to_owned()),
        ("P50", "[declaratia 100]".to_owned()),
    ]
    .into()
}

const FORMULAS: &str = "d101.formulas";

/// Whole lei.
fn lei(amount: Money) -> Result<Money> {
    share(amount, 1, 1)
}

impl Ledger {
    /// The year of the declaration: that of the working month when it is December, or the
    /// last year that is over. It is filed when the books are months further.
    fn d101_year(&self, wanted: Option<i32>) -> Result<i32> {
        let current = self.current_month()?;
        let year = wanted.unwrap_or(if current.is_year_end() {
            current.year()
        } else {
            current.year() - 1
        });
        let december = Month::new(year, 12)?;
        if december > current || december < self.require_start()? {
            return Err(Error::Refused(
                "Declarația 101 se completează în luna decembrie",
            ));
        }
        if self.regime_booked(december)? != Regime::Profit {
            return Err(Error::Refused(
                "Societatea nu este plătitoare de impozit pe profit",
            ));
        }
        Ok(year)
    }

    fn d101_formulas(&self) -> Result<BTreeMap<String, String>> {
        Ok(match self.setting(FORMULAS)? {
            Some(text) => serde_json::from_str(&text).unwrap_or_default(),
            None => BTreeMap::new(),
        })
    }

    /// Changes the formula of a row; an empty one gives the standard formula back.
    pub fn save_d101_formula(&mut self, actor: &Actor, key: &str, formula: &str) -> Result<()> {
        let row = ROWS
            .iter()
            .find(|r| r.0 == key && !matches!(r.3, Sum(_)))
            .ok_or(Error::OutOfRange("Rândul declarației"))?;
        let formula = formula.trim();
        if formula.chars().count() > 2_000 {
            return Err(Error::TooLarge);
        }
        let terms =
            parse(formula).map_err(|e| Error::Rule(format!("Formula rândului {}: {e}", row.1)))?;
        let accounts = self.accounts()?;
        for (_, term) in &terms {
            if let Term::Account(account, _) = term
                && !accounts
                    .iter()
                    .any(|a| a.symbol.as_str().starts_with(account.as_str()))
            {
                return Err(Error::Rule(format!(
                    "Formula rândului {}: contul {account} nu există în planul de conturi",
                    row.1
                )));
            }
        }
        let mut formulas = self.d101_formulas()?;
        let auto = self.auto_accounts()?;
        let standard = standard_formulas(&auto);
        if formula.is_empty() || standard.get(key).is_some_and(|s| s == formula) {
            formulas.remove(key);
        } else {
            formulas.insert(key.to_owned(), formula.to_owned());
        }
        circles(&standard, &formulas)?;
        let text = serde_json::to_string(&formulas).map_err(|_| Error::TooLarge)?;
        let tx = self.write()?;
        put_setting(&tx, FORMULAS, &text)?;
        log(&tx, actor, "formulă D101", &format!("rândul {}", row.1))?;
        tx.commit()?;
        Ok(())
    }

    /// `Actualizare formule`: the standard formulas for every row.
    pub fn reset_d101_formulas(&mut self, actor: &Actor) -> Result<()> {
        let tx = self.write()?;
        if !self.d101_formulas()?.is_empty() {
            actor.confirm(
                "Se renunță la toate formulele schimbate de dvs. în declarația 101. Continuați?"
                    .to_owned(),
            )?;
        }
        tx.execute("DELETE FROM setting WHERE key = ?1", [FORMULAS])?;
        log(&tx, actor, "formule D101", "standard")?;
        tx.commit()?;
        Ok(())
    }

    /// Who pays the profit tax. The obligation of declarations 100 and 101 follows it.
    pub fn save_profit_payer(&mut self, actor: &Actor, payer: u32) -> Result<()> {
        if !PAYERS.iter().any(|p| p.0 == payer) {
            return Err(Error::OutOfRange("Tipul de plătitor"));
        }
        let tx = self.write()?;
        put_setting(&tx, "tax.payer", &payer.to_string())?;
        log(
            &tx,
            actor,
            "tip plătitor impozit pe profit",
            &payer.to_string(),
        )?;
        tx.commit()?;
        Ok(())
    }

    fn d101_typed(&self, year: i32) -> Result<BTreeMap<String, Money>> {
        Ok(match self.setting(&format!("d101.{year}"))? {
            Some(text) => serde_json::from_str(&text).unwrap_or_default(),
            None => BTreeMap::new(),
        })
    }

    /// Keeps the values the user wrote over. An empty map gives the computed ones back.
    pub fn save_d101(&mut self, actor: &Actor, values: &BTreeMap<String, Money>) -> Result<()> {
        self.save_d101_of(actor, None, values)
    }

    pub fn save_d101_of(
        &mut self,
        actor: &Actor,
        year: Option<i32>,
        values: &BTreeMap<String, Money>,
    ) -> Result<()> {
        let year = self.d101_year(year)?;
        for (key, value) in values {
            let editable = ROWS.iter().any(|r| r.0 == key && !matches!(r.3, Sum(_)));
            if !editable {
                return Err(Error::OutOfRange("Rândul declarației"));
            }
            // Only the revenue and expense rows can be negative.
            let signed = matches!(key.as_str(), "P1" | "P2" | "P4" | "P5");
            if value.abs() > PAY_LIMIT
                || value.bani() % 100 != 0
                || (value.is_negative() && !signed)
            {
                return Err(Error::OutOfRange("Sume în lei întregi"));
            }
        }
        let text = serde_json::to_string(values).map_err(|_| Error::TooLarge)?;
        let tx = self.write()?;
        put_setting(&tx, &format!("d101.{year}"), &text)?;
        log(&tx, actor, "declarația 101", &year.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// What the formulas read: the books and the calculation of the last quarter.
    fn d101_sources(&self, year: i32, statement: &TaxStatement) -> Result<Sources> {
        let mut net = self.result_turnover(statement.from, statement.to)?;
        let balances = self.leaf_balances(statement.to, |s| !s.as_str().starts_with(['6', '7']))?;
        net.extend(balances.into_iter().map(|(s, m)| (s.to_string(), m)));
        let mut excluded = BTreeMap::new();
        for r in statement.rows.iter().filter(|r| !r.account.is_empty()) {
            // Row 23 has the tax itself, which its own line of the table shows.
            if !r.tax {
                excluded.insert(r.account.clone(), r.excluded);
            }
        }
        let input = &statement.input;
        let added = |income: bool| -> Money {
            let rows = input.manual.iter().filter(|m| m.income == income);
            rows.map(|m| m.amount).sum()
        };
        Ok(Sources {
            net,
            excluded,
            named: [
                ("venituri adaugate", added(true)),
                ("cheltuieli adaugate", added(false)),
                ("rezerva legala", input.reserve),
                ("pierdere", input.losses),
                ("sponsorizare", statement.sponsorship),
                ("suma dedusa", input.tax_deduction),
                ("bonificatie", input.bonus),
                // What declaration 100 takes for the first three quarters.
                (
                    "declaratia 100",
                    self.profit_declared(year, 3)?.into_iter().sum(),
                ),
            ]
            .into(),
        })
    }

    /// All rows of a year: the formulas, what the user wrote over them and the sums.
    pub(crate) fn d101_values(
        &self,
        year: i32,
        statement: &TaxStatement,
    ) -> Result<BTreeMap<&'static str, Money>> {
        let typed = self.d101_typed(year)?;
        let changed = self.d101_formulas()?;
        let standard = standard_formulas(&self.auto_accounts()?);
        let sources = self.d101_sources(year, statement)?;
        let mut v: BTreeMap<&'static str, Money> = BTreeMap::new();
        for (key, _, _, fill) in ROWS {
            if !matches!(fill, Sum(_)) {
                let value = input_row(key, &typed, &changed, &standard, &sources, 0)?;
                v.insert(key, value);
            }
        }
        // A row is at least what its parts are, unless the user says what it is.
        for (key, _, _, _) in ROWS {
            let parts: Money = ROWS
                .iter()
                .filter(|r| r.3 == Part(key))
                .filter_map(|r| v.get(r.0))
                .copied()
                .sum();
            if !parts.is_zero() && !typed.contains_key(key) {
                let whole = v.entry(key).or_default();
                *whole = (*whole).max(parts);
            }
        }
        let get = |v: &BTreeMap<&str, Money>, key: &str| v.get(key).copied().unwrap_or_default();
        let sum = |v: &BTreeMap<&str, Money>, keys: &[&str]| {
            keys.iter().map(|k| get(v, k)).sum::<Money>()
        };
        let p3 = get(&v, "P1") - get(&v, "P2");
        let p6 = get(&v, "P4") - get(&v, "P5");
        v.insert("P3", p3);
        v.insert("P6", p6);
        v.insert("P7", p3 + p6);
        v.insert("P10", p3 + p6 + get(&v, "P8") - get(&v, "P9"));
        v.insert("P16", sum(&v, &["P11", "P12", "P13", "P14", "P15"]));
        v.insert("P17", sum(&v, &["P171", "P172", "P173"]));
        v.insert("P21", sum(&v, &["P17", "P18", "P19", "P20"]));
        v.insert("P22", get(&v, "P10") - get(&v, "P16") - get(&v, "P21"));
        let nondeductible = [
            "P23", "P24", "P25", "P26", "P27", "P28", "P29", "P30", "P31", "P32", "P33",
        ];
        v.insert("P34", sum(&v, &nondeductible));
        v.insert("P35", get(&v, "P22") + get(&v, "P34"));
        let before = sum(&v, &["P35", "P36", "P37"]) - get(&v, "P38");
        v.insert("P38a", before);
        // Art. 31 (1): earlier losses take at most this much of the profit of the year.
        let limit: i64 = rate("loss_limit", year)?
            .parse()
            .map_err(|_| Error::TooLarge)?;
        let used = share(before.max(Money::ZERO), limit, 100)?.min(get(&v, "P39"));
        v.insert("P39a", used);
        v.insert("P40", (before - used).max(Money::ZERO));
        v.insert("P40a", (-before).max(Money::ZERO));
        let percent: i64 = rate("profit_rate", year)?
            .parse()
            .map_err(|_| Error::TooLarge)?;
        let p411 = share(get(&v, "P40"), percent, 100)?;
        v.insert("P411", p411);
        v.insert("P41", p411 + get(&v, "P412"));
        v.insert("P42", sum(&v, &["P421", "P422", "P423"]));
        v.insert("P43", sum(&v, &["P431", "P432"]));
        let tax = get(&v, "P41") - sum(&v, &["P42", "P43", "P44", "P45"]);
        let tax = tax.max(Money::ZERO);
        // Art. 18^1 (5): above 50 million euro the minimum tax is owed when it is the larger.
        // Row 46 is the tax that it is compared with.
        if !get(&v, "P47").is_zero() && get(&v, "P46").is_zero() {
            v.insert("P46", tax);
        }
        let (own, minimum) = if get(&v, "P47") > get(&v, "P46") {
            let owed = get(&v, "P47") - sum(&v, &["P421", "P431", "P43a"]);
            (Money::ZERO, owed.max(Money::ZERO))
        } else {
            (tax, Money::ZERO)
        };
        v.insert("P481", own);
        v.insert("P482", minimum);
        v.insert("P48", own + minimum);
        let difference = sum(&v, &["P48", "P51"]) - sum(&v, &["P49", "P50"]);
        v.insert("P52", difference.max(Money::ZERO));
        v.insert("P53", (-difference).max(Money::ZERO));
        Ok(v)
    }

    /// `Actualizare date` with what the user wrote over it.
    pub fn declaration_101(&self) -> Result<D101> {
        self.declaration_101_of(None)
    }

    pub fn declaration_101_of(&self, year: Option<i32>) -> Result<D101> {
        let year = self.d101_year(year)?;
        let december = Month::new(year, 12)?;
        let typed = self.d101_typed(year)?;
        let changed = self.d101_formulas()?;
        let standard = standard_formulas(&self.auto_accounts()?);
        let statement = self.tax_statement_of(december)?;
        let v = self.d101_values(year, &statement)?;
        let get = |v: &BTreeMap<&str, Money>, key: &str| v.get(key).copied().unwrap_or_default();

        let month: u32 = rate("d101_due", year)?
            .parse()
            .map_err(|_| Error::TooLarge)?;
        let due = NaiveDate::from_ymd_opt(year + 1, month, 25).ok_or(Error::InvalidPeriod)?;
        let rows = ROWS
            .iter()
            .map(|&(key, number, label, fill)| D101Row {
                key,
                number,
                label,
                value: get(&v, key),
                computed: matches!(fill, Sum(_)),
                typed: typed.contains_key(key),
                formula: match fill {
                    Sum(formula) => formula.to_owned(),
                    _ => changed
                        .get(key)
                        .or_else(|| standard.get(key))
                        .cloned()
                        .unwrap_or_default(),
                },
                changed: changed.contains_key(key),
            })
            .collect();
        let mut warnings = vec![
            "Verificați fișierul cu DUKIntegrator. Impozitul minim pe cifra de afaceri \
             (rândurile 46-47) nu se calculează: completați-l dacă îl datorați."
                .to_owned(),
        ];
        if self.has_revaluation()? {
            warnings.push(
                "Există reevaluări: rezerva din reevaluare dedusă prin amortizare se \
                 impozitează (art. 26 (6)). Completați rândul 8."
                    .to_owned(),
            );
        }
        for (key, number, _, _) in ROWS {
            let parts = || ROWS.iter().filter(move |r| r.3 == Part(key));
            let sum: Money = parts().map(|r| get(&v, r.0)).sum();
            if parts().next().is_some() && sum > get(&v, key) {
                let names: Vec<&str> = parts().map(|r| r.1).collect();
                warnings.push(format!(
                    "Rândul {number} este mai mic decât suma rândurilor {}",
                    names.join(", ")
                ));
            }
        }
        if statement.validated && statement.due != Money::ZERO {
            warnings.push(format!(
                "Impozitul anual din declarație diferă cu {} lei de cel înregistrat în \
                 contabilitate",
                statement.due
            ));
        }
        Ok(D101 {
            payer: self.profit_code()?,
            rectifying: false,
            year,
            from: statement.from,
            to: NaiveDate::from_ymd_opt(year, 12, 31).ok_or(Error::InvalidPeriod)?,
            due,
            rows,
            warnings,
        })
    }
}

/// The amount of a row that is no sum: typed, or by its formula, in whole lei.
fn input_row(
    key: &'static str,
    typed: &BTreeMap<String, Money>,
    changed: &BTreeMap<String, String>,
    standard: &BTreeMap<&'static str, String>,
    sources: &Sources,
    depth: usize,
) -> Result<Money> {
    if let Some(value) = typed.get(key) {
        return Ok(*value);
    }
    let formula = changed.get(key).or_else(|| standard.get(key));
    let Some(formula) = formula.filter(|_| depth < ROWS.len()) else {
        return Ok(Money::ZERO);
    };
    let mut other = |key| input_row(key, typed, changed, standard, sources, depth + 1);
    lei(sources.compute(formula, &mut other)?)
}

/// Refuses a formula that leads back to its own row.
fn circles(
    standard: &BTreeMap<&'static str, String>,
    changed: &BTreeMap<String, String>,
) -> Result<()> {
    let named = |key: &str| -> Vec<&'static str> {
        let formula = changed.get(key).or_else(|| standard.get(key));
        let terms = formula.and_then(|f| parse(f).ok()).unwrap_or_default();
        terms
            .into_iter()
            .filter_map(|(_, term)| match term {
                Term::Row(key) => Some(key),
                _ => None,
            })
            .collect()
    };
    for (start, number, _, _) in ROWS {
        let mut ahead = named(start);
        let mut seen = Vec::new();
        while let Some(key) = ahead.pop() {
            if key == start {
                return Err(Error::Rule(format!(
                    "Formula rândului {number} se întoarce la același rând"
                )));
            }
            if !seen.contains(&key) {
                seen.push(key);
                ahead.extend(named(key));
            }
        }
    }
    Ok(())
}

/// `Nr. de evidență a plății` of declaration 101.
pub(crate) fn evidence_number(payer: u32, year: i32, due: NaiveDate) -> String {
    // 11, the obligation, 01, month and year, the date due, no dissolution, 000.
    let body = format!("11{payer}0112{:02}{}0000", year % 100, due.format("%d%m%y"));
    let check: u32 = body.chars().filter_map(|c| c.to_digit(10)).sum();
    format!("{body}{:02}", check % 100)
}

fn is_part(key: &str) -> bool {
    ROWS.iter().any(|r| r.0 == key && matches!(r.3, Part(_)))
}

fn seldom(key: &str) -> bool {
    is_part(key) || ["P43a", "P46", "P47"].contains(&key)
}

/// The quarter in which the profit tax starts inside the year, after a change from the micro
/// tax; `None` when it is that of the whole year.
fn micro_quarter(d: &D101) -> Result<Option<String>> {
    match (d.from.month0(), d.from.day()) {
        (0, 1) => Ok(None),
        (month, 1) if month % 3 == 0 => Ok(Some((month / 3 + 1).to_string())),
        _ => Err(Error::Refused(
            "Calculul impozitului trebuie să înceapă în prima zi a unui trimestru",
        )),
    }
}

/// The XML of declaration 101.
pub fn declaration_101_xml(
    company: &Company,
    signer: &Representative,
    d: &D101,
) -> Result<Vec<u8>> {
    declarant(company, signer)?;
    if company.caen.trim().len() != 4 {
        return Err(Error::MissingField("Cod CAEN (Configurare societăți)"));
    }
    micro_quarter(d)?;
    Ok(declaration_101_draft(company, signer, d).into_bytes())
}

/// The return also with what its official file would refuse: ANAF's form takes it, and the rest
/// can be typed there.
pub(crate) fn declaration_101_draft(
    company: &Company,
    signer: &Representative,
    d: &D101,
) -> String {
    let address = full_address(company);
    let micro_quarter = micro_quarter(d).unwrap_or_default();
    let lei = |m: Money| (m.bani() / 100).to_string();
    let control: i64 = d
        .rows
        .iter()
        .filter(|r| !PARTS.contains(&r.key) && !is_part(r.key))
        .map(|r| r.value.bani() / 100)
        .sum();
    let year = d.year.to_string();
    let control = control.to_string();
    let due = d.due.format("%d%m%y").to_string();
    let evidence = evidence_number(d.payer, d.year, d.due);
    let payer = d.payer.to_string();
    let start_month = d.from.month().to_string();
    let start = d.from.format("%d.%m.%Y").to_string();
    let end = d.to.format("%d.%m.%Y").to_string();
    let values: Vec<(&str, String)> = d
        .rows
        .iter()
        // The rows that few companies have stand in the file only with an amount.
        .filter(|r| !r.value.is_zero() || !seldom(r.key))
        .map(|r| (r.key, lei(r.value)))
        .collect();
    let mut attributes = vec![
        ("xmlns", "mfp:anaf:dgti:d101:declaratie:v10"),
        ("luna_i", start_month.as_str()),
        ("luna", "12"),
        ("an", year.as_str()),
        ("an_i", year.as_str()),
        ("d_rec", if d.rectifying { "1" } else { "0" }),
        ("d_reg", "0"),
        ("d_anulare", "0"),
        ("d_succ", "0"),
        ("d_alte", "0"),
        ("d_reglem", "0"),
        ("Data_I", start.as_str()),
        ("Data_S", end.as_str()),
        ("cod_obligatie", payer.as_str()),
        ("scadenta", due.as_str()),
        ("cod_bug", "5503XXXXXX"),
        ("nr_evid", evidence.as_str()),
        ("totalPlata_A", control.as_str()),
        ("nume_declar", signer.name.as_str()),
        ("prenume_declar", signer.first_name.as_str()),
        ("functie_declar", signer.function.as_str()),
        ("cif", company.tax_code.as_str()),
        ("caen", company.caen.trim()),
        ("denumire", company.name.as_str()),
        ("adresa", address.as_str()),
    ];
    if let Some(quarter) = micro_quarter.as_ref().filter(|_| d.payer != 102) {
        attributes.push(("trim_micro", quarter.as_str()));
    }
    attributes.extend(values.iter().map(|(k, v)| (*k, v.as_str())));
    let mut xml = Writer::new();
    xml.empty("declaratie101", &attributes);
    xml.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row that ANAF's form has no place for would be lost without a word.
    #[test]
    fn every_row_has_its_field_in_the_form() {
        let layout = include_str!("../data/forms/D101.xml");
        for (key, ..) in ROWS {
            let number = &key[1..];
            let zero = if number.len() == 1 { "0" } else { "" };
            let field = format!("<C1>@{key}</C1></R{zero}{number}>");
            assert!(layout.contains(&field), "{field}");
        }
    }
}
