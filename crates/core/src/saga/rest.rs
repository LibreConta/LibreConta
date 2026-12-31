//! Fixed assets, deferrals, cheques, vehicles, per diem, orders, contracts, reminders and the
//! options of the company.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::params;

use super::books::month_of;
use super::read::Record;
use super::{Rows, Taking};
use crate::account::Symbol;
use crate::asset::NUMBER_LENGTH;
use crate::firebird::Value;
use crate::ledger::put_setting;
use crate::money::Money;
use crate::period::Month;
use crate::{Error, Result};

/// What the operations of an asset are called there and here.
const ASSET_EVENTS: [(&str, &str); 7] = [
    ("Moderniz", "modernization"),
    ("Suspend", "suspension"),
    ("Reactiv", "reactivation"),
    ("Casa", "scrapping"),
    ("Vanz", "sale"),
    ("Reevaluare net", "revaluation_net"),
    ("Reevaluare", "revaluation_gross"),
];

/// Options that are ticked in both programs.
pub(super) const OPTIONS: [(&str, &str); 7] = [
    ("IS_TVAI", "cash_vat"),
    ("IS_PTVA", "prices_from_gross"),
    ("IS_FILIALE", "has_branches"),
    ("IS_LOTURI", "lot_tracking"),
    ("NCAS_DATA", "stock_entries_on_operation_date"),
    ("NCAS_TRAN", "transfer_entries"),
    ("INDICE_ART", "branch_items"),
];

/// Texts of the company that both programs keep.
pub(super) const TEXTS: [(&str, &str); 5] = [
    ("SECT", "sector"),
    ("COD_POST", "postal_code"),
    ("TELEFON", "phone"),
    ("EMAIL", "email"),
    ("INDICE", "branch_index"),
];

/// The lists whose codes get the letter of the branch.
pub(super) const INDEXED: [(&str, &str); 3] = [
    ("INDICE_FUR", "branch_suppliers"),
    ("INDICE_CLI", "branch_customers"),
    ("INDICE_GEST", "branch_warehouses"),
];

/// Declarations and sums that the program makes again from the books.
const COMPUTED: [&str; 24] = [
    "A3B",
    "D100_DET",
    "D103_DET",
    "D205",
    "D205_DET",
    "D205_SAL",
    "D390",
    "D394",
    "D394_C",
    "D394_CUMPARARI",
    "D394_R",
    "D394_VANZARI",
    "DU",
    "DU_A",
    "DU_DECES",
    "DU_SAL",
    "DU_SAL_C",
    "DU_SOMAJ",
    "F101",
    "INCH_CV",
    "INTRASTAT_NC",
    "SAFT_ART_MOVEMENT",
    "SAFT_ART_OWNER",
    "SAFT_TAX_INFO_PAYMENTS",
];

/// Settings of the old screens, papers and services, which have their own here.
const SETTINGS: [&str; 16] = [
    "CONFIGURARE",
    "CONFIGURARE_UBC",
    "D100CONT",
    "IMPORT",
    "IMPORT_N",
    "IMPORT_N_DET",
    "INTRASTAT_ANTET",
    "OSUP_C",
    "PRIME_C",
    "SAFT_CONFIGURARE",
    "SEMNATURI",
    "SETARI",
    "SETARI_G",
    "SOC_SUPL",
    "TIP_O",
    "V_MISCPREL",
];

/// A moment as the trips and the per diem keep it.
fn moment(record: &Record, column: &str) -> String {
    match record.value(column) {
        Value::Moment(moment) => moment.format("%Y-%m-%dT%H:%M").to_string(),
        Value::Date(date) => format!("{date}T00:00"),
        _ => String::new(),
    }
}

/// The record, the document, the kind, the day, the number, the value, the text and whether
/// it is validated.
type AssetEvent = (
    i64,
    i64,
    String,
    chrono::NaiveDate,
    String,
    Money,
    String,
    bool,
);

/// `Nr. inv.` as text, as long as it may be.
fn asset_number(record: &Record) -> String {
    let number: String = record.text("NRINV").chars().take(NUMBER_LENGTH).collect();
    number.trim().to_owned()
}

/// Whether the database of SAGA carries this setting.
pub(super) fn carries(key: &str) -> bool {
    const PLAIN: [&str; 9] = [
        "cumulated_markup",
        "payroll.accounts",
        "payroll.bases",
        "payroll.kinds",
        "result_account",
        "result_closing",
        "start_month",
        "treasury",
        "vat",
    ];
    const MORE: [&str; 9] = [
        "sector",
        "postal_code",
        "phone",
        "email",
        "branch_index",
        "branch_suppliers",
        "branch_customers",
        "branch_warehouses",
        "due_working_days",
    ];
    PLAIN.contains(&key)
        || key.strip_prefix("option.").is_some_and(|key| {
            key == "variable_production"
                || MORE.contains(&key)
                || OPTIONS.iter().any(|(_, option)| *option == key)
        })
}

