//! Payment files that Romanian banks import, for payment orders and for salaries. The
//! layouts are those of the banks' own documents, read on 28.12.2026. None of the files was
//! tried at a bank.
//!
//! - BT Ultra `.CV1`:
//!   <https://www.bancatransilvania.ro/files/app/media/Documente-utile/BT-Ultra/Structura-fisier-CSV.pdf>
//! - BCR George, salaries: <https://cdn.erstegroup.com/content/dam/ro/bcr/www_bcr_ro/Business/Electronic-banking/Ghid_generare_automata_fisiere_plati.pdf>
//! - BRD@ffice: <https://www.brdoffice.ro/smartoffice/resource/specificatii_fisiere_ro.pdf>
//! - ING Business: <https://business.ing.ro/ing2/ingdocuments/import-plati.pdf>
//! - UniCredit MultiCash ROI:
//!   <https://www.unicredit.ro/content/dam/cee2020-pws-ro/DocumentePDF/DocumenteCIB/Structure_ROI.pdf>
//! - pain.001.001.03 in lei, Romanian Banking Association:
//!   <https://www.arb.ro/wp-content/uploads/User-Guide-PAIN-001-001-03-RON_vers_june_2022-1.pdf>
//!
//! BT Go CSV is left out: its page does not say the separator.
//!
//! Every text file is plain ASCII without diacritics, with CRLF lines. UniCredit asks for
//! ASCII; the other banks name no encoding, and ASCII reads the same in any that they may
//! expect. CRLF is what the Windows programs of their examples write.
//!
//! A payment to the Treasury names the payer's own fiscal code as that of the beneficiary,
//! as the rules of the Treasury order say: the money goes to the file of that code.

use chrono::{NaiveDate, NaiveDateTime};
use serde::Deserialize;

use crate::company::Company;
use crate::credit_transfer::{Debtor, Transfer, checked, iban, latin, pain001, transfers_csv};
use crate::ledger::Ledger;
use crate::money::Money;
use crate::xml::Writer;
use crate::{Error, Result};

