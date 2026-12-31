//! The working days of each leave, the requests and decisions of a leave and the payslip
//! as an e-mail that the user sends with their own program.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use serde::Serialize;

use crate::company::Company;
use crate::employee::{Leave, LeaveKind};
use crate::hr::{Template, fill};
use crate::ledger::{Actor, Ledger, log};
use crate::mail::{Letter, MailFile};
use crate::money::Money;
use crate::period::Month;
use crate::{Error, Result};

const BOUNDARY: &str = "libreconta-fluturas";

#[derive(Debug, Clone, Serialize)]
pub struct LeaveDays {
    pub id: i64,
    pub days: u32,
}

/// A file for the user's own mail program.
#[derive(Debug, Clone)]
pub struct Mail {
    pub name: String,
    pub content: Vec<u8>,
}

fn ro_date(date: NaiveDate) -> String {
    date.format("%d.%m.%Y").to_string()
}

fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let mut word = 0_u32;
        for at in 0..3 {
            word = (word << 8) | u32::from(chunk.get(at).copied().unwrap_or(0));
        }
        for at in 0..4 {
            if at <= chunk.len() {
                let index = (word >> (18 - 6 * at)) & 63;
                out.push(char::from(ABC[index as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// One address, with nothing that could add a header or a second receiver.
fn is_address(text: &str) -> bool {
    let plain = !text
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, ',' | ';' | '<' | '>' | '"'));
    plain
        && matches!(text.split_once('@'), Some((user, host)) if !user.is_empty()
        && host.contains('.') && !host.contains('@'))
}

impl Ledger {
    /// The working days of a period. A leave of more than ten years is a typing mistake
    /// that a save refuses; one that is stored is counted for ten years, so that it does
    /// not stop the list.
    pub(crate) fn days_between(&self, from: NaiveDate, to: NaiveDate) -> Result<u32> {
        let mut month = Month::of(from);
        let mut days = 0;
        for _ in 0..120 {
            if month > Month::of(to) {
                break;
            }
            let inside = self.working_days(month)?;
            let count = inside.iter().filter(|d| (from..=to).contains(d)).count();
            days += u32::try_from(count).unwrap_or(0);
            month = month.next();
        }
        Ok(days)
    }

    /// `Nr. zile` of each leave.
    pub fn leave_days(&self) -> Result<Vec<LeaveDays>> {
        self.leaves()?
            .into_iter()
            .map(|l| {
                Ok(LeaveDays {
                    id: l.id,
                    days: self.days_between(l.from, l.to)?,
                })
            })
            .collect()
    }

    fn leave(&self, id: i64) -> Result<Leave> {
        self.leaves()?
            .into_iter()
            .find(|l| l.id == id)
            .ok_or(Error::UnknownRecord("Concediul"))
    }

    /// A template filled with the company, the contract and `extra`. It holds no pay of
    /// earlier months, so no right over the payroll is needed for it.
    pub(crate) fn contract_document(
        &self,
        company: &Company,
        employee: i64,
        key: &str,
        on: NaiveDate,
        extra: BTreeMap<&str, String>,
    ) -> Result<Template> {
        let template = self
            .templates()?
            .into_iter()
            .find(|t| t.key == key)
            .ok_or(Error::UnknownRecord("Modelul"))?;
        let who = self.employee(employee)?;
        let company_address = [&company.address, &company.city, &company.county]
            .into_iter()
            .filter(|p| !p.trim().is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        let mut values = BTreeMap::from([
            ("societate", company.name.clone()),
            ("cui", company.tax_code.clone()),
            ("adresa_societate", company_address),
            ("data", ro_date(on)),
            ("nume", who.name),
            ("prenume", who.first_name),
            ("functie", who.job),
            ("contract_nr", who.contract_number),
        ]);
        if let Some(date) = who.contract_date {
            values.insert("contract_data", ro_date(date));
        }
        // The acts of the contract name the person by the personal code.
        if matches!(key, "termination" | "addendum") && !who.cnp.is_empty() {
            values.insert("cnp", who.cnp);
        }
        values.extend(extra);
        Ok(Template {
            body: fill(&template.body, &values),
            ..template
        })
    }

    /// The request or decision that goes with a leave, by its type.
    pub fn leave_document(&self, company: &Company, id: i64, on: NaiveDate) -> Result<Template> {
        let leave = self.leave(id)?;
        let key = match leave.kind {
            LeaveKind::Annual => "annual_leave",
            LeaveKind::Unpaid => "unpaid_leave",
            LeaveKind::ChildCare => "child_care_leave",
            LeaveKind::Parental => "parental_leave",
            LeaveKind::Reduced50 | LeaveKind::Reduced80 => "reduced_time",
            LeaveKind::Suspension | LeaveKind::Technical | LeaveKind::TechnicalOug30 => {
                "suspension"
            }
        };
        let mut values = BTreeMap::from([
            (
                "perioada",
                format!("{} - {}", ro_date(leave.from), ro_date(leave.to)),
            ),
            ("zile", self.days_between(leave.from, leave.to)?.to_string()),
        ]);
        if !leave.note.trim().is_empty() {
            values.insert("motiv", leave.note.trim().to_owned());
        }
        match leave.kind {
            LeaveKind::Reduced50 => {
                values.insert("reducere", "50%".to_owned());
            }
            LeaveKind::Reduced80 => {
                values.insert("reducere", "80%".to_owned());
            }
            _ => {}
        }
        self.contract_document(company, leave.employee, key, on, values)
    }

    /// The payslip of a validated payroll as a message with the slip attached, and the code
    /// of the employee.
    fn payslip(&self, company: &Company, payroll: i64, employee: i64) -> Result<Payslip> {
        let header = self.payroll(payroll)?;
        if !header.validated {
            return Err(Error::NotValidated(format!("stat nr. {}", header.number)));
        }
        let line = self
            .payroll_lines(payroll)?
            .into_iter()
            .find(|l| l.employee == employee)
            .ok_or(Error::UnknownRecord("Linia"))?;
        let who = self.employee(employee)?;
        let address = who.email.trim();
        if !is_address(address) {
            return Err(Error::Refused(
                "Completați o adresă de e-mail corectă a salariatului",
            ));
        }
        let month = header.month.title();
        let f = &line.figures;
        let rows: Vec<String> = [
            ("Salariu de încadrare", f.salary),
            ("Salariu pentru timpul lucrat", f.salary_worked),
            ("Sporuri permanente", f.permanent),
            ("Alte sporuri și drepturi", f.extras),
            ("Concediu de odihnă", f.leave_pay),
            ("Șomaj tehnic", f.technical_pay),
            ("Concediu medical (angajator)", f.sick_employer),
            ("Concediu medical (fonduri)", f.sick_fund),
            ("Rețineri din salariul brut", f.retained_gross),
            ("Venit brut realizat", line.earned),
            ("CAS", f.cas),
            ("CASS", f.cass),
            ("Deducere personală", f.deduction),
            ("Bază impozit", f.base),
            ("Impozit", f.tax),
            ("Salariu net", line.salary_net),
            ("din care tichete", line.input.vouchers),
            ("din care avantaje în natură", f.benefit),
            ("Avans", f.advance),
            ("Rețineri", f.retained),
            ("Rest de plată", f.rest),
        ]
        .into_iter()
        .filter(|(_, amount)| *amount != Money::ZERO)
        .map(|(name, amount)| format!("<tr><td>{name}</td><td align=\"right\">{amount}</td></tr>"))
        .collect();
        let slip = format!(
            "<!doctype html><meta charset=\"utf-8\"><title>Fluturaș {month}</title>\
             <h2>{}</h2><p>{} {} {}, {month}. Ore lucrate: {}.</p>\
             <table border=\"1\" cellpadding=\"4\">{}</table>",
            escaped(&company.name),
            escaped(&line.code),
            escaped(&line.name),
            escaped(&line.first_name),
            f.hours,
            rows.join("")
        );
        let file = format!(
            "fluturas-{}-{:02}-{}.html",
            header.month.first_day().year(),
            header.month.first_day().month(),
            line.code
        );
        Ok(Payslip {
            address: address.to_owned(),
            subject: format!("Fluturaș de salariu {month}"),
            text: format!(
                "Bună ziua,\r\n\r\nAtașat este fluturașul de salariu pentru {month}.\r\n\r\n{}\r\n",
                company.name.replace(['\r', '\n'], " ")
            ),
            file,
            slip,
            code: line.code,
        })
    }

    /// The payslip as a message that the program sends, and the code of the employee.
    pub fn payslip_letter(
        &self,
        company: &Company,
        payroll: i64,
        employee: i64,
    ) -> Result<(Letter, String)> {
        let p = self.payslip(company, payroll, employee)?;
        let letter = Letter {
            to: vec![p.address],
            subject: p.subject,
            text: p.text,
            files: vec![MailFile::new(&p.file, p.slip.into_bytes())?],
        };
        Ok((letter, p.code))
    }

    /// The payslip as a draft e-mail for the mail program of the user.
    pub fn payslip_mail(
        &mut self,
        actor: &Actor,
        company: &Company,
        payroll: i64,
        employee: i64,
    ) -> Result<Mail> {
        let tx = self.write()?;
        let p = self.payslip(company, payroll, employee)?;
        let content = [
            format!("To: {}", p.address),
            format!("Subject: =?UTF-8?B?{}?=", base64(p.subject.as_bytes())),
            "X-Unsent: 1".to_owned(),
            "MIME-Version: 1.0".to_owned(),
            format!("Content-Type: multipart/mixed; boundary=\"{BOUNDARY}\""),
            String::new(),
            format!("--{BOUNDARY}"),
            "Content-Type: text/plain; charset=utf-8".to_owned(),
            "Content-Transfer-Encoding: 8bit".to_owned(),
            String::new(),
            p.text,
            format!("--{BOUNDARY}"),
            "Content-Type: text/html; charset=utf-8".to_owned(),
            format!("Content-Disposition: attachment; filename=\"{}\"", p.file),
            "Content-Transfer-Encoding: base64".to_owned(),
            String::new(),
            base64(p.slip.as_bytes())
                .as_bytes()
                .chunks(76)
                .map(String::from_utf8_lossy)
                .collect::<Vec<_>>()
                .join("\r\n"),
            format!("--{BOUNDARY}--"),
            String::new(),
        ]
        .join("\r\n");
        log(&tx, actor, "fluturaș pe e-mail", &p.code)?;
        tx.commit()?;
        Ok(Mail {
            name: format!("fluturas-{}.eml", p.code),
            content: content.into_bytes(),
        })
    }
}

struct Payslip {
    address: String,
    subject: String,
    text: String,
    /// The name of the attached page.
    file: String,
    slip: String,
    code: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_and_addresses() {
        for (plain, coded) in [("", ""), ("a", "YQ=="), ("ab", "YWI="), ("abc", "YWJj")] {
            assert_eq!(base64(plain.as_bytes()), coded);
        }
        assert!(is_address("ana.pop@example.ro"));
        for wrong in ["", "ana", "a@b", "a@b.ro\r\nBcc: x@y.ro", "a@b.ro, c@d.ro"] {
            assert!(!is_address(wrong), "{wrong:?}");
        }
    }
}
