//! Writes the D406 file in the order of the schema `Ro_SAFT_Schema_v249`. The journal is
//! read from the books while it is written, so the file is never whole in memory.

use std::collections::BTreeMap;
use std::fmt::Display;
use std::io::Write;

use chrono::{Datelike, NaiveDate};
use quick_xml::Writer;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};

use super::codes::{CHART, CODES, NO_CODE, NO_TAX, follows_pro_rata};
use super::collect::{mapped, names_partner, percent_of};
use super::{
    AccountLine, AssetSupplier, Declaration, EntryTax, Foreign, Invoice, PartnerLine, SaftFile, Tax,
};
use crate::account::Symbol;
use crate::decimal::Decimal;
use crate::fiscal::county;
use crate::ledger::{Entry, VatMode};
use crate::money::Money;
use crate::{Error, Result};

const NAMESPACE: &str = "mfp:anaf:dgti:d406:declaratie:v1";
const TEST_NAMESPACE: &str = "mfp:anaf:dgti:d406t:declaratie:v1";
/// The entries of the journal: those of the period, without off-balance accounts.
const REPORTED: &str = "date BETWEEN ?1 AND ?2
    AND substr(debit, 1, 1) NOT IN ('8', '9') AND substr(credit, 1, 1) NOT IN ('8', '9')";
/// The longest text of the schema for names and descriptions.
const LONG: usize = 256;

struct Xml<W: Write>(Writer<W>);

impl<W: Write> Xml<W> {
    fn event(&mut self, event: Event<'_>) -> Result<()> {
        self.0.write_event(event).map_err(Error::Io)
    }

    fn node(&mut self, name: &str, body: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        self.event(Event::Start(BytesStart::new(name)))?;
        body(self)?;
        self.event(Event::End(BytesEnd::new(name)))
    }

    /// A section that the declaration leaves without content.
    fn empty(&mut self, name: &str) -> Result<()> {
        self.event(Event::Empty(BytesStart::new(name)))
    }

    /// A text element, cut to `length` characters and without control characters.
    fn cut(&mut self, name: &str, value: &str, length: usize) -> Result<()> {
        let clean: String = value
            .chars()
            .filter(|c| !c.is_control())
            .take(length)
            .collect();
        self.event(Event::Start(BytesStart::new(name)))?;
        self.event(Event::Text(BytesText::new(&clean)))?;
        self.event(Event::End(BytesEnd::new(name)))
    }

    fn leaf(&mut self, name: &str, value: impl Display) -> Result<()> {
        self.cut(name, &value.to_string(), LONG)
    }

    fn amount(&mut self, name: &str, value: Money) -> Result<()> {
        self.converted(name, value, None)
    }

    /// An amount in lei, with what it was in its currency.
    fn converted(&mut self, name: &str, value: Money, foreign: Option<&Foreign>) -> Result<()> {
        self.node(name, |x| {
            x.leaf("Amount", value)?;
            let Some(foreign) = foreign else {
                x.leaf("CurrencyCode", "RON")?;
                return x.leaf("CurrencyAmount", value);
            };
            x.leaf("CurrencyCode", &foreign.currency)?;
            let amount = if value.is_negative() {
                -foreign.amount
            } else {
                foreign.amount
            };
            x.leaf("CurrencyAmount", amount)?;
            // The schema allows four decimals.
            let rate = Decimal::<4>::from_units((foreign.rate.units() + 50) / 100);
            x.leaf("ExchangeRate", rate)
        })
    }

    /// An opening or closing balance on the side of its sign.
    fn balance(&mut self, moment: &str, net: Money) -> Result<()> {
        if net.is_negative() {
            self.leaf(&format!("{moment}CreditBalance"), -net)
        } else {
            self.leaf(&format!("{moment}DebitBalance"), net)
        }
    }

    fn tax(&mut self, name: &str, tax: Option<&Tax>) -> Result<()> {
        let code = tax.map_or(NO_CODE, |t| t.code.as_str());
        let kind = CODES.get(code).map_or(NO_TAX, |c| c.tax_type());
        self.node(name, |x| {
            x.leaf("TaxType", kind)?;
            x.leaf("TaxCode", code)?;
            if let Some(tax) = tax {
                let percent = percent_of(code);
                if !percent.is_empty() {
                    x.leaf("TaxPercentage", percent)?;
                }
                x.leaf("TaxBase", tax.base)?;
            }
            x.amount("TaxAmount", tax.map_or(Money::ZERO, |t| t.amount))
        })
    }

