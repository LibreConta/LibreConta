//! Sending through the SMTP server of the page "Mail": its settings, the messages and the
//! note of what was sent. The settings are in `mail.json` of the data folder, never in the
//! books of a company, so no copy or archive carries a password. The network is behind
//! [`Smtp`].

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{Local, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::company::Company;
use crate::document::Direction;
use crate::efactura_auto::AutoReport;
use crate::fiscal::digits;
use crate::ledger::{Actor, Ledger};
use crate::mail_draft::{address, encoded, words, wrapped};
use crate::partner_report::PartnerReport;
use crate::{Error, Result, base64, secret_file};

const FILE: &str = "mail.json";
const MAX_ADDRESSES: usize = 10;
const MAX_SUBJECT: usize = 200;
const MAX_TEXT: usize = 20_000;
/// All the files of one message together.
const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;
const BOUNDARY: &str = "=_libreconta_parte";

/// The server and the sender, as the page saves them. Not `Debug`: it holds a password.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MailAccount {
    pub server: String,
    /// The sender, and the user name of the login.
    pub address: String,
    pub password: String,
    pub port: u16,
    /// The connection is encrypted. Without it only a relay on this computer is accepted.
    pub ssl: bool,
}

/// What the page shows: the password never leaves the program.
#[derive(Debug, Clone, Default, Serialize)]
pub struct MailSetup {
    pub server: String,
    pub address: String,
    pub port: u16,
    pub ssl: bool,
    pub has_password: bool,
    pub configured: bool,
}

