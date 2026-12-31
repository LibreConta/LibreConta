//! What goes on paper besides the data: the headers and footers of all reports, and the
//! bank accounts offered on an invoice.

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use crate::company::Company;
use crate::document::Direction;
use crate::ledger::{Actor, Ledger, log, put_setting};
use crate::{Error, Result};

const TEXT: usize = 300;
const ACCOUNTS: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrintSettings {
    /// A line at the top of every printed page.
    pub header: String,
    /// A line at the bottom of every printed page.
    pub footer: String,
    pub landscape: bool,
    /// In points.
    pub font_size: String,
    /// In millimetres.
    pub margin: String,
    pub page_numbers: bool,
    /// Under the total of every printed invoice.
    pub invoice_note: String,
    /// Further bank accounts of the company for invoices, one on a line.
    pub accounts: String,
    /// What a sale with the margin scheme (type H) is of: second-hand goods, `art` or
    /// `antiques` (Cod fiscal art. 319 (20) o)).
    pub margin_goods: String,
    /// Why the company has no VAT: the small undertaking of art. 310, or `exempt`, only
    /// operations of art. 292.
    pub no_vat_reason: String,
}

impl Default for PrintSettings {
    fn default() -> Self {
        PrintSettings {
            header: String::new(),
            footer: String::new(),
            landscape: false,
            font_size: "10".to_owned(),
            margin: "12".to_owned(),
            page_numbers: true,
            invoice_note: String::new(),
            accounts: String::new(),
            margin_goods: String::new(),
            no_vat_reason: String::new(),
        }
    }
}

/// One line of text, without control characters.
fn one_line(text: &str, label: &'static str) -> Result<String> {
    let text = text.trim();
    if text.chars().count() > TEXT || text.chars().any(char::is_control) {
        return Err(Error::OutOfRange(label));
    }
    Ok(text.to_owned())
}

impl Ledger {
    pub fn print_settings(&self) -> Result<PrintSettings> {
        self.stored("print.")
    }

    pub fn save_print_settings(&mut self, actor: &Actor, new: &PrintSettings) -> Result<()> {
        let within = |text: &str, range: std::ops::RangeInclusive<u8>| {
            text.trim().parse().is_ok_and(|n| range.contains(&n))
        };
        if !within(&new.font_size, 6..=16) {
            return Err(Error::OutOfRange("Mărimea literei"));
        }
        if !within(&new.margin, 5..=30) {
            return Err(Error::OutOfRange("Margine"));
        }
        if !["", "art", "antiques"].contains(&new.margin_goods.as_str()) {
            return Err(Error::OutOfRange("Regimul marjei"));
        }
        if !["", "exempt"].contains(&new.no_vat_reason.as_str()) {
            return Err(Error::OutOfRange("Motivul scutirii"));
        }
        let accounts: Vec<String> = new
            .accounts
            .lines()
            .map(|line| one_line(line, "Conturi bancare"))
            .filter(|line| line.as_ref().map_or(true, |l| !l.is_empty()))
            .collect::<Result<_>>()?;
        if accounts.len() > ACCOUNTS {
            return Err(Error::OutOfRange("Conturi bancare"));
        }
        let clean = PrintSettings {
            header: one_line(&new.header, "Antet")?,
            footer: one_line(&new.footer, "Subsol")?,
            invoice_note: one_line(&new.invoice_note, "Mențiune pe factură")?,
            accounts: accounts.join("\n"),
            ..new.clone()
        };
        self.store(actor, "print.", &clean, "setări tipărire", &[])
    }

    fn chosen_account(&self, document: i64) -> Result<String> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM setting WHERE key = ?1",
                [format!("invoice-account.{document}")],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default())
    }

    /// Remembers the bank account of one sales invoice. A new one joins the offered list of
    /// the company, so only a user who may change that list adds one.
    pub fn set_invoice_account(
        &mut self,
        actor: &Actor,
        company: &Company,
        document: i64,
        account: &str,
        may_add: bool,
    ) -> Result<()> {
        let account = one_line(account, "Cont bancar")?;
        let header = self.document(document)?.header;
        if header.direction != Direction::Out {
            return Err(Error::Refused("Contul bancar se alege numai pe ieșiri"));
        }
        let mut settings = self.print_settings()?;
        let known = own_accounts(company).contains(&account)
            || settings.accounts.lines().any(|l| l == account);
        if !known && !account.is_empty() {
            if !may_add {
                return Err(Error::Forbidden("a adăuga un cont bancar al societății"));
            }
            if settings.accounts.lines().count() >= ACCOUNTS {
                return Err(Error::OutOfRange("Conturi bancare"));
            }
            if !settings.accounts.is_empty() {
                settings.accounts.push('\n');
            }
            settings.accounts.push_str(&account);
        }
        let tx = self.write()?;
        put_setting(&tx, "print.accounts", &settings.accounts)?;
        put_setting(&tx, &format!("invoice-account.{document}"), &account)?;
        log(&tx, actor, "cont bancar pe factură", &header.number)?;
        tx.commit()?;
        Ok(())
    }

    /// The bank accounts that a sales invoice can carry, and the one chosen for it.
    pub(crate) fn invoice_accounts(
        &self,
        company: &Company,
        document: i64,
    ) -> Result<(Vec<String>, String)> {
        let mut accounts = own_accounts(company);
        accounts.extend(self.print_settings()?.accounts.lines().map(str::to_owned));
        let chosen = self.chosen_account(document)?;
        Ok((accounts, chosen))
    }
}

/// The accounts of the company setup, as they are printed.
fn own_accounts(company: &Company) -> Vec<String> {
    [
        (&company.iban_1, &company.bank_1),
        (&company.iban_2, &company.bank_2),
    ]
    .into_iter()
    .filter(|(iban, _)| !iban.trim().is_empty())
    .map(|(iban, bank)| format!("{} {}", iban.trim(), bank.trim()).trim().to_owned())
    .collect()
}
