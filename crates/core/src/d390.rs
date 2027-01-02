//! Declaration 390, the trade with other member states, and declaration 301 of the
//! acquisitions of a company that is not a VAT payer.
//!
//! The amounts are the VAT bases in lei, as in return 300. The member state is the country
//! of the partner.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use serde::Serialize;

use crate::company::Company;
use crate::currency::Rate;
use crate::decimal::{Percent, Price};
use crate::declaration::{Draft, Fields, XmlFile, due_date, payment_reference};
use crate::document::{Direction, Document, DocumentFilter, Line};
use crate::fiscal::digits;
use crate::ledger::{Ledger, VatMode};
use crate::money::Money;
use crate::partner::{Partner, PartnerKind};
use crate::period::Month;
use crate::sgr::DEPOSIT_ACCOUNT;
use crate::vat::{Place, lei, nature, unclear};
use crate::xml::Writer;
use crate::{Error, Result};

/// `L` goods supplied, `T` triangular, `A` goods acquired, `P` services supplied,
/// `S` services received.
const TYPES: [&str; 5] = ["A", "L", "T", "P", "S"];

/// One operator with what it traded in the month, in whole lei.
#[derive(Debug, Clone, Serialize)]
pub struct Operator {
    pub country: String,
    /// The VAT code without the country.
    pub code: String,
    pub name: String,
    pub operation: &'static str,
    pub amount: i64,
    pub included: bool,
    /// The key of the tick.
    pub key: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Declaration390 {
    pub month: Month,
    pub operators: Vec<Operator>,
    pub notices: Vec<String>,
    pub fields: Fields,
}

/// An acquisition of declaration 301.
#[derive(Debug, Clone, Serialize)]
pub struct Acquisition {
    pub document: i64,
    /// 1 goods, 2 new means of transport, 3 excisable goods, 4 services and goods from
    /// outside, 5 intra-Community services.
    pub section: u8,
    pub number: String,
    pub date: NaiveDate,
    pub partner: String,
    /// In the currency of the document.
    pub value: Money,
    pub currency: String,
    /// The rate of the invoice, one for lei.
    pub rate: Rate,
    pub base: i64,
    pub vat: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Declaration301 {
    pub month: Month,
    pub acquisitions: Vec<Acquisition>,
    pub fields: Fields,
}

impl Declaration301 {
    fn new_transport(&self) -> bool {
        self.acquisitions.iter().any(|a| a.section == 2)
    }

    /// The payment reference. Its position 18 says whether a new means of transport is
    /// declared.
    pub(crate) fn reference(&self, month: Month) -> Result<String> {
        let mut reference = payment_reference("301", month, due_date(month)?);
        reference.replace_range(17..18, if self.new_transport() { "1" } else { "0" });
        reference.truncate(21);
        let sum: u32 = reference.chars().filter_map(|c| c.to_digit(10)).sum();
        Ok(format!("{reference}{:02}", sum % 100))
    }
}

/// The VAT code of a partner abroad without its country prefix.
fn vat_code(partner: &Partner) -> String {
    let code: String = partner
        .tax_code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_uppercase();
    let greek = (partner.country == "GR")
        .then(|| code.strip_prefix("EL"))
        .flatten();
    greek
        .or_else(|| code.strip_prefix(&partner.country))
        .unwrap_or(&code)
        .chars()
        .take(12)
        .collect()
}

/// The month in which the tax of an intra-Community operation became due: that of the invoice
/// (`Data document`), also when it was recorded later. Codul fiscal art. 283, 284 (2) and 325,
/// OPANAF 705/2020 annex 2 point 1.2. Return 300 takes a late one on its adjustment rows.
fn tax_month(document: &Document) -> Month {
    let recorded = document.header.date;
    Month::of(
        document
            .header
            .document_date
            .map_or(recorded, |d| d.min(recorded)),
    )
}

struct OfMonth {
    due: Vec<Document>,
    earlier: Vec<Document>,
}

impl Ledger {
    fn partners_by_id(&self, direction: Direction) -> Result<BTreeMap<i64, Partner>> {
        let kind = match direction {
            Direction::In => PartnerKind::Supplier,
            Direction::Out => PartnerKind::Customer,
        };
        Ok(self
            .partners(kind)?
            .into_iter()
            .map(|p| (p.id, p))
            .collect())
    }