/// A name that means this computer.
pub fn is_this_computer(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// What the page may save: nothing that can add a command or a header, and no password on a
/// connection that is not encrypted. A password that was not typed again is kept only for
/// the same server and sender, so that a changed server does not get the old one.
fn checked(form: &MailAccount, old: &MailAccount) -> Result<MailAccount> {
    let server = form.server.trim();
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':');
    if server.is_empty() {
        return Err(Error::MissingField("Server de mail"));
    }
    if server.len() > 253 || server.starts_with(['-', '.']) || !server.chars().all(plain) {
        return Err(Error::Invalid(
            "Serverul de mail este un nume sau o adresă IP, fără spații".to_owned(),
        ));
    }
    let sender = address(&form.address)
        .filter(|a| a.len() <= 254)
        .ok_or_else(|| Error::Invalid("Adresa de mail nu este validă".to_owned()))?;
    if form.port == 0 {
        return Err(Error::OutOfRange("Port SMTP"));
    }
    let same = form.ssl && old.server == server && old.port == form.port && old.address == sender;
    let password = if form.password.is_empty() && same {
        &old.password
    } else {
        &form.password
    };
    if password.len() > 200 || password.chars().any(char::is_control) {
        return Err(Error::OutOfRange("Parola"));
    }
    if !form.ssl && !(password.is_empty() && is_this_computer(server)) {
        return Err(Error::Refused(
            "Fără SSL parola și mesajele ar circula necriptate. Bifați SSL. Fără SSL se poate \
             folosi doar un server de pe acest calculator, fără parolă",
        ));
    }
    Ok(MailAccount {
        server: server.to_owned(),
        address: sender.to_owned(),
        password: password.clone(),
        port: form.port,
        ssl: form.ssl,
    })
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    companies: Vec<Entry>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Entry {
    code: String,
    tax_code: String,
    account: MailAccount,
}

fn entry(company: &Company, account: MailAccount) -> Entry {
    Entry {
        code: company.code.clone(),
        tax_code: digits(&company.tax_code),
        account,
    }
}

pub struct MailStore {
    path: PathBuf,
    /// One change of the file at a time.
    lock: Mutex<()>,
}

impl MailStore {
    pub fn new(folder: &Path) -> Self {
        MailStore {
            path: folder.join(FILE),
            lock: Mutex::new(()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The settings of this company, by its code and tax code together.
    fn stored(&self, company: &Company) -> Result<MailAccount> {
        let tax_code = digits(&company.tax_code);
        Ok(secret_file::read::<Data>(&self.path)?
            .companies
            .into_iter()
            .find(|e| e.code == company.code && e.tax_code == tax_code)
            .map(|e| e.account)
            .unwrap_or_default())
    }

    /// Puts the entries in place of those with their codes; `removed` only goes away.
    fn replace(&self, removed: &str, entries: Vec<Entry>) -> Result<()> {
        let mut data: Data = secret_file::read(&self.path)?;
        data.companies
            .retain(|e| e.code != removed && entries.iter().all(|new| new.code != e.code));
        data.companies.extend(entries);
        secret_file::write(&self.path, &data)
    }

    pub fn setup(&self, company: &Company) -> Result<MailSetup> {
        let a = self.stored(company)?;
        Ok(MailSetup {
            configured: !a.server.is_empty(),
            has_password: !a.password.is_empty(),
            server: a.server,
            address: a.address,
            port: a.port,
            ssl: a.ssl,
        })
    }

    /// The server to send through, when one is set. Without it messages are drafts.
    pub fn account(&self, company: &Company) -> Result<Option<MailAccount>> {
        Ok(Some(self.stored(company)?).filter(|a| !a.server.is_empty()))
    }

    /// The settings of a form, ready to be tried.
    pub fn candidate(&self, company: &Company, form: &MailAccount) -> Result<MailAccount> {
        checked(form, &self.stored(company)?)
    }

    /// Keeps the settings of a candidate that was tried.
    pub fn save(
        &self,
        ledger: &mut Ledger,
        actor: &Actor,
        company: &Company,
        account: MailAccount,
    ) -> Result<()> {
        only_admin(actor)?;
        let detail = format!("server {} port {}", account.server, account.port);
        let _one = self.lock();
        self.replace(&company.code, vec![entry(company, account)])?;
        ledger.note(actor, "setări de mail", &detail)
    }

    /// The same settings for all the companies.
    pub fn apply_everywhere(
        &self,
        actor: &Actor,
        from: &Company,
        companies: &[Company],
    ) -> Result<()> {
        only_admin(actor)?;
        let _one = self.lock();
        let account = self.stored(from)?;
        if account.server.is_empty() {
            return Err(Error::Refused(
                "Testați și salvați întâi setările societății curente",
            ));
        }
        let entries = companies
            .iter()
            .map(|c| entry(c, account.clone()))
            .collect();
        self.replace("", entries)
    }

    pub fn delete(&self, ledger: &mut Ledger, actor: &Actor, company: &Company) -> Result<()> {
        only_admin(actor)?;
        let _one = self.lock();
        self.replace(&company.code, Vec::new())?;
        ledger.note(actor, "setări de mail", "șterse")
    }

    /// The same for a company that is deleted.
    pub fn forget(&self, code: &str) -> Result<()> {
        let _one = self.lock();
        self.replace(code, Vec::new())
    }
}

fn only_admin(actor: &Actor) -> Result<()> {
    if actor.admin {
        Ok(())
    } else {
        Err(Error::AdminOnly)
    }
}

/// The addresses of a list separated by commas or semicolons, each one checked.
pub fn recipients(list: &str) -> Result<Vec<String>> {
    let mut found: Vec<String> = Vec::new();
    for part in list.split([',', ';']).filter(|p| !p.trim().is_empty()) {
        let one = address(part)
            .filter(|a| a.len() <= 254 && !part.contains(['\r', '\n']))
            .ok_or_else(|| {
                let shown: String = part.chars().filter(|c| !c.is_control()).take(80).collect();
                Error::Invalid(format!(
                    "Adresa de e-mail „{}” nu este validă",
                    shown.trim()
                ))
            })?;
        if !found.iter().any(|a| a.eq_ignore_ascii_case(one)) {
            found.push(one.to_owned());
        }
    }
    if found.is_empty() {
        return Err(Error::MissingField("Către"));
    }
    if found.len() > MAX_ADDRESSES {
        return Err(Error::Invalid(format!(
            "Un mesaj are cel mult {MAX_ADDRESSES} destinatari"
        )));
    }
    Ok(found)
}

/// An attached file. Its name is plain, and only the kinds that the program makes go out.
#[derive(Debug, Clone)]
pub struct MailFile {
    name: String,
    content: Vec<u8>,
}

/// A file name that fits in a header: letters without diacritics, digits, `-` and `_`.
fn plain_name(text: &str) -> String {
    let name: String = text
        .chars()
        .map(|c| match c {
            'ă' | 'â' => 'a',
            'Ă' | 'Â' => 'A',
            'î' => 'i',
            'Î' => 'I',
            'ș' | 'ş' => 's',
            'Ș' | 'Ş' => 'S',
            'ț' | 'ţ' => 't',
            'Ț' | 'Ţ' => 'T',
            c if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') => c,
            _ => '-',
        })
        .take(80)
        .collect();
    let name = name.trim_matches('-');
    if name.is_empty() {
        "document".to_owned()
    } else {
        name.to_owned()
    }
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

impl MailFile {
    /// A file of the browser, `name.html` or `name.xlsx`.
    pub fn new(name: &str, content: Vec<u8>) -> Result<Self> {
        let (stem, kind) = name.rsplit_once('.').unwrap_or((name, ""));
        if !matches!(kind, "html" | "xlsx") {
            return Err(Error::Refused("Se pot atașa numai fișiere HTML sau XLSX"));
        }
        Ok(MailFile {
            name: format!("{}.{kind}", plain_name(stem)),
            content,
        })
    }

    /// A printed page as a document that opens in any browser. Its policy stops scripts and
    /// everything that would be fetched from elsewhere.
    pub fn page(name: &str, title: &str, fragment: &str) -> Self {
        let content = format!(
            "<!doctype html><html lang=\"ro\"><head><meta charset=\"utf-8\">\
             <meta http-equiv=\"Content-Security-Policy\" \
             content=\"default-src 'none'; style-src 'unsafe-inline'\">\
             <title>{}</title><style>body{{font:10pt system-ui,sans-serif;margin:2em}}\
             table{{border-collapse:collapse;margin:.5em 0}}\
             td,th{{border:1px solid #888;padding:2px 6px}}.two{{display:flex;gap:2em}}\
             .two>div{{flex:1}}.right{{text-align:right}}.right table{{margin-left:auto}}\
             .due{{font-weight:bold}}.pre{{white-space:pre-wrap}}\
             .signs{{display:flex;justify-content:space-between;margin-top:3em}}\
             </style></head><body>{fragment}</body></html>",
            escaped(title)
        );
        MailFile {
            name: format!("{}.html", plain_name(name)),
            content: content.into_bytes(),
        }
    }

    fn content_type(&self) -> &'static str {
        if self.name.ends_with(".xlsx") {
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        } else {
            "text/html; charset=utf-8"
        }
    }
}

/// A message before it is written for the server.
#[derive(Debug, Clone, Default)]
pub struct Letter {
    /// Empty when the partner has no address that can be used.
    pub to: Vec<String>,
    pub subject: String,
    pub text: String,
    pub files: Vec<MailFile>,
}

/// A message as it goes to the server.
#[derive(Debug, Clone)]
pub struct Outgoing {
    pub from: String,
    pub to: Vec<String>,
    /// Headers and body, in ASCII, with CRLF line ends.
    pub data: Vec<u8>,
}

/// Why a message did not go. The text never holds what the server wrote, only its codes:
/// a server could write the password back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotSent {
    pub why: String,
    /// The next message would fail the same way.
    pub stop: bool,
}

/// The SMTP server, as the program reaches it.
pub trait Smtp: Send + Sync {
    fn send(&self, account: &MailAccount, message: &Outgoing) -> std::result::Result<(), NotSent>;
}

fn encoded_part(content: &[u8]) -> String {
    wrapped(&base64::encode(content))
}

impl Letter {
    /// The message to a partner with its unpaid invoices. Its page is made from the data of
    /// the printed report, so nobody writes into it.
    pub fn statement(
        company: &Company,
        unpaid: &PartnerReport,
        date: NaiveDate,
        currency: Option<&str>,
    ) -> Self {
        let name = &unpaid.card.name;
        let page = MailFile::page(
            &format!("facturi-neachitate-{name}"),
            "Facturi neachitate",
            &unpaid_page(&company.name, unpaid, date, currency.unwrap_or("lei")),
        );
        Letter {
            to: recipients(&unpaid.email).unwrap_or_default(),
            subject: one_line(&format!("Facturi neachitate - {}", company.name)),
            text: format!(
                "Bună ziua,\n\nVă trimitem atașat situația facturilor neachitate la data de \
                 {}.\n\nCu stimă,\n{}\n",
                ro_date(date),
                company.name
            ),
            files: vec![page],
        }
    }

    /// The message for the server, from the address of the account under the name of the
    /// company.
    pub fn outgoing(&self, account: &MailAccount, sender: &str) -> Result<Outgoing> {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let from = address(&account.address)
            .ok_or_else(|| Error::Invalid("Adresa de mail nu este validă".to_owned()))?;
        let to = recipients(&self.to.join(","))?;
        if self.subject.trim().is_empty() {
            return Err(Error::MissingField("Subiect"));
        }
        if self.subject.chars().any(char::is_control) {
            return Err(Error::Invalid(
                "Subiectul nu poate avea sfârșituri de rând sau caractere de control".to_owned(),
            ));
        }
        let size: usize = self.files.iter().map(|f| f.content.len()).sum();
        if self.subject.chars().count() > MAX_SUBJECT
            || self.text.len() > MAX_TEXT
            || size > MAX_FILE_BYTES
        {
            return Err(Error::TooLarge);
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let domain = from.rsplit_once('@').map_or("localhost", |(_, d)| d);
        let text: String = self
            .text
            .replace("\r\n", "\n")
            .chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .collect();
        let text = encoded_part(text.replace('\n', "\r\n").as_bytes());
        let mut data = format!(
            "Date: {}\r\nFrom: {} <{from}>\r\nTo: {}\r\nSubject: {}\r\n\
             Message-ID: <{now:x}.{:x}.{:x}@{domain}>\r\nMIME-Version: 1.0\r\n",
            Local::now().format("%a, %d %b %Y %H:%M:%S %z"),
            words(sender),
            to.join(",\r\n "),
            encoded(&self.subject),
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed),
        );
        let plain = "Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64";
        if self.files.is_empty() {
            data.push_str(&format!("{plain}\r\n\r\n{text}\r\n"));
        } else {
            data.push_str(&format!(
                "Content-Type: multipart/mixed; boundary=\"{BOUNDARY}\"\r\n\r\n\
                 --{BOUNDARY}\r\n{plain}\r\n\r\n{text}\r\n"
            ));
            for file in &self.files {
                data.push_str(&format!(
                    "--{BOUNDARY}\r\nContent-Type: {}\r\n\
                     Content-Disposition: attachment; filename=\"{}\"\r\n\
                     Content-Transfer-Encoding: base64\r\n\r\n{}\r\n",
                    file.content_type(),
                    file.name,
                    encoded_part(&file.content)
                ));
            }
            data.push_str(&format!("--{BOUNDARY}--\r\n"));
        }
        Ok(Outgoing {
            from: from.to_owned(),
            to,
            data: data.into_bytes(),
        })
    }
}

/// One line for a subject made from names of the books.
fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_SUBJECT)
        .collect()
}

fn ro_date(date: NaiveDate) -> String {
    date.format("%d.%m.%Y").to_string()
}

/// The unpaid invoices of one partner, with the columns of the printed report.
fn unpaid_page(company: &str, unpaid: &PartnerReport, date: NaiveDate, unit: &str) -> String {
    let rows: String = unpaid
        .rows
        .iter()
        .map(|row| {
            format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td class=\"right\">{}</td>\
                 <td class=\"right\">{}</td></tr>",
                escaped(&row.number),
                ro_date(row.date),
                row.due.map(ro_date).unwrap_or_default(),
                row.total,
                row.open
            )
        })
        .collect();
    format!(
        "<h1>Facturi neachitate</h1><p>{} | la data de {} | sume în {}</p><h2>{} {}</h2>\
         <table><tr><th>Nr. doc.</th><th>Data</th><th>Scadent</th><th>Total</th>\
         <th>Neachitat</th></tr>{rows}</table><p>Total: {} | Neachitat: {}</p>",
        escaped(company),
        ro_date(date),
        escaped(unit),
        escaped(&unpaid.code),
        escaped(&unpaid.card.name),
        unpaid.total,
        unpaid.open
    )
}