/// The banks by the four letters of their IBAN: name and BIC. Read on 28.12.2026 from
/// <https://validatefin.com/en/banks/romania>, <https://ibanok.com/en/iban/ro> and, for the
/// Treasury, <https://ibanapi.com/bank/58595/trezoreria-statului>.
const BANKS: &[(&str, &str, &str)] = &[
    ("BACX", "UNICREDIT ROMANIA", "BACXROBU"),
    ("BRDE", "BRD", "BRDEROBU"),
    ("BREL", "LIBRA INTERNET BANK", "BRELROBU"),
    ("BRMA", "EXIM BANCA ROMANEASCA", "BRMAROBU"),
    ("BTRL", "BANCA TRANSILVANIA", "BTRLRO22"),
    ("CARP", "PATRIA BANK", "CARPRO22"),
    ("CECE", "CEC BANK", "CECEROBU"),
    ("CRCO", "CREDITCOOP", "CRCOROBU"),
    ("EGNA", "VISTA BANK", "EGNAROBX"),
    ("EXIM", "EXIM BANCA ROMANEASCA", "EXIMROBU"),
    ("INGB", "ING BANK", "INGBROBU"),
    ("MIRO", "PROCREDIT BANK", "MIROROBU"),
    ("OTPV", "OTP BANK", "OTPVROBU"),
    ("REVO", "REVOLUT", "REVOROBB"),
    ("RNCB", "BCR", "RNCBROBU"),
    ("ROIN", "SALT BANK", "ROINROBU"),
    ("RZBR", "RAIFFEISEN BANK", "RZBRROBU"),
    ("TREZ", "TREZORERIA", "TREZROBU"),
    ("UGBI", "GARANTI BANK", "UGBIROBU"),
    ("WBAN", "INTESA SANPAOLO", "WBANRO22"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaymentFormat {
    /// ISO 20022 `pain.001.001.09`.
    #[default]
    Xml,
    Csv,
    /// `pain.001.001.03` with the rules of the Romanian Banking Association.
    Arb,
    Bt,
    /// Only salaries.
    Bcr,
    Brd,
    Ing,
    /// Only salaries: ING checks each CNP against its account.
    IngCnp,
    Unicredit,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PaymentChoices {
    pub format: PaymentFormat,
    pub urgent: bool,
    /// The number of the first payment order, 1 when empty.
    pub number: String,
    /// The name of the salary convention with BCR.
    pub convention: String,
}

/// What is to be paid, and by whom.
#[derive(Debug, Clone, Copy)]
pub struct PaymentBatch<'a> {
    pub company: &'a Company,
    /// The account chosen to pay from. A format of one bank takes the account at that bank.
    pub from: &'a str,
    pub transfers: &'a [Transfer],
    /// The name of the file, without its ending.
    pub stem: &'a str,
    /// The identifier of the message in the XML files.
    pub message: &'a str,
    pub date: NaiveDate,
    pub now: NaiveDateTime,
    pub salary: bool,
}

#[derive(Debug, Clone)]
pub struct PaymentFile {
    pub name: String,
    pub content_type: &'static str,
    pub content: Vec<u8>,
}

/// One payment, checked and in the characters of the banks.
struct Payment<'a> {
    name: String,
    /// The beneficiary's account.
    to: String,
    amount: Money,
    details: String,
    number: u64,
    treasury: bool,
    source: &'a Transfer,
}

/// Text as a bank takes it: the SEPA characters, one space between words, cut to its
/// length. It does not start as a formula of a spreadsheet or as a tag of a SWIFT file.
fn text(value: &str, limit: usize) -> String {
    let plain = latin(value, usize::MAX);
    let words = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let start = words.trim_start_matches([':', '-', '+', ' ']);
    start
        .chars()
        .take(limit)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// The text in at most `count` lines of `width` characters.
fn lines(value: &str, width: usize, count: usize) -> Vec<String> {
    let whole: Vec<char> = text(value, width * count).chars().collect();
    whole
        .chunks(width)
        .map(|c| text(&c.iter().collect::<String>(), width))
        .filter(|line| !line.is_empty())
        .collect()
}

fn digits(value: &str) -> String {
    value.chars().filter(char::is_ascii_digit).collect()
}

fn comma(amount: Money) -> String {
    amount.to_string().replace('.', ",")
}

fn bank_of(account: &str) -> &str {
    account.get(4..8).unwrap_or_default()
}

/// The company's account at one bank: the chosen one first.
fn account_at(batch: &PaymentBatch<'_>, code: &str, bank: &str) -> Result<String> {
    [batch.from, &batch.company.iban_1, &batch.company.iban_2]
        .into_iter()
        .filter_map(iban)
        .find(|a| a.starts_with("RO") && bank_of(a) == code)
        .ok_or_else(|| {
            Error::Invalid(format!(
                "Fișierul {bank} se face numai dintr-un cont deschis la {bank}. Completați-l în \
                 Configurare societăți"
            ))
        })
}

/// The numbers of the orders have at most 11 digits, which every format takes.
fn first_number(typed: &str, count: usize) -> Result<u64> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Ok(1);
    }
    typed
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0 && n.saturating_add(count as u64) <= 100_000_000_000)
        .ok_or(Error::Refused(
            "Numărul ordinului de plată are numai cifre, cel mult 11",
        ))
}

fn payments<'a>(transfers: &'a [Transfer], first: u64) -> Result<Vec<Payment<'a>>> {
    let mut wrong = Vec::new();
    let found = transfers
        .iter()
        .zip(first..)
        .map(|(t, number)| {
            let to = iban(&t.iban).unwrap_or_default();
            let name = text(&t.name, 70);
            if !to.starts_with("RO") {
                wrong.push(format!(
                    "{}: contul nu este un IBAN românesc; fișierul ales face numai plăți în lei \
                     în România",
                    t.name
                ));
            }
            if name.is_empty() {
                wrong.push("Un beneficiar nu are nume scris cu litere latine".to_owned());
            }
            let details = text(&t.details, 140);
            Payment {
                name,
                treasury: bank_of(&to) == "TREZ",
                to,
                amount: t.amount,
                details: if details.is_empty() {
                    "Plata".to_owned()
                } else {
                    details
                },
                number,
                source: t,
            }
        })
        .collect();
    if wrong.is_empty() {
        Ok(found)
    } else {
        Err(Error::Report(wrong))
    }
}

