//! Reads the books into the tables of the declaration.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{Datelike, Days, NaiveDate};
use rusqlite::{OptionalExtension, params};

use super::codes::{self, CHART, CODES, Facts, NO_CODE, deductibility_codes, unit_code, vat_code};
use super::{
    AccountLine, AssetLine, AssetMovement, AssetSupplier, Contact, Declaration, EntryLine,
    EntryTax, Foreign, Invoice, InvoiceLine, MovementLine, PartnerLine, PaymentRecord, Problem,
    ProductLine, SaftCompany, SaftData, SaftRequest, StockLine, Tax, VAT_STATUSES,
};
use crate::account::{Function, Symbol};
use crate::asset::{EventKind, Method};
use crate::catalog::GroupCategory;
use crate::company::has_valid_control_digit;
use crate::decimal::{Percent, Price, Quantity};
use crate::document::{
    Deductibility, Direction, Document, DocumentFilter, Line, is_discount, vat_groups,
};
use crate::ledger::{Entry, Ledger};
use crate::money::Money;
use crate::partner::{Partner, PartnerKind};
use crate::stock::{Source, StockKind};
use crate::{Error, Result};

/// Accounts of third parties, so that money against them is a payment or a receipt.
const PARTNER_ACCOUNTS: [&str; 12] = [
    "401", "403", "404", "405", "408", "409", "411", "413", "418", "419", "461", "462",
];

fn is_vat(account: &Symbol) -> bool {
    ["4426", "4427", "4428"].contains(&account.synthetic())
}

/// Cash, bank, and the advances out of which employees pay.
fn is_money(account: &Symbol) -> bool {
    ["531", "512", "542"]
        .iter()
        .any(|a| account.as_str().starts_with(a))
}

/// What the file says for a locality that nobody typed.
const NOT_DECLARED: &str = "Nedeclarat";

fn city_of(typed: &str) -> String {
    match typed.trim() {
        "" => NOT_DECLARED.to_owned(),
        city => city.to_owned(),
    }
}

/// The `AccountID` of an account, empty when the list of ANAF does not have it.
pub(super) fn mapped(account: &Symbol) -> String {
    CHART.id(account).unwrap_or_default()
}

fn price_money(price: Price) -> Money {
    let units = price.units();
    Money::from_bani((units + units.signum() * 50) / 100)
}

fn tax(code: &str, base: Money, amount: Money) -> Tax {
    Tax {
        code: code.to_owned(),
        base,
        amount,
    }
}

/// The type of the partner code and its tax code, as the schema documentation gives it.
/// The second value is false when the tax code of a Romanian partner is not a valid one.
fn partner_code(partner: &Partner) -> (String, bool) {
    let raw: String = partner
        .tax_code
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_uppercase();
    let country = partner.country.as_str();
    let prefix = if country == "GR" { "EL" } else { country };
    let own = raw.strip_prefix(prefix).unwrap_or(&raw);
    let digits = !own.is_empty() && own.bytes().all(|b| b.is_ascii_digit());
    if country == "RO" {
        return match own {
            "" => (format!("04{}", partner.code), true),
            _ if !digits => (format!("04{own}"), true),
            _ => {
                let kind = if own.len() == 13 { "03" } else { "00" };
                (format!("{kind}{own}"), has_valid_control_digit(own))
            }
        };
    }
    // A partner without a tax code is not registered for VAT in its country.
    let (kind, own) = match (codes::in_eu(country), own) {
        (true, "") => ("05", partner.code.as_str()),
        (true, own) => ("01", own),
        (false, "") => ("06", partner.code.as_str()),
        (false, own) => ("02", own),
    };
    (format!("{kind}{prefix}{own}"), true)
}

/// Adds the taxes of one code together.
fn gathered(taxes: Vec<Tax>) -> Vec<Tax> {
    let mut result: Vec<Tax> = Vec::new();
    for new in taxes {
        match result.iter_mut().find(|t| t.code == new.code) {
            Some(tax) => {
                tax.base += new.base;
                tax.amount += new.amount;
            }
            None => result.push(new),
        }
    }
    result
}

/// The codes alone. ANAF's guide of D406 (section 3): the amounts of a tax stand on the line
/// of its base, and what the other lines of the invoice carry is zero.
fn codes_of(taxes: &[Tax]) -> Vec<Tax> {
    taxes
        .iter()
        .map(|t| tax(&t.code, Money::ZERO, Money::ZERO))
        .collect()
}

/// Accounts of debts and receivables, whose entries name a partner.
pub(super) fn names_partner(account: &Symbol) -> bool {
    PARTNER_ACCOUNTS
        .iter()
        .any(|a| account.as_str().starts_with(a))
}

fn kind_of(function: Function) -> &'static str {
    match function {
        Function::Asset => "Activ",
        Function::Liability => "Pasiv",
        Function::Both => "Bifunctional",
    }
}

fn type_of(code: Option<&String>) -> &'static str {
    code.and_then(|c| CODES.get(c.as_str()))
        .map_or(codes::NO_TAX, codes::TaxCode::tax_type)
}

fn check_company(company: &SaftCompany, contact: &Contact, problems: &mut Problems) {
    for (value, what) in [
        (&company.name, "denumirea societății"),
        (&company.tax_code, "codul fiscal al societății"),
        (&company.city, "localitatea societății"),
        (&contact.last_name, "numele reprezentantului"),
        (&contact.first_name, "prenumele reprezentantului"),
        (&contact.phone, "telefonul"),
    ] {
        if value.trim().is_empty() {
            problems.block(format!("Completați {what} în pagina Informații generale"));
        }
    }
    if company.iban.trim().is_empty() {
        problems.warn("Societatea nu are cont IBAN; se raportează „Fara cont bancar”");
    }
}

/// What came into a stock and what went out of it: the quantity in units, and the value.
#[derive(Clone, Copy, Default)]
struct Flow {
    received: (i64, Money),
    issued: (i64, Money),
}

#[derive(Default)]
struct Problems(Vec<Problem>);

impl Problems {
    fn push(&mut self, message: String, blocking: bool) {
        self.0.push(Problem {
            message,
            blocking,
            entry: None,
            document: None,
            rate: None,
        });
    }

    fn block(&mut self, message: impl Into<String>) {
        self.push(message.into(), true);
    }

    fn warn(&mut self, message: impl Into<String>) {
        self.push(message.into(), false);
    }
}

/// The codes of one VAT group of a document, or why they are unknown.
struct Coding<'a> {
    document: &'a Document,
    country: &'a str,
    /// Codes chosen by the accountant per rate.
    chosen: HashMap<i64, String>,
}