impl Ledger {
    /// What was sent, or why not, and to whom: the operation log keeps who and when.
    pub fn log_mail(
        &mut self,
        actor: &Actor,
        to: &[String],
        subject: &str,
        document: &str,
        failure: Option<&str>,
    ) -> Result<()> {
        let action = if failure.is_none() {
            "e-mail trimis"
        } else {
            "e-mail netrimis"
        };
        let mut detail = format!(
            "{}; către {}; subiect „{}”",
            one_line(document),
            to.join(", "),
            one_line(subject)
        );
        if let Some(why) = failure {
            detail = format!("{detail}; {why}");
        }
        self.note(actor, action, &detail)
    }

    /// The notification of one invoice to its partner, without the attachment, and the
    /// name of the invoice for the log.
    pub fn invoice_letter(&self, company: &Company, id: i64) -> Result<(Letter, String)> {
        let invoice = self.print_invoice(company, id)?;
        let label = format!("{} {}", invoice.title, invoice.number);
        let (total, currency) = match &invoice.currency {
            Some(c) => (c.total, c.code.as_str()),
            None => (invoice.total, "lei"),
        };
        let due = if invoice.title.starts_with("Aviz") {
            String::new()
        } else {
            format!(", cu scadența la {}", ro_date(invoice.due))
        };
        let partner = if self.document(id)?.header.direction == Direction::In {
            &invoice.supplier
        } else {
            &invoice.customer
        };
        let letter = Letter {
            to: recipients(&partner.email).unwrap_or_default(),
            subject: one_line(&format!("{label} - {}", company.name)),
            text: format!(
                "Bună ziua,\n\nVă trimitem atașat documentul „{label}” din {}, în valoare de \
                 {total} {currency}{due}.\n\nCu stimă,\n{}\n",
                ro_date(invoice.date),
                company.name
            ),
            files: Vec::new(),
        };
        Ok((letter, label))
    }

