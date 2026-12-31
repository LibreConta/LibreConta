//! Employees, their leaves, retentions and bonuses, and the payrolls with what was paid.

use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use super::Taking;
use super::lists::county_code;
use super::read::Record;
use crate::decimal::Percent;
use crate::ledger::put_setting;
use crate::money::Money;
use crate::payroll::LineInput;
use crate::payroll_setup::{Predefined, PredefinedKinds};
use crate::period::Month;
use crate::timesheet::SheetRow;
use crate::{Error, Result};

/// The numbers under which the old program keeps the items of `PAY_ITEMS`.
const PAY_ITEMS: [i64; 7] = [-6, -5, -4, -3, -2, -1, 0];
/// And those of the three predefined types of hours.
const HOURS: [i64; 3] = [-3, -2, -1];
/// The names that nobody changed there keep the ones of this program.
const UNCHANGED: [&str; 10] = [
    "ore suplimentare 1",
    "ore suplimentare 2",
    "ore de noapte",
    "indemnizatie cf. oug132",
    "venituri fara contributii",
    "indemnizatie oug30 recuperata",
    "diurna impozabila",
    "depasiri de plan",
    "alte venituri",
    "compensatie co neefectuat",
];

/// The kinds of tickets by a word of their names, and what they are here.
const TICKETS: [(&str, &str); 16] = [
    ("cadouri", "present"),
    ("ajutoare", "aid"),
    ("alte avant", "others"),
    ("educat", "education"),
    ("transport", "transport"),
    ("masa", "meal"),
    ("cadou", "gift"),
    ("vacan", "holiday"),
    ("cres", "nursery"),
    ("cultur", "cultural"),
    ("natur", "benefit"),
    ("mobil", "mobility"),
    ("sport", "sport"),
    ("turis", "tourism"),
    ("hran", "food"),
    ("cazar", "lodging"),
];

/// Lower case and without the Romanian marks, for names that a list chooses from.
fn plain(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'ă' | 'â' => 'a',
            'î' => 'i',
            'ș' | 'ş' => 's',
            'ț' | 'ţ' => 't',
            other => other,
        })
        .collect()
}

fn contract(name: &str) -> &'static str {
    let name = plain(name);
    let has = |part: &str| name.contains(part);
    match () {
        () if has("zilier") => "day_labourer",
        () if has("autor") => "copyright",
        () if has("arend") => "lease",
        () if has("sport") => "sports",
        () if has("asoc") => "association",
        () if has("dministr") => "administrator",
        () if has("colabor") => "collaborator",
        () if has("asimil") || has("alte cat") => "assimilated",
        () => "permanent",
    }
}

/// `Tip plată` of SAGA C names the card of a bank; the program keeps the name of the bank.
fn payment_method(name: &str) -> &str {
    match plain(name).as_str() {
        "card bcr" => "BCR",
        "card cec" => "CEC Bank",
        "card transilvania" => "Banca Transilvania",
        "card raiffeisen" => "Raiffeisen Bank",
        "card brd" => "BRD",
        "card alpha bank" => "Alpha Bank",
        "card unicredit" => "UniCredit Bank",
        "card ing" => "ING Bank",
        "banca romaneasca" => "Exim Banca Românească",
        "otp" => "OTP Bank",
        _ => name,
    }
}

fn leave_kind(name: &str) -> &'static str {
    let name = plain(name);
    let has = |part: &str| name.contains(part);
    match () {
        () if has("oug30") || has("oug 30") => "technical_oug30",
        () if has("tehnic") => "technical",
        () if has("fara plata") => "unpaid",
        () if has("parint") || has("patern") => "parental",
        () if has("crestere") => "child_care",
        () if has("50") => "reduced_50",
        () if has("80") => "reduced_80",
        () if has("suspend") => "suspension",
        () => "annual",
    }
}

fn applied(name: &str) -> &'static str {
    let name = plain(name);
    let has = |part: &str| name.contains(part);
    match () {
        () if has("spor") => "bonuses",
        () if has("lucrat") => "worked",
        () if has("brut") => "gross",
        () if has("net") => "net",
        () => "salary",
    }
}

fn held_from(name: &str) -> &'static str {
    let name = plain(name);
    let has = |part: &str| name.contains(part);
    match () {
        () if has("doar") || has("impozabil") => "base_only",
        () if has("lucrat") => "worked",
        () if has("total") || has("brut") => "gross",
        () if has("calcul") => "taxable",
        () if has("nu se") || has("nimic") => "none",
        () => "net",
    }
}

/// What a payroll line of the old program paid.
#[derive(Default)]
struct Paid {
    norm: i64,
    hours: i64,
    absent: i64,
    unpaid_days: i64,
    leave_hours: i64,
    sick_hours: i64,
    amounts: Vec<(&'static str, Money)>,
    advance: Money,
    salary: Money,
    free: Money,
}

impl Paid {
    fn new(r: &Record) -> Result<Self> {
        let money = |column: &str| r.money(column);
        // The tickets are in the net pay of the old program and not in ours.
        let held = money("RETINERI")?;
        let advance = money("AVANS")?;
        let rest = money("REST_PLATA")?;
        Ok(Paid {
            norm: r.int("NORMA"),
            hours: r.int("LUCRAT"),
            absent: r.int("ABSENTE"),
            unpaid_days: r.int("ABS_CFP"),
            leave_hours: r.int("ORE_CO"),
            sick_hours: r.int("ORE_CM"),
            advance,
            salary: money("SALARIU")?,
            free: money("V_F_CONTR")?,
            amounts: vec![
                ("salary", money("SALARIU")?),
                ("permanent", money("SPOR_PERM")?),
                ("salary_worked", money("BRUT")?),
                ("leave_pay", money("C_ODIHNA")?),
                ("gross", money("BRUT1")?),
                ("cas", money("PENSIE")?),
                ("cass", money("SANATATE")?),
                ("net_income", money("VEN_NET")?),
                ("deduction", money("DED_PERS")?),
                ("base", money("BAZA_CALC")?),
                ("tax", money("IMPOZIT")?),
                ("net", rest + advance + held),
                ("advance", advance),
                ("retained", held),
                ("rest", rest),
                ("cas_difference", money("CAS_DIF")?),
                ("cass_difference", money("CASS_DIF")?),
                ("sick_employer", money("FS")?),
                ("sick_fund", money("ASS")?),
                ("tax_free", money("V_F_CONTR")?),
            ],
        })
    }
}

struct Statement {
    old: i64,
    number: i64,
    month: Month,
    paid_on: NaiveDate,
    hours: i64,
    validated: bool,
}

/// The first payroll that this program can compute; older ones only keep their figures.
fn first_computed() -> Month {
    Month::new(2025, 1).unwrap_or_else(|_| Month::of(NaiveDate::default()))
}

impl Taking<'_> {
    pub(super) fn people(&mut self) -> Result<()> {
        self.bonus_kinds()?;
        self.employees()?;
        self.family_and_leave()?;
        self.pay_kinds()?;
        self.payrolls()?;
        self.timesheets()?;
        self.day_records()?;
        for (doc, code) in std::mem::take(&mut self.holders) {
            if let Some(employee) = self.staff.get(&code) {
                self.tx.execute(
                    "INSERT OR IGNORE INTO stock_doc_employee VALUES (?1, ?2)",
                    [doc, *employee],
                )?;
            }
        }
        Ok(())
    }

