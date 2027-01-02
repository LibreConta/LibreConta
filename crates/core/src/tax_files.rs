//! The files of declarations 392, 398 and 700, by the structure documents of ANAF
//! (structura_D392_2019_230120.pdf, d398_v1.0.10_structuraXML_04092024.pdf and
//! structura_XML_D700_0126_110326.pdf).

use std::collections::{BTreeMap, HashMap};

use chrono::{Datelike, Days, NaiveDate};
use serde::Deserialize;

use crate::company::{Company, has_valid_control_digit};
use crate::decimal::Percent;
use crate::declaration::{Draft, XmlFile};
use crate::document::Direction;
use crate::fiscal::digits;
use crate::fiscal_change::FiscalChange;
use crate::ledger::Ledger;
use crate::money::Money;
use crate::period::Month;
use crate::xml::Writer;
use crate::{Error, Result};

const OSS_RATES: &str = include_str!("../data/oss-rates.tsv");

/// What the accountant adds to a recorded change for its declaration 700.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Request700 {
    /// The recorded change.
    pub change: i64,
    /// Why: see [`reasons`].
    pub reason: String,
    /// The day of the request.
    pub date: Option<NaiveDate>,
    /// The turnover that the box asks for, and that of the current year, in whole lei.
    pub turnover: Option<i64>,
    pub turnover_now: Option<i64>,
    /// The period of the turnover.
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// The day on which the ceiling was passed, or of the first purchase from the Union.
    pub event: Option<NaiveDate>,
    /// `02` quarterly, `04` yearly, `05` yearly with advances, for the profit tax.
    pub profit_period: String,
}

/// The reasons that declaration 700 has for a change, with their boxes.
pub fn reasons(kind: &str, value: &str) -> &'static [(&'static str, &'static str)] {
    match (kind, value) {
        ("vat", "monthly") => &[
            (
                "union",
                "1.18 Trec de la trimestru la lună după o achiziție intracomunitară",
            ),
            (
                "exceeded",
                "1.5 Mă înregistrez în scopuri de TVA: am depășit plafonul",
            ),
            (
                "option",
                "Mă înregistrez în scopuri de TVA prin opțiune, sub plafon",
            ),
        ],
        ("vat", "quarterly") => &[
            (
                "quarter",
                "1.19 Rămân la trimestru sau revin la el, fără achiziții intracomunitare",
            ),
            (
                "exceeded",
                "1.5 Mă înregistrez în scopuri de TVA: am depășit plafonul",
            ),
            (
                "option",
                "Mă înregistrez în scopuri de TVA prin opțiune, sub plafon",
            ),
        ],
        ("vat", "none") => &[
            ("1", "1.31 Încetarea activității"),
            ("2", "1.32 Numai operațiuni fără drept de deducere"),
            ("3", "1.33 Nu eram obligat și nici nu aveam dreptul"),
            ("4", "1.34 La cerere, sub plafonul de scutire"),
            ("5", "1.35 Au încetat operațiunile cu drept de deducere"),
        ],
        ("cash_vat", "yes") => &[("start", "1.21.1 Aplic sistemul TVA la încasare")],
        ("cash_vat", "no") => &[
            ("exceeded", "1.21.2 Am depășit plafonul"),
            ("renounced", "1.21.2 Renunț, sub plafon"),
        ],
        ("tax", "profit") => &[("profit", "Trec de la impozitul pe venit la cel pe profit")],
        ("tax", "micro") => &[("micro", "Trec de la impozitul pe profit la cel pe venit")],
        _ => &[],
    }
}

fn cut(text: &str, limit: usize) -> String {
    text.trim().chars().take(limit).collect()
}

fn dotted(date: NaiveDate) -> String {
    date.format("%d.%m.%Y").to_string()
}

impl Ledger {
    /// `an` and `luna` are those of the request, not of the change.
    pub fn declaration_700_xml(&self, company: &Company, request: &Request700) -> Result<XmlFile> {
        self.declaration_700_draft(company, request, false)?
            .finished()
    }

    /// For ANAF's form it also says the day of the request, which the XML does not carry.
    pub(crate) fn declaration_700_draft(
        &self,
        company: &Company,
        request: &Request700,
        for_form: bool,
    ) -> Result<Draft> {
        let change = self
            .fiscal_changes()?
            .into_iter()
            .find(|c| c.id == request.change)
            .ok_or(Error::UnknownRecord("Modificarea"))?;
        self.draft_700(company, &change, request, for_form)
    }

