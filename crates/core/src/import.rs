//! "Import date": partners, items, invoices, orders, collections, payments and journal
//! entries from files, with a preview, a result per record and the undo of one import. Each
//! record is saved through the same functions as when it is typed, so the same rules hold.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::catalog::{GroupCategory, Item, Warehouse, WarehouseKind, sale_prices};
use crate::currency::{Rate, currency_code};
use crate::decimal::{Percent, Price, Quantity};
use crate::document::{Deductibility, Direction, DocumentHeader, NewLine};
use crate::fx::{FxHeader, NewFxLine, Zone};
use crate::fx_treasury::{FxCashLine, FxPayment};
use crate::import_file::{Fields, FileData, LINES, Layout, Record, field_name};
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::partner::{Partner, PartnerKind};
use crate::partner_rules::waits_for_payment;
use crate::rules::check_classification;
use crate::treasury::{CashLine, NewPayment};
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImportKind {
    #[default]
    Suppliers,
    Customers,
    Items,
    Invoices,
    Receipts,
    Payments,
    Orders,
    Entries,
}

impl ImportKind {
    pub const fn code(self) -> &'static str {
        match self {
            ImportKind::Suppliers => "suppliers",
            ImportKind::Customers => "customers",
            ImportKind::Items => "items",
            ImportKind::Invoices => "invoices",
            ImportKind::Receipts => "receipts",
            ImportKind::Payments => "payments",
            ImportKind::Orders => "orders",
            ImportKind::Entries => "entries",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        use ImportKind::*;
        [
            Suppliers, Customers, Items, Invoices, Receipts, Payments, Orders, Entries,
        ]
        .into_iter()
        .find(|k| k.code() == code)
    }