    /// The documents whose tax became due in the month, and those recorded in it whose tax
    /// is of an earlier one.
    fn month_documents(&self, month: Month, direction: Direction) -> Result<OfMonth> {
        let filter = DocumentFilter {
            from: Some(month.first_day()),
            validated: Some(true),
            ..DocumentFilter::default()
        };
        let mut documents = self.documents(direction, &filter)?;
        // Services of art. 278 (4) and (7) (type E) and margin schemes (U, H) are not
        // intra-Community supplies of the recapitulative statement.
        documents.retain(|d| {
            !matches!(
                d.header.kind.as_str(),
                "A" | "n" | "B" | "C" | "E" | "U" | "H"
            )
        });
        let (due, others): (Vec<Document>, Vec<Document>) =
            documents.into_iter().partition(|d| tax_month(d) == month);
        let earlier = others
            .into_iter()
            .filter(|d| Month::of(d.header.date) == month)
            .collect();
        Ok(OfMonth { due, earlier })
    }

    /// The VAT base of a line in lei, with its value in the currency of the document. A
    /// document in currency keeps a base at the rate of the invoice (Codul fiscal art. 290),
    /// apart from the value at which the goods entered the books.
    pub(crate) fn vat_base(&self, line: &Line) -> Result<(Money, Money)> {
        Ok(self
            .line_fx(line.id)?
            .map_or((line.value, line.value), |fx| (fx.vat_base, fx.value)))
    }

    /// The supplies and acquisitions of a monthly return 300 must be those of 390. Each
    /// operator is rounded on its own, so as many lei as operators may be apart.
    /// `later` is what the month declares here of documents recorded after it.
    fn compare_with_300(
        &self,
        month: Month,
        operators: &[Operator],
        later: &BTreeMap<&str, Money>,
        notices: &mut Vec<String>,
    ) {
        if !self.settings().is_ok_and(|s| s.vat == VatMode::Monthly) {
            return;
        }
        let Ok(return_300) = self.return_300(month) else {
            return;
        };
        for (operation, row) in [("L", "1"), ("P", "3.1"), ("A", "5"), ("S", "7.1")] {
            let mine = || {
                operators
                    .iter()
                    .filter(|o| o.operation == operation && o.included)
            };
            let later = later.get(operation).map_or(0, |sum| lei(*sum).unwrap_or(0));
            let declared = mine().map(|o| o.amount).sum::<i64>() - later;
            let filed = return_300
                .rows
                .iter()
                .find(|r| r.row == row)
                .and_then(|r| r.base)
                .unwrap_or(0);
            if declared.abs_diff(filed) > mine().count() as u64 {
                notices.push(format!(
                    "Operațiunile {operation} din 390 ({declared} lei) diferă de rândul {row} din \
                     decontul 300 ({filed} lei)"
                ));
            }
        }
    }