impl Taking<'_> {
    pub(super) fn rest(&mut self) -> Result<()> {
        self.options()?;
        self.assets()?;
        self.deferrals()?;
        self.instruments()?;
        self.vehicles()?;
        self.per_diem()?;
        self.norms()?;
        self.orders()?;
        self.contracts()?;
        self.reminders()?;
        self.partners_of_the_company()?;
        self.papers()?;
        let mut declarations = 0;
        for table in COMPUTED {
            declarations += usize::from(self.source.read(table, |_| Ok(()))? > 0);
        }
        for table in SETTINGS {
            self.source.read(table, |_| Ok(()))?;
        }
        if declarations > 0 {
            self.note(
                "Declarațiile salvate în SAGA C nu se copiază: programul le face din nou din \
                 datele preluate. Păstrați fișierele depuse",
            );
        }
        Ok(())
    }

    fn options(&mut self) -> Result<()> {
        let tx = self.tx;
        self.source.read("SOCIET", |r| {
            for (column, key) in OPTIONS {
                let on = if r.flag(column) { "1" } else { "0" };
                put_setting(tx, &format!("option.{key}"), on)?;
            }
            for (column, key) in TEXTS {
                put_setting(tx, &format!("option.{key}"), &r.text(column))?;
            }
            for (column, key) in INDEXED {
                let on = if r.flag(column) { "1" } else { "0" };
                put_setting(tx, &format!("option.{key}"), on)?;
            }
            let working = if r.int("TIP_SCAD") == 2 { "1" } else { "0" };
            put_setting(tx, "option.due_working_days", working)
        })?;
        Ok(())
    }

    fn assets(&mut self) -> Result<()> {
        let source = self.source;
        let mut events: HashMap<i64, Vec<AssetEvent>> = HashMap::new();
        source.read("PVR_DET", |r| {
            let date = r.date("DATA").ok_or(Error::MissingField("DATA"))?;
            events.entry(r.int("ID")).or_default().push((
                r.int("PK"),
                r.int("ID_U"),
                r.text("TIP"),
                date,
                r.text("NR"),
                r.money("VALOARE")?,
                r.text("DENUMIRE"),
                !r.text("VALIDAT").is_empty(),
            ));
            Ok(())
        })?;
        // The depreciation of each month names the asset.
        let mut booked: HashMap<i64, BTreeMap<Month, i64>> = HashMap::new();
        source.read("REGISTRU", |r| {
            if r.text("FEL_D") == "Amortizare"
                && let Some(date) = r.date("DATA")
            {
                let place = r.int("PK");
                if let Some(entry) = self.journal.get(&place) {
                    booked
                        .entry(r.text("COD").parse().unwrap_or(0))
                        .or_default()
                        .insert(Month::of(date), *entry);
                }
            }
            Ok(())
        })?;
        let mut numbers: HashSet<String> = HashSet::new();
        source.read("PVR", |r| {
            numbers.insert(asset_number(r));
            Ok(())
        })?;
        // The next number for an asset without one of its own.
        let mut next = numbers
            .iter()
            .filter_map(|n| n.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        let mut given: HashSet<String> = HashSet::new();
        let mut differing = Vec::new();
        let count = source.read("PVR", |r| {
            let old = r.int("ID");
            let mut number = asset_number(r);
            if number.is_empty() || !given.insert(number.clone()) {
                next += 1;
                let new = next.to_string();
                differing.push(format!(
                    "{}: nr. inv. {number} lipsește sau este al alteia; a primit {new}",
                    r.text("DENUMIRE")
                ));
                number = new;
            }
            let class = r.text("CODCLS");
            self.tx.execute(
                "INSERT OR IGNORE INTO asset_class (code, name) VALUES (?1, ?1)",
                [&class],
            )?;
            let typed = [r.text("CONT"), r.text("CONT_AM"), r.text("CONT_CH")];
            if typed.iter().any(String::is_empty) {
                differing.push(format!(
                    "{number} {}: nu are toate conturile completate în SAGA C. Verificați-le",
                    r.text("DENUMIRE")
                ));
            }
            let [asset, depreciation, expense] = typed;
            let or = |symbol: String, usual: &str| match symbol {
                symbol if symbol.is_empty() => usual.to_owned(),
                symbol => symbol,
            };
            let accounts = [
                self.account(&or(asset, "2131"))?,
                self.account(&or(depreciation, "2813"))?,
                self.account(&or(expense, "6811"))?,
            ];
            let date = r.date("DATA").ok_or(Error::MissingField("DATA"))?;
            let value = r.money("VAL")?;
            let months = r.int("DURATA_N").clamp(1, 1200);
            let method = if r.text("TIP_AM").starts_with('A') {
                "accelerated"
            } else {
                "linear"
            };
            self.tx.execute(
                "INSERT INTO asset (number, name, document, warehouse, class, date, value, months,
                     method, opening, opening_months, account, depreciation_account,
                     expense_account)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, max(?7, 1), ?8, ?9, 0, 0, ?10, ?11, ?12)",
                params![
                    number,
                    r.text("DENUMIRE"),
                    r.text("NR"),
                    self.warehouse(&r.text("LOCATIE"), "")?,
                    class,
                    date,
                    value,
                    months,
                    method,
                    accounts[0],
                    accounts[1],
                    accounts[2],
                ],
            )?;
            let id = self.tx.last_insert_rowid();
            if old != 0 {
                self.assets.insert(id, old);
            }
            if r.flag("NECORP") {
                self.tx
                    .execute("INSERT INTO asset_flag VALUES (?1, 1)", [id])?;
            }
            let mut whole = value;
            let mut restated = Money::ZERO;
            let mut own = events.remove(&old).unwrap_or_default();
            own.sort_by_key(|e| (e.3, e.0));
            for (_, note, kind, date, document, amount, text, validated) in own {
                let kind = ASSET_EVENTS
                    .iter()
                    .find(|(name, _)| kind.starts_with(name))
                    .map_or("modernization", |(_, kind)| kind);
                self.tx.execute(
                    "INSERT INTO asset_event
                         (asset, kind, date, document, amount, months, note, validated)
                     VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7)",
                    params![
                        id,
                        kind,
                        date,
                        document,
                        amount.bani().max(0),
                        text,
                        validated
                    ],
                )?;
                let event = self.tx.last_insert_rowid();
                if note != 0 {
                    self.asset_events.insert(event, note);
                }
                // What SAGA C has not validated changes nothing yet.
                if !validated {
                    continue;
                }
                let changes = self.asset_changes(note, &accounts, event)?;
                if kind == "modernization" {
                    whole += amount;
                } else if kind.starts_with("revaluation") {
                    self.tx.execute(
                        "INSERT INTO asset_revaluation VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![event, changes[0], changes[1], changes[2], changes[3]],
                    )?;
                    whole += changes[0];
                    restated += changes[1];
                }
            }
            let own = booked.remove(&old).unwrap_or_default();
            let mut used = Money::ZERO;
            for (month, entry) in &own {
                self.tx.execute(
                    "INSERT INTO asset_depreciation VALUES (?1, ?2, ?3)",
                    params![id, month.to_string(), entry],
                )?;
                used +=
                    self.tx
                        .query_row("SELECT amount FROM entry WHERE id = ?1", [entry], |r| {
                            r.get::<_, Money>(0)
                        })?;
            }
            // What was depreciated before the program.
            let left = r.money("VALRAM")?;
            let opening = whole - restated - used - left;
            let gone = i64::try_from(own.len()).map_err(|_| Error::TooLarge)?;
            let opening_months = (months - gone - r.int("DUR_RAM")).max(0);
            if opening.is_negative() || opening.is_zero() && opening_months > 0 && left != value {
                differing.push(format!(
                    "{number} {}: rămas {left} în SAGA C, {} din contabilitate",
                    r.text("DENUMIRE"),
                    whole - restated - used
                ));
            } else {
                self.tx.execute(
                    "UPDATE asset SET opening = ?2, opening_months = ?3 WHERE id = ?1",
                    params![id, opening, opening_months],
                )?;
            }
            self.fixed_assets.insert(number, r.money("AMORTLUNA")?);
            Ok(())
        })?;
        for text in differing {
            self.report.differs.push(format!("Imobilizarea {text}"));
        }
        self.compare_monthly()?;
        self.count("imobilizări", count);
        Ok(())
    }

    /// What the entries of an operation did to the value, the depreciation, the reserve and
    /// the expense of an asset.
    fn asset_changes(&self, note: i64, accounts: &[Symbol; 3], event: i64) -> Result<[Money; 4]> {
        let mut changes = [Money::ZERO; 4];
        for made in self.notes.get(&note).into_iter().flatten() {
            self.tx.execute(
                "INSERT OR IGNORE INTO asset_event_entry VALUES (?1, ?2)",
                [event, made.id],
            )?;
            for (account, amount) in [(&made.debit, made.amount), (&made.credit, -made.amount)] {
                if *account == accounts[0] {
                    changes[0] += amount;
                } else if *account == accounts[1] {
                    changes[1] -= amount;
                } else if account.belongs_to("105") {
                    changes[2] -= amount;
                } else if account.as_str().starts_with("68") || account.as_str().starts_with("78") {
                    changes[3] += amount;
                }
            }
        }
        Ok(changes)
    }

    /// Each month spreads what is left over the months that are left. Where that is not what the
    /// old program shows, more than by rounding, the user is told.
    fn compare_monthly(&mut self) -> Result<()> {
        for asset in self.ledger.assets()? {
            if let Some(monthly) = self.fixed_assets.get(&asset.asset.number)
                && !monthly.is_zero()
                && (asset.monthly - *monthly).abs() > Money::from_bani(100)
            {
                self.report.differs.push(format!(
                    "Imobilizarea {} {}: amortizare lunară {monthly} în SAGA C, {} aici. \
                     Verificați metoda, durata și valoarea rămasă",
                    asset.asset.number, asset.asset.name, asset.monthly
                ));
            }
        }
        Ok(())
    }

    fn deferrals(&mut self) -> Result<()> {
        let source = self.source;
        let count = source.read("CV_AVANS", |r| {
            let income = r.text("TIP_OP").starts_with("Venit");
            let start = r.date("DATA").ok_or(Error::MissingField("DATA"))?;
            let number = r.text("NR_DOC");
            if r.text("CONT").is_empty() || r.text("CONT_COR").is_empty() {
                self.report.differs.push(format!(
                    "Cheltuiala sau venitul în avans {number} {} nu are conturile completate și nu \
                     a fost preluat",
                    r.text("EXPLICATIE")
                ));
                return Ok(());
            }
            let account = self.account(&r.text("CONT"))?;
            let counterpart = self.account(&r.text("CONT_COR"))?;
            let activity = self.group("activities", &r.text("CATEGORIE"))?;
            let months = r.int("DURATA").max(1);
            self.tx.execute(
                "INSERT INTO deferral (kind, number, start, stop, months, account, counterpart,
                     value, months_left, value_left, notes, activity)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    if income { "income" } else { "expense" },
                    number,
                    start,
                    r.date("DATA_SF").unwrap_or(start),
                    months,
                    account,
                    counterpart,
                    r.money("VALOARE")?,
                    r.int("DUR_RAM").clamp(0, months),
                    r.money("VAL_RAM")?,
                    r.text("EXPLICATIE"),
                    activity,
                ],
            )?;
            let id = self.tx.last_insert_rowid();
            if r.int("ID") != 0 {
                self.deferrals.insert(id, r.int("ID"));
            }
            // What each month took, by the text of its entry.
            let what = if income {
                "Ven. in avans nr."
            } else {
                "Ch. in avans nr."
            };
            let text = format!("{what} {number} {}", r.text("EXPLICATIE"));
            for (month, note) in &self.deferral_notes {
                for made in self.notes.get(note).into_iter().flatten() {
                    if made.text.trim() == text.trim() && !self.used.contains(&made.id) {
                        self.used.insert(made.id);
                        self.tx.execute(
                            "INSERT OR IGNORE INTO deferral_posting (month, deferral, amount)
                             VALUES (?1, ?2, ?3)",
                            params![month.to_string(), id, made.amount],
                        )?;
                        break;
                    }
                }
            }
            Ok(())
        })?;
        self.count("cheltuieli și venituri în avans", count);
        Ok(())
    }

    fn instruments(&mut self) -> Result<()> {
        let source = self.source;
        const KEPT: [&str; 4] = ["403", "405", "413", "5112"];
        let mut made: HashMap<i64, i64> = HashMap::new();
        // The old program keeps no more of a note than its partner and its due date.
        let named = |r: &Record| {
            let due = r
                .date("SCADENT")
                .map(|d| format!(", scadent {}", d.format("%d.%m.%Y")));
            format!("partener {}{}", r.text("COD"), due.unwrap_or_default())
        };
        let mut orphans = Vec::new();
        let count = source.read("CEC", |r| {
            let old = r.int("ID");
            let found = self.notes.get(&old).into_iter().flatten().find_map(|m| {
                [&m.debit, &m.credit]
                    .into_iter()
                    .find(|a| KEPT.iter().any(|k| a.belongs_to(k)))
                    .map(|a| (m.id, a.clone(), m.date, m.document.clone(), m.amount))
            });
            let Some((entry, account, date, number, amount)) = found else {
                orphans.push(named(r));
                return Ok(());
            };
            let received = account.belongs_to("413") || account.belongs_to("5112");
            let kind = if received { "C" } else { "S" };
            let partner = self.partner(kind, &r.text("COD"), &r.text("DENUMIRE"), "")?;
            if amount <= Money::ZERO {
                orphans.push(named(r));
                return Ok(());
            }
            self.tx.execute(
                "INSERT INTO instrument (account, partner, number, date, due, amount, alert, entry,
                     notes)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, '')",
                params![
                    account,
                    partner,
                    number,
                    date,
                    r.date("SCADENT").unwrap_or(date),
                    amount,
                    r.flag("IS_ALARMA"),
                    entry
                ],
            )?;
            made.insert(old, self.tx.last_insert_rowid());
            Ok(())
        })?;
        source.read("NOTE_CECURI", |r| {
            let entry = self.notes.get(&r.int("ID_NOTA")).and_then(|n| n.first());
            if let (Some(instrument), Some(entry)) = (made.get(&r.int("ID_CEC")), entry) {
                self.tx.execute(
                    "INSERT INTO instrument_settlement VALUES (?1, ?2, max(?3, 1))
                     ON CONFLICT (instrument, entry) DO UPDATE SET amount = amount + ?3",
                    params![instrument, entry.id, r.money("VALOARE")?],
                )?;
            }
            Ok(())
        })?;
        if !orphans.is_empty() {
            self.report.left.push(Rows {
                what: format!(
                    "cecuri sau bilete la ordin fără articol contabil ({})",
                    orphans.join("; ")
                ),
                table: "CEC".to_owned(),
                rows: orphans.len(),
            });
        }
        self.count("cecuri și bilete la ordin", count - orphans.len());
        Ok(())
    }

    fn vehicles(&mut self) -> Result<()> {
        let source = self.source;
        let mut made: HashMap<i64, i64> = HashMap::new();
        let count = source.read("MASINI", |r| {
            let old = r.int("ID");
            let mut registration = r.text("NR_INMATR");
            if registration.is_empty() {
                registration = format!("NR. {old}");
            }
            self.tx.execute(
                "INSERT INTO vehicle (registration, model, category, fuel, driver, consumption,
                     notes)
                 VALUES (?1, ?2, ?3, ?4, '', 0, '')
                 ON CONFLICT (registration) DO UPDATE SET model = excluded.model",
                params![
                    registration,
                    r.text("MODEL"),
                    r.text("CATEG"),
                    r.text("CARBURANT")
                ],
            )?;
            let id: i64 = self.tx.query_row(
                "SELECT id FROM vehicle WHERE registration = ?1",
                [&registration],
                |r| r.get(0),
            )?;
            made.insert(old, id);
            for (column, kind) in [
                ("ASIG_O", "insurance"),
                ("CASCO", "casco"),
                ("ITP", "inspection"),
                ("REVIZIE", "service"),
                ("ROVIGNETA", "vignette"),
                ("ALTE_ASIG", "other_insurance"),
                ("LICENTA", "licence"),
                ("TAHOGRAF", "tachograph"),
                ("IMPOZIT", "tax"),
            ] {
                if let Some(until) = r.date(column) {
                    self.tx.execute(
                        "INSERT INTO vehicle_paper (vehicle, kind, number, supplier, valid_from,
                             valid_until, cost, notes)
                         VALUES (?1, ?2, '', '', ?3, ?3, 0, '')",
                        params![id, kind, until],
                    )?;
                }
            }
            Ok(())
        })?;
        source.read("ASIGURARI", |r| {
            let vehicle = made.get(&r.int("ID"));
            if let (Some(vehicle), Some(until)) = (vehicle, r.date("VALAB")) {
                self.tx.execute(
                    "INSERT INTO vehicle_paper (vehicle, kind, number, supplier, valid_from,
                         valid_until, cost, notes, document_date)
                     VALUES (?1, 'other', ?2, '', ?3, ?4, ?5, ?6, ?3)",
                    params![
                        vehicle,
                        r.text("NR_DOC"),
                        r.date("DATA_DOC").unwrap_or(until).min(until),
                        until,
                        r.money("VALOARE")?,
                        r.text("EXPLICATII")
                    ],
                )?;
            }
            Ok(())
        })?;
        let trips = source.read("FOI", |r| {
            let start = moment(r, "DATA_ORA_P");
            let Some(vehicle) = made.get(&r.int("ID")).filter(|_| start.len() >= 10) else {
                return Ok(());
            };
            let first = r.int("DE_LA").max(0);
            let last = match r.int("PANA_LA") {
                0 => first + r.int("KM").max(0),
                last => last.max(first),
            };
            let norm = r.scaled("CONSUM_N", 2)?;
            self.tx.execute(
                "INSERT INTO trip (vehicle, number, date, driver, purpose, odometer_start,
                     odometer_end, fuel, departure, arrival, value, norm)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    vehicle,
                    r.int("PK").to_string(),
                    &start[..10],
                    r.text("SOFER"),
                    r.text("OBSERVATII"),
                    first,
                    last,
                    r.scaled("LITRI", 2)?.max(0),
                    start,
                    moment(r, "DATA_ORA_S"),
                    r.money("VALOARE")?.bani().max(0),
                    (norm > 0).then_some(norm),
                ],
            )?;
            let route = r.text("TRASEU");
            if !route.is_empty() {
                self.tx.execute(
                    "INSERT INTO trip_leg VALUES (?1, 0, ?2, '', ?3)",
                    params![self.tx.last_insert_rowid(), route, last - first],
                )?;
            }
            Ok(())
        })?;
        self.count("mașini", count);
        self.count("foi de parcurs", trips);
        Ok(())
    }

    fn per_diem(&mut self) -> Result<()> {
        let source = self.source;
        let count = source.read("DIURNE", |r| {
            let code = r.text("COD_SAL");
            let Some(&employee) = self.staff.get(&code) else {
                return Ok(());
            };
            let account = match r.text("CONT_542") {
                symbol if symbol.is_empty() => format!("542.{code}"),
                symbol => symbol,
            };
            let account = self.account(&account)?;
            let rate = r.scaled("CURS", 4)?.max(1);
            let currency = match r.text("MONEDA") {
                code if code.is_empty() || code == "LEI" => "RON".to_owned(),
                code => code,
            };
            let rate = if currency == "RON" { 10_000 } else { rate };
            let total = r.money("DIURNA")?.scaled(rate, 10_000)?;
            let taxable = r.money("D_NEDED")?.max(Money::ZERO).min(total);
            self.tx.execute(
                "INSERT INTO per_diem (employee, country, currency, departure, arrival, rate,
                     granted, half_days, legal, exempt, total, taxable, account, paid_on, purpose,
                     destination)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
                params![
                    employee,
                    r.text("TARA"),
                    currency,
                    moment(r, "DATA_I"),
                    moment(r, "DATA_S"),
                    rate,
                    r.money("D_ZI")?.bani().max(0),
                    r.scaled("ZILE", 1)? / 5,
                    r.money("D_MIN")?,
                    total - taxable,
                    total,
                    taxable,
                    account,
                    r.date("DATA_PLATA"),
                    r.text("SCOP"),
                    r.text("DESTINATIE"),
                ],
            )?;
            let id = self.tx.last_insert_rowid();
            for made in self.notes.get(&r.int("ID_PLATA")).into_iter().flatten() {
                self.tx.execute(
                    "INSERT OR IGNORE INTO per_diem_payment VALUES (?1, ?2)",
                    [id, made.id],
                )?;
            }
            Ok(())
        })?;
        self.count("diurne", count);
        Ok(())
    }

    fn norms(&mut self) -> Result<()> {
        let source = self.source;
        let mut norms: HashMap<String, i64> = HashMap::new();
        let count = source.read("NORME", |r| {
            let (code, name) = (r.text("COD"), r.text("DENUMIRE"));
            let name = if name.is_empty() { code.clone() } else { name };
            let id = self.tx.query_row(
                "INSERT INTO work_norm (name, unit, minutes, price) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (name) DO UPDATE SET unit = excluded.unit RETURNING id",
                params![
                    name,
                    r.text("UM"),
                    (r.scaled("ORE", 2)? * 60 / 100).max(0),
                    r.scaled("VALOARE", 4)?.max(0)
                ],
                |r| r.get(0),
            )?;
            norms.insert(code, id);
            Ok(())
        })?;
        source.read("NORME_CAL", |r| {
            let pair = (self.staff.get(&r.text("COD")), norms.get(&r.text("COD_N")));
            let quantity = r.scaled("CANTITATE", 4)?;
            if let ((Some(employee), Some(norm)), Some(date)) = (pair, r.date("DATA"))
                && quantity > 0
            {
                self.tx.execute(
                    "INSERT INTO work_record
                         (date, employee, norm, quantity, note, norm_name, unit, minutes, price)
                     SELECT ?1, ?2, ?3, ?4, ?5, name, unit, minutes, price FROM work_norm
                         WHERE id = ?3",
                    params![date, employee, norm, quantity, r.text("EXPLICATIE")],
                )?;
            }
            Ok(())
        })?;
        self.count("norme de lucru", count);
        Ok(())
    }

    fn orders(&mut self) -> Result<()> {
        let source = self.source;
        let mut orders: HashMap<i64, i64> = HashMap::new();
        let mut lines: HashMap<i64, (i64, i64)> = HashMap::new();
        let count = source.read("COM_M", |r| {
            let purchase = r.text("TIP").to_uppercase().starts_with("IN");
            let kind = if purchase { "S" } else { "C" };
            let partner = self.partner(kind, &r.text("COD"), &r.text("DENUMIRE"), "")?;
            let currency = match r.text("COD_VALUTA") {
                code if code.is_empty() || code == "LEI" => "RON".to_owned(),
                code => code,
            };
            self.tx.execute(
                "INSERT INTO trade_order (direction, number, date, delivery, closed, partner,
                     currency, notes)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    if purchase { "in" } else { "out" },
                    r.text("NR"),
                    r.date("DATA").ok_or(Error::MissingField("DATA"))?,
                    r.date("DATA_LIV"),
                    r.date("DATA_INCH"),
                    partner,
                    currency,
                    r.text("EXPLICATIE"),
                ],
            )?;
            orders.insert(r.int("ID"), self.tx.last_insert_rowid());
            Ok(())
        })?;
        source.read("COMENZI", |r| {
            let Some(&order) = orders.get(&r.int("ID_COM")) else {
                return Ok(());
            };
            let quantity = r.scaled("CANTITATE", 3)?;
            if quantity <= 0 {
                return Ok(());
            }
            self.tx.execute(
                "INSERT INTO order_line (trade_order, item_type, item, name, unit, rate, quantity,
                     price, delivery, closed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    order,
                    self.item_type(&r.text("DEN_TIP")),
                    self.item(&r.text("COD")),
                    r.text("DENUMIRE"),
                    r.text("UM"),
                    r.scaled("TVA_ART", 2)?.clamp(0, 10_000),
                    quantity,
                    r.scaled("PRET", 4)?.max(0),
                    r.date("DATA_LIV"),
                    r.date("DATA_INCH"),
                ],
            )?;
            let line = self.tx.last_insert_rowid();
            lines.insert(r.int("ID"), (order, line));
            let place = self.warehouse(&r.text("GESTIUNE"), &r.text("DEN_GEST"))?;
            let notes = r.text("EXPLICATIE");
            if place.is_some() || !notes.is_empty() {
                self.tx.execute(
                    "INSERT INTO order_line_tag (line, warehouse, notes) VALUES (?1, ?2, ?3)",
                    params![line, place, notes],
                )?;
            }
            Ok(())
        })?;
        source.read("COMENZI_DET", |r| {
            let item = self.item(&r.text("COD"));
            let quantity = r.scaled("CANTITATE", 3)?;
            if let (Some((order, line)), Some(item)) = (lines.get(&r.int("ID")), item)
                && quantity > 0
            {
                self.tx.execute(
                    "INSERT INTO order_consumption (trade_order, line, item, quantity)
                     VALUES (?1, ?2, ?3, ?4)",
                    [*order, *line, item, quantity],
                )?;
            }
            Ok(())
        })?;
        source.read("FACT_COMENZI", |r| {
            let pair = (
                self.lines.get(&r.int("ID_FACTURA")),
                lines.get(&r.int("ID_COMANDA")),
            );
            if let (Some(line), Some((_, order))) = pair {
                self.tx.execute(
                    "INSERT OR IGNORE INTO order_link VALUES (?1, ?2)",
                    [line, order],
                )?;
            }
            Ok(())
        })?;
        self.count("comenzi", count);
        Ok(())
    }

    fn contracts(&mut self) -> Result<()> {
        let source = self.source;
        let mut types: HashMap<String, i64> = HashMap::new();
        source.read("CONTRACTE_TIP", |r| {
            let (code, name) = (r.text("COD"), r.text("DENUMIRE"));
            let name = if name.is_empty() { code.clone() } else { name };
            let recurrence = match r.text("RECURENTA").to_lowercase() {
                text if text.contains("index") => "index",
                text if text.starts_with("trim") => "quarterly",
                text if text.starts_with("sem") => "halfyearly",
                text if text.starts_with("an") => "yearly",
                _ => "monthly",
            };
            let income = match r.text("CONT") {
                empty if empty.is_empty() => "704".to_owned(),
                symbol => symbol,
            };
            let income = self.account(&income)?;
            let penalty = self.account_of(&r.text("CONT_PENAL"))?;
            let advance = self.account_of(&r.text("CONT_AVANS"))?;
            let activity = self.group("activities", &r.text("CATEGORIE"))?;
            let currency = match r.text("MONEDA") {
                code if code.is_empty() || code == "LEI" => "RON".to_owned(),
                code => code,
            };
            let id = self.tx.query_row(
                "INSERT INTO contract_type (name, recurrence, currency, unlimited, penalty,
                     due_days, income_account, penalty_account, advance_account, rate_text,
                     activity, unit, price, vat)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                     coalesce((SELECT max(rate) FROM document_line
                               WHERE document IN (SELECT id FROM document WHERE direction = 'out')),
                         2100))
                 ON CONFLICT (name) DO UPDATE SET unit = excluded.unit RETURNING id",
                params![
                    name,
                    recurrence,
                    currency,
                    r.text("DURATA").to_lowercase().contains("nelim"),
                    r.scaled("PENALIZARI", 4)?.max(0),
                    r.int("ZILE_SCAD").max(0),
                    income,
                    penalty,
                    advance,
                    r.text("EXPLICATIE"),
                    activity,
                    r.text("UM"),
                    r.scaled("PRET", 4)?.max(0),
                ],
                |r| r.get(0),
            )?;
            types.insert(code, id);
            Ok(())
        })?;
        let mut contracts: HashMap<i64, i64> = HashMap::new();
        let count = source.read("CONTRACTE", |r| {
            let Some(&kind) = types.get(&r.text("COD_CONTR")) else {
                return Ok(());
            };
            let partner = self.partner("C", &r.text("COD"), &r.text("DENUMIRE"), "")?;
            let start = r
                .date("DATA_INC")
                .or_else(|| r.date("DATA"))
                .ok_or(Error::MissingField("DATA_INC"))?;
            self.tx.execute(
                "INSERT INTO contract (type, number, partner, advance, value, installments, amount,
                     start, closed, notes)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    kind,
                    r.text("NR"),
                    partner,
                    r.money("AVANS")?.bani().max(0),
                    r.money("VALOARE")?.bani().max(0),
                    r.int("NR_RATE").max(0),
                    r.money("RATA")?.bani().max(0),
                    start,
                    r.flag("INCHIS"),
                    r.text("INF_SUPLM"),
                ],
            )?;
            contracts.insert(r.int("ID"), self.tx.last_insert_rowid());
            Ok(())
        })?;
        source.read("CONTRACTE_DET", |r| {
            if let Some(contract) = contracts.get(&r.int("ID")) {
                let account = self.account_of(&r.text("CONT"))?;
                self.tx.execute(
                    "INSERT INTO contract_line (contract, position, name, unit, rate, quantity,
                         price, item_type, warehouse, item, account)
                     VALUES (?1, (SELECT count(*) FROM contract_line WHERE contract = ?1),
                         ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        contract,
                        r.text("DENUMIRE"),
                        r.text("UM"),
                        r.scaled("TVA_ART", 2)?,
                        r.scaled("CANTITATE", 3)?,
                        r.scaled("PRET_UNITAR", 4)?,
                        self.item_type(&r.text("DEN_TIP")),
                        self.warehouse(&r.text("GESTIUNE"), &r.text("DEN_GEST"))?,
                        self.item(&r.text("COD")),
                        account
                    ],
                )?;
            }
            Ok(())
        })?;
        source.read("CONTR_DET", |r| {
            let contract = contracts.get(&r.int("ID"));
            if let (Some(contract), Some(date)) = (contract, r.date("DATA")) {
                let index = |column: &str| -> Result<Option<i64>> {
                    let value = r.scaled(column, 3)?;
                    Ok((value != 0).then_some(value))
                };
                self.tx.execute(
                    "INSERT INTO installment (contract, number, date, advance, amount,
                         previous_index, current_index, document, printed)
                     VALUES (?1, (SELECT coalesce(max(number), 0) + 1 FROM installment
                                  WHERE contract = ?1), ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        contract,
                        date,
                        r.flag("ISAVANS"),
                        r.money("VALOARE")?,
                        index("INDEX_VECHI")?,
                        index("INDEX_NOU")?,
                        self.documents.get(&r.int("ID_FACT")),
                        r.flag("TIPARIT"),
                    ],
                )?;
            }
            Ok(())
        })?;
        source.read("C_FACTURI", |_| Ok(()))?;
        self.count("contracte", count);
        Ok(())
    }

    fn reminders(&mut self) -> Result<()> {
        let source = self.source;
        let count = source.read("ALARME", |r| {
            if let Some(due) = r.date("TERMEN") {
                self.tx.execute(
                    "INSERT INTO reminder (text, due, warn_days, done, prepared)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        r.text("TEXT"),
                        due,
                        r.int("ZILE").max(0),
                        r.flag("ANULATA"),
                        r.flag("PREGATIT")
                    ],
                )?;
            }
            Ok(())
        })?;
        self.count("mementouri", count);
        source.read("ALARME_CONF", |r| {
            let term = match r.text("TIP_TERMEN").to_lowercase() {
                text if text.starts_with("lun") => "monthly",
                text if text.starts_with("trim") => "quarterly",
                text if text.starts_with("an") => "yearly",
                _ => return Ok(()),
            };
            // The thirteen stand in the same order in both programs.
            self.tx.execute(
                "UPDATE permanent_alert SET active = ?2, day = ?3, month = ?4, warn_days = ?5,
                     term = ?6
                 WHERE position = ?1",
                params![
                    r.int("PK"),
                    r.flag("ACTIVA"),
                    r.int("ZI").clamp(1, 31),
                    r.int("LUNA").clamp(0, 12),
                    r.int("ZILE").clamp(0, 3650),
                    term
                ],
            )?;
            Ok(())
        })?;
        Ok(())
    }

    /// Shareholders and branches.
    fn partners_of_the_company(&mut self) -> Result<()> {
        let source = self.source;
        let count = source.read("B_ACT", |r| {
            let account = match r.text("CONT_DIV") {
                symbol if symbol.is_empty() => "457".to_owned(),
                symbol => symbol,
            };
            let account = self.account(&account)?;
            let first_name = r.text("PRENUME");
            self.tx.execute(
                "INSERT INTO shareholder (code, name, first_name, legal_person, tax_code,
                     administrator, share, shares, dividend_account, id_series, id_issuer, id_date,
                     county, city, sector, street, street_number, block, staircase, floor,
                     apartment, postal_code, country, citizenship, phone, email, iban, notes)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                     ?17, ?18, ?19, ?20, ?21, 'RO', ?22, ?23, ?24, ?25, ?26)
                 ON CONFLICT (code) DO NOTHING",
                params![
                    r.text("COD"),
                    r.text("NUME"),
                    first_name,
                    r.text("CN").len() != 13,
                    r.text("CN"),
                    r.flag("ADMINIST"),
                    r.scaled("DETINERI", 2)?.clamp(0, 10_000),
                    account,
                    r.text("CI"),
                    r.text("ELIBERAT"),
                    r.date("LADATA"),
                    super::lists::county_code(&r.text("JUDET")),
                    r.text("LOCALITATE"),
                    r.text("SECT"),
                    r.text("STR"),
                    r.text("NR"),
                    r.text("BL"),
                    r.text("SC"),
                    r.text("ET"),
                    r.text("AP"),
                    r.text("COD_POST"),
                    r.text("CETATENIE"),
                    r.text("TEL"),
                    r.text("EMAIL"),
                    r.text("IBAN"),
                    r.text("DETALII"),
                ],
            )?;
            Ok(())
        })?;
        self.count("acționari", count);
        let count = source.read("FILIALE", |r| {
            self.tx.execute(
                "INSERT OR IGNORE INTO branch (tax_code, address) VALUES (?1, ?2)",
                [r.text("COD_FISCAL"), r.text("ADRESA")],
            )?;
            Ok(())
        })?;
        self.count("filiale", count);
        Ok(())
    }

    /// Saved returns 300, tax codes of the accounts and what happened to the e-invoices.
    fn papers(&mut self) -> Result<()> {
        let source = self.source;
        let mut months = 1;
        source.read("SOCIET", |r| {
            months = if r.int("PLATA_TVA") == 2 { 3 } else { 1 };
            Ok(())
        })?;
        let mut periods: BTreeSet<Month> = BTreeSet::new();
        source.read("D300", |r| {
            let Some(month) = month_of(r, "LUNA", "an") else {
                return Ok(());
            };
            if periods.insert(month) {
                self.tx.execute(
                    "INSERT INTO d300_saved VALUES (?1, ?2, 0)",
                    params![month.to_string(), months],
                )?;
            }
            // Whole lei there, as in the return.
            let (base, vat) = (r.money("VALOARE")?, r.money("TVA")?);
            self.tx.execute(
                "INSERT OR IGNORE INTO d300_row VALUES (?1, ?2, ?3, ?4)",
                params![
                    month.to_string(),
                    r.text("RAND"),
                    base.bani() / 100,
                    vat.bani() / 100
                ],
            )?;
            Ok(())
        })?;
        self.count("deconturi 300", periods.len());
        source.read("SAFT_CONTURI", |r| {
            let symbol = r.text("CONT");
            let code = r.text("COD_TAXA");
            if self.accounts.contains(&symbol) && !code.is_empty() {
                self.tx.execute(
                    "INSERT OR IGNORE INTO saft_account_code VALUES (?1, ?2)",
                    [symbol, code],
                )?;
            }
            Ok(())
        })?;
        let events = source.read("EFACT_IST", |r| {
            if let Some(document) = self.documents.get(&r.int("ID_FACTURA")) {
                let text: Vec<String> = ["OPERATIUNE", "STATUS", "MESAJ", "ID_SOLICIT"]
                    .iter()
                    .map(|c| r.text(c))
                    .filter(|t| !t.is_empty())
                    .collect();
                let at = match r.value("DATA") {
                    Value::Moment(moment) => moment.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
                    Value::Date(date) => format!("{date}T00:00:00Z"),
                    _ => String::new(),
                };
                self.tx.execute(
                    "INSERT INTO efactura_event (document, at, text) VALUES (?1, ?2, ?3)",
                    params![document, at, text.join(" - ")],
                )?;
            }
            Ok(())
        })?;
        self.count("evenimente e-Factura", events);
        Ok(())
    }
}