    /// The bonuses that somebody has. The old program lists twenty that nobody named.
    fn bonus_kinds(&mut self) -> Result<()> {
        let source = self.source;
        let mut names: BTreeMap<String, (String, i64)> = BTreeMap::new();
        source.read("SPORURI", |r| {
            let code = r.text("COD");
            names.insert(code, (r.text("DENUMIRE"), 0));
            Ok(())
        })?;
        // Whether it counts for leave, stands on the salary for the time worked, and its type.
        let mut rules: HashMap<String, (bool, bool, &'static str)> = HashMap::new();
        let types = crate::bonus::bonus_types();
        let mut on_others = Vec::new();
        source.read("SPORURI_CONF", |r| {
            let (code, name) = (r.text("COD"), r.text("DEN_SPOR"));
            let own = !name.starts_with("Spor ") && !name.starts_with("Clauza");
            if own || names.contains_key(&code) {
                names.insert(code.clone(), (name, r.scaled("PROC", 2)?));
            }
            let kind = plain(&r.text("D_TIP_SPOR"));
            let kind = types
                .iter()
                .find(|(_, name)| !kind.is_empty() && plain(name) == kind)
                .map_or("", |(id, _)| *id);
            let on_worked = r.flag("SAL_AFTL") && !r.flag("SAL_BAZA");
            if names.contains_key(&code) && (1..=20).any(|n| r.flag(&format!("S{n}"))) {
                on_others.push(r.text("DEN_SPOR"));
            }
            rules.insert(code, (r.flag("CO"), on_worked, kind));
            Ok(())
        })?;
        if !on_others.is_empty() {
            self.note(format!(
                "Sporurile {} se aplică în SAGA C și la alte sporuri. Bifați-le în Configurare \
                 salarii, pagina Sporuri permanente",
                on_others.join(", ")
            ));
        }
        for (code, (name, percent)) in names {
            let name = if name.is_empty() { code.clone() } else { name };
            let (in_leave, on_worked, kind) =
                rules.get(&code).copied().unwrap_or((true, false, ""));
            self.tx.execute(
                "INSERT INTO bonus (name, percent, kind) VALUES (?1, ?2, ?3)
                 ON CONFLICT (name) DO UPDATE SET percent = ?2, kind = ?3",
                params![name, percent.max(0), kind],
            )?;
            let id: i64 =
                self.tx
                    .query_row("SELECT id FROM bonus WHERE name = ?1", [&name], |r| {
                        r.get(0)
                    })?;
            self.tx.execute(
                "INSERT OR IGNORE INTO bonus_rule (bonus, amount, on_worked, on_salary, in_leave,
                     mobility)
                 VALUES (?1, 0, ?4, NOT ?4, ?2, ?3)",
                params![id, in_leave, plain(&name).contains("mobilitate"), on_worked,],
            )?;
            self.bonuses.insert(code, id);
        }
        Ok(())
    }

