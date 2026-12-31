//! SAF-T, declaration D406: what goes into the file, the tax code of every line and the
//! problems that must be settled before the file is written.

mod codes;
mod collect;
mod xml;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::{Months, NaiveDate};
use rusqlite::{Transaction, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::currency::Rate;
use crate::decimal::Percent;
use crate::document::Deductibility;
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::period::Month;
use crate::{Error, Result};

pub use codes::{TaxCode, tax_codes};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Declaration {
    #[default]
    #[serde(rename = "L")]
    Monthly,
    #[serde(rename = "T")]
    Quarterly,
    /// The yearly declaration of the fixed assets.
    #[serde(rename = "A")]
    Assets,
    /// The declaration of the stock, only when ANAF asks for it.
    #[serde(rename = "C")]
    Stock,
    /// Companies from abroad that are registered for VAT here, by month and by quarter.
    /// ANAF's list of codes says what they report: invoices, products, units and taxes,
    /// without accounts, partners, journal and payments.
    #[serde(rename = "NL")]
    NonResidentMonthly,
    #[serde(rename = "NT")]
    NonResidentQuarterly,
}

impl Declaration {
    const fn code(self) -> &'static str {
        match self {
            Declaration::Monthly => "L",
            Declaration::Quarterly => "T",
            Declaration::Assets => "A",
            Declaration::Stock => "C",
            Declaration::NonResidentMonthly => "NL",
            Declaration::NonResidentQuarterly => "NT",
        }
    }

    /// Accounting entries and invoices.
    const fn accounting(self) -> bool {
        matches!(self, Declaration::Monthly | Declaration::Quarterly)
    }

    const fn non_resident(self) -> bool {
        matches!(
            self,
            Declaration::NonResidentMonthly | Declaration::NonResidentQuarterly
        )
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct SaftRequest {
    #[serde(default)]
    pub declaration: Declaration,
    /// The reported month, or the last one of the quarter. A yearly declaration takes
    /// the whole year of it.
    pub month: Month,
    /// The test declaration D406T has its own namespace.
    #[serde(default)]
    pub test: bool,
    /// The fiscal regime of the company, a code of [`VAT_STATUSES`]. Empty to take it from
    /// the company settings.
    #[serde(default)]
    pub vat_status: String,
}

/// `TaxAccountingBasis` of the schema `Ro_SAFT_Schema_v249`, with what each value is for.
pub const ACCOUNTING_BASES: [(&str, &str); 12] = [
    ("A", "Societăți comerciale (contabilitate, OMFP 1802/2014)"),
    ("I", "Contabilitate de facturare"),
    ("IFRS", "Standarde internaționale (IFRS)"),
    ("ONG", "Persoană juridică fără scop patrimonial"),
    (
        "ONGE",
        "Organizație fără scop patrimonial cu activități economice",
    ),
    ("IFN", "Instituție financiară nebancară"),
    ("INSURANCE", "Asigurări, brokeri de asigurare"),
    ("BANK", "Instituție de credit"),
    ("NORMA39", "Norma nr. 39 (sector asigurări, ASF)"),
    ("NORMA36", "Norma nr. 36 (fonduri de garantare)"),
    ("NORMA14", "Norma nr. 14 (pensii private)"),
    ("BNR6", "Ordinul BNR nr. 6"),
];

/// `Nomenclator_Regim_fiscal` of the ANAF list.
pub const VAT_STATUSES: [(&str, &str); 5] = [
    ("100010", "Înregistrat în scopuri de TVA"),
    (
        "100020",
        "Regim special de scutire pentru întreprinderile mici",
    ),
    (
        "100030",
        "Cod de TVA anulat din oficiu (art. 316 alin. (11))",
    ),
    (
        "100040",
        "Înregistrat în scopuri de TVA, cu TVA la încasare",
    ),
    ("100050", "Persoană neimpozabilă"),
];

impl crate::ledger::Ledger {
    /// The accounting type of the company (`Tip contabilitate`), a code of
    /// [`ACCOUNTING_BASES`].
    pub fn saft_basis(&self) -> crate::Result<String> {
        Ok(self
            .setting("saft.basis")?
            .unwrap_or_else(|| "A".to_owned()))
    }

    /// The representative: what the declaration keeps, else the general data of the
    /// statements, else the one who signs the VAT returns.
    pub fn saft_contact(&self) -> crate::Result<Contact> {
        let own = self.declaration_fields("saft", "")?;
        let general = self.general_data()?;
        let signer = self.declarant()?;
        let first = |key: &str, others: [&str; 2]| {
            [own.get(key).map_or("", String::as_str)]
                .into_iter()
                .chain(others)
                .map(str::trim)
                .find(|text| !text.is_empty())
                .unwrap_or_default()
                .to_owned()
        };
        Ok(Contact {
            last_name: first("last_name", [&general.contact_last_name, &signer.last_name]),
            first_name: first(
                "first_name",
                [&general.contact_first_name, &signer.first_name],
            ),
            function: first("function", [&signer.function, "ADMINISTRATOR"]),
            phone: first("phone", [&general.phone, &signer.phone]),
            email: first("email", [&signer.email, ""]),
            site: first("site", ["", ""]),
        })
    }

    /// The fiscal regime that the file states when none is chosen.
    pub fn saft_vat_status(&self) -> crate::Result<&'static str> {
        Ok(match self.settings()?.vat {
            crate::ledger::VatMode::None => "100020",
            _ if self.options()?.cash_vat => "100040",
            _ => "100010",
        })
    }

    /// Takes off every tax code that was chosen for an entry or a document.
    pub fn clear_saft_codes(&mut self, actor: &crate::ledger::Actor) -> crate::Result<usize> {
        let tx = self.write()?;
        let taken = tx.execute("DELETE FROM saft_entry_code", [])?
            + tx.execute("DELETE FROM saft_document_code", [])?;
        crate::ledger::log(
            &tx,
            actor,
            "anulare coduri de taxă SAF-T",
            &taken.to_string(),
        )?;
        tx.commit()?;
        Ok(taken)
    }

    pub fn save_saft_basis(
        &mut self,
        actor: &crate::ledger::Actor,
        code: &str,
    ) -> crate::Result<()> {
        if !ACCOUNTING_BASES.iter().any(|b| b.0 == code) {
            return Err(crate::Error::OutOfRange("Tip contabilitate"));
        }
        let tx = self.write()?;
        crate::ledger::put_setting(&tx, "saft.basis", code)?;
        crate::ledger::log(&tx, actor, "tip contabilitate SAF-T", code)?;
        tx.commit()?;
        Ok(())
    }
}

impl SaftRequest {
    pub fn period(&self) -> Result<(NaiveDate, NaiveDate)> {
        let end = self.month.last_day();
        let start = match self.declaration {
            Declaration::Monthly | Declaration::Stock | Declaration::NonResidentMonthly => {
                self.month.first_day()
            }
            Declaration::Quarterly | Declaration::NonResidentQuarterly => {
                if !self.month.is_quarter_end() {
                    return Err(Error::Rule(
                        "Pentru declarația trimestrială alegeți ultima lună a trimestrului"
                            .to_owned(),
                    ));
                }
                self.month
                    .first_day()
                    .checked_sub_months(Months::new(2))
                    .ok_or(Error::InvalidPeriod)?
            }
            Declaration::Assets => self.month.year_start(),
        };
        let end = match self.declaration {
            Declaration::Assets => Month::new(self.month.year(), 12)?.last_day(),
            _ => end,
        };
        Ok((start, end))
    }
}

/// What the header needs from the company configuration and the general data.
#[derive(Debug, Clone, Default)]
pub struct SaftCompany {
    pub name: String,
    pub tax_code: String,
    pub county: String,
    pub city: String,
    pub address: String,
    pub iban: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Problem {
    pub message: String,
    /// A blocking problem stops the file.
    pub blocking: bool,
    /// Set when choosing a code for this entry solves it.
    pub entry: Option<i64>,
    /// Set, with the rate, when choosing a code for the document solves it.
    pub document: Option<i64>,
    pub rate: Option<Percent>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccountLine {
    pub symbol: Symbol,
    /// Its `AccountID`; empty when the list of ANAF does not have it.
    pub account: String,
    pub name: String,
    pub kind: &'static str,
    /// Debit minus credit.
    pub opening: Money,
    pub debit: Money,
    pub credit: Money,
    pub closing: Money,
    /// `Tip taxă` and `Cod taxă prestabilit`.
    pub tax_type: &'static str,
    pub tax_code: String,
    /// It has a balance or a turnover, so the file lists it.
    pub used: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PartnerLine {
    pub supplier: bool,
    /// The partner code of the file: the type and the tax code.
    pub registration: String,
    pub code: String,
    pub name: String,
    pub country: String,
    pub county: String,
    pub city: String,
    pub account: Symbol,
    pub saft_account: String,
    pub opening: Money,
    pub closing: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProductLine {
    pub code: String,
    pub name: String,
    pub unit: String,
    pub saft_unit: &'static str,
    pub item_type: String,
    pub barcode: String,
    pub nc_code: String,
    pub group: String,
    pub service: bool,
}

/// Tax information of one transaction or invoice line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Tax {
    pub code: String,
    pub base: Money,
    pub amount: Money,
}

/// What a line in foreign currency adds to its amount in lei.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Foreign {
    pub currency: String,
    /// In the currency, without sign.
    pub amount: Money,
    pub rate: Rate,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct EntryTax {
    pub debit: Vec<Tax>,
    pub credit: Vec<Tax>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EntryLine {
    pub id: i64,
    pub date: NaiveDate,
    pub document: String,
    pub kind: String,
    pub debit: Symbol,
    pub credit: Symbol,
    pub amount: Money,
    pub explanation: String,
    pub debit_code: String,
    pub credit_code: String,
    pub debit_type: &'static str,
    pub credit_type: &'static str,
    pub tax_base: Money,
    pub tax_percent: String,
    pub tax_amount: Money,
    /// The `AccountID` of the two sides.
    pub debit_saft: String,
    pub credit_saft: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct InvoiceLine {
    pub number: u32,
    pub account: String,
    /// The account of the books, the warehouse and the type of purchase, for the screen.
    pub symbol: Symbol,
    pub warehouse: String,
    pub deductibility: Deductibility,
    pub product: String,
    pub name: String,
    pub quantity: String,
    pub unit: &'static str,
    pub price: Money,
    pub value: Money,
    pub taxes: Vec<Tax>,
    pub rate: Percent,
    pub foreign: Option<Foreign>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Invoice {
    pub id: i64,
    pub sale: bool,
    pub number: String,
    pub date: NaiveDate,
    pub partner: String,
    pub name: String,
    pub city: String,
    pub country: String,
    pub account: String,
    pub cash_vat: bool,
    pub document_date: Option<NaiveDate>,
    /// 380, 381 for a credit note or 389 for a self-billed invoice.
    pub invoice_type: &'static str,
    pub self_billed: bool,
    pub net: Money,
    pub gross: Money,
    pub lines: Vec<InvoiceLine>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaymentRecord {
    pub entry: i64,
    pub date: NaiveDate,
    pub number: String,
    pub description: String,
    /// `01` cash, `03` without cash.
    pub method: &'static str,
    pub account: String,
    pub partner: String,
    pub supplier: bool,
    pub settled: String,
    /// ANAF's guide of D406 (section 4.3): `D` for a receipt and `C` for a payment.
    pub side: &'static str,
    /// `Preluat`: the accountant can leave a payment out.
    pub taken: bool,
    pub amount: Money,
    pub tax_code: String,
    pub tax_base: Money,
    pub tax_percent: Percent,
    pub tax_note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct StockLine {
    pub warehouse: String,
    pub warehouse_name: String,
    pub product: String,
    pub item_type: String,
    pub account: String,
    pub nc_code: String,
    pub unit: &'static str,
    pub unit_price: Money,
    pub opening_quantity: String,
    pub opening_value: Money,
    /// What came in and what went out in the period.
    pub in_quantity: String,
    pub in_value: Money,
    pub out_quantity: String,
    pub out_value: Money,
    pub closing_quantity: String,
    pub closing_value: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct MovementLine {
    pub reference: String,
    pub date: NaiveDate,
    pub code: &'static str,
    pub document_type: String,
    pub document: String,
    pub warehouse: String,
    pub partner: String,
    pub account: String,
    pub customer: String,
    pub supplier: String,
    pub product: String,
    /// As the document of the movement has them: a sale is positive.
    pub quantity: String,
    pub unit: &'static str,
    pub value: Money,
    /// The change of the stock.
    pub received: i64,
    pub change: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct AssetLine {
    pub number: String,
    pub name: String,
    pub account: String,
    /// The supplier of the purchase document, when the books have it.
    pub supplier: Option<AssetSupplier>,
    pub class: String,
    pub date: NaiveDate,
    pub cost_begin: Money,
    pub cost_end: Money,
    pub months: u32,
    pub addition: Money,
    pub disposal: Money,
    pub book_begin: Money,
    pub method: &'static str,
    /// Percent of the value in a year, in hundredths.
    pub yearly_percent: Percent,
    pub depreciation: Money,
    pub appreciation: Money,
    pub accumulated: Money,
    pub book_end: Money,
}

#[derive(Debug, Clone, Serialize)]
pub struct AssetSupplier {
    /// The partner code of the file.
    pub registration: String,
    pub name: String,
    pub city: String,
    pub country: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AssetMovement {
    pub id: String,
    pub asset: String,
    pub code: &'static str,
    pub description: String,
    pub date: NaiveDate,
    pub transaction: String,
    pub cost: Money,
    /// What the transaction changed in the net value, as ANAF's guide (section 4.5) says.
    pub book: Money,
    pub amount: Money,
}

/// `Reprezentant` and how to reach him, as the screen of the declaration keeps them.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Contact {
    pub last_name: String,
    pub first_name: String,
    pub function: String,
    pub phone: String,
    pub email: String,
    pub site: String,
}

/// Everything of the file except the journal, which is read while it is written.
#[derive(Debug, Clone, Serialize)]
pub struct SaftData {
    pub declaration: Declaration,
    /// `TaxAccountingBasis`, the accounting type of the company.
    pub basis: String,
    pub contact: Contact,
    /// The pro-rata of the month, typed on return 300.
    pub pro_rata: Percent,
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub accounts: Vec<AccountLine>,
    pub partners: Vec<PartnerLine>,
    pub products: Vec<ProductLine>,
    pub entries: Vec<EntryLine>,
    pub invoices: Vec<Invoice>,
    pub payments: Vec<PaymentRecord>,
    pub stock: Vec<StockLine>,
    pub movements: Vec<MovementLine>,
    pub assets: Vec<AssetLine>,
    pub asset_movements: Vec<AssetMovement>,
    pub problems: Vec<Problem>,
    #[serde(skip)]
    pub(crate) taxes: HashMap<i64, EntryTax>,
    /// VAT codes used, with their percent.
    #[serde(skip)]
    pub(crate) tax_table: BTreeSet<String>,
    #[serde(skip)]
    pub(crate) units: BTreeMap<&'static str, &'static str>,
    /// The partner code of each partner account.
    #[serde(skip)]
    pub(crate) partner_codes: HashMap<Symbol, (String, bool)>,
    /// The partner code of each entry that a document or a payment made.
    #[serde(skip)]
    pub(crate) entry_partners: HashMap<i64, (String, bool)>,
    /// The partner code of the company itself, for what names no partner.
    #[serde(skip)]
    pub(crate) own_code: String,
    /// The currency side of the entries that have one, per account.
    #[serde(skip)]
    pub(crate) foreign: HashMap<(i64, Symbol), Foreign>,
}

impl SaftData {
    /// The partner code of one side of an entry, and whether it is a supplier.
    pub(crate) fn partner_of(&self, entry: i64, account: &Symbol) -> Option<(&str, bool)> {
        self.partner_codes
            .get(account)
            .or_else(|| self.entry_partners.get(&entry))
            .map(|(code, supplier)| (code.as_str(), *supplier))
    }
}

/// A file ready to be written. It holds a read transaction, so the books do not change
/// between the checks and the last byte.
pub struct SaftFile<'a> {
    ledger: &'a Ledger,
    _snapshot: Transaction<'a>,
    company: SaftCompany,
    request: SaftRequest,
    data: SaftData,
}

impl Ledger {
    /// The tables of the declaration with their problems, for the screen.
    pub fn saft_preview(&self, company: &SaftCompany, request: &SaftRequest) -> Result<SaftData> {
        let _snapshot = self.conn.unchecked_transaction()?;
        let mut data = self.saft_data(company, request)?;
        self.list_unused_accounts(&mut data)?;
        if request.declaration.accounting() {
            data.entries = self.saft_entries(&data)?;
        }
        Ok(data)
    }

    /// Refuses when a blocking problem is left.
    pub fn saft_file<'a>(
        &'a self,
        company: &SaftCompany,
        request: &SaftRequest,
    ) -> Result<SaftFile<'a>> {
        let snapshot = self.conn.unchecked_transaction()?;
        let data = self.saft_data(company, request)?;
        let blocking: Vec<&str> = data
            .problems
            .iter()
            .filter(|p| p.blocking)
            .map(|p| p.message.as_str())
            .collect();
        if !blocking.is_empty() {
            let shown = blocking.len().min(10);
            let mut message = format!(
                "Fișierul SAF-T nu poate fi scris. {} probleme de rezolvat:\n{}",
                blocking.len(),
                blocking[..shown].join("\n")
            );
            if blocking.len() > shown {
                message.push_str("\n…");
            }
            return Err(Error::Rule(message));
        }
        Ok(SaftFile {
            ledger: self,
            _snapshot: snapshot,
            company: company.clone(),
            request: request.clone(),
            data,
        })
    }

    /// The code that the accountant chose for an entry. An empty one removes the choice.
    pub fn save_saft_entry_code(&mut self, actor: &Actor, entry: i64, code: &str) -> Result<()> {
        self.entry(entry)?;
        check_code(code)?;
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM saft_entry_code WHERE entry = ?1", [entry])?;
        if !code.is_empty() {
            tx.execute(
                "INSERT INTO saft_entry_code VALUES (?1, ?2)",
                params![entry, code],
            )?;
        }
        log(
            &tx,
            actor,
            "cod taxă SAF-T",
            &format!("articol {entry} {code}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn save_saft_document_code(
        &mut self,
        actor: &Actor,
        document: i64,
        rate: Percent,
        code: &str,
    ) -> Result<()> {
        self.document(document)?;
        check_code(code)?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM saft_document_code WHERE document = ?1 AND rate = ?2",
            params![document, rate.units()],
        )?;
        if !code.is_empty() {
            tx.execute(
                "INSERT INTO saft_document_code VALUES (?1, ?2, ?3)",
                params![document, rate.units(), code],
            )?;
        }
        log(
            &tx,
            actor,
            "cod taxă SAF-T",
            &format!("document {document} {code}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// `Cod taxă prestabilit`: every entry on the account that has no tax of its own takes
    /// this code.
    pub fn save_saft_account_code(
        &mut self,
        actor: &Actor,
        account: &Symbol,
        code: &str,
    ) -> Result<()> {
        self.account(account)?;
        let code = if code == codes::NO_CODE { "" } else { code };
        check_code(code)?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM saft_account_code WHERE account = ?1",
            [account],
        )?;
        if !code.is_empty() {
            tx.execute(
                "INSERT INTO saft_account_code VALUES (?1, ?2)",
                params![account, code],
            )?;
        }
        log(&tx, actor, "cont taxă SAF-T", &format!("{account} {code}"))?;
        tx.commit()?;
        Ok(())
    }

    /// `Preluat` of a payment.
    pub fn take_saft_payment(&mut self, actor: &Actor, entry: i64, taken: bool) -> Result<()> {
        self.entry(entry)?;
        let tx = self.write()?;
        tx.execute(
            "INSERT INTO saft_payment (entry, code, base, percent, note, taken)
             VALUES (?1, '', 0, 0, '', ?2)
             ON CONFLICT (entry) DO UPDATE SET taken = excluded.taken",
            params![entry, taken],
        )?;
        log(
            &tx,
            actor,
            "plată SAF-T",
            &format!("{entry} {}", if taken { "preluată" } else { "nepreluată" }),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The withheld tax of a payment. An empty code removes it.
    pub fn save_saft_payment(
        &mut self,
        actor: &Actor,
        entry: i64,
        code: &str,
        base: Money,
        percent: Percent,
        note: &str,
    ) -> Result<()> {
        self.entry(entry)?;
        check_code(code)?;
        if !(0..=10_000).contains(&percent.units()) {
            return Err(Error::OutOfRange("% impozit"));
        }
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO saft_payment (entry, code, base, percent, note)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (entry) DO UPDATE SET code = excluded.code, base = excluded.base,
                 percent = excluded.percent, note = excluded.note",
            params![entry, code, base, percent.units(), note.trim()],
        )?;
        tx.execute(
            "DELETE FROM saft_payment WHERE entry = ?1 AND code = '' AND taken = 1",
            [entry],
        )?;
        log(
            &tx,
            actor,
            "impozit la plată SAF-T",
            &format!("{entry} {code}"),
        )?;
        tx.commit()?;
        Ok(())
    }
}

fn check_code(code: &str) -> Result<()> {
    if code.is_empty() || codes::CODES.contains_key(code) {
        Ok(())
    } else {
        Err(Error::Rule(format!(
            "Codul de taxă {code} nu este în nomenclatorul ANAF"
        )))
    }
}