    pub fn declaration_390(&self, month: Month) -> Result<Declaration390> {
        let fields = self.declaration_fields("390", &month.to_string())?;
        let mut sums: BTreeMap<(String, String, String, &str, i64), Money> = BTreeMap::new();
        let mut later: BTreeMap<&str, Money> = BTreeMap::new();
        let mut notices = Vec::new();
        for direction in [Direction::In, Direction::Out] {
            let partners = self.partners_by_id(direction)?;
            let abroad = |document: &Document| {
                let partner = partners.get(&document.header.partner)?;
                (Place::of(&partner.country) == Place::Union).then_some(partner)
            };
            let OfMonth { due, earlier } = self.month_documents(month, direction)?;
            for document in earlier.iter().filter(|d| abroad(d).is_some()) {
                notices.push(format!(
                    "{}: factura este din {}, deci se declară în D390 pe acea lună, nu aici \
                     (art. 325)",
                    document.header.number,
                    tax_month(document)
                ));
            }
            for document in due {
                let Some(partner) = abroad(&document) else {
                    continue;
                };
                let number = &document.header.number;
                let recorded = Month::of(document.header.date);
                if recorded != month {
                    notices.push(format!(
                        "{number}: factura acestei luni a fost înregistrată în {recorded}. Dacă \
                         declarația lunii este depusă, depuneți una rectificativă. În decontul \
                         300 pe {recorded} stă la regularizări"
                    ));
                }
                // Acquisitions are declared when the buyer applies the reverse charge,
                // supplies when they carry no VAT.
                let buying = direction == Direction::In;
                let kind = document.header.kind.as_str();
                // Services of art. 278 (4) and (7) are not in the statement (art. 325).
                if buying && !matches!(kind, "T" | "L") {
                    notices.push(format!(
                        "{number}: achiziție din UE de tip „{kind}”, nedeclarată"
                    ));
                    continue;
                }
                let code = vat_code(partner);
                for line in self.lines(document.id)? {
                    if line.account.belongs_to(DEPOSIT_ACCOUNT)
                        || !buying && (line.rate != Percent::ZERO || kind == "s")
                    {
                        continue;
                    }
                    // A transfer of art. 270 (10) is of goods, whatever its account.
                    let transfer = !buying && kind == "W";
                    if let Some(note) = unclear(number, &line.account, direction)
                        && !transfer
                        && !notices.contains(&note)
                    {
                        notices.push(note);
                    }
                    let Some(goods) = nature(&line.account, direction).or(transfer.then_some(true))
                    else {
                        continue;
                    };
                    let goods = goods || transfer;
                    // A non-transfer of goods is not a supply (art. 270 (12)).
                    if !buying && kind == "N" && goods {
                        continue;
                    }
                    let operation = match (buying, goods) {
                        (true, true) => "A",
                        (true, false) => "S",
                        (false, false) => "P",
                        (false, true)
                            if fields
                                .get(&format!("triangular:{}", partner.id))
                                .is_some_and(|v| v == "1") =>
                        {
                            "T"
                        }
                        (false, true) => "L",
                    };
                    let country = match partner.country.as_str() {
                        "GR" => "EL".to_owned(),
                        other => other.to_owned(),
                    };
                    let key = (
                        country,
                        code.clone(),
                        partner.name.clone(),
                        operation,
                        partner.id,
                    );
                    // Return 300 takes the value of a supply, and the VAT base of an
                    // acquisition.
                    let value = if buying {
                        self.vat_base(&line)?.0
                    } else {
                        line.value
                    };
                    *sums.entry(key).or_default() += value;
                    if recorded != month {
                        *later.entry(operation).or_default() += value;
                    }
                }
                if code.is_empty() {
                    notices.push(format!(
                        "{number}: partenerul {} nu are cod de TVA",
                        partner.name
                    ));
                }
            }
        }
        let mut operators = Vec::new();
        for ((country, code, name, operation, partner), sum) in sums {
            let key = format!("skip:{partner}:{operation}");
            let amount = lei(sum)?;
            if amount == 0 {
                continue;
            }
            operators.push(Operator {
                country,
                code,
                name,
                operation,
                amount,
                included: fields.get(&key).is_none_or(|v| v != "1"),
                key,
            });
        }
        self.compare_with_300(month, &operators, &later, &mut notices);
        Ok(Declaration390 {
            month,
            operators,
            notices,
            fields,
        })
    }

    pub fn declaration_390_xml(&self, company: &Company, month: Month) -> Result<XmlFile> {
        self.declaration_390_draft(company, month)?.finished()
    }