impl Coding<'_> {
    fn facts(&self, rate: Percent, cash_vat: bool) -> Facts<'_> {
        Facts {
            purchase: self.document.header.direction == Direction::In,
            kind: &self.document.header.kind,
            cash_vat,
            rate: rate.units(),
            country: self.country,
            date: self.document.header.date,
        }
    }

    fn code(&self, rate: Percent, cash_vat: bool) -> std::result::Result<String, &'static str> {
        let code = vat_code(&self.facts(rate, cash_vat))?;
        Ok(if self.document.header.direction == Direction::In {
            codes::pro_rata_code(&self.document.header.kind, rate.units(), code)
        } else {
            code
        })
    }

    /// The tax of the part of the VAT that cannot be deducted.
    fn kept(
        &self,
        rate: Percent,
        deductibility: Deductibility,
        value: Money,
        vat: Money,
    ) -> std::result::Result<Tax, &'static str> {
        let code = match self.chosen.get(&rate.units()) {
            Some(code) => code.clone(),
            None => {
                let code = self.code(rate, false)?;
                deductibility_codes(&code, deductibility)
                    .pop()
                    .unwrap_or(code)
            }
        };
        Ok(tax(&code, value, vat))
    }

    /// The taxes of some value and VAT of one rate and deductibility.
    fn taxes(
        &self,
        rate: Percent,
        deductibility: Deductibility,
        value: Money,
        vat: Money,
        cash_vat: bool,
    ) -> std::result::Result<Vec<Tax>, &'static str> {
        if let Some(code) = self.chosen.get(&rate.units()) {
            return Ok(vec![tax(code, value, vat)]);
        }
        let code = self.code(rate, cash_vat)?;
        let codes = if self.document.header.direction == Direction::In && !vat.is_zero() {
            deductibility_codes(&code, deductibility)
        } else {
            vec![code]
        };
        if let [first, second] = codes.as_slice() {
            // Half can be deducted and half cannot.
            let kept = vat.scaled(1, 2).map_err(|_| "suma este prea mare")?;
            let base = value.scaled(1, 2).map_err(|_| "suma este prea mare")?;
            return Ok(vec![
                tax(first, value - base, vat - kept),
                tax(second, base, kept),
            ]);
        }
        Ok(codes.iter().map(|c| tax(c, value, vat)).collect())
    }
}

impl Ledger {
    pub(super) fn saft_data(
        &self,
        company: &SaftCompany,
        request: &SaftRequest,
    ) -> Result<SaftData> {
        let (start, end) = request.period()?;
        let status = &request.vat_status;
        if !status.is_empty() && !VAT_STATUSES.iter().any(|(code, _)| code == status) {
            return Err(Error::OutOfRange("Regim TVA"));
        }
        let declaration = request.declaration;
        let mut problems = Problems::default();
        let contact = self.saft_contact()?;
        check_company(company, &contact, &mut problems);
        let pro_rata = self
            .declaration_fields("300", &request.month.to_string())?
            .get("pro_rata")
            .map_or("100", String::as_str)
            .parse()?;
        let mut data = SaftData {
            // ANAF's list of codes: `I` is the invoice accounting of non-residents.
            basis: if declaration.non_resident() {
                "I".to_owned()
            } else {
                self.saft_basis()?
            },
            contact,
            pro_rata,
            declaration,
            start,
            end,
            accounts: Vec::new(),
            partners: Vec::new(),
            products: Vec::new(),
            entries: Vec::new(),
            invoices: Vec::new(),
            payments: Vec::new(),
            stock: Vec::new(),
            movements: Vec::new(),
            assets: Vec::new(),
            asset_movements: Vec::new(),
            problems: Vec::new(),
            taxes: HashMap::new(),
            tax_table: std::collections::BTreeSet::new(),
            units: BTreeMap::new(),
            partner_codes: HashMap::new(),
            entry_partners: HashMap::new(),
            foreign: HashMap::new(),
            own_code: format!(
                "00{}",
                company
                    .tax_code
                    .trim_start_matches(|c: char| !c.is_ascii_digit())
            ),
        };
        if declaration.non_resident() {
            self.saft_taxes(start, end, &mut problems)?;
            // There is no journal, so only the documents have to be coded.
            problems.0.retain(|p| p.entry.is_none());
            self.saft_invoices(&mut data, &mut problems)?;
        } else {
            self.saft_accounts(&mut data, &mut problems)?;
        }
        if declaration.accounting() {
            if self
                .entries(start, end)?
                .iter()
                .any(|e| e.debit.is_off_balance() || e.credit.is_off_balance())
            {
                problems.warn(
                    "Articolele pe conturi în afara bilanțului (clasele 8 și 9) nu se raportează",
                );
            }
            self.saft_partners(&mut data, &mut problems)?;
            data.taxes = self.saft_taxes(start, end, &mut problems)?;
            data.foreign = self.saft_foreign(start, end)?;
            self.saft_invoices(&mut data, &mut problems)?;
            self.saft_payments(&mut data)?;
        }
        if declaration != Declaration::Assets {
            self.saft_products(&mut data, &mut problems)?;
        }
        if declaration == Declaration::Stock {
            self.saft_stock(&mut data)?;
            if data.stock.is_empty() {
                problems.block("Nu există stocuri de declarat în perioadă");
            }
        }
        if declaration == Declaration::Assets {
            self.saft_assets(&mut data, &mut problems)?;
        }
        if data.accounts.is_empty()
            && data.products.is_empty()
            && data.assets.is_empty()
            && data.invoices.is_empty()
        {
            problems.block(
                "Nu există conturi cu sold sau rulaj, facturi, produse sau mijloace fixe de declarat",
            );
        }
        let used: Vec<String> = data
            .taxes
            .values()
            .flat_map(|t| t.debit.iter().chain(&t.credit))
            .chain(
                data.invoices
                    .iter()
                    .flat_map(|i| &i.lines)
                    .flat_map(|l| &l.taxes),
            )
            .map(|t| t.code.clone())
            .chain(
                data.payments
                    .iter()
                    .filter(|p| p.taken)
                    .map(|p| p.tax_code.clone()),
            )
            .filter(|code| code != NO_CODE)
            .collect();
        data.tax_table = used.into_iter().collect();
        if data.tax_table.iter().any(|c| codes::follows_pro_rata(c)) {
            problems.warn(format!(
                "Există achiziții cu pro-rată. Fișierul are pro-rata de {pro_rata}% din decontul \
                 300 al lunii"
            ));
        }
        data.problems = problems.0;
        Ok(data)
    }