/// Each file of BT Ultra is one row per payment, without a row of names.
fn bt(from: &str, list: &[Payment<'_>], urgent: bool, code: &str) -> String {
    list.iter()
        .map(|p| {
            // The fiscal code is asked for payments to the budget.
            let (kind, code, budget) = if p.treasury {
                ("21", code, "TAXS")
            } else {
                ("", "", "")
            };
            let bic = BANKS
                .iter()
                .find(|b| b.0 == bank_of(&p.to))
                .map_or("", |b| b.2);
            format!(
                "1;{};{from};{};RON;;{};;;{kind};{code};RO;{};{bic};{};{budget};{}\r\n",
                u8::from(urgent),
                comma(p.amount),
                text(&p.name, 35),
                p.to,
                p.number,
                p.details
            )
        })
        .collect()
}

fn bcr(
    batch: &PaymentBatch<'_>,
    from: &str,
    list: &[Payment<'_>],
    convention: &str,
) -> Result<String> {
    let convention = text(convention, 20);
    if convention.is_empty() {
        return Err(Error::Refused(
            "Completați numele convenției de salarii cu BCR",
        ));
    }
    if batch.date < batch.now.date() {
        return Err(Error::Refused(
            "BCR cere o dată a plății de azi sau din viitor",
        ));
    }
    let date = batch.date.format("%Y%m%d");
    let total: Money = list.iter().map(|p| p.amount).sum();
    let mut out = format!("{convention}|{total}|{from}|RON|{date}|{date}|{date}\r\n");
    for p in list {
        let cnp = Some(digits(&p.source.cnp))
            .filter(|c| c.len() <= 13)
            .unwrap_or_default();
        out.push_str(&format!(
            "{}||||{}|{}|{}|{}||{cnp}|||N|6\r\n",
            p.amount,
            p.to,
            p.number,
            text(&p.name, 35),
            p.details
        ));
    }
    Ok(out)
}

fn brd(company: &Company, from: &str, list: &[Payment<'_>], urgent: bool) -> String {
    const NAMES: &str = "Banca platitor;IBAN Platitor;Nume platitor;Cod fiscal platitor;\
                         Banca beneficiar;IBAN Beneficiar;Nume Beneficiar;Cod fiscal beneficiar;\
                         Numar OP;Data;Valuta (RON);Suma;Detalii 1;Detalii 2;Detalii 3;\
                         Detalii 4;Urgent;Plata buget";
    let payer = text(&company.name, 35);
    let code = digits(&company.tax_code);
    let mut out = format!("{NAMES}\r\n");
    for p in list {
        let mut details = lines(&p.details, 35, 4);
        details.resize(4, String::new());
        let (own, budget) = if p.treasury {
            (code.as_str(), "Yes")
        } else {
            ("", "")
        };
        // The date is left empty: the import screen asks for it.
        out.push_str(&format!(
            "BRDE;{from};{payer};{code};{};{};{};{own};{};;RON;{};{};{};{budget}\r\n",
            bank_of(&p.to),
            p.to,
            text(&p.name, 35),
            p.number,
            comma(p.amount),
            details.join(";"),
            if urgent { "Yes" } else { "" },
        ));
    }
    out
}

/// `Plati in lei IBP CEE`: tabs, no row of names; the account is chosen at the import.
fn ing(company: &Company, list: &[Payment<'_>]) -> Result<String> {
    let code = digits(&company.tax_code);
    let mut out = String::new();
    for p in list {
        let amount = p.amount.to_string();
        if amount.len() > 10 {
            return Err(Error::Invalid(format!(
                "{}: suma are peste 10 caractere, prea mult pentru fișierul ING",
                p.name
            )));
        }
        out.push_str(&format!(
            "{}\t{}\t{amount}\t{}\t{}\r\n",
            text(&p.name, 35),
            p.to,
            p.details,
            if p.treasury { code.as_str() } else { "" },
        ));
    }
    Ok(out)
}

/// `Plati in lei validare CNP`, the salary file of ING.
fn ing_cnp(from: &str, list: &[Payment<'_>]) -> Result<String> {
    let missing: Vec<String> = list
        .iter()
        .filter(|p| digits(&p.source.cnp).len() != 13)
        .map(|p| format!("{}: CNP-ul lipsește sau nu are 13 cifre", p.name))
        .collect();
    if !missing.is_empty() {
        return Err(Error::Report(missing));
    }
    let mut out = "Cont sursa\tCont destinatie\tBeneficiar\tSuma\tDetalii 1\tDetalii 2\t\
                   Detalii 3\tCNP\r\n"
        .to_owned();
    for p in list {
        let mut details = lines(&p.details, 35, 3);
        details.resize(3, String::new());
        out.push_str(&format!(
            "{from}\t{}\t{}\t{}\t{}\t{}\r\n",
            p.to,
            text(&p.name, 35),
            p.amount,
            details.join("\t"),
            digits(&p.source.cnp),
        ));
    }
    Ok(out)
}

/// MultiCash ROI: a header from `:01:` to `:07:` and one block from `:20:` for each order.
/// Every line starts with CRLF and the file ends with one.
fn unicredit(
    batch: &PaymentBatch<'_>,
    from: &str,
    list: &[Payment<'_>],
    urgent: bool,
    name: &str,
) -> String {
    let company = batch.company;
    let code = digits(&company.tax_code);
    let mut payer = vec![text(&company.name, 35), code.clone()];
    payer.extend(
        [&company.address, &company.city]
            .map(|a| text(a, 35))
            .into_iter()
            .filter(|a| !a.is_empty()),
    );
    let payer = payer.join("\r\n");
    let total: Money = list.iter().map(|p| p.amount).sum();
    let mut out = format!(
        "\r\n:01:{}\r\n:02:{}\r\n:03:{}\r\n:04:BACX\r\n:05:{payer}\r\n:06:\r\n:07:{name}",
        batch.now.format("%m%d%H%M"),
        comma(total),
        list.len(),
    );
    for p in list {
        let bank = bank_of(&p.to);
        let named = BANKS
            .iter()
            .find(|b| b.0 == bank)
            .map_or_else(|| bank.to_owned(), |b| format!("{} {}", b.1, b.2));
        out.push_str(&format!(
            "\r\n:20:{}\r\n:32A:{}RON{}\r\n:50:{payer}\r\n:52A:/D/{from}\r\nBACX\r\n:57A:{bank}\
             \r\n:57D:{named}\r\n:59:/{}",
            p.number,
            batch.date.format("%y%m%d"),
            comma(p.amount),
            p.to,
        ));
        let mut names = lines(&p.name, 35, 2);
        if p.treasury {
            // The fiscal code is the third line after the account: the second name may be
            // empty.
            names.resize(2, String::new());
            names.push(code.clone());
        }
        for line in names {
            out.push_str("\r\n");
            out.push_str(&line);
        }
        // The details have at least 8 characters.
        let details = if p.details.len() < 8 {
            format!("Plata: {}", p.details)
        } else {
            p.details.clone()
        };
        for (at, line) in lines(&details, 35, 3).into_iter().enumerate() {
            out.push_str(if at == 0 { "\r\n:70:" } else { "\r\n" });
            out.push_str(&line);
        }
        let priority = match (p.treasury, urgent) {
            (true, true) => "URGENTBUDGET",
            (true, false) => "BUDGET",
            (false, true) => "URGENT",
            (false, false) => "",
        };
        if !priority.is_empty() {
            out.push_str("\r\n:72:");
            out.push_str(priority);
        }
    }
    out.push_str("\r\n");
    out
}

/// A `Ustrd` of the Association: with the number of evidence of a payment to the Treasury
/// it has its own shape.
fn remittance(p: &Payment<'_>) -> Result<String> {
    let evidence = p.source.evidence.trim();
    if !p.treasury || evidence.is_empty() {
        return Ok(p.details.clone());
    }
    if evidence.len() != 23 || !evidence.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::Refused(
            "Numărul de evidență a plății are exact 23 de cifre",
        ));
    }
    // The number stands in its own field and is not written twice.
    let details = p.source.details.split(", nr. evid.").next().unwrap_or("");
    Ok(format!("/ROC/{evidence}/RFB/{}", text(details, 89)))
}

fn pain001_arb(
    batch: &PaymentBatch<'_>,
    from: &str,
    list: &[Payment<'_>],
    urgent: bool,
) -> Result<String> {
    const MOST: Money = Money::from_bani(99_999_999_999);
    if list.iter().any(|p| p.amount > MOST) {
        return Err(Error::OutOfRange("Suma"));
    }
    let company = batch.company;
    let name = text(&company.name, 35);
    // An identifier has no `/` at its ends and no `//`.
    let id = text(batch.message, 22).replace('/', "-");
    let message = format!("{id}-{}", batch.now.format("%y%m%d%H%M%S"));
    let count = list.len().to_string();
    let total: Money = list.iter().map(|p| p.amount).sum();
    let total = total.to_string();
    let mut xml = Writer::new();
    xml.open(
        "Document",
        &[
            ("xmlns", "urn:iso:std:iso:20022:tech:xsd:pain.001.001.03"),
            ("xmlns:xsi", "http://www.w3.org/2001/XMLSchema-instance"),
        ],
    );
    xml.start("CstmrCdtTrfInitn");
    xml.start("GrpHdr");
    xml.leaf("MsgId", &message);
    xml.leaf(
        "CreDtTm",
        &batch.now.format("%Y-%m-%dT%H:%M:%S").to_string(),
    );
    xml.leaf("NbOfTxs", &count);
    xml.leaf("CtrlSum", &total);
    xml.start("InitgPty");
    xml.leaf("Nm", &name);
    xml.close();
    xml.close();
    xml.start("PmtInf");
    xml.leaf("PmtInfId", &message);
    xml.leaf("PmtMtd", "TRF");
    xml.leaf("NbOfTxs", &count);
    xml.leaf("CtrlSum", &total);
    xml.start("PmtTpInf");
    xml.leaf("InstrPrty", if urgent { "HIGH" } else { "NORM" });
    if batch.salary {
        xml.start("CtgyPurp");
        xml.leaf("Cd", "SALA");
        xml.close();
    }
    xml.close();
    xml.leaf("ReqdExctnDt", &batch.date.to_string());
    xml.start("Dbtr");
    xml.leaf("Nm", &name);
    xml.close();
    xml.start("DbtrAcct");
    xml.start("Id");
    xml.leaf("IBAN", from);
    xml.close();
    xml.close();
    xml.start("DbtrAgt");
    xml.start("FinInstnId");
    match BANKS.iter().find(|b| b.0 == bank_of(from)) {
        Some(bank) => xml.leaf("BIC", bank.2),
        None => {
            xml.start("Othr");
            xml.leaf("Id", "NOTPROVIDED");
            xml.close();
        }
    }
    xml.close();
    xml.close();
    for p in list {
        xml.start("CdtTrfTxInf");
        xml.start("PmtId");
        // The number of the order: at most 11 digits, also for an urgent or large one.
        xml.leaf("EndToEndId", &p.number.to_string());
        xml.close();
        xml.start("Amt");
        xml.leaf_with("InstdAmt", &[("Ccy", "RON")], &p.amount.to_string());
        xml.close();
        xml.start("Cdtr");
        xml.leaf("Nm", &text(&p.name, 35));
        if p.treasury {
            xml.start("Id");
            xml.start("OrgId");
            xml.start("Othr");
            xml.leaf("Id", &digits(&company.tax_code));
            xml.close();
            xml.close();
            xml.close();
        }
        xml.close();
        xml.start("CdtrAcct");
        xml.start("Id");
        xml.leaf("IBAN", &p.to);
        xml.close();
        xml.close();
        xml.start("RmtInf");
        xml.leaf("Ustrd", &remittance(p)?);
        xml.close();
        xml.close();
    }
    Ok(xml.finish())
}

/// The file of a batch in the chosen format, or why a bank would refuse it.
pub fn payment_file(batch: &PaymentBatch<'_>, choices: &PaymentChoices) -> Result<PaymentFile> {
    use PaymentFormat as F;
    let format = choices.format;
    if matches!(format, F::Bcr | F::IngCnp) && !batch.salary {
        return Err(Error::Refused("Formatul ales este numai pentru salarii"));
    }
    let from = match format {
        F::Bt => account_at(batch, "BTRL", "Banca Transilvania")?,
        F::Bcr => account_at(batch, "RNCB", "BCR")?,
        F::Brd => account_at(batch, "BRDE", "BRD")?,
        F::IngCnp => account_at(batch, "INGB", "ING")?,
        F::Unicredit => account_at(batch, "BACX", "UniCredit")?,
        F::Xml | F::Csv | F::Arb | F::Ing => batch.from.to_owned(),
    };
    let debtor = Debtor {
        name: &batch.company.name,
        iban: &from,
    };
    let made = |ending: &str, content_type, content: Vec<u8>| PaymentFile {
        name: format!("{}.{ending}", batch.stem),
        content_type,
        content,
    };
    let xml = "application/xml";
    let plain = "text/plain; charset=us-ascii";
    let csv = "text/csv; charset=us-ascii";
    match format {
        F::Xml => {
            let content = pain001(
                &debtor,
                batch.transfers,
                batch.message,
                batch.now,
                batch.date,
                batch.salary,
            )?;
            return Ok(made("xml", xml, content));
        }
        F::Csv => {
            let content = transfers_csv(&debtor, batch.transfers)?;
            return Ok(made("csv", "text/csv; charset=utf-8", content));
        }
        _ => {}
    }
    let (from, _) = checked(&debtor, batch.transfers)?;
    let first = first_number(&choices.number, batch.transfers.len())?;
    let list = payments(batch.transfers, first)?;
    let urgent = choices.urgent;
    Ok(match format {
        F::Xml | F::Csv => return Err(Error::Refused("Formatul nu este cunoscut")),
        F::Arb => made(
            "xml",
            xml,
            pain001_arb(batch, &from, &list, urgent)?.into_bytes(),
        ),
        F::Bt => made(
            "CV1",
            plain,
            bt(&from, &list, urgent, &digits(&batch.company.tax_code)).into_bytes(),
        ),
        F::Bcr => PaymentFile {
            // The name that the guide recommends.
            name: format!("{}.csv", batch.now.format("%y%m%d%H%M")),
            content_type: csv,
            content: bcr(batch, &from, &list, &choices.convention)?.into_bytes(),
        },
        F::Brd => made(
            "csv",
            csv,
            brd(batch.company, &from, &list, urgent).into_bytes(),
        ),
        F::Ing => made("txt", plain, ing(batch.company, &list)?.into_bytes()),
        F::IngCnp => made("txt", plain, ing_cnp(&from, &list)?.into_bytes()),
        F::Unicredit => {
            // The file names itself in its header, in 12 characters.
            let name = format!("RO{}.TXT", batch.now.format("%d%H%M"));
            PaymentFile {
                content: unicredit(batch, &from, &list, urgent, &name).into_bytes(),
                name,
                content_type: plain,
            }
        }
    })
}

impl Ledger {
    /// The payment of one line of a bank register, to the account of its partner. `text`
    /// is what the user wrote on the order; empty takes the invoices or the explanation.
    pub fn line_transfer(
        &self,
        company: &Company,
        entry: i64,
        text: &str,
        evidence: &str,
    ) -> Result<(Transfer, NaiveDate)> {
        let paper = self.cash_paper(company, entry)?;
        if paper.incoming
            || !paper.currency.is_empty()
            || !paper.account.as_str().starts_with("512")
        {
            return Err(Error::Refused(
                "Alegeți o plată în lei din registrul de bancă",
            ));
        }
        let partner = paper.partner.ok_or(Error::Refused(
            "Linia nu are un partener, deci nici contul în care se plătește",
        ))?;
        let mut details = if !text.trim().is_empty() {
            text.trim().to_owned()
        } else if paper.settles.is_empty() {
            paper.explanation
        } else {
            format!("Factura {}", paper.settles.join(", "))
        };
        // As the orders to the Treasury write it, so that every format carries the number.
        let evidence = evidence.trim();
        if !evidence.is_empty() {
            details = format!("{details}, nr. evid. {evidence}");
        }
        let transfer = Transfer {
            name: partner.name,
            iban: partner.iban,
            amount: paper.amount,
            details,
            cnp: String::new(),
            evidence: evidence.to_owned(),
        };
        Ok((transfer, paper.date))
    }
}