    /// The root element of the XML files.
    const fn root(self) -> &'static str {
        match self {
            ImportKind::Suppliers => "furnizori",
            ImportKind::Customers => "clienti",
            ImportKind::Items => "articole",
            ImportKind::Invoices => "facturi",
            ImportKind::Receipts => "incasari",
            ImportKind::Payments => "plati",
            ImportKind::Orders => "comenzi",
            // Journal entries come only as tables.
            ImportKind::Entries => "",
        }
    }

    /// The field that a column of a table stands for when the user did not choose: the one
    /// of the same name, or the one of a column name that the reference program reads.
    pub fn field_for(self, column: &str) -> String {
        let own = field_name(column);
        let other = match (self, own.as_str()) {
            (ImportKind::Items, "ptva") => "tva",
            (ImportKind::Items, "pretcutva") => "prettva",
            (ImportKind::Items, "pret2cutva") => "pret2tva",
            (ImportKind::Items, "textsupl") => "informatii",
            (ImportKind::Entries, "ndp") => "numar",
            (ImportKind::Entries, "contd") => "debit",
            (ImportKind::Entries, "contc") => "credit",
            _ => return own,
        };
        other.to_owned()
    }

    /// The fields that a DBF or CSV column can be mapped to.
    pub const fn fields(self) -> &'static [&'static str] {
        match self {
            ImportKind::Suppliers => &[
                "cod",
                "denumire",
                "codfiscal",
                "regcom",
                "tara",
                "judet",
                "localitate",
                "adresa",
                "contbanca",
                "banca",
                "tel",
                "email",
                "informatii",
                "guidcod",
            ],
            ImportKind::Customers => &[
                "cod",
                "denumire",
                "codfiscal",
                "regcom",
                "tara",
                "judet",
                "localitate",
                "adresa",
                "contbanca",
                "banca",
                "tel",
                "email",
                "discount",
                "informatii",
                "guidcod",
            ],
            ImportKind::Items => &[
                "cod",
                "denumire",
                "codnc",
                "codcpv",
                "plu",
                "um",
                "tip",
                "tva",
                "pret",
                "prettva",
                "pret2",
                "pret2tva",
                "codbare",
                "greutate",
                "greutateb",
                "grupa",
                "informatii",
                "guidcod",
            ],
            ImportKind::Invoices => &[
                "furnizornume",
                "furnizorcif",
                "clientnume",
                "clientcif",
                "clienttara",
                "clientjudet",
                "clientlocalitate",
                "clientadresa",
                "clientmail",
                "facturanumar",
                "facturadata",
                "facturascadenta",
                "facturamoneda",
                "facturatip",
                "facturainformatiisuplimentare",
                "descriere",
                "codarticolclient",
                "codarticolfurnizor",
                "codbare",
                "um",
                "cantitate",
                "pret",
                "proctva",
                "valoare",
                "tva",
                "total",
                "cont",
                "gestiune",
                "informatiisuplimentare",
                "activitate",
            ],
            ImportKind::Orders => &[],
            ImportKind::Entries => &[
                "data",
                "numar",
                "debit",
                "credit",
                "suma",
                "explicatie",
                "tip",
                "nrdoc",
            ],
            ImportKind::Receipts => &[
                "data",
                "numar",
                "suma",
                "cont",
                "contclient",
                "explicatie",
                "facturaid",
                "facturanumar",
                "codfiscal",
                "moneda",
            ],
            ImportKind::Payments => &[
                "data",
                "numar",
                "suma",
                "cont",
                "contfurnizor",
                "explicatie",
                "facturaid",
                "facturanumar",
                "codfiscal",
                "moneda",
            ],
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ImportOptions {
    /// Partners and items that exist take the filled fields of the file, but not its name.
    pub update_existing: bool,
    /// The account of an invoice line without an item and without its own account.
    pub purchase_account: String,
    pub sale_account: String,
    pub warehouse: Option<i64>,
    /// The activity of the invoice lines that name none.
    pub activity: Option<i64>,
    /// The rate of an invoice in currency whose day has none stored.
    pub rate: Option<Rate>,
    /// For DBF and CSV: column name to field. Unmapped columns are not taken.
    pub mapping: BTreeMap<String, String>,
    /// For CSV and TXT: what stands between the cells; found from the first line when empty.
    pub separator: String,
    /// For CSV, TXT and spreadsheets: the first line is a record, not the names of the columns.
    pub unnamed_columns: bool,
    /// Set by the program from the company, to tell purchases from sales.
    #[serde(skip)]
    pub company_tax_code: String,
    /// What tells that a record is there already: for documents `number_date` or `number`;
    /// for partners `tax_code`, `name` or `code`; for items `name`, `barcode` or `code`.
    /// `none` brings everything in. Empty is the default of the reference program: the fiscal code of a
    /// partner, the name of an item, the number and date of a document.
    pub sync: String,
    /// Set by the server: the screens that the user may not add to. A row that would go
    /// there is refused.
    #[serde(skip)]
    pub closed_screens: Vec<&'static str>,
    /// The invoice that a money row settles, as the user chose in the preview; 0 for none.
    pub links: BTreeMap<usize, i64>,
    /// Set by the program: a sale without a number takes the next one. Only for the orders
    /// of the online shops.
    #[serde(skip)]
    pub number_sales: bool,
    /// The VAT rate of the sales of a platform file that does not say it, as the user chose.
    pub platform_vat: Option<Percent>,
    /// The date of the sales of a platform file without dates, as the user chose.
    pub platform_date: Option<NaiveDate>,
}

impl ImportOptions {
    /// What the options say about the layout of a table.
    pub fn layout(&self) -> Layout {
        Layout {
            separator: self.separator.chars().next(),
            unnamed: self.unnamed_columns,
        }
    }
}

impl Default for ImportOptions {
    fn default() -> Self {
        ImportOptions {
            update_existing: false,
            purchase_account: "628".to_owned(),
            sale_account: "707".to_owned(),
            warehouse: None,
            activity: None,
            rate: None,
            mapping: BTreeMap::new(),
            separator: String::new(),
            unnamed_columns: false,
            company_tax_code: String::new(),
            sync: String::new(),
            closed_screens: Vec::new(),
            links: BTreeMap::new(),
            number_sales: false,
            platform_vat: None,
            platform_date: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Added,
    Updated,
    Skipped,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
pub struct RowResult {
    pub row: usize,
    pub label: String,
    pub outcome: Outcome,
    pub message: String,
    /// For a collection or payment: the unpaid invoices that it could settle.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<Candidate>,
}

/// An unpaid invoice that a money row could settle.
#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub id: i64,
    pub label: String,
    /// The row settles it, as the program chose.
    pub chosen: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportReport {
    /// Empty for a preview, or when nothing was saved.
    pub batch: Option<i64>,
    pub rows: Vec<RowResult>,
    /// What a file of a platform says as a whole: its kind, totals and commissions.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Batch {
    pub id: i64,
    pub at: String,
    pub user: String,
    pub kind: String,
    pub file: String,
    pub records: i64,
    pub unvalidated: i64,
}

pub(crate) fn bad(text: impl Into<String>) -> Error {
    Error::Invalid(text.into())
}

pub(crate) fn get<'a>(fields: &'a Fields, key: &str) -> &'a str {
    fields.get(key).map_or("", |v| v.trim())
}

pub(crate) fn needed<'a>(fields: &'a Fields, key: &str, label: &'static str) -> Result<&'a str> {
    Some(get(fields, key))
        .filter(|v| !v.is_empty())
        .ok_or(Error::MissingField(label))
}

pub(crate) fn yes(text: &str) -> bool {
    matches!(
        text.to_ascii_lowercase().as_str(),
        "da" | "d" | "1" | "true" | "yes"
    )
}

/// `1234.56`, `1.234,56` or `1,234.56`: the last of the two signs is the decimal one.
pub(crate) fn number(text: &str) -> String {
    let compact: String = text.split_whitespace().collect();
    match (compact.rfind(','), compact.rfind('.')) {
        (Some(comma), Some(dot)) if comma > dot => compact.replace('.', "").replace(',', "."),
        (Some(_), Some(_)) => compact.replace(',', ""),
        _ => compact.replace(',', "."),
    }
}

pub(crate) fn optional<T: std::str::FromStr<Err = Error>>(text: &str) -> Result<Option<T>> {
    if text.trim().is_empty() {
        Ok(None)
    } else {
        number(text).parse().map(Some)
    }
}

pub(crate) fn date(text: &str) -> Result<NaiveDate> {
    ["%d.%m.%Y", "%d/%m/%Y", "%d-%m-%Y", "%Y-%m-%d", "%Y%m%d"]
        .iter()
        .find_map(|format| NaiveDate::parse_from_str(text.trim(), format).ok())
        .ok_or_else(|| bad(format!("Data „{text}” nu este validă (ZZ.LL.AAAA)")))
}

pub(crate) fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

/// A country that is not a code of two letters is left out, and the county of a Romanian
/// partner becomes its code. Says what it could not read.
fn read_places(fields: &mut Fields) -> String {
    let mut warnings = String::new();
    let country = get(fields, "tara").to_owned();
    if !country.is_empty()
        && !(country.len() == 2 && country.bytes().all(|b| b.is_ascii_alphabetic()))
    {
        fields.remove("tara");
        if crate::fiscal::plain(&country) != "romania" {
            warnings = format!(" Atenție: „{country}” nu este un cod de țară; se consideră RO.");
        }
    }
    let typed = get(fields, "judet").to_owned();
    let domestic = matches!(get(fields, "tara"), "" | "RO" | "ro");
    if domestic && !typed.is_empty() {
        match crate::fiscal::county(&typed) {
            Some(county) => {
                fields.insert("judet".to_owned(), county.code.to_owned());
            }
            None => warnings.push_str(&format!(" Atenție: „{typed}” nu este un județ.")),
        }
    }
    warnings
}

/// A fiscal code as it is compared: without RO and spaces. Zeros name nobody.
fn tax_key(text: &str) -> String {
    let key: String = text.split_whitespace().collect();
    let key = key.to_uppercase().replace("RO", "");
    if key.chars().all(|c| c == '0' || !c.is_alphanumeric()) {
        String::new()
    } else {
        key
    }
}

pub(crate) fn set(target: &mut String, value: &str) {
    if !value.is_empty() {
        value.clone_into(target);
    }
}

/// What one record did.
pub(crate) struct Done {
    pub outcome: Outcome,
    pub message: String,
}

pub(crate) fn done(outcome: Outcome, message: impl Into<String>) -> Result<Done> {
    Ok(Done {
        outcome,
        message: message.into(),
    })
}

impl Ledger {
    /// A copy of the books in memory, on which a preview runs the whole import.
    pub(crate) fn scratch(&self) -> Result<Ledger> {
        let mut conn = Connection::open_in_memory()?;
        rusqlite::backup::Backup::new(&self.conn, &mut conn)?.run_to_completion(
            // In one step, as for an archive.
            i32::MAX,
            std::time::Duration::ZERO,
            None,
        )?;
        conn.pragma_update(None, "foreign_keys", true)?;
        let mut ledger = Ledger::around(conn);
        ledger.own_tax_code.clone_from(&self.own_tax_code);
        crate::guard::apply(&ledger)?;
        Ok(ledger)
    }

    pub fn preview_import(
        &self,
        actor: &Actor,
        kind: ImportKind,
        file: &str,
        data: &FileData,
        options: &ImportOptions,
    ) -> Result<ImportReport> {
        let report = self.scratch()?.import(actor, kind, file, data, options)?;
        Ok(ImportReport {
            batch: None,
            ..report
        })
    }

    pub fn import(
        &mut self,
        actor: &Actor,
        kind: ImportKind,
        file: &str,
        data: &FileData,
        options: &ImportOptions,
    ) -> Result<ImportReport> {
        if !data.root.is_empty() && data.root != kind.root() {
            return Err(bad(format!(
                "Fișierul este pentru altceva: rădăcina lui este <{}>",
                data.root
            )));
        }
        if data.root.is_empty() && kind == ImportKind::Orders {
            return Err(bad("Comenzile se importă numai din fișiere XML"));
        }
        let grouped;
        // Orders of a file that are not taken, with the reason.
        let mut left = Vec::new();
        let mut notes = Vec::new();
        let data = if data.root.is_empty() && kind == ImportKind::Invoices {
            // A column that the user matched to another name says that this is a plain table.
            let by_hand = options
                .mapping
                .iter()
                .any(|(column, tag)| !tag.is_empty() && *tag != field_name(column));
            let platform = || {
                let context = crate::platform_files::Context {
                    tax_code: &options.company_tax_code,
                    payer: self.default_vat()? != Percent::ZERO,
                    rate: options.platform_vat,
                    date: options.platform_date,
                };
                crate::platform_files::invoices(data, &context)
            };
            grouped = if !by_hand && crate::shopify_file::is_export(data) {
                let (orders, refused) =
                    crate::shopify_file::invoices(data, &options.company_tax_code)?;
                left = refused;
                orders
            } else if let Some(found) = if by_hand { None } else { platform()? } {
                (left, notes) = (found.left, found.notes);
                found.data
            } else {
                crate::table_invoices::grouped(data, options)?
            };
            &grouped
        } else {
            data
        };
        if !matches!(
            options.sync.as_str(),
            "" | "none" | "number_date" | "number" | "code" | "name" | "tax_code" | "barcode"
        ) {
            return Err(Error::OutOfRange("Sincronizare"));
        }
        self.require_group(GroupCategory::Activities, options.activity)?;
        let file: String = file
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .chars()
            .take(200)
            .collect();
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO import_batch (user, kind, file) VALUES (?1, ?2, ?3)",
            params![actor.name, kind.code(), file],
        )?;
        let batch = tx.last_insert_rowid();
        tx.commit()?;

        let mut rows = Vec::with_capacity(data.records.len());
        for (at, record) in data.records.iter().enumerate() {
            let record = mapped(kind, data, record, options);
            let label = ["denumire", "facturanumar", "comandanumar", "numar", "cod"]
                .iter()
                .map(|key| get(&record.fields, key))
                .find(|v| !v.is_empty())
                .unwrap_or("?")
                .to_owned();
            let mark = self.batch_end(batch)?;
            // A question of the program becomes a warning of the row.
            let strict = Actor {
                confirmed: false,
                ..actor.clone()
            };
            // The invoices that a money row could settle, as they are before it.
            let candidates = match kind {
                ImportKind::Receipts | ImportKind::Payments => {
                    self.money_candidates(kind, &record.fields)?
                }
                _ => Vec::new(),
            };
            let link = options.links.get(&(at + 1)).copied();
            let (result, warning) =
                match self.import_record(&strict, batch, kind, &record, options, link) {
                    Err(Error::Confirm(question)) => {
                        self.drop_since(&strict, batch, mark)?;
                        let sure = Actor {
                            confirmed: true,
                            ..actor.clone()
                        };
                        (
                            self.import_record(&sure, batch, kind, &record, options, link),
                            question,
                        )
                    }
                    other => (other, String::new()),
                };
            let (outcome, mut message) = match result {
                Ok(done) => (done.outcome, done.message),
                Err(error @ (Error::Database(_) | Error::Io(_))) => return Err(error),
                Err(error) => {
                    self.drop_since(actor, batch, mark)?;
                    (Outcome::Failed, error.to_string())
                }
            };
            if !warning.is_empty() && outcome != Outcome::Failed {
                message = format!("{message} Atenție: {warning}").trim().to_owned();
            }
            let settled = self.settled_by(batch, mark)?;
            rows.push(RowResult {
                row: at + 1,
                label,
                outcome,
                message,
                candidates: candidates
                    .into_iter()
                    .map(|c| Candidate {
                        chosen: settled == Some(c.id),
                        ..c
                    })
                    .collect(),
            });
        }

        for mut row in left {
            row.row = rows.len() + 1;
            rows.push(row);
        }

        let tx = self.write()?;
        let kept = tx
            .prepare("SELECT 1 FROM import_item WHERE batch = ?1")?
            .exists([batch])?;
        if kept {
            let count = |outcome| rows.iter().filter(|r| r.outcome == outcome).count();
            let detail = format!(
                "{} din {file}: {} adăugate, {} actualizate, {} cu erori",
                kind.code(),
                count(Outcome::Added),
                count(Outcome::Updated),
                count(Outcome::Failed)
            );
            log(&tx, actor, "import date", &detail)?;
        } else {
            tx.execute("DELETE FROM import_batch WHERE id = ?1", [batch])?;
        }
        tx.commit()?;
        Ok(ImportReport {
            batch: kept.then_some(batch),
            rows,
            notes,
        })
    }

    fn batch_end(&self, batch: i64) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT coalesce(max(id), 0) FROM import_item WHERE batch = ?1",
            [batch],
            |r| r.get(0),
        )?)
    }

    pub(crate) fn track(
        &self,
        batch: i64,
        what: &str,
        record: i64,
        before: Option<String>,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO import_item (batch, what, record, before) VALUES (?1, ?2, ?3, ?4)",
            params![batch, what, record, before],
        )?;
        Ok(())
    }

    pub(crate) fn external(&self, what: &str, code: &str) -> Result<Option<i64>> {
        if code.is_empty() {
            return Ok(None);
        }
        Ok(self
            .conn
            .query_row(
                "SELECT record FROM external_code WHERE what = ?1 AND code = ?2",
                [what, code],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub(crate) fn remember(&self, what: &str, code: &str, record: i64) -> Result<()> {
        if !code.is_empty() && code.len() <= 100 {
            self.conn.execute(
                "INSERT INTO external_code VALUES (?1, ?2, ?3)
                 ON CONFLICT (what, code) DO UPDATE SET record = ?3",
                params![what, code, record],
            )?;
        }
        Ok(())
    }

    fn import_record(
        &mut self,
        actor: &Actor,
        batch: i64,
        kind: ImportKind,
        record: &Record,
        options: &ImportOptions,
        link: Option<i64>,
    ) -> Result<Done> {
        let fields = &record.fields;
        match kind {
            ImportKind::Suppliers => self
                .import_partner(actor, batch, PartnerKind::Supplier, fields, options)
                .map(|(done, _)| done),
            ImportKind::Customers => self
                .import_partner(actor, batch, PartnerKind::Customer, fields, options)
                .map(|(done, _)| done),
            ImportKind::Items => self.import_item(actor, batch, fields, options),
            ImportKind::Invoices => self.import_invoice(actor, batch, record, options),
            ImportKind::Receipts => {
                self.import_money(actor, batch, Direction::Out, fields, options, link)
            }
            ImportKind::Payments => {
                self.import_money(actor, batch, Direction::In, fields, options, link)
            }
            ImportKind::Orders => self.import_order(actor, batch, record, options),
            ImportKind::Entries => self.import_entry(actor, batch, fields, options),
        }
    }

    /// A partner by its external code, its code, its tax code or its name, in this order.
    /// A tax code of nobody else makes a new partner, whatever the name.
    pub(crate) fn find_partner(
        &self,
        kind: PartnerKind,
        guid: &str,
        code: &str,
        tax_code: &str,
        name: &str,
    ) -> Result<Option<i64>> {
        if let Some(id) = self.external(kind.code(), guid)? {
            let sql = "SELECT 1 FROM partner WHERE id = ?1 AND kind = ?2";
            if self.conn.prepare(sql)?.exists(params![id, kind.code()])? {
                return Ok(Some(id));
            }
        }
        let by = |sql: &str, value: &str| -> Result<Option<i64>> {
            Ok(self
                .conn
                .query_row(sql, [kind.code(), value], |r| r.get(0))
                .optional()?)
        };
        // With a code given, nothing else counts: partners are matched by their code.
        if !code.is_empty() {
            return by("SELECT id FROM partner WHERE kind = ?1 AND code = ?2", code);
        }
        let tax_code = tax_key(tax_code);
        if !tax_code.is_empty() {
            return by(
                "SELECT id FROM partner WHERE kind = ?1
                 AND replace(replace(upper(tax_code), ' ', ''), 'RO', '') = ?2 ORDER BY id LIMIT 1",
                &tax_code,
            );
        }
        by(
            "SELECT id FROM partner WHERE kind = ?1 AND name = ?2 COLLATE NOCASE ORDER BY id LIMIT 1",
            name,
        )
    }

    /// The partner that a row of a nomenclature file is about. A code that exists says it,
    /// as in the reference program; otherwise the chosen column does.
    fn partner_of_row(
        &self,
        kind: PartnerKind,
        fields: &Fields,
        sync: &str,
    ) -> Result<Option<i64>> {
        if sync == "none" {
            return Ok(None);
        }
        let code = get(fields, "cod");
        if let Some(id) = self.external(kind.code(), get(fields, "guidcod"))? {
            let sql = "SELECT 1 FROM partner WHERE id = ?1 AND kind = ?2";
            if self.conn.prepare(sql)?.exists(params![id, kind.code()])? {
                return Ok(Some(id));
            }
        }
        if !code.is_empty() {
            let sql = "SELECT id FROM partner WHERE kind = ?1 AND code = ?2";
            let by_code = self
                .conn
                .query_row(sql, [kind.code(), code], |r| r.get(0))
                .optional()?;
            if by_code.is_some() || sync == "code" {
                return Ok(by_code);
            }
        }
        let name = get(fields, "denumire");
        match sync {
            "code" => Ok(None),
            "name" => self.find_partner(kind, "", "", "", name),
            // Without a fiscal code only the name is left to tell the partner by.
            _ => self.find_partner(kind, "", "", get(fields, "codfiscal"), name),
        }
    }

    /// What the row did, and the partner that it made or found.
    pub(crate) fn import_partner(
        &mut self,
        actor: &Actor,
        batch: i64,
        kind: PartnerKind,
        fields: &Fields,
        options: &ImportOptions,
    ) -> Result<(Done, i64)> {
        let mut fields = fields.clone();
        let warnings = read_places(&mut fields);
        let fields = &fields;
        let name = needed(fields, "denumire", "Denumire")?;
        let guid = get(fields, "guidcod");
        let code = get(fields, "cod");
        let tax_code = get(fields, "codfiscal");
        let found = self.partner_of_row(kind, fields, &options.sync)?;
        let differs = self.code_means_another(kind, found, code, tax_code, name)?;
        if let Some(id) = found
            && !options.update_existing
        {
            self.remember(kind.code(), guid, id)?;
            let done = done(Outcome::Skipped, format!("Există deja.{differs}"))?;
            return Ok((done, id));
        }
        let old = match found {
            Some(id) => self.partners(kind)?.into_iter().find(|p| p.id == id),
            None => None,
        };
        let mut partner = old.clone().unwrap_or_else(|| Partner {
            code: code.to_owned(),
            name: name.to_owned(),
            ..Partner::default()
        });
        for (target, key) in [
            (&mut partner.tax_code, "codfiscal"),
            (&mut partner.country, "tara"),
            (&mut partner.county, "judet"),
            (&mut partner.city, "localitate"),
            (&mut partner.address, "adresa"),
            (&mut partner.iban, "contbanca"),
            (&mut partner.bank, "banca"),
            (&mut partner.phone, "tel"),
            (&mut partner.email, "email"),
            (&mut partner.trade_register, "regcom"),
            (&mut partner.notes, "informatii"),
        ] {
            set(target, get(fields, key));
        }
        if let Some(discount) = optional::<Percent>(get(fields, "discount"))? {
            partner.discount = discount;
        }
        let before = old.as_ref().map(serde_json::to_string).transpose();
        let before = before.map_err(|_| Error::Refused("Înregistrarea nu poate fi păstrată"))?;
        let saved = self.save_partner(actor, kind, found, &partner)?;
        let what = match kind {
            PartnerKind::Supplier => "supplier",
            PartnerKind::Customer => "customer",
        };
        self.track(batch, what, saved.id, before)?;
        self.remember(kind.code(), guid, saved.id)?;
        let outcome = if found.is_some() {
            Outcome::Updated
        } else {
            Outcome::Added
        };
        let done = done(
            outcome,
            format!("{} {}{differs}{warnings}", saved.code, saved.name),
        )?;
        Ok((done, saved.id))
    }

    /// Codes must mean the same partner in every place that exchanges files. A warning when
    /// the code of the file belongs to someone with another tax code or name.
    fn code_means_another(
        &self,
        kind: PartnerKind,
        found: Option<i64>,
        code: &str,
        tax_code: &str,
        name: &str,
    ) -> Result<String> {
        let Some(id) = found.filter(|_| !code.is_empty()) else {
            return Ok(String::new());
        };
        let own: Option<(String, String, String)> = self
            .conn
            .query_row(
                "SELECT code, tax_code, name FROM partner WHERE id = ?1 AND kind = ?2",
                params![id, kind.code()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((own_code, own_tax, own_name)) = own.filter(|o| o.0 == code) else {
            return Ok(String::new());
        };
        let tax_differs = !digits(tax_code).is_empty()
            && !digits(&own_tax).is_empty()
            && digits(tax_code) != digits(&own_tax);
        let name_differs = !name.eq_ignore_ascii_case(&own_name);
        Ok(if tax_differs || name_differs {
            format!(
                " Atenție: codul {own_code} există pentru „{own_name}” cu codul fiscal „{own_tax}”."
            )
        } else {
            String::new()
        })
    }

    /// The item that a row of a file is about, told as `partner_of_row` tells a partner.
    fn item_of_row(&self, fields: &Fields, sync: &str) -> Result<Option<i64>> {
        if sync == "none" {
            return Ok(None);
        }
        if let Some(id) = self.external("item", get(fields, "guidcod"))? {
            return Ok(Some(id));
        }
        let by = |sql: &str, value: &str| -> Result<Option<i64>> {
            if value.is_empty() {
                return Ok(None);
            }
            Ok(self.conn.query_row(sql, [value], |r| r.get(0)).optional()?)
        };
        let code = by("SELECT id FROM item WHERE code = ?1", get(fields, "cod"))?;
        if code.is_some() {
            return Ok(code);
        }
        match sync {
            "code" => Ok(None),
            "barcode" => by(
                "SELECT id FROM item WHERE barcode = ?1",
                get(fields, "codbare"),
            ),
            _ => by(
                "SELECT id FROM item WHERE name = ?1 COLLATE NOCASE",
                get(fields, "denumire"),
            ),
        }
    }

    fn import_item(
        &mut self,
        actor: &Actor,
        batch: i64,
        fields: &Fields,
        options: &ImportOptions,
    ) -> Result<Done> {
        let name = needed(fields, "denumire", "Denumire")?;
        let guid = get(fields, "guidcod");
        let code = get(fields, "cod");
        let found = self.item_of_row(fields, &options.sync)?;
        if found.is_some() && !options.update_existing {
            return done(Outcome::Skipped, "Există deja.");
        }
        // Only an update needs the whole list, so a large file of new items stays fast.
        let old = match found {
            Some(id) => self.items()?.into_iter().find(|i| i.id == id),
            None => None,
        };
        let found = old.as_ref().map(|i| i.id);
        let mut item = old.clone().unwrap_or_else(|| Item {
            code: code.to_owned(),
            name: name.to_owned(),
            ..Item::default()
        });
        set(&mut item.unit, get(fields, "um"));
        set(&mut item.barcode, get(fields, "codbare"));
        set(&mut item.notes, get(fields, "informatii"));
        // The reference program keeps any text as a code. A wrong one is left out here, not the article.
        let mut warnings = String::new();
        let nc = get(fields, "codnc");
        let cpv = get(fields, "codcpv");
        for (target, value, valid, label) in [
            (
                &mut item.nc_code,
                nc,
                check_classification(nc, "").is_ok(),
                "NC",
            ),
            (
                &mut item.cpv_code,
                cpv,
                check_classification("", cpv).is_ok(),
                "CPV",
            ),
        ] {
            if valid {
                set(target, value);
            } else {
                warnings.push_str(&format!(
                    " Atenție: codul {label} „{value}” nu este valid și nu a fost preluat."
                ));
            }
        }
        let wanted = get(fields, "tip");
        if !wanted.is_empty() {
            let kinds = self.item_types()?;
            item.item_type = kinds
                .iter()
                .find(|t| t.code == wanted || t.name.eq_ignore_ascii_case(wanted))
                .map(|t| t.code.clone())
                .ok_or_else(|| bad(format!("Tipul de articol „{wanted}” nu există")))?;
        }
        if item.item_type.is_empty() {
            get(fields, "tipimplicit").clone_into(&mut item.item_type);
        }
        if item.item_type.is_empty() {
            return Err(Error::MissingField("Tip"));
        }
        if let Some(vat) = optional::<Percent>(get(fields, "tva"))? {
            item.vat = Some(vat);
        }
        // The price without VAT wins over the one with it.
        let price = optional::<Price>(get(fields, "pret"))?;
        let gross = optional::<Price>(get(fields, "prettva"))?;
        if price.is_some() {
            (item.price, item.price_with_vat) = (price, None);
        } else if gross.is_some() {
            (item.price, item.price_with_vat) = (None, gross);
        } else if old.is_some() {
            item.price_with_vat = None;
        }
        let plu = get(fields, "plu");
        if !plu.is_empty() {
            // A spreadsheet can give the number with decimals.
            let whole = plu.trim_end_matches('0').trim_end_matches(['.', ',']);
            let digits = if plu.contains(['.', ',']) { whole } else { plu };
            item.plu = digits
                .parse()
                .map_err(|_| bad(format!("Codul PLU „{plu}” nu este un număr")))?;
        }
        if let Some(weight) = optional::<Quantity>(get(fields, "greutate"))? {
            item.weight = weight;
        }
        if let Some(weight) = optional::<Quantity>(get(fields, "greutateb"))? {
            item.gross_weight = weight;
        }
        let group = get(fields, "grupa");
        if !group.is_empty() {
            let named = self
                .groups(GroupCategory::Items)?
                .into_iter()
                .find(|g| g.code == group || g.name.eq_ignore_ascii_case(group));
            let named =
                named.ok_or_else(|| bad(format!("Grupa de articole „{group}” nu există")))?;
            item.group = Some(named.id);
        }
        // The second sale price for everybody stands in the price list, without VAT.
        let net = optional::<Price>(get(fields, "pret2"))?;
        let gross = optional::<Price>(get(fields, "pret2tva"))?.filter(|_| net.is_none());
        let second = if net.is_none() && gross.is_none() {
            None
        } else {
            let rate = match item.vat {
                Some(rate) => rate,
                None => self.default_vat()?,
            };
            Some(sale_prices(net, gross, rate)?.0)
        };
        let kept = |_| Error::Refused("Înregistrarea nu poate fi păstrată");
        let before = match &old {
            Some(old) => {
                let mut json = serde_json::to_value(old).map_err(kept)?;
                if second.is_some() {
                    // Taken back together with the item.
                    json["second_price"] =
                        serde_json::to_value(self.second_price(old.id)?).map_err(kept)?;
                }
                Some(json.to_string())
            }
            None => None,
        };
        let saved = self.save_item(actor, found, &item)?;
        self.track(batch, "item", saved.id, before)?;
        self.remember("item", guid, saved.id)?;
        if second.is_some() {
            self.set_second_price(actor, saved.id, second)?;
        }
        let outcome = if found.is_some() {
            Outcome::Updated
        } else {
            Outcome::Added
        };
        done(outcome, format!("{} {}{warnings}", saved.code, saved.name))
    }

    fn import_invoice(
        &mut self,
        actor: &Actor,
        batch: i64,
        record: &Record,
        options: &ImportOptions,
    ) -> Result<Done> {
        let head = &record.fields;
        let company = digits(&options.company_tax_code);
        let supplier = digits(get(head, "furnizorcif"));
        let direction = if !company.is_empty() && supplier == company {
            Direction::Out
        } else {
            Direction::In
        };
        let mut notes = Vec::new();
        if direction == Direction::In && digits(get(head, "clientcif")) != company {
            notes.push("ClientCIF nu este codul fiscal al societății.".to_owned());
        }
        let currency = foreign(get(head, "facturamoneda"))?;
        if currency.is_some() {
            let screen = match direction {
                Direction::In => "purchasesFx",
                Direction::Out => "salesFx",
            };
            if options.closed_screens.contains(&screen) {
                return Err(bad("Nu aveți dreptul de adăugare a documentelor în valută"));
            }
        }
        let invoice = match get(head, "facturanumar") {
            "" if options.number_sales && direction == Direction::Out => "",
            _ => needed(head, "facturanumar", "FacturaNumar")?,
        };
        let day = date(needed(head, "facturadata", "FacturaData")?)?;
        if record.lines.is_empty() {
            return Err(bad("Factura nu are linii"));
        }
        // The limit of an XML file holds for every source of invoices.
        if record.lines.len() > LINES {
            return Err(bad("Un document are prea multe linii"));
        }

        let partner = self.imported_partner(actor, batch, head, direction, options, &mut notes)?;

        // By number and date, or by the number alone when the user chose so.
        let same = "SELECT 1 FROM document
                    WHERE direction = ?1 AND partner = ?2 AND number = ?3
                        AND (?4 IS NULL OR date = ?4)";
        let dated = (options.sync != "number").then_some(day);
        if options.sync != "none"
            && self.conn.prepare(same)?.exists(params![
                direction.code(),
                partner,
                invoice,
                dated
            ])?
        {
            return done(Outcome::Skipped, "Există deja un document cu acest număr.");
        }
        let mut document_type = get(head, "facturatip").to_owned();
        if yes(get(head, "facturataxareinversa")) {
            "T".clone_into(&mut document_type);
        }
        let due = get(head, "facturascadenta");
        // The tag says what the issuer of the invoice applies. A purchase of a company with
        // cash VAT waits for the payment all the same, and a sale without the tag starts as
        // one typed by hand.
        let tag = get(head, "facturatvaincasare");
        // A sale waits for its money only when the company applies cash VAT.
        let tagged = yes(tag) && (direction == Direction::In || self.trade_options()?.cash_vat);
        let usual = (tag.is_empty() || direction == Direction::In)
            && waits_for_payment(&document_type)
            && self.zone_of_partner(partner)? == Zone::Domestic
            && self.partner_defaults(partner, day)?.cash_vat;
        let header = DocumentHeader {
            direction,
            kind: document_type,
            number: invoice.to_owned(),
            partner,
            cash_vat: tagged || usual,
            date: day,
            // Without a due date in the file it is due at once, as in the reference program. An order of
            // a shop takes the term of its customer.
            due: match due {
                "" => (!options.number_sales).then_some(day),
                due => Some(date(due)?),
            },
            spv_id: get(head, "facturaindexspv").to_owned(),
            document_date: None,
            notes: invoice_notes(head),
            agent: None,
        };
        let document = match &currency {
            Some(currency) => {
                let header = FxHeader {
                    header,
                    currency: currency.clone(),
                    rate: match self.rate_for(currency, day)? {
                        Some(_) => None,
                        None => options.rate,
                    },
                    reception_rate: None,
                    duty_account: None,
                    commission_account: None,
                    excise_account: None,
                    vat_account: None,
                };
                self.save_fx_document(actor, None, &header)?
            }
            None => self.save_document(actor, None, &header)?,
        };
        self.track(batch, "document", document.id, None)?;
        // The excise is in the prices already; its accounts are chosen on the sale.
        if direction == Direction::Out
            && currency.is_none()
            && let Some(amount) = optional::<Money>(get(head, "facturaaccize"))?
        {
            let excise = crate::excise::SaleExcise {
                amount,
                ..crate::excise::SaleExcise::default()
            };
            self.save_sale_excise(actor, document.id, &excise)?;
            notes.push("Completați pe ieșire conturile pentru accize.".to_owned());
        }
        let mut free = 0;
        // A free line without an account takes the one of the free line before it.
        let mut account = None;
        // The document is read once and its lines go in one transaction: reading it again at
        // each line, with the sums of the lines before, made a big invoice very slow.
        let tx = self.write()?;
        self.open_document(actor, &document)?;
        // The lines stay in the order of the file, as in the reference program.
        for (at, fields) in record.lines.iter().enumerate() {
            let line = self
                .invoice_line(direction, partner, fields, account.as_ref(), options)
                .and_then(|(new, unknown)| {
                    if new.item_type.is_none() {
                        free += 1;
                        account.clone_from(&new.account);
                    }
                    if let Some(code) = unknown {
                        notes.push(format!(
                            "Linia {}: gestiunea „{code}” nu există; linia a rămas fără gestiune.",
                            at + 1
                        ));
                    }
                    let item = new.item;
                    let saved = if currency.is_some() {
                        let new = NewFxLine {
                            line: new,
                            ..NewFxLine::default()
                        };
                        self.write_fx_line(&tx, &document, None, &new, true)?
                    } else {
                        let made =
                            self.append_line(&tx, actor, &document, None, &new, Some(&new))?;
                        // The reference program asks about such a VAT; here the row says it.
                        let due = made.value.scaled(made.rate.units(), 10_000)?;
                        if new.vat.is_some() && (due - made.vat).abs() > Money::from_bani(1) {
                            notes.push(format!(
                                "Linia {}: TVA din fișier ({}) nu corespunde cotei de {}%.",
                                at + 1,
                                made.vat,
                                made.rate
                            ));
                        }
                        self.follow_packaging(&tx, actor, document.id, &made)?;
                        made.id
                    };
                    if let Some(item) = item {
                        self.remember("item", get(fields, "guidcodarticol"), item)?;
                    }
                    let wanted = get(fields, "activitate");
                    if wanted.is_empty() {
                        if options.activity.is_some() {
                            self.put_line_activity(&tx, saved, options.activity)?;
                        }
                    } else {
                        match self.activity(wanted)? {
                            Some(activity) => {
                                self.put_line_activity(&tx, saved, Some(activity))?;
                                log(&tx, actor, "activitate", &document.header.number)?;
                            }
                            None => notes.push(format!("Activitatea „{wanted}” nu există.")),
                        }
                    }
                    Ok(())
                });
            if let Err(error) = line {
                return Err(match error {
                    error @ (Error::Database(_) | Error::Io(_) | Error::Confirm(_)) => error,
                    other => bad(format!("Linia {}: {other}", at + 1)),
                });
            }
        }
        if currency.is_some() {
            self.spread_tariffs(&tx, document.id)?;
            let detail = document.header.number.clone();
            log(&tx, actor, "salvare linie", &detail)?;
        }
        tx.commit()?;
        for tag in ["facturaid", "guidfactura"] {
            self.remember("document", get(head, tag), document.id)?;
        }
        if free > 0 {
            notes.push(format!("{free} linii fără articol (Nedefinit)."));
        }
        let what = if direction == Direction::In {
            "Intrare"
        } else {
            "Ieșire"
        };
        let invoice = &document.header.number;
        done(
            Outcome::Added,
            format!("{what} {invoice}, nevalidată. {}", notes.join(" ")),
        )
    }

    /// The partner of the header of an invoice or order: found, or added from its tags.
    pub(crate) fn imported_partner(
        &mut self,
        actor: &Actor,
        batch: i64,
        head: &Fields,
        direction: Direction,
        options: &ImportOptions,
        notes: &mut Vec<String>,
    ) -> Result<i64> {
        let role = match direction {
            Direction::Out => "client",
            Direction::In => "furnizor",
        };
        let key = |name: &str| format!("{role}{name}");
        let name = get(head, &key("nume"));
        let tax_code = get(head, &key("cif"));
        let kind = direction.partner_kind();
        let guid = if direction == Direction::Out {
            get(head, "guidcodclient")
        } else {
            ""
        };
        // What the header says about the partner, under the names of the partner files.
        let mut fields = Fields::new();
        for (field, tag) in [
            ("denumire", "nume"),
            ("codfiscal", "cif"),
            ("regcom", "nrregcom"),
            ("tara", "tara"),
            ("judet", "judet"),
            ("localitate", "localitate"),
            ("adresa", "adresa"),
            ("contbanca", "iban"),
            ("banca", "banca"),
            ("tel", "telefon"),
            ("email", "mail"),
        ] {
            fields.insert(field.to_owned(), get(head, &key(tag)).to_owned());
        }
        fields.insert("cod".to_owned(), get(head, "cod").to_owned());
        let screen = match kind {
            PartnerKind::Supplier => "suppliers",
            PartnerKind::Customer => "customers",
        };
        let partner = match self.find_partner(kind, guid, get(head, "cod"), tax_code, name)? {
            // With the box ticked the partner takes what the header says, as in the reference program.
            Some(id) if options.update_existing && !options.closed_screens.contains(&screen) => {
                let known = self.partners(kind)?.into_iter().find(|p| p.id == id);
                let known = known.ok_or(Error::UnknownRecord("Partenerul"))?;
                fields.insert("cod".to_owned(), known.code);
                fields.insert("denumire".to_owned(), known.name);
                let warnings = read_places(&mut fields);
                notes.extend(Some(warnings.trim().to_owned()).filter(|w| !w.is_empty()));
                self.import_partner(actor, batch, kind, &fields, options)?;
                id
            }
            Some(id) => id,
            None => {
                needed(head, &key("nume"), "Numele partenerului")?;
                let warnings = read_places(&mut fields);
                notes.extend(Some(warnings.trim().to_owned()).filter(|w| !w.is_empty()));
                fields.insert("guidcod".to_owned(), guid.to_owned());
                let capital = get(head, &key("capital"));
                let mut about = Vec::new();
                if !capital.is_empty() {
                    about.push(format!("Capital social: {capital}"));
                }
                about.extend(
                    Some(get(head, &key("informatiisuplimentare")))
                        .filter(|t| !t.is_empty())
                        .map(str::to_owned),
                );
                fields.insert("informatii".to_owned(), about.join("; "));
                // A code that no partner has yet: the fiscal code can still name one.
                let (done, id) = self.import_partner(actor, batch, kind, &fields, options)?;
                if done.outcome == Outcome::Added {
                    notes.push(format!("Partener nou: {name}."));
                }
                id
            }
        };
        self.remember(kind.code(), guid, partner)?;
        Ok(partner)
    }

    /// An activity by its code or name.
    pub(crate) fn activity(&self, wanted: &str) -> Result<Option<i64>> {
        Ok(self
            .groups(GroupCategory::Activities)?
            .into_iter()
            .find(|g| g.code == wanted || g.name.eq_ignore_ascii_case(wanted))
            .map(|g| g.id))
    }

    /// The article that the codes of a line of a file mean: the partner's own code once it is
    /// tied to an article, or else our code. The reference program takes either tag for ours, on both sides.
    pub(crate) fn article_by_codes(
        &self,
        direction: Direction,
        partner: i64,
        line: &Fields,
    ) -> Result<Option<i64>> {
        let (theirs, ours) = match direction {
            Direction::In => ("codarticolfurnizor", "codarticolclient"),
            Direction::Out => ("codarticolclient", "codarticolfurnizor"),
        };
        let (theirs, ours) = (get(line, theirs), get(line, ours));
        let one = |sql: &str, values: &[&dyn rusqlite::ToSql]| -> Result<Option<i64>> {
            Ok(self.conn.query_row(sql, values, |r| r.get(0)).optional()?)
        };
        if !theirs.is_empty() {
            let tied = "SELECT item FROM item_code WHERE partner = ?1 AND code = ?2";
            if let Some(id) = one(tied, &[&partner, &theirs])? {
                return Ok(Some(id));
            }
        }
        for code in [ours, theirs].into_iter().filter(|c| !c.is_empty()) {
            if let Some(id) = one("SELECT id FROM item WHERE code = ?1", &[&code])? {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    /// The line of an invoice, with the code of a warehouse that the books do not have.
    fn invoice_line(
        &self,
        direction: Direction,
        partner: i64,
        line: &Fields,
        before: Option<&Symbol>,
        options: &ImportOptions,
    ) -> Result<(NewLine, Option<String>)> {
        let one = |sql: &str, values: &[&dyn rusqlite::ToSql]| -> Result<Option<i64>> {
            Ok(self.conn.query_row(sql, values, |r| r.get(0)).optional()?)
        };
        let barcode = get(line, "codbare");
        let mut found = self.external("item", get(line, "guidcodarticol"))?;
        // The own code wins over the barcode, as in the reference program.
        if found.is_none() {
            found = self.article_by_codes(direction, partner, line)?;
        }
        if found.is_none() && !barcode.is_empty() {
            found = one("SELECT id FROM item WHERE barcode = ?1", &[&barcode])?;
        }
        // One article by its number: the whole list at each line is slow with many of them.
        let article = match found.map(|id| self.item(id)) {
            None | Some(Err(Error::UnknownRecord(_))) => None,
            Some(article) => Some(article?),
        };
        let kinds = self.item_types()?;
        let kind = article.as_ref().and_then(|a| {
            kinds.iter().find(|t| {
                t.code == a.item_type
                    && match direction {
                        Direction::In => t.purchasable,
                        Direction::Out => t.sellable,
                    }
            })
        });
        let wanted = get(line, "gestiune");
        let warehouses = self.warehouses()?;
        let mut unknown = None;
        let warehouse = if wanted.is_empty() {
            // The first warehouse by quantity, as in the reference program, when none is chosen.
            let first = || {
                let by_quantity = |w: &&Warehouse| w.kind == WarehouseKind::QuantityValue;
                warehouses.iter().find(by_quantity).map(|w| w.id)
            };
            options.warehouse.or_else(first)
        } else {
            let named = warehouses.iter().find(|w| w.code == wanted).map(|w| w.id);
            if named.is_none() {
                unknown = Some(wanted.to_owned());
            }
            named
        };
        let warehouse = warehouse.filter(|id| match kind {
            Some(kind) => {
                !kind.unstocked
                    && warehouses
                        .iter()
                        .any(|w| w.id == *id && w.kind == WarehouseKind::QuantityValue)
            }
            None => warehouses
                .iter()
                .any(|w| w.id == *id && w.kind == WarehouseKind::GlobalValue),
        });
        let account = get(line, "cont");
        let account: Option<Symbol> = if !account.is_empty() {
            Some(account.parse()?)
        } else if kind.is_none() && before.is_some() {
            before.cloned()
        } else if kind.is_none() {
            let usual = match direction {
                Direction::In => &options.purchase_account,
                Direction::Out => &options.sale_account,
            };
            Some(usual.parse()?)
        } else {
            None
        };
        let deductibility = match (direction, get(line, "tipdeducere")) {
            (Direction::In, "N50") => Deductibility::Half,
            (Direction::In, "I") => Deductibility::NonDeductible,
            _ => Deductibility::Full,
        };
        let value = optional::<Money>(get(line, "valoare"))?;
        let vat = optional::<Money>(get(line, "tva"))?;
        // A table may say only the amount with VAT.
        let total = match value {
            Some(_) => None,
            None => optional::<Money>(get(line, "total"))?,
        };
        let quantity: Quantity = optional(needed(line, "cantitate", "Cantitate")?)?
            .ok_or(Error::MissingField("Cantitate"))?;
        let new = NewLine {
            item_type: kind.map(|k| k.code.clone()),
            warehouse,
            item: kind.and(found),
            name: get(line, "descriere").to_owned(),
            unit: get(line, "um").to_owned(),
            rate: optional(get(line, "proctva"))?,
            quantity,
            price: optional(get(line, "pret"))?.unwrap_or_default(),
            value,
            vat,
            total,
            deductibility,
            account,
            notes: get(line, "informatiisuplimentare").to_owned(),
            sale_price: optional(get(line, "pretvanzare"))?,
        };
        Ok((new, unknown))
    }

    /// A collection (`Out`) or a payment (`In`). It settles the invoice it names when
    /// that one has enough unpaid; otherwise it is a plain line of the register.
    fn import_money(
        &mut self,
        actor: &Actor,
        batch: i64,
        direction: Direction,
        fields: &Fields,
        options: &ImportOptions,
        link: Option<i64>,
    ) -> Result<Done> {
        let day = date(needed(fields, "data", "Data")?)?;
        let amount: Money =
            optional(needed(fields, "suma", "Suma")?)?.ok_or(Error::MissingField("Suma"))?;
        let account: Symbol = needed(fields, "cont", "Cont")?.parse()?;
        let currency = foreign(get(fields, "moneda"))?;
        if options.closed_screens.contains(&"pay") {
            return Err(bad("Nu aveți dreptul de plată / încasare"));
        }
        let reference = get(fields, "numar");
        let receipt = direction == Direction::Out;
        // The same number on the same day is the same line, whatever its sum, as in the reference program.
        // The lines that this file has added meanwhile do not count.
        let side = if receipt { "debit" } else { "credit" };
        let same = format!(
            "SELECT 1 FROM entry e WHERE date = ?1 AND document = ?2 AND {side} = ?3
             AND NOT EXISTS (SELECT 1 FROM import_item i
                 WHERE i.batch = ?4 AND i.what = 'cash' AND i.record = e.id)"
        );
        if options.sync != "none"
            && !reference.is_empty()
            && self
                .conn
                .prepare(&same)?
                .exists(params![day, reference, account, batch])?
        {
            return done(
                Outcome::Skipped,
                "Există deja în registru o poziție cu același număr și aceeași dată.",
            );
        }

        let kind = direction.partner_kind();
        let partner = self.money_partner(kind, fields)?;
        let invoice = match link {
            // The user chose the invoice, or none.
            Some(0) => None,
            Some(id) => Some(id),
            None => self.named_invoice(direction, fields, partner)?,
        };
        let own = get(
            fields,
            if receipt {
                "contclient"
            } else {
                "contfurnizor"
            },
        );
        if let Some(id) = invoice {
            let document = self.document(id)?;
            let in_currency = self.currency_of(id)?;
            let unpaid = match &in_currency {
                Some(_) => self.unpaid_fx(id)?,
                None => document.unpaid,
            };
            let fits = document.validated
                && document.header.direction == direction
                && (own.is_empty() || document.account.as_ref().is_some_and(|a| a.as_str() == own))
                && in_currency == currency
                && amount.abs() <= unpaid.abs()
                && amount.is_negative() == unpaid.is_negative();
            if fits {
                if let Some(currency) = &currency {
                    self.check_currency_screen(&account, options)?;
                    let payment = FxPayment {
                        date: day,
                        account: account.clone(),
                        amount,
                        currency: None,
                        // The rate of the day of the money, when it is known.
                        rate: self.rate_for(currency, day)?.map(|r| r.rate),
                        settled: None,
                        number: reference.to_owned(),
                        differences: true,
                        difference_account: None,
                    };
                    self.pay_fx(actor, id, &payment)?;
                } else {
                    let payment = NewPayment {
                        date: day,
                        account: account.clone(),
                        amount,
                        number: reference.to_owned(),
                    };
                    self.pay(actor, id, &payment)?;
                }
                let entry: i64 = self.conn.query_row(
                    "SELECT entry FROM payment WHERE document = ?1 ORDER BY id DESC LIMIT 1",
                    [id],
                    |r| r.get(0),
                )?;
                // The words of the file stay, as in the reference program.
                let explanation = get(fields, "explicatie");
                if !explanation.is_empty() {
                    self.conn.execute(
                        "UPDATE entry SET explanation = ?2 WHERE id = ?1",
                        params![entry, explanation],
                    )?;
                }
                self.track(batch, "cash", entry, None)?;
                return done(
                    Outcome::Added,
                    format!("Stinge documentul {}.", document.header.number),
                );
            }
            if link.is_some() {
                return Err(bad(
                    "Factura aleasă nu poate fi stinsă cu această sumă și monedă",
                ));
            }
        }
        let other: Symbol = if !own.is_empty() {
            own.parse()?
        } else {
            let analytic: Option<Symbol> = match partner {
                Some(id) => self
                    .conn
                    .query_row("SELECT account FROM partner WHERE id = ?1", [id], |r| {
                        r.get(0)
                    })
                    .optional()?,
                None => None,
            };
            match analytic {
                Some(account) => account,
                None => self.partner_synthetic(kind)?,
            }
        };
        let (debit, credit) = if receipt {
            (account.clone(), other)
        } else {
            (other, account.clone())
        };
        let explanation = get(fields, "explicatie").to_owned();
        let entry = if let Some(currency) = currency {
            self.check_currency_screen(&account, options)?;
            let line = FxCashLine {
                account,
                date: day,
                number: reference.to_owned(),
                currency,
                rate: None,
                debit,
                credit,
                amount,
                explanation,
                partner: None,
                settle: Vec::new(),
                project: None,
            };
            self.add_fx_line(actor, &line)?
        } else {
            let line = CashLine {
                account,
                date: day,
                number: reference.to_owned(),
                debit,
                credit,
                amount,
                explanation,
                partner: None,
                settle: Vec::new(),
                project: None,
            };
            self.add_cash_line(actor, &line)?
        };
        self.track(batch, "cash", entry, None)?;
        done(Outcome::Added, "Fără legătură cu o factură.")
    }

    /// The registers in currency have their own screens.
    fn check_currency_screen(&self, account: &Symbol, options: &ImportOptions) -> Result<()> {
        let screen = if account.belongs_to("5314") {
            "cashFx"
        } else if account.belongs_to("5124") {
            "bankFx"
        } else {
            return Ok(());
        };
        if options.closed_screens.contains(&screen) {
            return Err(bad("Nu aveți dreptul de adăugare în registrele în valută"));
        }
        Ok(())
    }

    /// The partner of a money row, by its tax code.
    fn money_partner(&self, kind: PartnerKind, fields: &Fields) -> Result<Option<i64>> {
        let tax_code = get(fields, "codfiscal");
        if tax_key(tax_code).is_empty() {
            return Ok(None);
        }
        self.find_partner(kind, "", "", tax_code, "")
    }

    /// The invoice that a money row names, by its external identifier or its number.
    fn named_invoice(
        &self,
        direction: Direction,
        fields: &Fields,
        partner: Option<i64>,
    ) -> Result<Option<i64>> {
        if let Some(id) = self.external("document", get(fields, "facturaid"))? {
            return Ok(Some(id));
        }
        let number = get(fields, "facturanumar");
        if number.is_empty() {
            return Ok(None);
        }
        let mut statement = self.conn.prepare(
            "SELECT id FROM document WHERE direction = ?1 AND number = ?2
                 AND (?3 IS NULL OR partner = ?3) AND account IS NOT NULL",
        )?;
        let ids: Vec<i64> = statement
            .query_map(params![direction.code(), number, partner], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        // Two invoices with the same number are not guessed between.
        Ok(match ids[..] {
            [one] => Some(one),
            _ => None,
        })
    }

    /// The unpaid invoices that a money row could settle: those of its partner, or those
    /// with its number.
    fn money_candidates(&self, kind: ImportKind, fields: &Fields) -> Result<Vec<Candidate>> {
        let direction = if kind == ImportKind::Receipts {
            Direction::Out
        } else {
            Direction::In
        };
        let partner = self.money_partner(direction.partner_kind(), fields)?;
        let number = get(fields, "facturanumar");
        if partner.is_none() && number.is_empty() {
            return Ok(Vec::new());
        }
        let currency = foreign(get(fields, "moneda"))?;
        let mut statement = self.conn.prepare(
            "SELECT d.id FROM document d WHERE d.direction = ?1 AND d.account IS NOT NULL
                 AND (d.partner = ?2 OR (?2 IS NULL AND d.number = ?3))
             ORDER BY d.date, d.id LIMIT 200",
        )?;
        let ids: Vec<i64> = statement
            .query_map(params![direction.code(), partner, number], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut found = Vec::new();
        for id in ids {
            let in_currency = self.currency_of(id)?;
            if in_currency != currency {
                continue;
            }
            let document = self.document(id)?;
            let unpaid = match &in_currency {
                Some(_) => self.unpaid_fx(id)?,
                None => document.unpaid,
            };
            if !unpaid.is_zero() {
                found.push(Candidate {
                    id,
                    label: format!(
                        "{} din {}, neachitat {unpaid} {}",
                        document.header.number,
                        document.header.date.format("%d.%m.%Y"),
                        in_currency.as_deref().unwrap_or("lei"),
                    ),
                    chosen: false,
                });
            }
        }
        Ok(found)
    }

    /// The invoice that the records of one row settled.
    fn settled_by(&self, batch: i64, mark: i64) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT p.document FROM import_item i JOIN payment p ON p.entry = i.record
                 WHERE i.batch = ?1 AND i.id > ?2 AND i.what = 'cash' LIMIT 1",
                [batch, mark],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn import_batches(&self) -> Result<Vec<Batch>> {
        let mut statement = self.conn.prepare(
            "SELECT b.id, b.at, b.user, b.kind, b.file,
                 (SELECT count(*) FROM import_item WHERE batch = b.id),
                 (SELECT count(*) FROM import_item i JOIN document d ON d.id = i.record
                     WHERE i.batch = b.id AND i.what = 'document' AND d.account IS NULL)
             FROM import_batch b ORDER BY b.id DESC",
        )?;
        let rows = statement.query_map([], |r| {
            Ok(Batch {
                id: r.get(0)?,
                at: r.get(1)?,
                user: r.get(2)?,
                kind: r.get(3)?,
                file: r.get(4)?,
                records: r.get(5)?,
                unvalidated: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The kind of one import.
    pub fn import_kind(&self, batch: i64) -> Result<ImportKind> {
        let kind: Option<String> = self
            .conn
            .query_row(
                "SELECT kind FROM import_batch WHERE id = ?1",
                [batch],
                |r| r.get(0),
            )
            .optional()?;
        kind.and_then(|k| ImportKind::from_code(&k))
            .ok_or(Error::UnknownRecord("Importul"))
    }

    fn batch_documents(&self, batch: i64) -> Result<Vec<(i64, bool)>> {
        let mut statement = self.conn.prepare(
            "SELECT d.id, d.account IS NOT NULL FROM import_item i
             JOIN document d ON d.id = i.record
             WHERE i.batch = ?1 AND i.what = 'document' ORDER BY d.date, d.id",
        )?;
        let rows = statement.query_map([batch], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Validates the documents of an import, all or none.
    pub fn validate_import(&mut self, actor: &Actor, batch: i64) -> Result<usize> {
        self.import_kind(batch)?;
        let ids: Vec<i64> = self
            .batch_documents(batch)?
            .into_iter()
            .filter(|(_, validated)| !validated)
            .map(|(id, _)| id)
            .collect();
        if ids.is_empty() {
            return Err(Error::Refused("Importul nu are documente nevalidate"));
        }
        self.validate_documents(actor, &ids)?;
        Ok(ids.len())
    }

    /// Takes back what an import made, the newest first.
    pub fn undo_import(&mut self, actor: &Actor, batch: i64) -> Result<()> {
        self.import_kind(batch)?;
        if self.batch_documents(batch)?.iter().any(|(_, v)| *v) {
            return Err(Error::Refused(
                "Devalidați mai întâi documentele importate, din Intrări sau Ieșiri",
            ));
        }
        actor.confirm("Anulați importul? Datele aduse de el se șterg.".to_owned())?;
        self.drop_since(actor, batch, 0)?;
        let tx = self.write()?;
        tx.execute("DELETE FROM import_batch WHERE id = ?1", [batch])?;
        log(&tx, actor, "anulare import", &batch.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// Undoes the records of a batch made after `mark`. Each one that is done leaves the
    /// batch, so a refusal half way can be tried again.
    fn drop_since(&mut self, actor: &Actor, batch: i64, mark: i64) -> Result<()> {
        let items: Vec<(i64, String, i64, Option<String>)> = {
            let mut statement = self.conn.prepare(
                "SELECT id, what, record, before FROM import_item
                 WHERE batch = ?1 AND id > ?2 ORDER BY id DESC",
            )?;
            let rows = statement.query_map([batch, mark], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let damaged = |_| Error::Refused("Starea de dinaintea importului nu poate fi citită");
        for (id, what, record, before) in items {
            let exists = |ledger: &Ledger, sql: &str| -> Result<bool> {
                Ok(ledger.conn.prepare(sql)?.exists([record])?)
            };
            let kind = if what == "customer" {
                PartnerKind::Customer
            } else {
                PartnerKind::Supplier
            };
            match what.as_str() {
                "cash" if exists(self, "SELECT 1 FROM entry WHERE id = ?1")? => {
                    self.delete_cash_line(actor, record)?;
                }
                "document" if exists(self, "SELECT 1 FROM document WHERE id = ?1")? => {
                    self.drop_document(actor, record)?;
                }
                "order" if exists(self, "SELECT 1 FROM trade_order WHERE id = ?1")? => {
                    self.delete_order(actor, record)?;
                }
                "entry" if exists(self, "SELECT 1 FROM entry WHERE id = ?1")? => {
                    self.delete_entry(actor, record)?;
                }
                "supplier" | "customer" if exists(self, "SELECT 1 FROM partner WHERE id = ?1")? => {
                    match &before {
                        Some(json) => {
                            let old: Partner = serde_json::from_str(json).map_err(damaged)?;
                            let sure = Actor {
                                confirmed: true,
                                ..actor.clone()
                            };
                            self.save_partner(&sure, kind, Some(record), &old)?;
                        }
                        None => self.delete_partner(actor, kind, record)?,
                    }
                }
                "item" if exists(self, "SELECT 1 FROM item WHERE id = ?1")? => match &before {
                    Some(json) => {
                        let kept: serde_json::Value =
                            serde_json::from_str(json).map_err(damaged)?;
                        let mut old = Item::deserialize(&kept).map_err(damaged)?;
                        old.price_with_vat = None;
                        self.save_item(actor, Some(record), &old)?;
                        if let Some(second) = kept.get("second_price") {
                            let second = Option::deserialize(second).map_err(damaged)?;
                            self.set_second_price(actor, record, second)?;
                        }
                    }
                    None => self.delete_item(actor, record)?,
                },
                _ => {}
            }
            if before.is_none() {
                let external = match what.as_str() {
                    "supplier" => Some(PartnerKind::Supplier.code()),
                    "customer" => Some(PartnerKind::Customer.code()),
                    "item" => Some("item"),
                    "document" => Some("document"),
                    _ => None,
                };
                if let Some(external) = external {
                    self.conn.execute(
                        "DELETE FROM external_code WHERE what = ?1 AND record = ?2",
                        params![external, record],
                    )?;
                }
            }
            self.conn
                .execute("DELETE FROM import_item WHERE id = ?1", [id])?;
        }
        Ok(())
    }
}

/// The code of a currency other than lei.
pub(crate) fn foreign(text: &str) -> Result<Option<String>> {
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("RON") || text.eq_ignore_ascii_case("LEI") {
        return Ok(None);
    }
    currency_code(text).map(Some)
}

/// The notes of an imported invoice, with what has no field of its own.
fn invoice_notes(head: &Fields) -> String {
    let mut notes = vec![get(head, "facturainformatiisuplimentare").to_owned()];
    for (tag, label) in [
        ("facturagreutate", "Greutate"),
        ("facturaaccize", "Accize"),
        ("facturaindexdescarcarespv", "ID recipisă SPV"),
    ] {
        let value = get(head, tag);
        if !value.is_empty() {
            notes.push(format!("{label}: {value}"));
        }
    }
    notes.retain(|n| !n.is_empty());
    notes.join("; ")
}

/// The record with the fields that the mapping names, for DBF, CSV and XLSX files.
fn mapped(kind: ImportKind, data: &FileData, record: &Record, options: &ImportOptions) -> Record {
    if !data.root.is_empty() {
        return record.clone();
    }
    let mut fields = Fields::new();
    for column in &data.columns {
        let own = field_name(column);
        let target = options.mapping.get(column).cloned().unwrap_or_else(|| {
            if options.mapping.is_empty() {
                kind.field_for(column)
            } else {
                String::new()
            }
        });
        if kind.fields().contains(&target.as_str())
            && let Some(value) = record.fields.get(&own)
        {
            fields.insert(target, value.clone());
        }
    }
    // As in the reference program, a new article of a table without a type is goods.
    if kind == ImportKind::Items && !fields.contains_key("tip") {
        fields.insert("tipimplicit".to_owned(), "01".to_owned());
    }
    Record {
        fields,
        lines: Vec::new(),
    }
}