    fn saft_accounts(&self, data: &mut SaftData, problems: &mut Problems) -> Result<()> {
        let mut unsplit = HashSet::new();
        let preset = self.saft_presets()?;
        // Also an account whose entries cancel each other stands in the journal.
        for (symbol, sum) in self.sums_of_moved(data.start, data.end)? {
            if symbol.is_off_balance() {
                continue;
            }
            let synthetic = symbol.synthetic();
            let account = mapped(&symbol);
            if account.is_empty() {
                problems.block(format!(
                    "Contul {symbol} nu are corespondent în planul de conturi SAF-T"
                ));
                continue;
            }
            if CHART.split.contains(synthetic) && !sum.current.is_zero() {
                unsplit.insert(synthetic.to_owned());
            }
            let own = self.account(&symbol)?;
            data.accounts.push(AccountLine {
                account,
                name: own.name,
                kind: kind_of(own.function),
                opening: sum.prior.net(),
                debit: sum.current.debit,
                credit: sum.current.credit,
                closing: (sum.prior + sum.current).net(),
                tax_type: type_of(preset.get(&symbol)),
                tax_code: preset
                    .get(&symbol)
                    .map_or(NO_CODE, String::as_str)
                    .to_owned(),
                used: true,
                symbol,
            });
        }
        for account in unsplit {
            problems.block(format!(
                "Contul sintetic {account} are conturi de gradul II. Mutați înregistrările pe \
                 contul de gradul II"
            ));
        }
        Ok(())
    }

    /// `Plan de conturi` of the screen has every account, as in the reference program; the file has only
    /// those with a balance or a turnover.
    pub(super) fn list_unused_accounts(&self, data: &mut SaftData) -> Result<()> {
        let preset = self.saft_presets()?;
        let used: HashSet<Symbol> = data.accounts.iter().map(|a| a.symbol.clone()).collect();
        for own in self.accounts()? {
            if used.contains(&own.symbol) || own.symbol.is_off_balance() {
                continue;
            }
            data.accounts.push(AccountLine {
                account: mapped(&own.symbol),
                name: own.name,
                kind: kind_of(own.function),
                opening: Money::ZERO,
                debit: Money::ZERO,
                credit: Money::ZERO,
                closing: Money::ZERO,
                tax_type: type_of(preset.get(&own.symbol)),
                tax_code: preset
                    .get(&own.symbol)
                    .map_or(NO_CODE, String::as_str)
                    .to_owned(),
                used: false,
                symbol: own.symbol,
            });
        }
        data.accounts.sort_by(|a, b| a.symbol.cmp(&b.symbol));
        Ok(())
    }