    fn taxes(&mut self, taxes: &[Tax]) -> Result<()> {
        if taxes.is_empty() {
            return self.tax("TaxInformation", None);
        }
        taxes
            .iter()
            .try_for_each(|t| self.tax("TaxInformation", Some(t)))
    }
}

/// The county as ISO 3166-2 writes it.
fn region(typed: &str) -> Option<String> {
    county(typed).map(|c| format!("RO-{}", c.code))
}

fn journal_id(kind: &str) -> String {
    let plain: String = kind
        .chars()
        .filter_map(|c| match c {
            'ă' | 'â' => Some('A'),
            'î' | 'Î' => Some('I'),
            'ș' | 'Ș' => Some('S'),
            'ț' | 'Ț' => Some('T'),
            c if c.is_ascii_alphanumeric() => Some(c.to_ascii_uppercase()),
            _ => None,
        })
        .take(18)
        .collect();
    if plain.is_empty() {
        "DIVERSE".to_owned()
    } else {
        plain
    }
}

impl SaftFile<'_> {
    /// The name ANAF uses for a declaration of this period.
    pub fn file_name(&self) -> String {
        let test = if self.request.test { "T" } else { "" };
        format!(
            "D406{test}_{}_{}.xml",
            self.company.tax_code, self.request.month
        )
    }

    pub fn write(&self, output: impl Write) -> Result<()> {
        let mut x = Xml(Writer::new_with_indent(output, ' ', 1));
        x.event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))?;
        let namespace = if self.request.test {
            TEST_NAMESPACE
        } else {
            NAMESPACE
        };
        let root = BytesStart::new("AuditFile").with_attributes([("xmlns", namespace)]);
        x.event(Event::Start(root))?;
        self.header(&mut x)?;
        x.node("MasterFiles", |x| self.master_files(x))?;
        self.journals(&mut x)?;
        x.node("SourceDocuments", |x| self.source_documents(x))?;
        x.event(Event::End(BytesEnd::new("AuditFile")))?;
        x.0.into_inner().flush().map_err(Error::Io)
    }

    fn header<W: Write>(&self, x: &mut Xml<W>) -> Result<()> {
        let company = &self.company;
        let contact = &self.data.contact;
        let settings = self.ledger.settings()?;
        let vat_payer = settings.vat != VatMode::None;
        let regime = match self.request.vat_status.as_str() {
            "" => self.ledger.saft_vat_status()?,
            chosen => chosen,
        };
        let cui = company
            .tax_code
            .trim_start_matches(|c: char| !c.is_ascii_digit());
        x.node("Header", |x| {
            x.leaf("AuditFileVersion", "2.0")?;
            x.leaf("AuditFileCountry", "RO")?;
            x.leaf("AuditFileDateCreated", chrono::Local::now().date_naive())?;
            x.leaf("SoftwareCompanyName", "LibreConta")?;
            x.leaf("SoftwareID", "LibreConta")?;
            x.leaf("SoftwareVersion", env!("CARGO_PKG_VERSION"))?;
            x.node("Company", |x| {
                let prefix = if vat_payer { "RO" } else { "" };
                x.cut("RegistrationNumber", &format!("{prefix}{cui}"), 35)?;
                x.leaf("Name", &company.name)?;
                x.node("Address", |x| {
                    if !company.address.trim().is_empty() {
                        x.cut("StreetName", &company.address, 70)?;
                    }
                    x.cut("City", &company.city, 35)?;
                    if let Some(region) = region(&company.county) {
                        x.leaf("Region", region)?;
                    }
                    x.leaf("Country", "RO")?;
                    x.leaf("AddressType", "StreetAddress")
                })?;
                x.node("Contact", |x| {
                    x.node("ContactPerson", |x| {
                        x.cut("FirstName", &contact.first_name, 35)?;
                        x.cut("LastName", &contact.last_name, 70)
                    })?;
                    x.cut("Telephone", &contact.phone, 18)?;
                    for (name, value) in [("Email", &contact.email), ("Website", &contact.site)] {
                        if !value.is_empty() {
                            x.cut(name, value, 70)?;
                        }
                    }
                    Ok(())
                })?;
                x.node("TaxRegistration", |x| {
                    x.cut("TaxRegistrationNumber", cui, 35)?;
                    x.leaf("TaxType", regime)?;
                    x.leaf("TaxAuthority", "ANAF")
                })?;
                x.node("BankAccount", |x| {
                    // The text that ANAF's list of codes gives for a company without a bank.
                    match company.iban.replace(' ', "") {
                        none if none.is_empty() => x.leaf("BankAccountNumber", "Fara cont bancar"),
                        iban => x.cut("IBANNumber", &iban, 35),
                    }
                })
            })?;
            x.leaf("DefaultCurrencyCode", "RON")?;
            x.node("SelectionCriteria", |x| {
                x.leaf("SelectionStartDate", self.data.start)?;
                x.leaf("SelectionEndDate", self.data.end)
            })?;
            x.leaf("HeaderComment", self.data.declaration.code())?;
            x.leaf("SegmentIndex", 1)?;
            x.leaf("TotalSegmentsInsequence", 1)?;
            x.leaf("TaxAccountingBasis", &self.data.basis)
        })
    }

    fn master_files<W: Write>(&self, x: &mut Xml<W>) -> Result<()> {
        let data = &self.data;
        x.node("GeneralLedgerAccounts", |x| {
            // Analytics with letters come together on their account of the list.
            let mut accounts: BTreeMap<&str, AccountLine> = BTreeMap::new();
            for line in data.accounts.iter().filter(|a| a.used) {
                accounts
                    .entry(&line.account)
                    .and_modify(|sum| {
                        sum.opening += line.opening;
                        sum.closing += line.closing;
                        if let Some(name) = CHART.names.get(line.account.as_str()) {
                            (*name).clone_into(&mut sum.name);
                        }
                    })
                    .or_insert_with(|| line.clone());
            }
            accounts.values().try_for_each(|a| {
                x.node("Account", |x| {
                    x.leaf("AccountID", &a.account)?;
                    x.leaf("AccountDescription", &a.name)?;
                    x.leaf("AccountType", a.kind)?;
                    x.balance("Opening", a.opening)?;
                    x.balance("Closing", a.closing)
                })
            })
        })?;
        for (list, item, id, supplier) in [
            ("Customers", "Customer", "CustomerID", false),
            ("Suppliers", "Supplier", "SupplierID", true),
        ] {
            x.node(list, |x| {
                data.partners
                    .iter()
                    .filter(|p| p.supplier == supplier)
                    .try_for_each(|p| partner(x, item, id, p))
            })?;
        }
        x.node("TaxTable", |x| {
            // One entry for each tax type that the file uses.
            let mut kinds: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
            for code in &data.tax_table {
                if let Some(found) = CODES.get(code.as_str()) {
                    kinds.entry(found.tax_type()).or_default().push(code);
                }
            }
            kinds.into_iter().try_for_each(|(kind, codes)| {
                x.node("TaxTableEntry", |x| {
                    x.leaf("TaxType", kind)?;
                    let name = if kind == "300" {
                        "TVA"
                    } else {
                        "Impozit reținut la sursă"
                    };
                    x.leaf("Description", name)?;
                    codes.iter().try_for_each(|code| {
                        x.node("TaxCodeDetails", |x| {
                            x.leaf("TaxCode", code)?;
                            let percent = percent_of(code);
                            x.leaf(
                                "TaxPercentage",
                                if percent.is_empty() { "0" } else { percent },
                            )?;
                            // Between 0 and 1: the part that the pro-rata lets deduct.
                            if follows_pro_rata(code) {
                                let units = data.pro_rata.units();
                                x.leaf("BaseRate", Decimal::<4>::from_units(units))?;
                            } else {
                                x.leaf("BaseRate", 1)?;
                            }
                            x.leaf("Country", "RO")
                        })
                    })
                })
            })
        })?;
        x.node("UOMTable", |x| {
            data.units.iter().try_for_each(|(code, name)| {
                x.node("UOMTableEntry", |x| {
                    x.leaf("UnitOfMeasure", code)?;
                    x.leaf("Description", name)
                })
            })
        })?;
        // ANAF's validator refuses this table, even empty, from a non-resident.
        if !data.declaration.non_resident() {
            x.node("AnalysisTypeTable", |_| Ok(()))?;
        }
        x.node("MovementTypeTable", |x| {
            let used: BTreeMap<&str, &str> = data
                .movements
                .iter()
                .map(|m| (m.code, m.document_type.as_str()))
                .collect();
            used.into_iter().try_for_each(|(code, name)| {
                x.node("MovementTypeTableEntry", |x| {
                    x.leaf("MovementType", code)?;
                    x.leaf("Description", name)
                })
            })
        })?;
        x.node("Products", |x| {
            data.products.iter().try_for_each(|p| {
                x.node("Product", |x| {
                    x.cut("ProductCode", &p.code, 70)?;
                    x.leaf("GoodsServicesID", if p.service { "02" } else { "01" })?;
                    if !p.group.is_empty() {
                        x.cut("ProductGroup", &p.group, 70)?;
                    }
                    x.leaf("Description", &p.name)?;
                    let code = if p.nc_code.is_empty() {
                        "0"
                    } else {
                        &p.nc_code
                    };
                    x.cut("ProductCommodityCode", code, 35)?;
                    x.leaf("UOMBase", p.saft_unit)?;
                    x.leaf("UOMStandard", p.saft_unit)?;
                    x.leaf("UOMToUOMBaseConversionFactor", 1)
                })
            })
        })?;
        if !data.stock.is_empty() {
            x.node("PhysicalStock", |x| {
                data.stock.iter().try_for_each(|s| {
                    x.node("PhysicalStockEntry", |x| {
                        x.cut("WarehouseID", &s.warehouse, 35)?;
                        x.cut("ProductCode", &s.product, 70)?;
                        x.leaf("StockAccountNo", &s.account)?;
                        x.cut("ProductType", &s.item_type, 18)?;
                        let code = if s.nc_code.is_empty() {
                            "0"
                        } else {
                            &s.nc_code
                        };
                        x.cut("StockAccountCommodityCode", code, 35)?;
                        x.cut("OwnerID", &data.own_code, 35)?;
                        x.leaf("UOMPhysicalStock", s.unit)?;
                        x.leaf("UOMToUOMBaseConversionFactor", 1)?;
                        x.leaf("UnitPrice", s.unit_price)?;
                        x.leaf("OpeningStockQuantity", &s.opening_quantity)?;
                        x.leaf("OpeningStockValue", s.opening_value)?;
                        x.leaf("ClosingStockQuantity", &s.closing_quantity)?;
                        x.leaf("ClosingStockValue", s.closing_value)?;
                        x.node("StockCharacteristics", |x| {
                            x.leaf("StockCharacteristic", 0)?;
                            x.leaf("StockCharacteristicValue", 0)
                        })
                    })
                })
            })?;
        }
        x.node("Owners", |_| Ok(()))?;
        x.node("Assets", |x| {
            data.assets.iter().try_for_each(|a| {
                x.node("Asset", |x| {
                    x.leaf("AssetID", &a.number)?;
                    x.leaf("AccountID", &a.account)?;
                    x.leaf("Description", &a.name)?;
                    if let Some(supplier) = &a.supplier {
                        x.node("AssetSupplier", |x| asset_supplier(x, supplier))?;
                    }
                    x.leaf("DateOfAcquisition", a.date)?;
                    x.leaf("StartUpDate", a.date)?;
                    x.node("Valuations", |x| {
                        x.node("Valuation", |x| {
                            x.leaf("AssetValuationType", "contabil")?;
                            x.cut("ValuationClass", &a.class, 18)?;
                            x.leaf("AcquisitionAndProductionCostsBegin", a.cost_begin)?;
                            x.leaf("AcquisitionAndProductionCostsEnd", a.cost_end)?;
                            x.leaf("InvestmentSupport", Money::ZERO)?;
                            x.leaf("AssetLifeMonth", a.months)?;
                            x.leaf("AssetAddition", a.addition)?;
                            x.leaf("Transfers", Money::ZERO)?;
                            x.leaf("AssetDisposal", a.disposal)?;
                            x.leaf("BookValueBegin", a.book_begin)?;
                            x.leaf("DepreciationMethod", a.method)?;
                            x.leaf("DepreciationPercentage", a.yearly_percent)?;
                            x.leaf("DepreciationForPeriod", a.depreciation)?;
                            x.leaf("AppreciationForPeriod", a.appreciation)?;
                            x.node("ExtraordinaryDepreciationsForPeriod", |x| {
                                x.node("ExtraordinaryDepreciationForPeriod", |x| {
                                    x.leaf("ExtraordinaryDepreciationMethod", 0)?;
                                    x.leaf("ExtraordinaryDepreciationAmountForPeriod", Money::ZERO)
                                })
                            })?;
                            x.leaf("AccumulatedDepreciation", a.accumulated)?;
                            x.leaf("BookValueEnd", a.book_end)
                        })
                    })
                })
            })
        })
    }

    fn journals<W: Write>(&self, x: &mut Xml<W>) -> Result<()> {
        if !self.data.declaration.accounting() {
            return x.empty("GeneralLedgerEntries");
        }
        let conn = &self.ledger.conn;
        let (count, total): (i64, Money) = conn.query_row(
            &format!(
                "SELECT count(DISTINCT coalesce(compound, id)), coalesce(sum(amount), 0)
                 FROM entry WHERE {REPORTED}"
            ),
            [self.data.start, self.data.end],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if count == 0 {
            return x.empty("GeneralLedgerEntries");
        }
        x.event(Event::Start(BytesStart::new("GeneralLedgerEntries")))?;
        x.leaf("NumberOfEntries", count)?;
        x.leaf("TotalDebit", total)?;
        x.leaf("TotalCredit", total)?;
        let mut statement = conn.prepare(&format!(
            "SELECT * FROM entry WHERE {REPORTED}
             ORDER BY kind, date, coalesce(compound, id), id"
        ))?;
        let mut rows = statement.query_map([self.data.start, self.data.end], Entry::from_row)?;
        let mut next = rows.next().transpose()?;
        while let Some(first) = next.take() {
            let kind = first.kind.clone();
            let id = journal_id(&kind);
            x.event(Event::Start(BytesStart::new("Journal")))?;
            x.leaf("JournalID", &id)?;
            x.leaf(
                "Description",
                if kind.is_empty() { "Diverse" } else { &kind },
            )?;
            x.cut("Type", &id, 9)?;
            let mut current = Some(first);
            while let Some(entry) = current.take() {
                // The lines of one compound entry make one transaction.
                let group = entry.compound.unwrap_or(entry.id);
                let mut lines = vec![entry];
                while let Some(following) = rows.next().transpose()? {
                    let same = following.kind == kind
                        && following.compound.unwrap_or(following.id) == group
                        && following.date == lines[0].date;
                    if same {
                        lines.push(following);
                    } else if following.kind == kind {
                        current = Some(following);
                        break;
                    } else {
                        next = Some(following);
                        break;
                    }
                }
                self.transaction(x, group, &lines)?;
            }
            x.event(Event::End(BytesEnd::new("Journal")))?;
        }
        x.event(Event::End(BytesEnd::new("GeneralLedgerEntries")))
    }

    /// `CustomerID` and `SupplierID` of one side of an entry. What is no debt or claim
    /// against a partner names the company in both.
    fn parties(&self, entry: i64, account: &Symbol) -> (&str, &str) {
        let partner = names_partner(account)
            .then(|| self.data.partner_of(entry, account))
            .flatten();
        match partner {
            Some((code, true)) => ("0", code),
            Some((code, false)) => (code, "0"),
            None => (&self.data.own_code, &self.data.own_code),
        }
    }

    fn transaction<W: Write>(&self, x: &mut Xml<W>, group: i64, lines: &[Entry]) -> Result<()> {
        let first = &lines[0];
        let own = self.data.own_code.as_str();
        // The first customer and the first supplier that the lines name.
        let named = |pick: for<'a> fn((&'a str, &'a str)) -> &'a str| {
            lines
                .iter()
                .flat_map(|e| [(e.id, &e.debit), (e.id, &e.credit)])
                .map(|(id, account)| pick(self.parties(id, account)))
                .find(|code| *code != "0" && *code != own)
        };
        let header = match (named(|p| p.0), named(|p| p.1)) {
            (None, None) => (own, own),
            (customer, supplier) => (customer.unwrap_or("0"), supplier.unwrap_or("0")),
        };
        let description = |e: &Entry| {
            if e.explanation.is_empty() {
                format!("{}={}", e.debit, e.credit)
            } else {
                e.explanation.clone()
            }
        };
        let empty = EntryTax::default();
        x.node("Transaction", |x| {
            x.leaf("TransactionID", group)?;
            x.leaf("Period", first.date.month())?;
            x.leaf("PeriodYear", first.date.year())?;
            x.leaf("TransactionDate", first.date)?;
            x.leaf(
                "Description",
                first
                    .header_explanation
                    .clone()
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| description(first)),
            )?;
            x.leaf("SystemEntryDate", first.date)?;
            x.leaf("GLPostingDate", first.date)?;
            x.leaf("CustomerID", header.0)?;
            x.leaf("SupplierID", header.1)?;
            for entry in lines {
                let taxes = self.data.taxes.get(&entry.id).unwrap_or(&empty);
                for (account, side, taxes, name) in [
                    (&entry.debit, "D", &taxes.debit, "DebitAmount"),
                    (&entry.credit, "C", &taxes.credit, "CreditAmount"),
                ] {
                    x.node("TransactionLine", |x| {
                        x.leaf("RecordID", format!("{}{side}", entry.id))?;
                        x.leaf("AccountID", mapped(account))?;
                        if !entry.document.is_empty() {
                            x.cut("SourceDocumentID", &entry.document, 35)?;
                        }
                        let (customer, supplier) = self.parties(entry.id, account);
                        x.leaf("CustomerID", customer)?;
                        x.leaf("SupplierID", supplier)?;
                        x.leaf("Description", description(entry))?;
                        let foreign = self.data.foreign.get(&(entry.id, account.clone()));
                        x.converted(name, entry.amount, foreign)?;
                        x.taxes(taxes)
                    })?;
                }
            }
            Ok(())
        })
    }

    fn invoices_and_payments<W: Write>(&self, x: &mut Xml<W>) -> Result<()> {
        let data = &self.data;
        // The validator of ANAF takes a list with totals only when something is in it.
        for (list, sale) in [("SalesInvoices", true), ("PurchaseInvoices", false)] {
            let invoices = || data.invoices.iter().filter(|i| i.sale == sale);
            if invoices().next().is_none() {
                x.empty(list)?;
                continue;
            }
            x.node(list, |x| {
                x.leaf("NumberOfEntries", invoices().count())?;
                // Sales are on credit and purchases on debit; what a storno or a discount
                // takes back stands on the other side.
                let (mut usual, mut back) = (Money::ZERO, Money::ZERO);
                for line in invoices().flat_map(|i| &i.lines) {
                    if line.value.is_negative() {
                        back -= line.value;
                    } else {
                        usual += line.value;
                    }
                }
                x.leaf("TotalDebit", if sale { back } else { usual })?;
                x.leaf("TotalCredit", if sale { usual } else { back })?;
                invoices().try_for_each(|i| invoice(x, i))
            })?;
        }
        let payments: Vec<_> = data.payments.iter().filter(|p| p.taken).collect();
        if payments.is_empty() {
            return x.empty("Payments");
        }
        x.node("Payments", |x| {
            let total = |side| -> Money {
                payments
                    .iter()
                    .filter(|p| p.side == side)
                    .map(|p| p.amount)
                    .sum()
            };
            x.leaf("NumberOfEntries", payments.len())?;
            x.leaf("TotalDebit", total("D"))?;
            x.leaf("TotalCredit", total("C"))?;
            payments.iter().try_for_each(|p| {
                x.node("Payment", |x| {
                    x.cut("PaymentRefNo", &p.number, 35)?;
                    x.leaf("Period", p.date.month())?;
                    x.leaf("PeriodYear", p.date.year())?;
                    x.leaf("TransactionID", p.entry)?;
                    x.leaf("TransactionDate", p.date)?;
                    x.leaf("PaymentMethod", p.method)?;
                    let description = if p.description.is_empty() {
                        &p.number
                    } else {
                        &p.description
                    };
                    x.leaf("Description", description)?;
                    x.node("PaymentLine", |x| {
                        if !p.settled.is_empty() {
                            x.cut("SourceDocumentID", &p.settled, 35)?;
                        }
                        x.leaf("AccountID", &p.account)?;
                        let (customer, supplier) = match p.partner == data.own_code {
                            true => (p.partner.as_str(), p.partner.as_str()),
                            false if p.supplier => ("0", p.partner.as_str()),
                            false => (p.partner.as_str(), "0"),
                        };
                        x.leaf("CustomerID", customer)?;
                        x.leaf("SupplierID", supplier)?;
                        if !p.tax_note.is_empty() {
                            x.leaf("Description", &p.tax_note)?;
                        }
                        x.leaf("DebitCreditIndicator", p.side)?;
                        let foreign = data
                            .foreign
                            .iter()
                            .find(|((entry, _), _)| *entry == p.entry)
                            .map(|(_, foreign)| foreign);
                        x.converted("PaymentLineAmount", p.amount, foreign)?;
                        if p.tax_code == NO_CODE {
                            return x.tax("TaxInformation", None);
                        }
                        let withheld = p.tax_base.scaled(p.tax_percent.units(), 10_000)?;
                        x.node("TaxInformation", |x| {
                            let kind = CODES
                                .get(p.tax_code.as_str())
                                .map_or(NO_TAX, |c| c.tax_type());
                            x.leaf("TaxType", kind)?;
                            x.leaf("TaxCode", &p.tax_code)?;
                            x.leaf("TaxPercentage", p.tax_percent)?;
                            x.leaf("TaxBase", p.tax_base)?;
                            x.amount("TaxAmount", withheld)
                        })
                    })
                })
            })
        })?;
        Ok(())
    }

    fn movements<W: Write>(&self, x: &mut Xml<W>) -> Result<()> {
        let data = &self.data;
        x.node("MovementOfGoods", |x| {
            let quantity = |received: bool| {
                let units: i64 = data
                    .movements
                    .iter()
                    .filter(|m| (m.received > 0) == received)
                    .map(|m| m.received.abs())
                    .sum();
                crate::decimal::Quantity::from_units(units)
            };
            x.leaf("NumberOfMovementLines", data.movements.len())?;
            x.leaf("TotalQuantityReceived", quantity(true))?;
            x.leaf("TotalQuantityIssued", quantity(false))?;
            data.movements.iter().try_for_each(|m| {
                x.node("StockMovement", |x| {
                    x.cut("MovementReference", &m.reference, 35)?;
                    x.leaf("MovementDate", m.date)?;
                    x.leaf("MovementType", m.code)?;
                    x.node("DocumentReference", |x| {
                        x.cut("DocumentType", &m.document_type, 18)?;
                        let number = if m.document.is_empty() {
                            &m.reference
                        } else {
                            &m.document
                        };
                        x.cut("DocumentNumber", number, 35)
                    })?;
                    x.node("StockMovementLine", |x| {
                        x.leaf("LineNumber", 1)?;
                        x.leaf("AccountID", &m.account)?;
                        x.leaf("CustomerID", &m.customer)?;
                        x.leaf("SupplierID", &m.supplier)?;
                        x.cut("ProductCode", &m.product, 70)?;
                        x.leaf("Quantity", &m.quantity)?;
                        x.leaf("UnitOfMeasure", m.unit)?;
                        x.leaf("UOMToUOMPhysicalStockConversionFactor", 1)?;
                        x.leaf("BookValue", m.value)?;
                        x.leaf("MovementSubType", m.code)
                    })
                })
            })
        })
    }

    fn source_documents<W: Write>(&self, x: &mut Xml<W>) -> Result<()> {
        let data = &self.data;
        if data.declaration.accounting() || data.declaration.non_resident() {
            self.invoices_and_payments(x)?;
        } else {
            for list in ["SalesInvoices", "PurchaseInvoices", "Payments"] {
                x.empty(list)?;
            }
        }
        if data.movements.is_empty() {
            x.empty("MovementOfGoods")?;
        } else {
            self.movements(x)?;
        }
        if data.declaration != Declaration::Assets {
            return Ok(());
        }
        x.node("AssetTransactions", |x| {
            x.leaf("NumberOfAssetTransactions", data.asset_movements.len())?;
            data.asset_movements.iter().try_for_each(|m| {
                x.node("AssetTransaction", |x| {
                    x.leaf("AssetTransactionID", &m.id)?;
                    x.leaf("AssetID", &m.asset)?;
                    x.leaf("AssetTransactionType", m.code)?;
                    x.leaf("Description", &m.description)?;
                    x.leaf("AssetTransactionDate", m.date)?;
                    let asset = data.assets.iter().find(|a| a.number == m.asset);
                    if let Some(supplier) = asset.and_then(|a| a.supplier.as_ref())
                        && m.code == "10"
                    {
                        x.node("AssetSupplier", |x| asset_supplier(x, supplier))?;
                    }
                    x.leaf("TransactionID", &m.transaction)?;
                    x.node("AssetTransactionValuations", |x| {
                        x.node("AssetTransactionValuation", |x| {
                            x.leaf("AssetValuationType", "contabil")?;
                            x.leaf("AcquisitionAndProductionCostsOnTransaction", m.cost)?;
                            x.leaf("BookValueOnTransaction", m.book)?;
                            x.leaf("AssetTransactionAmount", m.amount)
                        })
                    })
                })
            })
        })
    }
}