    fn employees(&mut self) -> Result<()> {
        let source = self.source;
        let mut contracts: HashMap<String, usize> = HashMap::new();
        let mut incomplete = 0;
        let count = source.read("SALARIATI", |r| {
            let code = r.text("COD");
            let hired = match (r.date("DATAI"), r.date("D_CONTRACT")) {
                (Some(day), _) | (None, Some(day)) => day,
                _ => {
                    incomplete += 1;
                    return Ok(());
                }
            };
            let country = match r.text("TARA_DOM") {
                name if name.len() == 2 => name,
                _ => "RO".to_owned(),
            };
            let nationality = match r.text("CETATENIE") {
                name if name.is_empty() || plain(&name) == "romania" => "Română".to_owned(),
                name => name,
            };
            // The number is unique here; a contract without one takes the code.
            let mut number = r.text("NR_CONTR");
            if number.is_empty() {
                number.clone_from(&code);
            }
            let same = contracts.entry(number.clone()).or_default();
            *same += 1;
            if *same > 1 {
                number = format!("{number} ({code})");
            }
            let salary_kind = match plain(&r.text("TIP_REM")).as_str() {
                "orar" => "hourly",
                "plan" => "plan",
                _ => "monthly",
            };
            let daily = r.int("ORE_ZI").clamp(0, 8);
            let conditions = match plain(&r.text("CAS_SAL")) {
                name if name.starts_with("deose") => "hard",
                name if name.starts_with("spec") => "special",
                _ => "normal",
            };
            self.tx.execute(
                "INSERT INTO employee (code, name, first_name, work_point, cor_code, job, hired,
                     contract, main_job, daily_hours, monthly_hours, cas_due, leave_days,
                     salary_kind, advance, salary, hourly, cnp, county, city, street,
                     street_number, postal_code, block, staircase, floor, apartment, sector,
                     phone, country, nationality, contract_number, contract_date, health_house,
                     taxed, pensioner, no_cam, no_health, base_is_salary, payment_method, id_card,
                     email, start_hour, end_hour, account_542, last_day, conditions)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                     ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31,
                     ?32, ?33, ?34, ?35, ?36, ?37, ?38, ?39, ?40, ?41, ?42, ?43, ?44, ?45, ?46,
                     ?47)",
                params![
                    code,
                    r.text("NUME"),
                    r.text("PRENUME"),
                    r.text("LOCATIE"),
                    r.text("COR_COD"),
                    r.text("FUNCTIE"),
                    hired,
                    contract(&r.text("TIP")),
                    r.flag("FUNCT_BAZA"),
                    daily,
                    if daily == 0 {
                        r.int("ORE_LUNA").clamp(1, 744)
                    } else {
                        r.int("ORE_LUNA").clamp(0, 744)
                    },
                    !plain(&r.text("CAS_SAL")).starts_with("fara"),
                    r.int("NR_ZILE_CO").clamp(0, 366),
                    salary_kind,
                    r.money("AVANS_P")?.bani().max(0),
                    r.money("SALAR_BRUT")?.bani().max(0),
                    r.money("SAL_ORAR")?.bani().max(0),
                    r.text("CN"),
                    county_code(&r.text("JUDET")),
                    r.text("LOCALITATE"),
                    r.text("STR"),
                    r.text("NR"),
                    r.text("COD_POST"),
                    r.text("BL"),
                    r.text("SC"),
                    r.text("ET"),
                    r.text("AP"),
                    r.text("SECT"),
                    r.text("TEL"),
                    country,
                    nationality,
                    number,
                    r.date("D_CONTRACT"),
                    county_code(&r.text("CASA_S")),
                    !r.flag("IS_NO_IMP"),
                    r.flag("IS_PENS"),
                    r.flag("NO_SAN_SOC") && r.text("TIP") == "Permanent",
                    r.flag("NO_SAN_SAL"),
                    r.flag("BAZA_SAN"),
                    payment_method(&r.text("TIP_PLATA")),
                    r.text("CI"),
                    r.text("EMAIL"),
                    r.text("ORA_INC"),
                    r.text("ORA_SF"),
                    r.flag("IS_CONT"),
                    r.date("DATAL").filter(|last| *last >= hired),
                    conditions,
                ],
            )?;
            let id = self.tx.last_insert_rowid();
            self.tx.execute(
                "UPDATE employee SET id_card_by = ?2, id_card_date = ?3 WHERE id = ?1",
                params![id, r.text("ELIBERAT"), r.date("LADATA")],
            )?;
            self.tx.execute(
                "INSERT INTO employee_detail VALUES (?1, ?2, 0, 0, 0)",
                params![id, r.text("IBAN")],
            )?;
            if let Some(activity) = self.group("activities", &r.text("CATEGORIE"))? {
                self.tx.execute(
                    "INSERT INTO employee_activity VALUES (?1, ?2, 10000)",
                    [id, activity],
                )?;
            }
            let point = r.text("LOCATIE");
            if !point.is_empty() {
                self.tx.execute(
                    "INSERT OR IGNORE INTO work_point (name, tax_code, county, city, address)
                     VALUES (?1, '', '', '', '')",
                    [point],
                )?;
            }
            self.staff.insert(code, id);
            Ok(())
        })?;
        // A salary can be shared between activities, by percent.
        source.read("SAL_GR", |r| {
            let employee = self.staff.get(&r.text("COD")).copied();
            let share = r.scaled("PROC", 2)?;
            let activity = self.group("activities", &r.text("COD_GR"))?;
            if let (Some(employee), Some(activity), 1..=10_000) = (employee, activity, share) {
                self.tx.execute(
                    "INSERT INTO employee_activity VALUES (?1, ?2, ?3)
                     ON CONFLICT (employee, activity) DO UPDATE SET share = ?3",
                    [employee, activity, share],
                )?;
            }
            Ok(())
        })?;
        if incomplete > 0 {
            self.note(format!(
                "{incomplete} salariați fără data angajării nu au fost preluați"
            ));
        }
        self.count("salariați", count - incomplete);
        Ok(())
    }

    fn family_and_leave(&mut self) -> Result<()> {
        let source = self.source;
        let mut positions: HashMap<i64, i64> = HashMap::new();
        let family = source.read("INTRETINUTI", |r| {
            let Some(&employee) = self.staff.get(&r.text("COD")) else {
                return Ok(());
            };
            let position = positions.entry(employee).or_default();
            self.tx.execute(
                "INSERT INTO dependant VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    employee,
                    *position,
                    r.text("NUME"),
                    r.text("PRENUME"),
                    r.text("CNP"),
                    r.date("DATA_IN"),
                    r.date("DATA_SF"),
                    r.flag("SCOLAR"),
                ],
            )?;
            *position += 1;
            Ok(())
        })?;
        self.count("persoane în întreținere", family);
        source.read("SPORURI", |r| {
            let pair = (
                self.staff.get(&r.text("COD_SAL")),
                self.bonuses.get(&r.text("COD")),
            );
            if let (Some(employee), Some(bonus)) = pair {
                self.tx.execute(
                    "INSERT OR IGNORE INTO employee_bonus VALUES (?1, ?2)",
                    [employee, bonus],
                )?;
                let (percent, amount) = (r.scaled("PROCENT", 2)?, r.money("SUMA")?.bani());
                self.tx.execute(
                    "INSERT OR IGNORE INTO employee_bonus_term (employee, bonus, percent, amount)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![
                        employee,
                        bonus,
                        (percent > 0).then_some(percent),
                        (amount > 0 && percent <= 0).then_some(amount)
                    ],
                )?;
            }
            Ok(())
        })?;
        let leaves = source.read("CON_O", |r| {
            let employee = self.staff.get(&r.text("COD_SAL"));
            if let (Some(employee), Some(start)) = (employee, r.date("DATA_I")) {
                self.tx.execute(
                    "INSERT INTO leave (employee, kind, start, stop, note)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        employee,
                        leave_kind(&r.text("DENUMIRE")),
                        start,
                        r.date("DATA_S").unwrap_or(start).max(start),
                        r.text("EXPLICATIE"),
                    ],
                )?;
            }
            Ok(())
        })?;
        self.count("concedii", leaves);
        let sick = self.sick_leaves()?;
        self.count("concedii medicale", sick);
        let held = source.read("RETINERI", |r| {
            let Some(&employee) = self.staff.get(&r.text("COD_SAL")) else {
                return Ok(());
            };
            let month = super::books::month_of(r, "LUNA", "an");
            let start = r
                .date("DATA_I")
                .or_else(|| month.map(|m| m.first_day()))
                .ok_or(Error::MissingField("DATA_I"))?;
            let account = match r.text("CONT") {
                symbol if symbol.is_empty() => None,
                symbol => Some(self.account(&symbol)?),
            };
            self.tx.execute(
                "INSERT INTO retention (employee, name, start, stop, percent, applied, amount,
                     source, account, total)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    employee,
                    r.text("DENUMIRE"),
                    start,
                    r.date("DATA_S"),
                    r.scaled("PROCENT", 2)?.clamp(0, 10_000),
                    applied(&r.text("APLICAT")),
                    r.money("SUMA")?.bani().max(0),
                    held_from(&r.text("SCAZUT")),
                    account,
                    r.money("S_MAX")?.bani().max(0),
                ],
            )?;
            Ok(())
        })?;
        self.count("rețineri", held);
        Ok(())
    }

    fn sick_leaves(&mut self) -> Result<usize> {
        let source = self.source;
        let mut certificates: HashMap<(String, String), i64> = HashMap::new();
        let mut continued = Vec::new();
        let count = source.read("CONCEDII", |r| {
            let employee = self.staff.get(&r.text("COD_SAL"));
            let (Some(employee), Some(start)) = (employee, r.date("DATA_I")) else {
                return Ok(());
            };
            let place = plain(&r.text("LOCUL"));
            let place = match () {
                () if place.contains("spital") => 2,
                () if place.contains("ambulat") => 3,
                () if place.contains("cas") => 4,
                () if place.contains("cex") || place.contains("expert") => 5,
                () => 1,
            };
            let positive = |value: i64| (value > 0).then_some(value);
            let typed = positive(r.int("ZILE_BAZA")).zip(positive(r.scaled("VEN_BAZA", 2)?));
            self.tx.execute(
                "INSERT INTO sick_leave (employee, series, number, granted, code, diagnosis,
                     emergency_code, contagious_code, place, start, stop, percent, base_days,
                     base_income, expert_note, child_cnp, doctor, national_programme)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                     ?17, 0)",
                params![
                    employee,
                    r.text("SERIE"),
                    r.text("NR"),
                    r.date("DATA").unwrap_or(start),
                    r.text("COD_CON"),
                    r.text("COD_DIAG"),
                    r.text("C_URGENTA"),
                    r.text("C_CONTAG"),
                    place,
                    start,
                    r.date("DATA_S").unwrap_or(start).max(start),
                    positive(r.scaled("PROCENT", 0)?).map(|p| p.min(100)),
                    typed.map(|t| t.0),
                    typed.map(|t| t.1),
                    r.text("NR_AVIZ"),
                    r.text("CNP_COPIL"),
                    r.text("MEDIC"),
                ],
            )?;
            let id = self.tx.last_insert_rowid();
            certificates.insert((r.text("SERIE"), r.text("NR")), id);
            let first = (r.text("SERIE_INIT"), r.text("NR_INIT"));
            if !first.1.is_empty() {
                continued.push((id, first));
            }
            let payer = r.text("SUPORTAT");
            if ["FS", "CCI", "FAAMBP"].contains(&payer.as_str()) {
                self.tx
                    .execute("INSERT INTO sick_payer VALUES (?1, ?2)", params![id, payer])?;
            }
            Ok(())
        })?;
        for (id, first) in continued {
            match certificates.get(&first) {
                Some(&known) if known == id => {}
                Some(known) => {
                    self.tx.execute(
                        "UPDATE sick_leave SET initial = ?2 WHERE id = ?1",
                        [id, *known],
                    )?;
                }
                // Paid by another employer, or before these books: only its name is known.
                None => {
                    self.tx.execute(
                        "INSERT INTO sick_initial VALUES (?1, ?2, ?3, NULL)",
                        params![id, first.0, first.1],
                    )?;
                }
            }
        }
        Ok(count)
    }

    fn payrolls(&mut self) -> Result<()> {
        let source = self.source;
        let mut statements = Vec::new();
        source.read("STATE", |r| {
            let month = super::books::month_of(r, "LUNA", "an").ok_or(Error::InvalidPeriod)?;
            statements.push(Statement {
                old: r.int("ID"),
                number: r.text("NR").parse().unwrap_or(0),
                month,
                paid_on: r
                    .date("DATA_PLATA")
                    .unwrap_or_else(|| month.next().first_day()),
                hours: r.int("ORE_LUCRAT"),
                validated: !r.text("VALIDAT").is_empty(),
            });
            Ok(())
        })?;
        statements.sort_by_key(|s| (s.month, s.old));
        let mut lines: HashMap<i64, Vec<(i64, Paid)>> = HashMap::new();
        source.read("CALCULE", |r| {
            if let Some(&employee) = self.staff.get(&r.text("COD")) {
                let paid = Paid::new(r)?;
                lines.entry(r.int("ID")).or_default().push((employee, paid));
            }
            Ok(())
        })?;
        let mut inputs: HashMap<(i64, i64), LineInput> = HashMap::new();
        self.typed_pay(&mut inputs)?;
        let mut taken = BTreeMap::new();
        let mut differing = 0;
        for statement in &statements {
            if taken.insert(statement.month, ()).is_some() {
                self.note(format!(
                    "Luna {} are două state de salarii. Al doilea nu a fost preluat",
                    statement.month
                ));
                continue;
            }
            let own = lines.remove(&statement.old).unwrap_or_default();
            differing += self.payroll(statement, &own, &inputs)?;
        }
        self.count("state de salarii", taken.len());
        if differing > 0 {
            self.note(format!(
                "{differing} linii din statele de salarii au alte sume decât ar calcula programul. \
                 Au rămas cele din SAGA C"
            ));
        }
        self.other_income(&statements)
    }

    /// `Ore suplimentare sau de noapte` and `Prime, depășiri de plan, alte drepturi`: the names,
    /// the percentages and the locks of `Configurare salarii`.
    fn pay_kinds(&mut self) -> Result<()> {
        let source = self.source;
        let mut kinds = PredefinedKinds {
            hours: Default::default(),
            items: Default::default(),
        };
        let mut bases = [true, true, false];
        let percent = |r: &Record| -> Result<Percent> {
            Ok(Percent::from_units(
                r.scaled("PROCENT", 2)?.clamp(0, 100_000),
            ))
        };
        let named = |r: &Record| -> Result<Predefined> {
            Ok(Predefined {
                name: match r.text("DENUMIRE") {
                    name if UNCHANGED.contains(&plain(&name).trim()) => String::new(),
                    name => name.chars().take(100).collect(),
                },
                percent: percent(r)?,
                blocked: r.flag("BLOCAT"),
            })
        };
        let mut without = false;
        source.read("OSUP_C", |r| {
            let on_bonuses = plain(&r.text("APLICAT")).contains("sporuri");
            let kind = named(r)?;
            if let Some(at) = HOURS.iter().position(|c| *c == r.int("COD")) {
                if kind.percent.units() > 0 {
                    let key = ["overtime_1_pay", "overtime_2_pay", "night"][at];
                    put_setting(
                        self.tx,
                        &format!("payroll.{key}"),
                        &kind.percent.to_string(),
                    )?;
                } else {
                    without = true;
                }
                bases[at] = on_bonuses;
                kinds.hours[at] = kind;
            } else if !kind.name.is_empty() {
                let id = self.hour_kind(&kind.name)?;
                self.tx.execute(
                    "UPDATE hour_kind SET percent = ?2, at_night = ?3, blocked = ?4 WHERE id = ?1",
                    params![
                        id,
                        (kind.percent.units() > 0).then_some(kind.percent),
                        r.flag("DE_NOAPTE"),
                        kind.blocked
                    ],
                )?;
                self.tx.execute(
                    "INSERT OR REPLACE INTO rest_hour_base VALUES (?1, ?2)",
                    params![id, on_bonuses],
                )?;
            }
            Ok(())
        })?;
        if without {
            self.note(
                "Procentele orelor suplimentare și de noapte lipsesc în SAGA C. Aici rămân cele \
                 din Codul muncii (175%, 200% și 25%). Le schimbați în Configurare salarii"
                    .to_owned(),
            );
        }
        source.read("PRIME_C", |r| {
            let kind = named(r)?;
            if let Some(at) = PAY_ITEMS.iter().position(|c| *c == r.int("COD")) {
                kinds.items[at] = kind;
            } else if !kind.name.is_empty() {
                self.tx.execute(
                    "INSERT INTO award_kind (name, cas, cass, tax, cam, percent, blocked)
                     VALUES (?1, 1, 1, 1, 1, ?2, ?3)
                     ON CONFLICT (name) DO UPDATE SET percent = ?2, blocked = ?3",
                    params![kind.name, kind.percent, kind.blocked],
                )?;
            }
            Ok(())
        })?;
        let bases: String = bases.map(|on| if on { '1' } else { '0' }).iter().collect();
        put_setting(self.tx, "payroll.bases", &bases)?;
        let kinds = serde_json::to_string(&kinds).map_err(|_| Error::TooLarge)?;
        put_setting(self.tx, "payroll.kinds", &kinds)
    }

    /// The type of hours with this name, which is added when it is missing.
    fn hour_kind(&self, name: &str) -> Result<i64> {
        self.tx.execute(
            "INSERT OR IGNORE INTO hour_kind (name, percent) VALUES (?1, NULL)",
            [name],
        )?;
        let id = "SELECT id FROM hour_kind WHERE name = ?1";
        Ok(self.tx.query_row(id, [name], |r| r.get(0))?)
    }

    /// `Foaie colectivă de prezență`: the sheets of the payrolls that came over, as they were
    /// typed. `Actualizare date` makes a sheet again, after a question.
    fn timesheets(&mut self) -> Result<()> {
        let source = self.source;
        let (mut unread, mut kept) = (0, 0);
        source.read("PONTAJ", |r| {
            let Some(month) = super::books::month_of(r, "LUNA", "an") else {
                return Ok(());
            };
            let Some(&payroll) = self.payroll_ids.get(&month) else {
                return Ok(());
            };
            let employee = self.staff.get(&r.text("COD")).copied();
            let norm: Option<u32> = self
                .tx
                .query_row(
                    "SELECT norm FROM payroll_line WHERE payroll = ?1 AND employee = ?2",
                    params![payroll, employee],
                    |row| row.get(0),
                )
                .optional()?;
            let norm = norm.unwrap_or(8);
            let last = chrono::Datelike::day(&month.last_day());
            let mut days = Vec::new();
            for day in 1..=last {
                let text = r.text(&format!("Z{day}"));
                let mark = crate::timesheet::known_mark(&text, norm);
                unread += usize::from(mark.is_none());
                days.push(mark.unwrap_or_default());
            }
            let hours = |column: &str| u32::try_from(r.int(column).clamp(0, 744)).unwrap_or(0);
            let row = SheetRow {
                id: 0,
                employee,
                code: r.text("COD"),
                name: r.text("NUME"),
                first_name: r.text("PRENUME"),
                job: r.text("FUNCTIE"),
                work_point: r.text("LOCATIE"),
                start_hour: hour_of(&r.text("ORA_INC")),
                end_hour: hour_of(&r.text("ORA_SF")),
                norm: norm.min(24),
                days,
                overtime: (hours("ORE_SUP_1") + hours("ORE_SUP_2")).min(744),
                night: hours("ORE_NOAPTE"),
                typed: true,
            };
            let twice = "SELECT 1 FROM timesheet_row WHERE payroll = ?1 AND employee = ?2";
            if !self
                .tx
                .prepare_cached(twice)?
                .exists(params![payroll, employee])?
            {
                crate::timesheet::put_row(self.tx, payroll, None, &row)?;
                kept += 1;
            }
            Ok(())
        })?;
        self.count("rânduri de pontaj", kept);
        if unread > 0 {
            self.note(format!(
                "{unread} zile din pontaje au un text care nu este nici număr de ore, nici cod. \
                 Au rămas goale"
            ));
        }
        Ok(())
    }

    /// Overtime and the other pay items, by payroll and employee.
    fn typed_pay(&mut self, inputs: &mut HashMap<(i64, i64), LineInput>) -> Result<()> {
        let source = self.source;
        source.read("OSUP_ST", |r| {
            let Some(&employee) = self.staff.get(&r.text("COD_SAL")) else {
                return Ok(());
            };
            let input = inputs.entry((r.int("ID_STAT"), employee)).or_default();
            let hours = u32::try_from(r.int("ORE").max(0)).unwrap_or(0);
            let percent = match r.scaled("PROCENT", 2)? {
                0 => None,
                percent => Some(Percent::from_units(percent)),
            };
            match r.int("COD") {
                -3 => (input.overtime_1, input.overtime_1_percent) = (hours, percent),
                -2 => (input.overtime_2, input.overtime_2_percent) = (hours, percent),
                -1 => (input.night_hours, input.night_percent) = (hours, percent),
                _ if hours > 0 || !r.money("SUMA")?.is_zero() => {
                    let kind = self.hour_kind(&r.text("DENUMIRE"))?;
                    self.hours.push((
                        r.int("ID_STAT"),
                        employee,
                        kind,
                        hours,
                        percent,
                        r.money("SUMA")?,
                    ));
                }
                _ => {}
            }
            Ok(())
        })?;
        source.read("PRIME_S", |r| {
            let Some(&employee) = self.staff.get(&r.text("COD_SAL")) else {
                return Ok(());
            };
            let code = r.int("COD");
            let input = inputs.entry((r.int("ID_STAT"), employee)).or_default();
            if let Some(at) = PAY_ITEMS.iter().position(|c| *c == code) {
                input.items[at] += r.money("SUMA")?;
            } else {
                let name = r.text("DENUMIRE");
                self.awards
                    .push((r.int("ID_STAT"), employee, name, r.money("SUMA")?));
            }
            Ok(())
        })?;
        Ok(())
    }

    fn tickets(&self, statement: &Statement, payroll: i64) -> Result<()> {
        self.source.read("TICHETE", |r| {
            if super::books::month_of(r, "LUNA", "an") != Some(statement.month) {
                return Ok(());
            }
            let Some(employee) = self.staff.get(&r.text("COD_SAL")) else {
                return Ok(());
            };
            let name = plain(&r.text("DENUMIRE"));
            let kind = TICKETS
                .iter()
                .find(|(part, _)| name.contains(part))
                .map_or("other", |(_, kind)| kind);
            let (count, unit) = (r.int("NR"), r.money("PRET")?);
            if (1..=1000).contains(&count) && unit > Money::ZERO {
                self.tx.execute(
                    "INSERT INTO payroll_ticket (payroll, employee, kind, note, count, unit)
                     VALUES (?1, ?2, ?3, '', ?4, ?5)",
                    params![payroll, employee, kind, count, unit],
                )?;
            }
            Ok(())
        })?;
        Ok(())
    }

    /// One month. The program computes the lines, for all that its reports need, and then
    /// the amounts that were paid take the place of the computed ones. Gives how many
    /// lines came out different.
    fn payroll(
        &mut self,
        statement: &Statement,
        lines: &[(i64, Paid)],
        inputs: &HashMap<(i64, i64), LineInput>,
    ) -> Result<usize> {
        let taken = self
            .tx
            .prepare("SELECT 1 FROM payroll WHERE number = ?1")?
            .exists([statement.number])?;
        let number: i64 = if taken || statement.number <= 0 {
            self.tx.query_row(
                "SELECT coalesce(max(number), 0) + 1 FROM payroll",
                [],
                |r| r.get(0),
            )?
        } else {
            statement.number
        };
        self.tx.execute(
            "INSERT INTO payroll (number, month, payment_date, hours, minimum_wage)
             VALUES (?1, ?2, ?3, ?4, 0)",
            params![
                number,
                statement.month.to_string(),
                statement.paid_on.max(statement.month.first_day()),
                statement.hours
            ],
        )?;
        let id = self.tx.last_insert_rowid();
        self.tickets(statement, id)?;
        for (note, employee, kind, hours, percent, amount) in &self.hours {
            if *note == statement.old {
                self.tx.execute(
                    "INSERT INTO payroll_hour VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT DO UPDATE SET hours = min(hours + ?4, 744), amount = amount + ?6",
                    params![
                        id,
                        employee,
                        kind,
                        (*hours).min(744),
                        percent,
                        (*amount).max(Money::ZERO)
                    ],
                )?;
            }
        }
        for (note, employee, name, amount) in &self.awards {
            if *note == statement.old && *amount > Money::ZERO {
                self.award(*employee, statement.month, name, *amount)?;
            }
        }
        let mut typed = Vec::new();
        // The pay of then, not of today. A typed one would switch off the tax-free part.
        let mut today: Vec<(i64, Money)> = Vec::new();
        for (employee, paid) in lines {
            let monthly = "SELECT salary FROM employee WHERE id = ?1 AND salary_kind = 'monthly'";
            let salary: Option<Money> = self
                .tx
                .query_row(monthly, [employee], |r| r.get(0))
                .optional()?;
            if let Some(salary) = salary {
                today.push((*employee, salary));
                self.set_salary(*employee, paid.salary)?;
            }
            let mut input = inputs
                .get(&(statement.old, *employee))
                .copied()
                .unwrap_or_default();
            input.advance = (!paid.advance.is_zero()).then_some(paid.advance);
            input.no_tax_free = paid.free.is_zero();
            // The program adds the tax-free part of the minimum wage by itself.
            if input.items[1] == paid.free {
                input.items[1] = Money::ZERO;
            }
            let unpaid = paid.unpaid_days * paid.norm.max(1);
            input.unpaid_hours = u32::try_from(unpaid.max(0)).unwrap_or(0);
            if paid.absent > 0 {
                let whole = statement.hours * paid.norm / 8;
                let away = whole - paid.hours - paid.leave_hours - paid.sick_hours - unpaid;
                input.absence_hours = u32::try_from(away.max(0)).unwrap_or(0);
            }
            typed.push((*employee, input));
        }
        let mut computed = statement.month >= first_computed();
        if computed {
            let belongs = |id: i64| typed.iter().any(|t| t.0 == id);
            self.tx.execute_batch("SAVEPOINT computed")?;
            let done = self
                .ledger
                .fill_payroll(self.tx, id, statement.month, &typed, |e| belongs(e.id));
            match done {
                Ok(()) => {}
                Err(error @ (Error::Database(_) | Error::Io(_))) => return Err(error),
                Err(error) => {
                    // The amounts that were paid are known all the same.
                    self.tx.execute_batch("ROLLBACK TO computed")?;
                    computed = false;
                    let why = error.to_string();
                    self.note(format!(
                        "Statul de salarii din {} are numai sumele din SAGA C, fără calculul lor: {}",
                        super::books::shown(&statement.month.to_string()),
                        why.lines().next().unwrap_or_default()
                    ));
                }
            }
            self.tx.execute_batch("RELEASE computed")?;
        }
        for (employee, salary) in today {
            self.set_salary(employee, salary)?;
        }
        let mut differing = 0;
        for (employee, paid) in lines {
            if !computed {
                self.tx.execute(
                    "INSERT INTO payroll_line
                     SELECT ?1, ?2, NULL, NULL, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                         0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0",
                    [id, *employee],
                )?;
            }
            // The old program names no holiday for a present and taxes none of it, so what was
            // taken over stays untaxed.
            let presents: Money = self.tx.query_row(
                "SELECT coalesce(sum(t.count * t.unit), 0) - coalesce(max(d.presents_free), 0)
                 FROM payroll_ticket t LEFT JOIN payroll_declared d
                     ON d.payroll = t.payroll AND d.employee = t.employee
                 WHERE t.payroll = ?1 AND t.employee = ?2 AND t.kind = 'present'",
                [id, *employee],
                |r| r.get(0),
            )?;
            if computed && !presents.is_zero() {
                for change in [
                    "UPDATE payroll_declared SET presents_free = presents_free + ?3",
                    "UPDATE payroll_extra SET benefit = benefit - ?3",
                    "UPDATE payroll_line SET cam_base = max(cam_base - ?3, 0),
                         insured = max(insured - ?3, 0)",
                    "UPDATE payroll_conditions SET base = max(base - ?3, 0)",
                ] {
                    self.tx.execute(
                        &format!("{change} WHERE payroll = ?1 AND employee = ?2"),
                        params![id, employee, presents],
                    )?;
                }
            }
            // A benefit in kind stands beside the gross pay of the old program, without
            // contributions.
            let benefit: Money = self.tx.query_row(
                "SELECT coalesce(max(benefit), 0) FROM payroll_extra
                 WHERE payroll = ?1 AND employee = ?2",
                [id, *employee],
                |r| r.get(0),
            )?;
            self.tx.execute(
                "UPDATE payroll_line SET cam_base = max(cam_base - ?3, 0),
                     insured = max(insured - ?3, 0)
                 WHERE payroll = ?1 AND employee = ?2",
                params![id, employee, benefit],
            )?;
            let mut same = true;
            for (column, amount) in &paid.amounts {
                let amount = if *column == "gross" {
                    *amount + benefit
                } else {
                    *amount
                };
                let changed = self.tx.execute(
                    &format!(
                        "UPDATE payroll_line SET {column} = ?3
                         WHERE payroll = ?1 AND employee = ?2 AND {column} <> ?3"
                    ),
                    params![id, employee, amount],
                )?;
                // What is owed and paid; the rest only explains it.
                let counts = ["gross", "cas", "cass", "tax", "rest"].contains(column);
                same &= changed == 0 || !counts;
            }
            self.tx.execute(
                "UPDATE payroll_line SET norm = ?3, hours = ?4, leave_hours = ?5, sick_hours = ?6
                 WHERE payroll = ?1 AND employee = ?2",
                params![
                    id,
                    employee,
                    paid.norm.max(0),
                    paid.hours.max(0),
                    paid.leave_hours.max(0),
                    paid.sick_hours.max(0)
                ],
            )?;
            if !computed {
                // What the base of a later medical leave takes from this month.
                self.tx.execute(
                    "UPDATE payroll_line SET insured = max(gross - sick_employer - tax_free, 0),
                         insured_days = CASE WHEN norm > 0 THEN (hours + leave_hours) / norm
                             ELSE (hours + leave_hours + 4) / 8 END
                     WHERE payroll = ?1 AND employee = ?2",
                    [id, *employee],
                )?;
            }
            differing += usize::from(!same && computed);
        }
        if statement.validated {
            self.tx
                .execute("UPDATE payroll SET validated = 1 WHERE id = ?1", [id])?;
        }
        for made in self.notes.get(&statement.old).into_iter().flatten() {
            if !of_others(&made.text) {
                // Advances, the sick pay of the fund and tickets are not owed to anyone.
                let settled = ["425", "423", "532"];
                let payable = !settled.iter().any(|a| made.credit.as_str().starts_with(a));
                self.tx.execute(
                    "INSERT INTO payroll_entry VALUES (?1, ?2, ?3)",
                    params![id, made.id, payable],
                )?;
            }
        }
        self.payroll_ids.insert(statement.month, id);
        Ok(differing)
    }

    fn set_salary(&self, employee: i64, salary: Money) -> Result<()> {
        self.tx.execute(
            "UPDATE employee SET salary = ?2 WHERE id = ?1",
            params![employee, salary],
        )?;
        Ok(())
    }

    fn award(&self, employee: i64, month: Month, name: &str, amount: Money) -> Result<()> {
        self.tx.execute(
            "INSERT OR IGNORE INTO award_kind (name, cas, cass, tax, cam) VALUES (?1, 1, 1, 1, 1)",
            [name],
        )?;
        self.tx.execute(
            "INSERT INTO award (employee, month, kind, amount)
             SELECT ?1, ?2, id, ?4 FROM award_kind WHERE name = ?3
             ON CONFLICT (employee, month, kind) DO UPDATE SET amount = amount + ?4",
            params![employee, month.to_string(), name, amount],
        )?;
        Ok(())
    }

    /// Day labourers, copyright, lease and sport: they stand in the payroll of the old
    /// program and in a statement of their own here.
    fn other_income(&mut self, statements: &[Statement]) -> Result<()> {
        let source = self.source;
        let mut lines: HashMap<i64, Vec<[i64; 11]>> = HashMap::new();
        source.read("CALCULE_COL", |r| {
            let Some(&employee) = self.staff.get(&r.text("COD")) else {
                return Ok(());
            };
            let amount = |column: &str| r.money(column).map(Money::bani);
            let gross = amount("SALARIU")?;
            let base = amount("BAZA_CONTR")?;
            let (cas, cass) = (amount("CAS")?, amount("SANATATE")?);
            lines.entry(r.int("ID")).or_default().push([
                employee,
                r.int("LUCRAT").max(0),
                gross,
                amount("SUMA_FO")?,
                if cas == 0 { 0 } else { base },
                if cass == 0 { 0 } else { base },
                cas,
                cass,
                amount("BAZA_CALC")?,
                amount("IMPOZIT")?,
                amount("NET")?,
            ]);
            Ok(())
        })?;
        for statement in statements {
            let Some(own) = lines.remove(&statement.old) else {
                continue;
            };
            let Some(&payroll) = self.payroll_ids.get(&statement.month) else {
                continue;
            };
            self.tx.execute(
                "INSERT INTO income_payroll (month, payment_date, validated) VALUES (?1, ?2, ?3)",
                params![
                    statement.month.to_string(),
                    statement.paid_on,
                    statement.validated
                ],
            )?;
            let id = self.tx.last_insert_rowid();
            for (position, line) in (0_i64..).zip(own) {
                self.tx.execute(
                    "INSERT INTO income_line
                     SELECT ?1, ?2, id, contract, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14
                     FROM employee WHERE id = ?3",
                    params![
                        id,
                        position,
                        line[0],
                        statement.month.last_day(),
                        line[1],
                        line[2],
                        line[3],
                        line[4],
                        line[5],
                        line[6],
                        line[7],
                        line[8],
                        line[9],
                        line[10]
                    ],
                )?;
            }
            if statement.validated {
                self.tx
                    .execute("INSERT INTO payroll_income VALUES (?1, ?2)", [payroll, id])?;
            }
            for made in self.notes.get(&statement.old).into_iter().flatten() {
                if of_others(&made.text) {
                    self.tx
                        .execute("INSERT INTO income_entry VALUES (?1, ?2)", [id, made.id])?;
                }
            }
        }
        Ok(())
    }

    /// The days and amounts of those who are not employees.
    fn day_records(&mut self) -> Result<()> {
        let source = self.source;
        let count = source.read("ZILIERI", |r| {
            let employee = self.staff.get(&r.text("COD"));
            let gross = r.money("BRUT")?;
            if let (Some(employee), Some(date)) = (employee, r.date("DATA"))
                && gross > Money::ZERO
            {
                let contract: String = self.tx.query_row(
                    "SELECT contract FROM employee WHERE id = ?1",
                    [employee],
                    |r| r.get(0),
                )?;
                // One column there: the place of work of a day labourer, else the explanation.
                let text = r.text("INF_SUPL");
                let (note, place) = if contract == "day_labourer" {
                    (String::new(), text)
                } else {
                    (text, String::new())
                };
                let hourly = Some(r.money("PRET_ORA")?).filter(|pay| *pay > Money::ZERO);
                self.tx.execute(
                    "INSERT INTO income_record (employee, date, hours, gross, cas_base, cass_base,
                         note, hourly, place)
                     VALUES (?1, ?2, ?3, ?4, 0, 0, ?5, ?6, ?7)",
                    params![
                        employee,
                        date,
                        r.int("NR_ORE").clamp(0, 12),
                        gross,
                        note,
                        hourly,
                        place
                    ],
                )?;
            }
            Ok(())
        })?;
        self.count("zile de lucru și venituri fără contract de muncă", count);
        Ok(())
    }
}

/// `08:30`, or nothing when the field of the old program holds only its mask.
fn hour_of(text: &str) -> String {
    let text = text.trim();
    if text.chars().any(|c| c.is_ascii_digit()) {
        text.to_owned()
    } else {
        String::new()
    }
}

/// Whether an entry of a payroll note belongs to those who are not employees.
fn of_others(text: &str) -> bool {
    let text = plain(text);
    text.contains("arenda") || text.contains("dr. de autor") || text.contains("zilier")
}