    pub(crate) fn declaration_390_draft(&self, company: &Company, month: Month) -> Result<Draft> {
        let data = self.declaration_390(month)?;
        let mut problems = Vec::new();
        let payer = self.payer(company, &mut problems)?;
        let chosen: Vec<&Operator> = data.operators.iter().filter(|o| o.included).collect();
        if chosen.is_empty() {
            problems.push("Nu există operațiuni de declarat în această lună".to_owned());
        }
        for operator in &chosen {
            // The VAT code may miss only for acquisitions.
            if operator.code.is_empty() && !matches!(operator.operation, "A" | "S") {
                problems.push(format!("{}: completați codul de TVA", operator.name));
            }
        }
        let total_of = |operation: &str| -> i64 {
            chosen
                .iter()
                .filter(|o| o.operation == operation)
                .map(|o| o.amount)
                .sum()
        };
        let total: i64 = chosen.iter().map(|o| o.amount).sum();
        let text = |limit: usize, text: &str| text.chars().take(limit).collect::<String>();
        let rectifying = data.fields.get("rectifying").is_some_and(|v| v == "1");
        let mut header = vec![
            ("xmlns", "mfp:anaf:dgti:d390:declaratie:v3".to_owned()),
            ("luna", month.first_day().month().to_string()),
            ("an", month.year().to_string()),
            ("d_rec", u8::from(rectifying).to_string()),
            ("nume_declar", text(75, &payer.declarant.last_name)),
            ("prenume_declar", text(75, &payer.declarant.first_name)),
            ("functie_declar", text(50, &payer.declarant.function)),
            ("cui", payer.cui.clone()),
            ("den", payer.name.clone()),
            ("adresa", payer.address.clone()),
            ("totalPlata_A", (chosen.len() as i64 + total).to_string()),
        ];
        if !payer.declarant.phone.is_empty() {
            header.push(("telefon", text(15, &payer.declarant.phone)));
        }
        if !payer.declarant.email.is_empty() {
            header.push(("mail", text(200, &payer.declarant.email)));
        }
        let mut w = Writer::new();
        w.open("declaratie390", &header);
        let mut summary = vec![
            ("nr_pag".to_owned(), "1".to_owned()),
            ("nrOPI".to_owned(), chosen.len().to_string()),
        ];
        for operation in TYPES {
            summary.push((format!("baza{operation}"), total_of(operation).to_string()));
        }
        summary.push(("bazaR".to_owned(), "0".to_owned()));
        summary.push(("total_baza".to_owned(), total.to_string()));
        w.empty("rezumat", &summary);
        for operator in chosen {
            let mut attributes = vec![
                ("tip", operator.operation.to_owned()),
                ("tara", operator.country.clone()),
            ];
            if !operator.code.is_empty() {
                attributes.push(("codO", operator.code.clone()));
            }
            attributes.push(("denO", text(200, &operator.name)));
            attributes.push(("baza", operator.amount.to_string()));
            w.empty("operatie", &attributes);
        }
        let file = XmlFile {
            name: format!("D390_{}_{month}.xml", payer.cui),
            xml: w.finish(),
        };
        Ok(Draft { file, problems })
    }

    pub fn declaration_301(&self, month: Month) -> Result<Declaration301> {
        if self.settings()?.vat != VatMode::None {
            return Err(Error::Refused(
                "Decontul special 301 este pentru societățile neplătitoare de TVA",
            ));
        }
        let fields = self.declaration_fields("301", &month.to_string())?;
        let partners = self.partners_by_id(Direction::In)?;
        let mut acquisitions: BTreeMap<(u8, i64), (Money, Money, Acquisition)> = BTreeMap::new();
        for document in self.month_documents(month, Direction::In)?.due {
            let Some(partner) = partners.get(&document.header.partner) else {
                continue;
            };
            let place = Place::of(&partner.country);
            if !self.reverse_charged(&document.header)? || place == Place::Home {
                continue;
            }
            let number = document.header.number.clone();
            let (currency, rate) = self.document_fx(document.id)?.map_or_else(
                || ("RON".to_owned(), Rate::from_units(1_000_000)),
                |fx| (fx.currency, fx.rate),
            );
            let chosen = fields
                .get(&format!("section:{}", document.id))
                .and_then(|v| v.parse::<u8>().ok())
                .filter(|s| (1..=5).contains(s));
            for line in self.lines(document.id)? {
                if line.rate == Percent::ZERO {
                    return Err(Error::Invalid(format!(
                        "{number}: completați cota de TVA pe linie, din ea se calculează taxa"
                    )));
                }
                let section = match (chosen, place, nature(&line.account, Direction::In)) {
                    (Some(section), _, _) => section,
                    (None, Place::Union, Some(true)) => 1,
                    (None, Place::Union, Some(false)) => 5,
                    (None, Place::Abroad, Some(false)) => 4,
                    _ => {
                        return Err(Error::Invalid(format!(
                            "{number}: alegeți secțiunea decontului 301"
                        )));
                    }
                };
                let (base, value) = self.vat_base(&line)?;
                let entry = acquisitions
                    .entry((section, document.id))
                    .or_insert_with(|| {
                        let row = Acquisition {
                            document: document.id,
                            section,
                            number: number.clone(),
                            date: document
                                .header
                                .document_date
                                .unwrap_or(document.header.date),
                            partner: partner.name.clone(),
                            value: Money::ZERO,
                            currency: currency.clone(),
                            rate,
                            base: 0,
                            vat: 0,
                        };
                        (Money::ZERO, Money::ZERO, row)
                    });
                entry.0 += base;
                entry.1 += base.scaled(line.rate.units(), 10_000)?;
                entry.2.value += value;
            }
        }
        let mut rows = Vec::new();
        for (base, vat, mut row) in acquisitions.into_values() {
            row.base = lei(base)?;
            row.vat = lei(vat)?;
            rows.push(row);
        }
        Ok(Declaration301 {
            month,
            acquisitions: rows,
            fields,
        })
    }