    /// The report of a day of automatic sending to the address of the company, or nothing
    /// when nothing happened.
    pub fn auto_report_letter(
        &self,
        company: &Company,
        report: &AutoReport,
    ) -> Result<Option<Letter>> {
        if report.sent.is_empty() && report.failed.is_empty() {
            return Ok(None);
        }
        let mut text = format!(
            "Transmiterea automată a e-facturilor din {}, societatea {}.\n\nTrimise în SPV: {}\n",
            ro_date(report.day),
            company.name,
            report.sent.len()
        );
        for (number, upload) in &report.sent {
            text.push_str(&format!("  {number}: index de încărcare {upload}\n"));
        }
        text.push_str(&format!("Netrimise: {}\n", report.failed.len()));
        for (number, why) in &report.failed {
            let what = if number.is_empty() { "toate" } else { number };
            text.push_str(&format!("  {what}: {why}\n"));
        }
        // A long list of refusals must not stop the report.
        if text.len() > MAX_TEXT {
            let mut end = MAX_TEXT - 100;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
            text.push_str("\nLista continuă în program, la e-Facturi.\n");
        }
        Ok(Some(Letter {
            to: recipients(&self.options()?.email).unwrap_or_default(),
            subject: one_line(&format!(
                "Raport e-Factura {} - {}",
                ro_date(report.day),
                company.name
            )),
            text,
            files: Vec::new(),
        }))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn account() -> MailAccount {
        MailAccount {
            server: "smtp.exemplu.ro".into(),
            address: "firma@exemplu.ro".into(),
            password: "Tainic-Parolă-9".into(),
            port: 587,
            ssl: true,
        }
    }

    fn letter() -> Letter {
        Letter {
            to: vec!["client@exemplu.ro".into()],
            subject: "Situație".into(),
            text: "Bună ziua".into(),
            files: Vec::new(),
        }
    }

    #[test]
    fn settings_cannot_carry_commands_or_an_open_password() {
        let old = MailAccount::default();
        assert!(checked(&account(), &old).is_ok());
        for server in ["", "a b", "a\r\nRCPT", "-x", "http://x", "a/b", "ă.ro"] {
            let form = MailAccount {
                server: server.into(),
                ..account()
            };
            assert!(checked(&form, &old).is_err(), "{server:?}");
        }
        for sender in ["", "a@b", "a@b.ro\r\nBcc: x@y.ro", "a <a@b.ro>"] {
            let form = MailAccount {
                address: sender.into(),
                ..account()
            };
            assert!(checked(&form, &old).is_err(), "{sender:?}");
        }
        let broken = MailAccount {
            password: "a\r\nb".into(),
            ..account()
        };
        assert!(checked(&broken, &old).is_err());
        // Without encryption: neither a password nor another computer.
        let open = MailAccount {
            ssl: false,
            ..account()
        };
        assert!(checked(&open, &old).is_err());
        let remote = MailAccount {
            password: String::new(),
            ..open.clone()
        };
        assert!(checked(&remote, &old).is_err());
        let local = MailAccount {
            server: "127.0.0.1".into(),
            ..remote
        };
        assert!(checked(&local, &old).is_ok());
    }

    #[test]
    fn a_kept_password_stays_with_its_server_and_sender() {
        let old = account();
        let blank = MailAccount {
            password: String::new(),
            ..account()
        };
        assert_eq!(checked(&blank, &old).unwrap().password, old.password);
        for changed in [
            MailAccount {
                server: "smtp.altul.ro".into(),
                ..blank.clone()
            },
            MailAccount {
                port: 25,
                ..blank.clone()
            },
            MailAccount {
                address: "alt@exemplu.ro".into(),
                ..blank.clone()
            },
        ] {
            assert_eq!(checked(&changed, &old).unwrap().password, "");
        }
    }

    #[test]
    fn a_recipient_list_is_checked_address_by_address() {
        assert_eq!(
            recipients(" a@b.ro; c@d.ro,A@B.RO, ").unwrap(),
            ["a@b.ro", "c@d.ro"]
        );
        for bad in [
            "",
            " ; ",
            "a@b",
            "a@b.ro\r\nBcc: x@y.ro",
            "a@b.ro> RCPT TO:<x@y.ro",
            "a@b.ro x@y.ro",
            "Ana <a@b.ro>",
        ] {
            assert!(recipients(bad).is_err(), "{bad:?}");
        }
        let many = (0..11).map(|n| format!("a{n}@b.ro")).collect::<Vec<_>>();
        assert!(recipients(&many.join(",")).is_err());
    }

    fn decoded(data: &str) -> Vec<String> {
        data.split("\r\n\r\n")
            .skip(1)
            .filter_map(|block| {
                let block = block.split("\r\n--").next()?;
                String::from_utf8(base64::decode(block)?).ok()
            })
            .collect()
    }

    #[test]
    fn diacritics_go_through_and_nothing_adds_a_header() {
        let mut message = letter();
        message.subject = "Facturi neachitate - Șoimul & Țâța SRL, București".into();
        message.files = vec![MailFile::page(
            "Situație \"x\"\r\n",
            "Sold <b>",
            "<p>Țară</p>",
        )];
        let out = message
            .outgoing(&account(), "Ana, Bădescu <SRL>\r\nBcc: x@y.ro")
            .unwrap();
        let data = String::from_utf8(out.data).unwrap();
        assert!(data.is_ascii());
        let headers = data.split("\r\n\r\n").next().unwrap();
        assert!(!headers.contains("\r\nBcc"), "{headers}");
        assert!(headers.contains("From: =?UTF-8?B?"), "{headers}");
        assert!(headers.contains("Subject: =?UTF-8?B?"), "{headers}");
        assert!(headers.lines().all(|line| line.len() <= 90), "{headers}");
        // Joined encoded words give the subject back.
        let subject: Vec<u8> = headers
            .split("Subject: ")
            .nth(1)
            .unwrap()
            .split("\r\nMessage-ID")
            .next()
            .unwrap()
            .split("\r\n ")
            .flat_map(|word| base64::decode(&word[10..word.len() - 2]).unwrap())
            .collect();
        assert_eq!(String::from_utf8(subject).unwrap(), message.subject);
        assert!(data.contains("filename=\"Situatie--x.html\""), "{data}");
        let parts = decoded(&data);
        assert_eq!(parts[0], "Bună ziua");
        assert!(parts[1].contains("<title>Sold &lt;b&gt;</title>"));
        assert!(parts[1].contains("default-src 'none'") && parts[1].contains("<p>Țară</p>"));
        assert!(!data.contains("Tainic"));

        for subject in ["a\r\nBcc: x@y.ro", "a\nb", "", "a\0"] {
            let bad = Letter {
                subject: subject.into(),
                ..letter()
            };
            assert!(bad.outgoing(&account(), "Firma").is_err(), "{subject:?}");
        }
        let bad = Letter {
            to: vec!["a@b.ro\r\nDATA".into()],
            ..letter()
        };
        assert!(bad.outgoing(&account(), "Firma").is_err());
        assert!(MailFile::new("virus.exe", Vec::new()).is_err());
    }

    #[test]
    fn the_password_is_only_in_the_secret_file() {
        let folder = tempfile::tempdir().unwrap();
        let mut ledger = Ledger::create(&folder.path().join("registre.db")).unwrap();
        let store = MailStore::new(folder.path());
        let admin = Actor {
            name: "ADMIN".into(),
            admin: true,
            confirmed: false,
        };
        let user = Actor {
            admin: false,
            ..admin.clone()
        };
        let first = Company {
            code: "0001".into(),
            tax_code: "1".into(),
            ..Company::default()
        };
        let second = Company {
            code: "0002".into(),
            tax_code: "2".into(),
            ..Company::default()
        };
        assert!(store.account(&first).unwrap().is_none());
        assert!(store.save(&mut ledger, &user, &first, account()).is_err());
        store.save(&mut ledger, &admin, &first, account()).unwrap();
        let shown = serde_json::to_string(&store.setup(&first).unwrap()).unwrap();
        assert!(!shown.contains("Tainic") && shown.contains("\"has_password\":true"));
        let log = ledger.operation_log(10).unwrap();
        assert!(log.iter().all(|l| !l.detail.contains("Tainic")));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(folder.path().join(FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // A company with another tax code in the same place gets nothing.
        let other = Company {
            tax_code: "3".into(),
            ..first.clone()
        };
        assert!(store.account(&other).unwrap().is_none());
        assert!(
            store
                .apply_everywhere(&admin, &second, std::slice::from_ref(&first))
                .is_err()
        );
        store
            .apply_everywhere(&admin, &first, &[first.clone(), second.clone()])
            .unwrap();
        assert!(store.account(&second).unwrap().unwrap().password == account().password);
        store.delete(&mut ledger, &admin, &first).unwrap();
        store.forget("0002").unwrap();
        assert!(store.account(&first).unwrap().is_none());
        assert!(store.account(&second).unwrap().is_none());
    }

    #[test]
    fn a_report_goes_only_when_something_happened() {
        let folder = tempfile::tempdir().unwrap();
        let ledger = Ledger::create(&folder.path().join("registre.db")).unwrap();
        let company = Company {
            name: "Șoimul SRL".into(),
            ..Company::default()
        };
        let mut report = AutoReport {
            day: NaiveDate::from_ymd_opt(2026, 3, 5).unwrap(),
            ..AutoReport::default()
        };
        assert!(
            ledger
                .auto_report_letter(&company, &report)
                .unwrap()
                .is_none()
        );
        report.sent.push(("V1".into(), "5000".into()));
        report.failed.push((String::new(), "Acces expirat".into()));
        let letter = ledger
            .auto_report_letter(&company, &report)
            .unwrap()
            .unwrap();
        assert_eq!(letter.subject, "Raport e-Factura 05.03.2026 - Șoimul SRL");
        assert!(letter.text.contains("V1: index de încărcare 5000"));
        assert!(letter.text.contains("toate: Acces expirat"));
        // No address of the company: there is nobody to send it to.
        assert!(letter.to.is_empty());
    }
}