fn asset_supplier<W: Write>(x: &mut Xml<W>, supplier: &AssetSupplier) -> Result<()> {
    x.leaf("SupplierName", &supplier.name)?;
    x.cut("SupplierID", &supplier.registration, 35)?;
    x.node("PostalAddress", |x| {
        x.cut("City", &supplier.city, 35)?;
        x.leaf("Country", &supplier.country)
    })
}

fn partner<W: Write>(x: &mut Xml<W>, item: &str, id: &str, p: &PartnerLine) -> Result<()> {
    x.node(item, |x| {
        x.node("CompanyStructure", |x| {
            x.cut("RegistrationNumber", &p.registration, 35)?;
            x.leaf("Name", &p.name)?;
            x.node("Address", |x| {
                x.cut("City", &p.city, 35)?;
                if p.country == "RO"
                    && let Some(region) = region(&p.county)
                {
                    x.leaf("Region", region)?;
                }
                x.leaf("Country", &p.country)
            })
        })?;
        x.cut(id, &p.registration, 35)?;
        x.leaf("AccountID", &p.saft_account)?;
        x.balance("Opening", p.opening)?;
        x.balance("Closing", p.closing)
    })
}

/// ANAF's answers 151 and 152 on D406: the amounts of an invoice are positive, and a line that
/// takes something back stands on the other side.
fn invoice<W: Write>(x: &mut Xml<W>, i: &Invoice) -> Result<()> {
    let (party, id) = if i.sale {
        ("CustomerInfo", "CustomerID")
    } else {
        ("SupplierInfo", "SupplierID")
    };
    let date: NaiveDate = i.date;
    x.node("Invoice", |x| {
        x.cut("InvoiceNo", &i.number, 70)?;
        x.node(party, |x| {
            x.cut(id, &i.partner, 35)?;
            x.node("BillingAddress", |x| {
                x.cut("City", &i.city, 35)?;
                x.leaf("Country", &i.country)
            })
        })?;
        x.leaf("AccountID", &i.account)?;
        x.leaf("Period", date.month())?;
        x.leaf("PeriodYear", date.year())?;
        x.leaf("InvoiceDate", date)?;
        x.leaf("InvoiceType", i.invoice_type)?;
        x.leaf(
            "SelfBillingIndicator",
            if i.self_billed { "389" } else { "0" },
        )?;
        for line in &i.lines {
            let back = line.value.is_negative();
            x.node("InvoiceLine", |x| {
                x.leaf("LineNumber", line.number)?;
                x.leaf("AccountID", &line.account)?;
                if !line.product.is_empty() {
                    x.cut("ProductCode", &line.product, 70)?;
                }
                x.leaf("ProductDescription", &line.name)?;
                x.leaf("Quantity", line.quantity.trim_start_matches('-'))?;
                x.leaf("InvoiceUOM", line.unit)?;
                x.leaf("UnitPrice", line.price.abs())?;
                x.leaf("TaxPointDate", date)?;
                x.leaf("Description", &line.name)?;
                x.converted("InvoiceLineAmount", line.value.abs(), line.foreign.as_ref())?;
                x.leaf(
                    "DebitCreditIndicator",
                    if i.sale == back { "D" } else { "C" },
                )?;
                if back {
                    let taxes: Vec<Tax> = line.taxes.iter().map(turned).collect();
                    return x.taxes(&taxes);
                }
                x.taxes(&line.taxes)
            })?;
        }
        x.node("InvoiceDocumentTotals", |x| {
            let mut totals: BTreeMap<&str, Tax> = BTreeMap::new();
            for tax in i.lines.iter().flat_map(|l| &l.taxes) {
                let sum = totals.entry(&tax.code).or_insert_with(|| Tax {
                    code: tax.code.clone(),
                    base: Money::ZERO,
                    amount: Money::ZERO,
                });
                sum.base += tax.base;
                sum.amount += tax.amount;
            }
            let back = i.gross.is_negative();
            totals.values().try_for_each(|t| {
                let shown = if back { turned(t) } else { t.clone() };
                x.tax("TaxInformationTotals", Some(&shown))
            })?;
            x.leaf("NetTotal", if back { -i.net } else { i.net })?;
            x.leaf("GrossTotal", i.gross.abs())
        })
    })
}

fn turned(tax: &Tax) -> Tax {
    Tax {
        code: tax.code.clone(),
        base: -tax.base,
        amount: -tax.amount,
    }
}