    pub fn declaration_301_xml(&self, company: &Company, month: Month) -> Result<XmlFile> {
        self.declaration_301_draft(company, month)?.finished()
    }

    pub(crate) fn declaration_301_draft(&self, company: &Company, month: Month) -> Result<Draft> {
        let data = self.declaration_301(month)?;
        let field = |name: &str| data.fields.get(name).map_or("", String::as_str);
        let mut problems = Vec::new();
        let payer = self.payer(company, &mut problems)?;
        let bank = company.bank_1.trim();
        let account = company.iban_1.replace(' ', "");
        if bank.is_empty() || account.is_empty() || bank.contains([',', '#']) {
            problems.push("Completați banca și contul societății".to_owned());
        }
        if data.acquisitions.is_empty() {
            problems.push("Nu există achiziții de declarat în această lună".to_owned());
        }
        // The code for intra-Community acquisitions, when it is not the tax code.
        let cif = match digits(field("aic_code")) {
            code if code.is_empty() => payer.cui.clone(),
            code => code,
        };
        let reference = data.reference(month)?;

        // Section 4.1 (5) is a part of section 4, so its rows are declared in both.
        let declared: Vec<(u8, &Acquisition)> = data
            .acquisitions
            .iter()
            .flat_map(|a| {
                let whole = (a.section == 5).then_some((4, a));
                whole.into_iter().chain([(a.section, a)])
            })
            .collect();
        let totals = |section: u8| {
            declared
                .iter()
                .filter(|a| a.0 == section)
                .fold((0, 0), |sum, a| (sum.0 + a.1.base, sum.1 + a.1.vat))
        };
        let text = |limit: usize, text: &str| text.chars().take(limit).collect::<String>();
        let mut header: Vec<(String, String)> = [
            ("xmlns", "mfp:anaf:dgti:d301:declaratie:v1".to_owned()),
            ("luna", month.first_day().month().to_string()),
            ("an", month.year().to_string()),
            ("d_rec", u8::from(field("rectifying") == "1").to_string()),
            ("mijl_trans", u8::from(data.new_transport()).to_string()),
            ("temei", "0".to_owned()),
            ("cif", cif),
            ("denumire", payer.name.clone()),
            ("adresa", payer.address.clone()),
            ("banca", text(50, bank)),
            ("cont", text(50, &account)),
            (
                "pers_inreg",
                if field("registered") == "0" { "1" } else { "2" }.to_owned(),
            ),
            ("nr_evid", reference),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        let mut control = 0;
        for section in 1..=5 {
            let (base, vat) = totals(section);
            control += base + vat;
            header.push((format!("baza{section}"), base.to_string()));
            header.push((format!("tva{section}"), vat.to_string()));
        }
        header.push(("totalPlata_A".to_owned(), control.to_string()));
        for (name, value, limit) in [
            ("nume_declarant", &payer.declarant.last_name, 75),
            ("prenume_declarant", &payer.declarant.first_name, 75),
            ("functia_declarant", &payer.declarant.function, 50),
        ] {
            header.push((name.to_owned(), text(limit, value)));
        }
        let mut w = Writer::new();
        w.open("declaratie301", &header);
        for (section, row) in &declared {
            // The form has four decimals.
            let rate = Price::from_units((row.rate.units() + 50) / 100);
            w.empty(
                "sectiune",
                &[
                    ("tip_operatie", section.to_string()),
                    ("nr_doc", text(20, &row.number)),
                    ("data_doc", row.date.format("%d.%m.%Y").to_string()),
                    ("val_valuta", row.value.to_string()),
                    ("tip_valuta", row.currency.clone()),
                    ("curs_valutar", rate.to_string()),
                    ("baza", row.base.to_string()),
                    ("tva", row.vat.to_string()),
                ],
            );
        }
        let file = XmlFile {
            name: format!("D301_{}_{month}.xml", payer.cui),
            xml: w.finish(),
        };
        Ok(Draft { file, problems })
    }
}