    /// For a change that need not be recorded, as the quarter that stays for another year.
    pub(crate) fn draft_700(
        &self,
        company: &Company,
        change: &FiscalChange,
        request: &Request700,
        for_form: bool,
    ) -> Result<Draft> {
        let known = reasons(&change.kind, &change.value);
        let reason = request.reason.as_str();
        if !known.iter().any(|(key, _)| *key == reason) {
            return Err(Error::OutOfRange("Motivul"));
        }
        let mut problems = Vec::new();
        let payer = self.payer(company, &mut problems)?;
        let mut boxes: Vec<(&str, String)> = Vec::new();
        let start = change.effective;
        let mut section = "Bifa_B";
        let mut part = "";
        {
            let mut set = |name: &'static str, value: &str| boxes.push((name, value.to_owned()));
            let mut lei = |value: Option<i64>, what: &str| match value.filter(|v| *v >= 0) {
                Some(value) => value.to_string(),
                None => {
                    problems.push(format!("Completați {what}"));
                    String::new()
                }
            };
            let turnover = |lei: &mut dyn FnMut(Option<i64>, &str) -> String| {
                lei(request.turnover, "cifra de afaceri")
            };
            let mut days = Vec::new();
            let mut day = |date: Option<NaiveDate>, what: &'static str| match date {
                Some(date) => dotted(date),
                None => {
                    days.push(format!("Completați {what}"));
                    String::new()
                }
            };
            match (change.kind.as_str(), reason) {
                ("vat", "union") => {
                    part = "Bifa_B2";
                    let event = request.event.unwrap_or(start);
                    set("Bifa_2b", "1");
                    set("Luna1_2b", &event.month().to_string());
                    set("An1_2b", &event.year().to_string());
                    set("Luna2_2b", &start.month().to_string());
                    set("An2_2b", &start.year().to_string());
                    set("Per1_2b", "01");
                }
                ("vat", "quarter") => {
                    part = "Bifa_B2";
                    set("Bifa_2b", "2");
                    set("CifAf_2b", &turnover(&mut lei));
                    set("Per2_2b", "02");
                }
                ("vat", "exceeded" | "option") => {
                    part = "Bifa_B1";
                    let exceeded = reason == "exceeded";
                    set("Bifa_1b", "2");
                    set("Bifa1_1b", if exceeded { "6" } else { "7" });
                    if exceeded {
                        set("data_1b", &day(request.event, "data depășirii plafonului"));
                    }
                    set("CifAf1_1b", &turnover(&mut lei));
                    set("d_modif_B1", "0");
                    let monthly = change.value == "monthly";
                    set("Per_1b", if monthly { "01" } else { "02" });
                }
                ("vat", cancelled) => {
                    part = "Bifa_B8";
                    set("Bifa_8b", cancelled);
                    if cancelled == "4" {
                        set("CifAf1_8b", &turnover(&mut lei));
                        let now = lei(request.turnover_now, "cifra de afaceri a anului în curs");
                        set("CifAf2_8b", &now);
                    }
                    if matches!(cancelled, "1" | "2" | "5") {
                        set("Data_8b", &dotted(start));
                    }
                }
                ("cash_vat", _) => {
                    part = "Bifa_B4";
                    let names = match reason {
                        "start" => {
                            set("Bifa_4b", "1");
                            set("Bifa1_4b", "1");
                            ["Data1_4b", "Data2_4b", "Data3_4b", "CifAf1_4b"]
                        }
                        "exceeded" => {
                            set("Bifa_4b", "2");
                            set("Bifa2_4b", "1");
                            ["Data4_4b", "Data5_4b", "Data6_4b", "CifAf2_4b"]
                        }
                        _ => {
                            set("Bifa_4b", "2");
                            set("Bifa2_4b", "2");
                            ["Data7_4b", "Data8_4b", "Data9_4b", "CifAf3_4b"]
                        }
                    };
                    set(names[0], &day(request.from, "începutul perioadei"));
                    set(names[1], &day(request.to, "sfârșitul perioadei"));
                    set(names[2], &dotted(start));
                    set(names[3], &turnover(&mut lei));
                }
                (_, direction) => {
                    section = "Bifa_C";
                    set("Bifa_C1", "1");
                    set("Bifa_C2", "1");
                    set("Bifa_1c13", "1");
                    set("d_modif_C1", "0");
                    set("d_dizolv_C1", "0");
                    let before = start - Days::new(1);
                    if direction == "profit" {
                        let period = match request.profit_period.as_str() {
                            chosen @ ("04" | "05") => chosen,
                            _ => "02",
                        };
                        set("Bifa_trecePM", "2");
                        set("Data_1c11", &dotted(start));
                        set("Per_1c13", period);
                        set("Data2_2c", &dotted(before));
                    } else {
                        set("Bifa_trecePM", "1");
                        set("Data_1c12", &dotted(before));
                        set("Data1_2c", &dotted(start));
                    }
                }
            }
            problems.append(&mut days);
        }