    fn saft_presets(&self) -> Result<HashMap<Symbol, String>> {
        let mut statement = self
            .conn
            .prepare("SELECT account, code FROM saft_account_code")?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn saft_partners(&self, data: &mut SaftData, problems: &mut Problems) -> Result<()> {
        let sums = self.sums(data.start, data.end)?;
        let named = self.saft_entry_documents(data.start, data.end)?;
        let mut owners: HashMap<Symbol, String> = HashMap::new();
        for kind in [PartnerKind::Supplier, PartnerKind::Customer] {
            for partner in self.partners(kind)? {
                let supplier = kind == PartnerKind::Supplier;
                let (registration, valid) = partner_code(&partner);
                let entries = named.iter().filter(|n| n.1 == partner.id).map(|n| n.0);
                let mut used = false;
                for entry in entries {
                    data.entry_partners
                        .insert(entry, (registration.clone(), supplier));
                    used = true;
                }
                let Some(account) = partner.account.clone() else {
                    continue;
                };
                data.partner_codes
                    .insert(account.clone(), (registration.clone(), supplier));
                let sum = sums.get(&account);
                if let Some(sum) = sum {
                    if let Some(other) = owners.insert(account.clone(), partner.name.clone()) {
                        problems.block(format!(
                            "Partenerii {other} și {} au același cont {account}",
                            partner.name
                        ));
                    }
                    used |= !sum.prior.net().is_zero() || !sum.current.is_zero();
                }
                if !used {
                    continue;
                }
                // As the reference program, a partner without a locality does not stop the file.
                if partner.city.trim().is_empty() {
                    problems.warn(format!(
                        "Partenerul {} {} nu are localitate; se raportează „{NOT_DECLARED}”",
                        partner.code, partner.name
                    ));
                }
                if !valid {
                    problems.block(format!(
                        "Codul fiscal {} al partenerului {} {} nu este valid",
                        partner.tax_code, partner.code, partner.name
                    ));
                }
                if partner.tax_code.trim().is_empty() {
                    problems.warn(format!(
                        "Partenerul {} nu are cod fiscal; se raportează cu cod intern",
                        partner.name
                    ));
                }
                let (opening, closing) = sum.map_or((Money::ZERO, Money::ZERO), |s| {
                    (s.prior.net(), (s.prior + s.current).net())
                });
                data.partners.push(PartnerLine {
                    supplier,
                    registration,
                    code: partner.code,
                    name: partner.name,
                    country: partner.country,
                    county: partner.county,
                    city: city_of(&partner.city),
                    saft_account: mapped(&account),
                    account,
                    opening,
                    closing,
                });
            }
        }
        for synthetic in ["401", "4111"] {
            let direct = synthetic.parse::<Symbol>()?;
            if sums.contains_key(&direct) && !owners.contains_key(&direct) {
                problems.warn(format!(
                    "Contul {synthetic} are sume fără analitic de partener; ele nu apar la \
                     parteneri"
                ));
            }
        }
        Ok(())
    }

    /// The entries of the period that a document or a payment made, with its partner.
    fn saft_entry_documents(&self, start: NaiveDate, end: NaiveDate) -> Result<Vec<(i64, i64)>> {
        let mut statement = self.conn.prepare(
            "SELECT e.id, d.partner FROM entry e
             JOIN (SELECT document, entry FROM document_entry
                   UNION SELECT document, entry FROM payment WHERE entry IS NOT NULL
                   UNION SELECT document, vat_entry FROM payment WHERE vat_entry IS NOT NULL) l
               ON l.entry = e.id
             JOIN document d ON d.id = l.document
             WHERE e.date BETWEEN ?1 AND ?2",
        )?;
        let rows = statement.query_map([start, end], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn saft_foreign(
        &self,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<HashMap<(i64, Symbol), Foreign>> {
        let mut statement = self.conn.prepare(
            "SELECT f.entry, f.account, f.currency, abs(f.amount), f.rate
             FROM entry_fx f JOIN entry e ON e.id = f.entry WHERE e.date BETWEEN ?1 AND ?2",
        )?;
        let rows = statement.query_map([start, end], |r| {
            let foreign = Foreign {
                currency: r.get(2)?,
                amount: r.get(3)?,
                rate: r.get(4)?,
            };
            Ok(((r.get(0)?, r.get(1)?), foreign))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn partner_countries(&self) -> Result<HashMap<i64, Partner>> {
        let mut all = self.partners(PartnerKind::Supplier)?;
        all.extend(self.partners(PartnerKind::Customer)?);
        Ok(all.into_iter().map(|p| (p.id, p)).collect())
    }

    fn saft_documents(&self, start: NaiveDate, end: NaiveDate) -> Result<Vec<Document>> {
        let filter = DocumentFilter {
            from: Some(start),
            to: Some(end),
            validated: Some(true),
            ..DocumentFilter::default()
        };
        let mut documents = self.documents(Direction::In, &filter)?;
        documents.extend(self.documents(Direction::Out, &filter)?);
        Ok(documents)
    }

    fn coding<'a>(&self, document: &'a Document, country: &'a str) -> Result<Coding<'a>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT rate, code FROM saft_document_code WHERE document = ?1")?;
        let chosen = statement
            .query_map([document.id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Coding {
            document,
            country,
            chosen,
        })
    }

    fn query_entries(&self, sql: &str, parameters: impl rusqlite::Params) -> Result<Vec<Entry>> {
        let mut statement = self.conn.prepare_cached(sql)?;
        let rows = statement.query_map(parameters, Entry::from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The tax code of each side of each entry that carries a tax.
    fn saft_taxes(
        &self,
        start: NaiveDate,
        end: NaiveDate,
        problems: &mut Problems,
    ) -> Result<HashMap<i64, EntryTax>> {
        let mut taxes: HashMap<i64, EntryTax> = HashMap::new();
        // The entries of documents: the codes stand on their bases, or a problem says why not.
        let mut explained: HashSet<i64> = HashSet::new();
        let partners = self.partner_countries()?;
        let country = |id: i64| partners.get(&id).map_or("RO", |p| p.country.as_str());

        for document in self.saft_documents(start, end)? {
            let lines = self.lines(document.id)?;
            let coding = self.coding(&document, country(document.header.partner))?;
            let entries = self.query_entries(
                "SELECT e.* FROM document_entry d JOIN entry e ON e.id = d.entry
                 WHERE d.document = ?1 ORDER BY e.id",
                [document.id],
            )?;
            let failed = self.document_taxes(&document, &coding, &lines, &entries, &mut taxes)?;
            explained.extend(entries.iter().map(|e| e.id));
            for (rate, reason) in failed {
                problems.0.push(Problem {
                    message: format!(
                        "Documentul {} din {} ({}): {reason}. Alegeți codul de taxă",
                        document.header.number,
                        document.header.date.format("%d.%m.%Y"),
                        document.partner_name
                    ),
                    blocking: true,
                    entry: None,
                    document: Some(document.id),
                    rate: Some(rate),
                });
            }
        }

        // Cash VAT becomes due with the payment.
        let mut statement = self.conn.prepare(
            "SELECT p.id, p.document, p.vat_entry FROM payment p JOIN entry e ON e.id = p.vat_entry
             WHERE e.date BETWEEN ?1 AND ?2",
        )?;
        let settled: Vec<(i64, i64, i64)> = statement
            .query_map([start, end], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (payment, document, entry) in settled {
            let document = self.document(document)?;
            let coding = self.coding(&document, country(document.header.partner))?;
            let mut parts = self.conn.prepare_cached(
                "SELECT rate, deductibility, total, vat FROM payment_vat WHERE payment = ?1",
            )?;
            let parts: Vec<(Percent, Deductibility, Money, Money)> = parts
                .query_map([payment], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            let purchase = document.header.direction == Direction::In;
            let found = taxes.entry(entry).or_default();
            for (rate, deductibility, total, vat) in parts {
                let base = total - vat;
                // Only the code of the payment has a row on return 300; that of the invoice
                // says that its VAT waits for the payment.
                let (Ok(due), Ok(waiting)) = (
                    coding.taxes(rate, deductibility, base, vat, false),
                    coding.taxes(rate, deductibility, base, vat, true),
                ) else {
                    continue;
                };
                if purchase {
                    found.debit.extend(due);
                    found.credit.extend(waiting);
                } else {
                    found.debit.extend(waiting);
                    found.credit.extend(due);
                }
            }
        }

        let mut statement = self.conn.prepare(
            "SELECT c.entry FROM closing_entry c JOIN closing_step s ON s.id = c.step
             JOIN entry e ON e.id = c.entry
             WHERE s.step = 'vat' AND e.date BETWEEN ?1 AND ?2",
        )?;
        let closing: HashSet<i64> = statement
            .query_map([start, end], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;

        let preset = self.saft_presets()?;
        let mut statement = self
            .conn
            .prepare("SELECT entry, code FROM saft_entry_code")?;
        let chosen: HashMap<i64, String> = statement
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;

        for entry in self.accounting_entries(start, end)? {
            let id = entry.id;
            if closing.contains(&id) {
                let found = taxes.entry(id).or_default();
                let amount = entry.amount;
                let side = |account: &Symbol| {
                    is_vat(account) || ["4423", "4424"].contains(&account.synthetic())
                };
                if side(&entry.debit) {
                    found.debit = vec![tax(codes::CLOSING, amount, amount)];
                }
                if side(&entry.credit) {
                    found.credit = vec![tax(codes::CLOSING, amount, amount)];
                }
            }
            if let Some(code) = chosen.get(&id) {
                choose(taxes.entry(id).or_default(), &entry, code)?;
            }
            for (account, debit) in [(&entry.debit, true), (&entry.credit, false)] {
                if let Some(code) = preset.get(account) {
                    let found = taxes.entry(id).or_default();
                    let side = if debit {
                        &mut found.debit
                    } else {
                        &mut found.credit
                    };
                    if side.is_empty() {
                        side.push(tax(code, Money::ZERO, entry.amount));
                    }
                }
            }
            let known = taxes
                .get(&id)
                .is_some_and(|t| !t.debit.is_empty() || !t.credit.is_empty());
            if !known && !explained.contains(&id) && (is_vat(&entry.debit) || is_vat(&entry.credit))
            {
                problems.0.push(Problem {
                    message: format!(
                        "Articolul din {} {}={} {} ({}) nu are un cod de taxă cunoscut. Alegeți-l",
                        entry.date.format("%d.%m.%Y"),
                        entry.debit,
                        entry.credit,
                        entry.amount,
                        entry.explanation
                    ),
                    blocking: true,
                    entry: Some(id),
                    document: None,
                    rate: None,
                });
            }
        }
        Ok(taxes)
    }

    /// Codes the entries of one document. Returns the rates whose code is unknown.
    ///
    /// ANAF's guide of D406 (section 3): the information on VAT belongs to the line of the
    /// taxable base, with its amount; the line of the VAT itself carries none.
    fn document_taxes(
        &self,
        document: &Document,
        coding: &Coding<'_>,
        lines: &[Line],
        entries: &[Entry],
        taxes: &mut HashMap<i64, EntryTax>,
    ) -> Result<Vec<(Percent, &'static str)>> {
        let mut failed: Vec<(Percent, &'static str)> = Vec::new();
        let Some(partner) = &document.account else {
            return Ok(failed);
        };
        let direction = document.header.direction;
        let purchase = direction == Direction::In;
        let note = document.header.kind == "A";
        // The invoice of an import has no Romanian VAT; what is paid at customs has.
        let import = purchase && self.is_import(document)?;
        let swapped = |l: &Line| l.value.is_negative() && is_discount(direction, &l.account);
        let mut free: Vec<&Line> = lines.iter().collect();
        let mut groups = vat_groups(lines)?;
        for entry in entries {
            let found = taxes.entry(entry.id).or_default();
            let (vat_debit, vat_credit) = (is_vat(&entry.debit), is_vat(&entry.credit));
            if !vat_debit && !vat_credit {
                let (own, on_debit) = if entry.credit == *partner {
                    (&entry.debit, true)
                } else if entry.debit == *partner {
                    (&entry.credit, false)
                } else {
                    // An invoice takes back the delivery note that it follows.
                    if let Some(taken) = note_taken_back(entry, lines)? {
                        if purchase {
                            found.debit = taken;
                        } else {
                            found.credit = taken;
                        }
                    }
                    continue;
                };
                let turned = purchase != on_debit;
                let of = |d: Option<Deductibility>| -> Vec<&Line> {
                    free.iter()
                        .copied()
                        .filter(|l| l.account == *own && swapped(l) == turned)
                        .filter(|l| d.is_none_or(|d| l.deductibility == d))
                        .collect()
                };
                // The lines of one account and right to deduct make one entry. A document in
                // currency books them by account alone.
                let mine = [
                    Deductibility::Full,
                    Deductibility::Half,
                    Deductibility::NonDeductible,
                ]
                .into_iter()
                .map(|d| of(Some(d)))
                .find(|m| {
                    let sum: Money = m.iter().map(|l| l.value).sum();
                    !m.is_empty() && sum.abs() == entry.amount.abs()
                })
                .unwrap_or_else(|| of(None));
                free.retain(|l| !mine.iter().any(|m| m.id == l.id));
                if import {
                    continue;
                }
                let mine: Vec<Line> = mine.into_iter().cloned().collect();
                let mut coded = Vec::new();
                for group in vat_groups(&mine)? {
                    let (value, vat) = if turned {
                        (-group.value, -group.vat)
                    } else {
                        (group.value, group.vat)
                    };
                    if note {
                        if let Some(code) = codes::not_due(group.rate.units()) {
                            coded.push(tax(code, value, vat));
                        }
                        continue;
                    }
                    let cash = document.cash_vat();
                    match coding.taxes(group.rate, group.deductibility, value, vat, cash) {
                        Ok(due) => coded.extend(due),
                        Err(reason) => failed.push((group.rate, reason)),
                    }
                }
                if on_debit {
                    found.debit = gathered(coded);
                } else {
                    found.credit = gathered(coded);
                }
                continue;
            }
            let other = if vat_debit {
                &entry.credit
            } else {
                &entry.debit
            };
            let at = groups.iter().position(|g| g.vat == entry.amount);
            if vat_debit && vat_credit {
                // Reverse charge. Its base has the amounts.
                if let Some(group) = at.map(|at| groups.remove(at))
                    && let Ok(due) = coding.taxes(
                        group.rate,
                        group.deductibility,
                        group.value,
                        group.vat,
                        false,
                    )
                {
                    found.debit = codes_of(&due);
                    found.credit = codes_of(&due);
                }
            } else if other == partner || names_partner(other) && !import {
                // The VAT of the invoice, or that of a delivery note that goes back.
            } else if let Some(line) = lines
                .iter()
                .find(|l| l.account == *other && l.deductibility != Deductibility::Full)
            {
                // The part that cannot be deducted.
                if let Ok(kept) =
                    coding.kept(line.rate, line.deductibility, Money::ZERO, Money::ZERO)
                {
                    found.credit = vec![kept];
                }
            } else if waiting_retail(entry) {
                // The deferred VAT inside goods kept at sale price.
                if let [group] = groups.as_slice()
                    && let Some(code) = codes::not_due(group.rate.units())
                {
                    let choice = vec![tax(code, entry.amount, entry.amount)];
                    if vat_debit {
                        found.debit = choice;
                    } else {
                        found.credit = choice;
                    }
                }
            } else if let Some(group) = at.map(|at| groups.remove(at)) {
                // VAT without a base in the books: at customs, or of a self-invoice.
                match coding.taxes(
                    group.rate,
                    group.deductibility,
                    group.value,
                    group.vat,
                    false,
                ) {
                    Ok(due) if vat_debit => found.debit = due,
                    Ok(due) => found.credit = due,
                    Err(reason) => failed.push((group.rate, reason)),
                }
            }
        }
        failed.sort_by_key(|f| f.0);
        failed.dedup_by_key(|f| f.0);
        Ok(failed)
    }

    fn saft_invoices(&self, data: &mut SaftData, problems: &mut Problems) -> Result<()> {
        let partners = self.partner_countries()?;
        let warehouses: HashMap<i64, String> = self
            .warehouses()?
            .into_iter()
            .map(|w| (w.id, w.name))
            .collect();
        for document in self.saft_documents(data.start, data.end)? {
            if document.header.kind == "A" {
                continue;
            }
            let Some(partner) = partners.get(&document.header.partner) else {
                continue;
            };
            let sale = document.header.direction == Direction::Out;
            let coding = self.coding(&document, &partner.country)?;
            let cash = document.cash_vat();
            let fx = self.document_fx(document.id)?;
            // A self-invoice books only its VAT, `635 = 4427`: no customer and no income.
            let own = self.is_self_invoice(document.id)?;
            // ANAF's guide of D406 (section 4.2): an import is listed without a tax.
            let import = !sale && self.is_import(&document)?;
            let mut lines = Vec::new();
            for (at, line) in self.lines(document.id)?.into_iter().enumerate() {
                // An unknown code is already among the problems of the entries.
                let taxes = if import {
                    Vec::new()
                } else {
                    coding
                        .taxes(line.rate, line.deductibility, line.value, line.vat, cash)
                        .unwrap_or_default()
                };
                let unit = unit_code(&line.unit);
                if let Some((code, name)) = unit {
                    data.units.insert(code, name);
                } else {
                    problems.block(format!(
                        "Unitatea de măsură „{}” de pe documentul {} nu are cod SAF-T",
                        line.unit, document.header.number
                    ));
                }
                let foreign = match &fx {
                    Some(fx) => self.line_fx(line.id)?.map(|typed| Foreign {
                        currency: fx.currency.clone(),
                        amount: typed.value.max(-typed.value),
                        rate: fx.reception_rate,
                    }),
                    None => None,
                };
                lines.push(InvoiceLine {
                    number: at as u32 + 1,
                    account: if own {
                        "4427".to_owned()
                    } else {
                        mapped(&line.account)
                    },
                    symbol: line.account.clone(),
                    warehouse: line
                        .warehouse
                        .and_then(|id| warehouses.get(&id).cloned())
                        .unwrap_or_default(),
                    deductibility: line.deductibility,
                    product: line.code,
                    name: line.name,
                    quantity: line.quantity.to_string(),
                    unit: unit.map_or("", |u| u.0),
                    price: price_money(line.price),
                    value: line.value,
                    taxes,
                    rate: line.rate,
                    foreign,
                });
            }
            if lines.is_empty() {
                continue;
            }
            let self_billed = own || document.header.kind == "L";
            data.invoices.push(Invoice {
                id: document.id,
                sale,
                number: document.header.number.clone(),
                date: document.header.date,
                partner: partner_code(partner).0,
                name: partner.name.clone(),
                city: city_of(&partner.city),
                country: partner.country.clone(),
                account: if own {
                    mapped(&self.auto_accounts()?.taxes.parse()?)
                } else {
                    document.account.as_ref().map_or_else(String::new, mapped)
                },
                cash_vat: cash,
                document_date: document.header.document_date,
                invoice_type: match () {
                    _ if self_billed => "389",
                    _ if document.total.is_negative() => "381",
                    _ => "380",
                },
                self_billed,
                net: document.value,
                gross: document.total,
                lines,
            });
        }
        Ok(())
    }

    fn saft_payments(&self, data: &mut SaftData) -> Result<()> {
        let mut settled = self.conn.prepare(
            "SELECT d.number FROM payment p JOIN document d ON d.id = p.document
             WHERE p.entry = ?1 ORDER BY d.date",
        )?;
        let mut added = self.conn.prepare(
            "SELECT code, base, percent, note, taken FROM saft_payment WHERE entry = ?1",
        )?;
        for entry in self.entries(data.start, data.end)? {
            let (money, other, side) = match (is_money(&entry.debit), is_money(&entry.credit)) {
                (true, false) => (&entry.debit, &entry.credit, "D"),
                (false, true) => (&entry.credit, &entry.debit, "C"),
                _ => continue,
            };
            if !names_partner(other) {
                continue;
            }
            let (partner, supplier) = data
                .partner_of(entry.id, other)
                .map(|(code, supplier)| (code.to_owned(), supplier))
                .unwrap_or_else(|| (data.own_code.clone(), side == "C"));
            let documents: Vec<String> = settled
                .query_map([entry.id], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let tax: Option<(String, Money, i64, String, bool)> = added
                .query_row([entry.id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .optional()?;
            let (mut tax_code, tax_base, percent, tax_note, taken) =
                tax.unwrap_or_else(|| (String::new(), Money::ZERO, 0, String::new(), true));
            if tax_code.is_empty() {
                NO_CODE.clone_into(&mut tax_code);
            }
            data.payments.push(PaymentRecord {
                entry: entry.id,
                date: entry.date,
                number: if entry.document.is_empty() {
                    entry.id.to_string()
                } else {
                    entry.document.clone()
                },
                description: entry.explanation.clone(),
                method: if money.as_str().starts_with("512") {
                    "03"
                } else {
                    "01"
                },
                account: mapped(other),
                partner,
                supplier,
                settled: documents.join(", "),
                side,
                taken,
                amount: entry.amount,
                tax_code,
                tax_base,
                tax_percent: Percent::from_units(percent),
                tax_note,
            });
        }
        Ok(())
    }

    fn saft_products(&self, data: &mut SaftData, problems: &mut Problems) -> Result<()> {
        let groups = self.groups(GroupCategory::Items)?;
        let types = self.item_types()?;
        let mut without_code = 0;
        for item in self.items()? {
            let kind = types.iter().find(|t| t.code == item.item_type);
            let unit = unit_code(&item.unit);
            match unit {
                Some((code, name)) => {
                    data.units.insert(code, name);
                }
                None => problems.block(format!(
                    "Unitatea de măsură „{}” a articolului {} nu are cod SAF-T",
                    item.unit, item.name
                )),
            }
            without_code += u32::from(item.nc_code.trim().is_empty());
            data.products.push(ProductLine {
                code: item.code,
                name: item.name,
                unit: item.unit,
                saft_unit: unit.map_or("", |u| u.0),
                item_type: item.item_type,
                barcode: item.barcode,
                nc_code: item.nc_code.trim().to_owned(),
                group: item
                    .group
                    .and_then(|id| groups.iter().find(|g| g.id == id))
                    .map_or_else(String::new, |g| g.name.clone()),
                service: kind.is_some_and(|t| t.unstocked),
            });
        }
        if without_code > 0 {
            problems.warn(format!(
                "{without_code} articole nu au cod NC; se raportează cu codul 0"
            ));
        }
        Ok(())
    }

    fn saft_stock(&self, data: &mut SaftData) -> Result<()> {
        let before = data
            .start
            .checked_sub_days(Days::new(1))
            .ok_or(Error::InvalidPeriod)?;
        let opening = self.stock_book_until(None, Some(before))?;
        let closing = self.stock_book_until(None, Some(data.end))?;
        let catalog = self.catalog()?;
        let account = |warehouse, item| -> Result<String> {
            Ok(mapped(&catalog.accounts(warehouse, item)?.stock))
        };
        let mut flows: HashMap<(i64, i64), Flow> = HashMap::new();
        for m in closing.movements.iter().filter(|m| m.date >= data.start) {
            let Flow { received, issued } = flows.entry((m.warehouse, m.item)).or_default();
            let units = m.quantity.units();
            // A change of value alone goes by its sign.
            if units > 0 || units == 0 && !m.value.cost.is_negative() {
                *received = (received.0 + units, received.1 + m.value.cost);
            } else {
                *issued = (issued.0 - units, issued.1 - m.value.cost);
            }
        }
        for (&(warehouse, item), pile) in &closing.piles {
            let (Some(article), Some(place)) =
                (catalog.items.get(&item), catalog.warehouses.get(&warehouse))
            else {
                continue;
            };
            let start = opening.piles.get(&(warehouse, item));
            let opening_quantity = start.map_or(0, crate::stock::Pile::quantity);
            let opening_value = start.map_or(Money::ZERO, |p| p.value().cost);
            let quantity = pile.quantity();
            let value = pile.value().cost;
            let flow = flows.get(&(warehouse, item)).copied();
            if quantity == 0 && opening_quantity == 0 && flow.is_none() {
                continue;
            }
            let Flow { received, issued } = flow.unwrap_or_default();
            let unit = unit_code(&article.unit).map_or("", |u| u.0);
            data.stock.push(StockLine {
                warehouse: place.code.clone(),
                warehouse_name: place.name.clone(),
                product: article.code.clone(),
                item_type: article.item_type.clone(),
                account: account(warehouse, item)?,
                nc_code: article.nc_code.trim().to_owned(),
                unit,
                unit_price: price_money(crate::stock::unit_price(
                    value,
                    Quantity::from_units(quantity),
                )),
                opening_quantity: Quantity::from_units(opening_quantity).to_string(),
                opening_value,
                in_quantity: Quantity::from_units(received.0).to_string(),
                in_value: received.1,
                out_quantity: Quantity::from_units(issued.0).to_string(),
                out_value: issued.1,
                closing_quantity: Quantity::from_units(quantity).to_string(),
                closing_value: value,
            });
        }
        let partners = self.partner_countries()?;
        let mut line = 0;
        for m in &closing.movements {
            // A change of value alone, such as a count at another price, is a movement too:
            // without it the closing stock would not follow from the opening one. Objects
            // in use are in no warehouse, so what happens to them there is not listed.
            if m.date < data.start
                || m.warehouse == crate::stock::IN_USE
                || m.quantity.units() == 0 && m.value.cost.is_zero()
            {
                continue;
            }
            let receipt = m.quantity.units() > 0;
            let pick = |up, down| if receipt { up } else { down };
            let code = match m.source {
                // Price differences, positive and negative.
                _ if m.quantity.units() == 0 && m.value.cost.is_negative() => "101",
                _ if m.quantity.units() == 0 => "100",
                Source::Purchase => pick("10", "50"),
                Source::Sale => pick("40", "30"),
                Source::Stock(kind) => match kind {
                    StockKind::Transfer => "80",
                    StockKind::Consumption | StockKind::Use => "70",
                    // Line 0 is the product; the others are what it consumed or gave back.
                    StockKind::Production => {
                        if m.line == 0 {
                            "20"
                        } else {
                            "70"
                        }
                    }
                    StockKind::Count => pick("110", "120"),
                    StockKind::Scrap => "160",
                    StockKind::Price => continue,
                    StockKind::Opening
                    | StockKind::Disassembly
                    | StockKind::Special
                    | StockKind::Adjustment => "180",
                },
            };
            let partner = match m.source {
                Source::Purchase | Source::Sale => partners
                    .get(&self.document(m.document)?.header.partner)
                    .map(|p| partner_code(p).0),
                Source::Stock(_) => None,
            };
            let Some(article) = catalog.items.get(&m.item) else {
                continue;
            };
            // A movement inside the company names the company on both sides.
            let (customer, supplier) = match (m.source, partner) {
                (Source::Sale, Some(code)) => (code, "0".to_owned()),
                (_, Some(code)) => ("0".to_owned(), code),
                (_, None) => (data.own_code.clone(), data.own_code.clone()),
            };
            line += 1;
            // ANAF's guide of D406 (section 4.4): the quantity is that of the document, so what
            // is sold or consumed is positive. The codes that can go both ways keep the sign.
            let leaves = matches!(code, "30" | "50" | "70" | "120" | "160");
            let (units, value) = if leaves {
                (-m.quantity.units(), -m.value.cost)
            } else {
                (m.quantity.units(), m.value.cost)
            };
            data.movements.push(MovementLine {
                reference: format!("{}-{line}", m.line),
                date: m.date,
                code,
                document_type: m.source.label().to_owned(),
                document: m.number.clone(),
                warehouse: catalog
                    .warehouses
                    .get(&m.warehouse)
                    .map_or_else(String::new, |w| w.name.clone()),
                partner: m.partner.clone(),
                account: account(m.warehouse, m.item)?,
                customer,
                supplier,
                product: article.code.clone(),
                quantity: Quantity::from_units(units).to_string(),
                unit: unit_code(&article.unit).map_or("", |u| u.0),
                value,
                received: m.quantity.units(),
                change: m.value.cost,
            });
        }
        Ok(())
    }

    fn saft_assets(&self, data: &mut SaftData, problems: &mut Problems) -> Result<()> {
        let before = data
            .start
            .checked_sub_days(Days::new(1))
            .ok_or(Error::InvalidPeriod)?;
        let opening = self.asset_register(before)?;
        let closing = self.asset_register(data.end)?;
        let mut booked = self.conn.prepare(
            "SELECT e.id, e.date, e.amount FROM asset_depreciation d JOIN entry e ON e.id = d.entry
             WHERE d.asset = ?1 AND e.date BETWEEN ?2 AND ?3 ORDER BY e.date",
        )?;
        let partners = self.partner_countries()?;
        let mut bought = self.conn.prepare(
            "SELECT DISTINCT partner FROM document
             WHERE direction = 'in' AND account IS NOT NULL AND number = ?1 AND date <= ?2
                 AND date >= date(?2, '-1 year')",
        )?;
        for state in self.assets()? {
            let asset = state.asset;
            let (Some(date), Some(account)) = (asset.date, asset.account.clone()) else {
                continue;
            };
            let events = self.asset_events(asset.id)?;
            let gone = events
                .iter()
                .find(|e| matches!(e.kind, EventKind::Scrapping | EventKind::Sale));
            if date > data.end || gone.is_some_and(|e| e.date < data.start) {
                continue;
            }
            let number = asset.number.clone();
            let begin = opening.iter().find(|r| r.number == asset.number);
            let finish = closing.iter().find(|r| r.number == asset.number);
            let inside = |d: NaiveDate| d >= data.start && d <= data.end;
            let cost_begin = begin.map_or(Money::ZERO, |r| r.value);
            let addition = if inside(date) {
                asset.value
            } else {
                Money::ZERO
            };
            let mut appreciation = Money::ZERO;
            for event in events.iter().filter(|e| inside(e.date)) {
                appreciation += match event.kind {
                    EventKind::Modernization => event.amount,
                    EventKind::RevaluationGross | EventKind::RevaluationNet => {
                        self.revaluation_change(event.id)?.max(Money::ZERO)
                    }
                    _ => Money::ZERO,
                };
            }
            let disposed = gone.filter(|e| inside(e.date));
            let disposal = disposed.map_or(Money::ZERO, |_| {
                finish.map_or(cost_begin + addition + appreciation, |r| r.value)
            });
            let months: Vec<(i64, NaiveDate, Money)> = booked
                .query_map(params![asset.id, data.start, data.end], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            let depreciation: Money = months.iter().map(|m| m.2).sum();
            let recorded_before = begin.map_or(Money::ZERO, |r| r.recorded);
            let accumulated = finish.map_or(recorded_before + depreciation, |r| r.recorded);
            let cost_end = finish.map_or(Money::ZERO, |r| r.value);
            let saft_account = mapped(&account);
            if saft_account.is_empty() {
                problems.block(format!(
                    "Contul {account} al imobilizării {number} nu are corespondent SAF-T"
                ));
            }
            // Two suppliers with one document number say nothing.
            let sellers: Vec<i64> = bought
                .query_map(params![asset.document, date], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let supplier = match sellers.as_slice() {
                [seller] => partners.get(seller).map(|p| AssetSupplier {
                    registration: partner_code(p).0,
                    name: p.name.clone(),
                    city: city_of(&p.city),
                    country: p.country.clone(),
                }),
                _ => None,
            };
            let life = finish.map_or(asset.months, |r| r.months).max(1);
            data.assets.push(AssetLine {
                number: number.clone(),
                name: asset.name.clone(),
                account: saft_account,
                supplier,
                class: asset.class.clone(),
                date,
                cost_begin,
                cost_end,
                months: life,
                addition,
                disposal,
                book_begin: cost_begin - recorded_before,
                method: match asset.method {
                    Method::Linear => "Liniara",
                    Method::Accelerated => "Accelerata",
                },
                yearly_percent: Percent::from_units(120_000 / i64::from(life)),
                depreciation,
                appreciation,
                accumulated,
                book_end: finish.map_or(Money::ZERO, |r| r.value - r.recorded),
            });
            let mut add = |kind: &'static str,
                           what: &str,
                           day: NaiveDate,
                           transaction: String,
                           amount: Money| {
                data.asset_movements.push(AssetMovement {
                    id: format!("{number}-{}", data.asset_movements.len() + 1),
                    asset: number.clone(),
                    code: kind,
                    description: format!("{what} {}", asset.name),
                    date: day,
                    transaction,
                    cost: cost_begin.max(asset.value),
                    book: amount,
                    amount,
                });
            };
            if inside(date) {
                add("10", "Achiziție", date, "0".to_owned(), asset.value);
            }
            let mut book = cost_begin - recorded_before + addition;
            for (entry, day, amount) in months {
                book -= amount;
                add("30", "Amortizare", day, entry.to_string(), amount);
            }
            for event in events.iter().filter(|e| inside(e.date)) {
                let (code, what, amount) = match event.kind {
                    EventKind::Modernization => {
                        book += event.amount;
                        ("130", "Modernizare", event.amount)
                    }
                    // What leaves is worth what is left of it.
                    EventKind::Scrapping => ("50", "Casare", book),
                    EventKind::Sale => ("20", "Vânzare", book),
                    EventKind::RevaluationGross | EventKind::RevaluationNet => {
                        let change = self.revaluation_change(event.id)?;
                        book += change;
                        if change.is_negative() {
                            ("60", "Reevaluare negativă", -change)
                        } else {
                            ("70", "Reevaluare pozitivă", change)
                        }
                    }
                    EventKind::Suspension | EventKind::Reactivation => continue,
                };
                add(code, what, event.date, "0".to_owned(), amount);
            }
        }
        if data.assets.is_empty() {
            problems.warn(format!(
                "Nu există imobilizări în anul {}",
                data.start.year()
            ));
        }
        Ok(())
    }

    /// The entries of the journal. Off-balance accounts are not reported.
    fn accounting_entries(&self, start: NaiveDate, end: NaiveDate) -> Result<Vec<Entry>> {
        let mut entries = self.entries(start, end)?;
        entries.retain(|e| !e.debit.is_off_balance() && !e.credit.is_off_balance());
        Ok(entries)
    }

    /// The journal as the screen lists it.
    pub(super) fn saft_entries(&self, data: &SaftData) -> Result<Vec<EntryLine>> {
        let text = |taxes: &[Tax]| {
            taxes
                .iter()
                .map(|t| t.code.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        };
        Ok(self
            .accounting_entries(data.start, data.end)?
            .into_iter()
            .map(|e| {
                let tax = data.taxes.get(&e.id);
                let sides = tax.map(|t| (t.debit.as_slice(), t.credit.as_slice()));
                let (debit, credit) = sides.unwrap_or_default();
                let kind = |taxes: &[Tax]| {
                    let code = taxes.first().and_then(|t| CODES.get(t.code.as_str()));
                    code.map_or(codes::NO_TAX, codes::TaxCode::tax_type)
                };
                // A payment of cash VAT has the same amounts on both sides.
                let counted = if debit.is_empty() { credit } else { debit };
                let percent = counted.first().map_or("", |t| percent_of(&t.code));
                EntryLine {
                    debit_type: kind(debit),
                    credit_type: kind(credit),
                    tax_base: counted.iter().map(|t| t.base).sum(),
                    tax_percent: percent.to_owned(),
                    tax_amount: counted.iter().map(|t| t.amount).sum(),
                    id: e.id,
                    date: e.date,
                    document: e.document,
                    kind: e.kind,
                    debit_saft: mapped(&e.debit),
                    credit_saft: mapped(&e.credit),
                    debit: e.debit,
                    credit: e.credit,
                    amount: e.amount,
                    explanation: e.explanation,
                    debit_code: text(debit),
                    credit_code: text(credit),
                }
            })
            .collect())
    }
}

/// The code of the base that an invoice takes back from a delivery note, `371 = 408`.
fn note_taken_back(entry: &Entry, lines: &[Line]) -> Result<Option<Vec<Tax>>> {
    let own = match (entry.debit.synthetic(), entry.credit.synthetic()) {
        (_, "408") => &entry.debit,
        ("418", _) => &entry.credit,
        _ => return Ok(None),
    };
    let mut rates: Vec<Percent> = lines
        .iter()
        .filter(|l| l.account == *own)
        .map(|l| l.rate)
        .collect();
    rates.dedup();
    let [rate] = rates.as_slice() else {
        return Ok(None);
    };
    let vat = entry.amount.scaled(rate.units(), 10_000)?;
    Ok(codes::not_due(rate.units()).map(|code| vec![tax(code, entry.amount, vat)]))
}

/// Puts the code that the accountant chose on the side that carries the tax: where the
/// program had one, else on the VAT, else on the income or on the debit.
fn choose(found: &mut EntryTax, entry: &Entry, code: &str) -> Result<()> {
    let credit = if found.debit.is_empty() != found.credit.is_empty() {
        found.debit.is_empty()
    } else if is_vat(&entry.debit) || is_vat(&entry.credit) {
        !is_vat(&entry.debit)
    } else {
        entry.credit.as_str().starts_with('7')
    };
    let side = if credit {
        &mut found.credit
    } else {
        &mut found.debit
    };
    let choice = if side.iter().any(|t| !t.base.is_zero()) {
        tax(
            code,
            side.iter().map(|t| t.base).sum(),
            side.iter().map(|t| t.amount).sum(),
        )
    } else if is_vat(&entry.debit) || is_vat(&entry.credit) {
        tax(code, Money::ZERO, entry.amount)
    } else {
        let rate: Percent = match percent_of(code) {
            "" => Percent::default(),
            percent => percent.parse()?,
        };
        tax(
            code,
            entry.amount,
            entry.amount.scaled(rate.units(), 10_000)?,
        )
    };
    *side = vec![choice];
    Ok(())
}

/// An entry between goods and their deferred VAT, as warehouses at sale price book it.
fn waiting_retail(entry: &Entry) -> bool {
    entry.debit.as_str().starts_with('3') || entry.credit.as_str().starts_with('3')
}

/// The percent of a tax code, for the tax table.
pub(super) fn percent_of(code: &str) -> &'static str {
    CODES.get(code).map_or("", |c| c.rate)
}