        let date = request.date.unwrap_or(start);
        let on = |name: &str| if name == section { "1" } else { "0" }.to_owned();
        let mut head: Vec<(&str, String)> = vec![
            ("xmlns", "mfp:anaf:dgti:d700:declaratie:v4".to_owned()),
            ("an", date.year().to_string()),
            ("luna", date.month().to_string()),
            ("nume_decl", cut(&payer.declarant.last_name, 75)),
            ("pren_decl", cut(&payer.declarant.first_name, 75)),
            ("func_decl", cut(&payer.declarant.function, 50)),
            ("totalPlata_A", "1".to_owned()),
            ("felD", "2".to_owned()),
            ("cif", payer.cui.clone()),
            ("den", payer.name.clone()),
            ("dec_inreg", "010".to_owned()),
            ("Bifa_III", "0".to_owned()),
        ];
        for name in [
            "Bifa_A", "Bifa_B", "Bifa_C", "Bifa_D", "Bifa_E", "Bifa_F", "Bifa_G",
        ] {
            head.push((name, on(name)));
        }
        for name in [
            "Bifa_B1", "Bifa_B2", "Bifa_B3", "Bifa_B4", "Bifa_B5", "Bifa_B6", "Bifa_B7", "Bifa_B8",
        ] {
            head.push((name, if name == part { "1" } else { "0" }.to_owned()));
        }
        head.extend(boxes);
        if for_form {
            head.push(("data1", dotted(date)));
        }
        let mut xml = Writer::new();
        xml.empty("D700", &head);
        let file = XmlFile {
            name: format!("D700_{}_{}.xml", payer.cui, date.format("%Y-%m-%d")),
            xml: xml.finish(),
        };
        Ok(Draft { file, problems })
    }

    /// The turnover for VAT of a period, in whole lei, from the sales journal.
    pub fn vat_turnover(&self, from: NaiveDate, to: NaiveDate) -> Result<i64> {
        let from = from.max(self.require_start()?.first_day());
        if from > to {
            return Ok(0);
        }
        let rows = self.vat_journal(Direction::Out, from, to)?.rows;
        let own = rows.iter().filter(|r| !r.mirrored() && !r.deposit);
        let sum: Money = own.map(|r| r.amounts.base).sum();
        Ok((sum.bani() + 50).div_euclid(100))
    }

    /// The return of the quarter that holds the month. What the user left out stays out.
    pub fn declaration_398_xml(&self, company: &Company, month: Month) -> Result<XmlFile> {
        self.declaration_398_draft(company, month)?.finished()
    }

    pub(crate) fn declaration_398_draft(&self, company: &Company, month: Month) -> Result<Draft> {
        let data = self.declaration_398(month)?;
        let mut problems = Vec::new();
        let payer = self.payer(company, &mut problems)?;
        // State, goods and rate of the supplies made from Romania.
        type Supplies = BTreeMap<(bool, Percent), (Money, Money)>;
        let mut states: BTreeMap<String, Supplies> = BTreeMap::new();
        for line in data.lines.iter().filter(|l| l.included) {
            let (Some(base), Some(vat)) = (line.base_eur, line.vat_eur) else {
                problems.push(format!("Introduceți cursul BCE pentru {}", line.currency));
                continue;
            };
            // ANAF writes Greece as the Commission does.
            let state = if line.country == "GR" {
                "EL"
            } else {
                &line.country
            };
            let sum = states
                .entry(state.to_owned())
                .or_default()
                .entry((!line.service, line.rate))
                .or_default();
            sum.0 += base;
            sum.1 += vat;
        }
        let mut corrections: BTreeMap<(String, i32, u32), Money> = BTreeMap::new();
        for line in data
            .fields
            .get("corrections")
            .iter()
            .flat_map(|t| t.split(';'))
        {
            let words: Vec<&str> = line.split_whitespace().collect();
            match words.as_slice() {
                [] => {}
                [state, quarter, amount] => {
                    let quarter: Month = quarter.parse()?;
                    let amount: Money = amount.replace(',', ".").parse()?;
                    let last = quarter.first_day().month();
                    if state.len() != 2 || !last.is_multiple_of(3) || amount == Money::ZERO {
                        return Err(Error::OutOfRange("Corecții"));
                    }
                    let key = (state.to_uppercase(), quarter.year(), last);
                    *corrections.entry(key).or_default() += amount;
                }
                _ => return Err(Error::OutOfRange("Corecții")),
            }
        }
        // `Cod de înregistrare TVA`, when it is not the tax code of the company.
        let code = match digits(data.fields.get("vat_code").map_or("", String::as_str)) {
            typed if typed.is_empty() => payer.cui.clone(),
            typed => typed,
        };
        if !has_valid_control_digit(&code) {
            problems.push("Codul de înregistrare TVA nu este corect".to_owned());
        }
        let interface = data.fields.get("e_int").is_some_and(|v| v == "1");

        let corrected = |state: &str| -> Money {
            let own = corrections.iter().filter(|((s, _, _), _)| s == state);
            own.map(|(_, amount)| *amount).sum()
        };
        let mut due = Money::ZERO;
        for (state, supplies) in &states {
            let vat: Money = supplies.values().map(|(_, vat)| *vat).sum();
            due += (vat + corrected(state)).max(Money::ZERO);
        }
        for ((state, _, _), amount) in &corrections {
            if !states.contains_key(state) {
                due += (*amount).max(Money::ZERO);
            }
        }
        let nil = states.is_empty() && corrections.is_empty();
        let mut xml = Writer::new();
        xml.open(
            "d398",
            &[
                ("xmlns", "mfp:anaf:dgti:d398:declaratie:v1".to_owned()),
                ("an_r", data.to.year().to_string()),
                ("luna_r", data.to.month().to_string()),
                ("d_rec", "0".to_owned()),
                ("totalPlata_A", if nil { "2" } else { "1" }.to_owned()),
                ("moes_voes_imp", "1".to_owned()),
                ("e_int", u8::from(interface).to_string()),
                ("nil_vat_return", if nil { "1" } else { "0" }.to_owned()),
                ("currency", "EUR".to_owned()),
                ("vat_id_no", format!("RO{code}")),
                ("name", cut(&payer.name, 100)),
                ("grand_total_vat_due", due.to_string()),
            ],
        );
        for (state, supplies) in &states {
            let of = |goods: bool| -> Money {
                let own = supplies.iter().filter(|((g, _), _)| *g == goods);
                own.map(|(_, (_, vat))| *vat).sum()
            };
            let (goods, services) = (of(true), of(false));
            let total = goods + services;
            xml.open(
                "MS",
                &[
                    ("mscon_state", state.clone()),
                    ("grand_total", total.to_string()),
                    ("vat_total_services_msid", services.to_string()),
                    ("vat_total_goods_msid", goods.to_string()),
                    ("vat_total_services_msest", Money::ZERO.to_string()),
                    ("vat_total_goods_msest", Money::ZERO.to_string()),
                    ("due_balance", (total + corrected(state)).to_string()),
                ],
            );
            for ((goods, rate), (base, vat)) in supplies {
                let kind = if is_standard(state, *rate, data.to)? {
                    "1"
                } else {
                    "2"
                };
                xml.empty(
                    "SUPPLY",
                    &[
                        ("trade_type", "1".to_owned()),
                        ("supply_type", if *goods { "1" } else { "2" }.to_owned()),
                        ("vat_rate_type", kind.to_owned()),
                        ("vat_rate", rate.to_string()),
                        ("taxable_amount", base.to_string()),
                        ("vat_amount", vat.to_string()),
                    ],
                );
            }
            xml.close();
        }
        for ((state, year, month), amount) in &corrections {
            xml.empty(
                "CORRECTION",
                &[
                    ("mscon_state_correction", state.clone()),
                    ("vat_return_correction_period", month.to_string()),
                    ("year", year.to_string()),
                    ("vat_amount_correction", amount.to_string()),
                ],
            );
        }
        xml.close();
        let file = XmlFile {
            name: format!("D398_{}_{}.xml", payer.cui, data.to.format("%Y-%m")),
            xml: xml.finish(),
        };
        Ok(Draft { file, problems })
    }

    /// Declaration 392 A or B of the year that is being closed.
    pub fn declaration_392_xml(&self, company: &Company, year: Option<i32>) -> Result<XmlFile> {
        self.declaration_392_draft(company, year, &[])?.finished()
    }

    /// `more` are attributes that only ANAF's form shows.
    pub(crate) fn declaration_392_draft(
        &self,
        company: &Company,
        year: Option<i32>,
        more: &[(&str, &str)],
    ) -> Result<Draft> {
        let data = self.year_values(year)?;
        let mut problems = Vec::new();
        let payer = self.payer(company, &mut problems)?;
        if company.caen.trim().len() != 4 {
            problems.push("Completați codul CAEN (4 cifre) al societății".to_owned());
        }
        // What is not a number stays as it was typed: the XML refuses it, and ANAF's form shows
        // it for what it is.
        let mut values: HashMap<&str, String> = HashMap::new();
        for field in data
            .fields
            .iter()
            .filter(|f| f.key == "turnover" || f.section == "392")
        {
            match field.value.trim() {
                "" => {}
                typed => match typed.replace(' ', "").parse::<i64>() {
                    Ok(number) => {
                        values.insert(field.key, number.to_string());
                    }
                    Err(_) => {
                        problems.push(format!("„{}” nu este un număr întreg", field.label));
                        values.insert(field.key, typed.to_owned());
                    }
                },
            }
        }
        let value = |key: &str| values.get(key).map_or_else(|| "0".to_owned(), Clone::clone);
        let registered = data.form == "392A";
        let mut head = vec![
            ("xmlns", "mfp:anaf:dgti:d392:declaratie:v1".to_owned()),
            ("luna", "12".to_owned()),
            ("an", data.year.to_string()),
            ("d_rec", "0".to_owned()),
            ("tip_AB", if registered { "1" } else { "2" }.to_owned()),
            ("nume_declarant", cut(&payer.declarant.last_name, 75)),
            ("prenume_declarant", cut(&payer.declarant.first_name, 75)),
            ("functia_declarant", cut(&payer.declarant.function, 50)),
            ("totalPlata_A", value("turnover")),
            ("cif", payer.cui.clone()),
            ("cod_CAEN", company.caen.trim().to_owned()),
            ("nume1", payer.name.clone()),
            ("adresa1", payer.address.clone()),
            ("cifra_afaceri", value("turnover")),
            ("val1_L", value("out_payers_base")),
            ("val2_L", value("out_others_base")),
        ];
        head.extend(if registered {
            vec![
                ("tva1_L", value("out_payers_vat")),
                ("tva2_L", value("out_others_vat")),
            ]
        } else {
            vec![
                ("val1_A", value("in_payers_base")),
                ("tva1_A", value("in_payers_vat")),
                ("val2_A", value("in_others_base")),
            ]
        });
        head.extend(
            more.iter()
                .map(|(name, value)| (*name, (*value).to_owned())),
        );
        let mut xml = Writer::new();
        xml.empty("d392", &head);
        let file = XmlFile {
            name: format!("D392_{}_{}-12.xml", payer.cui, data.year),
            xml: xml.finish(),
        };
        Ok(Draft { file, problems })
    }
}

/// Whether a sale to the state has its standard rate. A higher one is a standard one too.
pub(crate) fn is_standard(state: &str, rate: Percent, day: NaiveDate) -> Result<bool> {
    let state = if state == "GR" { "EL" } else { state };
    Ok(standard_rate(state, day)?.is_none_or(|s| rate >= s))
}

fn standard_rate(state: &str, day: NaiveDate) -> Result<Option<Percent>> {
    let mut found = None;
    for line in OSS_RATES.lines().filter(|l| !l.starts_with('#')) {
        let fields: Vec<&str> = line.split('\t').collect();
        if let [code, year, month, rate] = fields.as_slice()
            && *code == state
        {
            let first = (
                year.parse().unwrap_or(i32::MAX),
                month.parse().unwrap_or(12),
            );
            if first <= (day.year(), day.month()) {
                found = Some(rate.parse()?);
            }
        }
    }
    Ok(found)
}
