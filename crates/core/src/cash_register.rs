//! Command files for the interface programs of cash registers. No device is driven here:
//! the file is saved where the interface program of the distributor watches for it.
//!
//! Three kinds of file: FiscalNet text, FPrint `.inp` (DxPrint, FiscalWire, Fisco) and the
//! numbered commands of SuccesM7DRV. The sources are named in `fiscal_drivers`.
//!
//! The same number is another payment in another program: each has its own codes.

use serde::{Deserialize, Serialize};

use crate::decimal::{Percent, Quantity, divide};
use crate::fiscal_drivers::{succes_opening, succes_unit};
use crate::ledger::{Actor, Ledger, log, put_setting};
use crate::money::Money;
use crate::{Error, Result};

/// Registers print at most this much of a name.
const NAME_LENGTH: usize = 36;
/// SuccesM7 takes a longer name of an article, and at most so many lines in one file.
const SUCCES_NAME_LENGTH: usize = 38;
const SUCCES_LINES: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FiscalProtocol {
    #[default]
    Fiscalnet,
    Fprint,
    Dxprint,
    Succesm7,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tender {
    #[default]
    Cash,
    Card,
    MealTickets,
    Voucher,
    Credit,
}

impl Tender {
    /// The factory codes; FiscalWire gives these for the registers of 2018 and later.
    /// SuccesM7's manual also has a list where 4 and 5 are the other way round; its commands
    /// and samples say 4 for a voucher.
    const fn code(self, protocol: FiscalProtocol) -> u8 {
        use Tender::{Card, Cash, Credit, MealTickets, Voucher};
        match protocol {
            FiscalProtocol::Fiscalnet => match self {
                Cash => 1,
                Card => 2,
                Credit => 3,
                MealTickets => 4,
                Voucher => 6,
            },
            FiscalProtocol::Fprint | FiscalProtocol::Dxprint => match self {
                Cash => 0,
                Card => 1,
                Credit => 2,
                MealTickets => 3,
                Voucher => 5,
            },
            FiscalProtocol::Succesm7 => match self {
                Cash => 1,
                Card => 2,
                MealTickets => 3,
                Voucher => 4,
                Credit => 6,
            },
        }
    }
}

const TENDERS: [(Tender, &str); 5] = [
    (Tender::Cash, "cash"),
    (Tender::Card, "card"),
    (Tender::MealTickets, "mealtickets"),
    (Tender::Voucher, "voucher"),
    (Tender::Credit, "credit"),
];

/// What the customer pays with: one way for the whole receipt, or an amount for each. Cash
/// may be more than what is left, and the register gives the change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Paid {
    Whole(Tender),
    Parts(Vec<(Tender, Money)>),
}

impl From<Tender> for Paid {
    fn from(tender: Tender) -> Self {
        Paid::Whole(tender)
    }
}

/// The number under which the register was programmed to take a way of payment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TenderCode {
    pub tender: Tender,
    pub code: u8,
}

/// The VAT group that the register was programmed with for a rate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VatGroupCode {
    pub rate: Percent,
    pub group: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FiscalSettings {
    pub protocol: FiscalProtocol,
    pub groups: Vec<VatGroupCode>,
    /// The payment numbers that differ from the factory ones of the program.
    #[serde(default)]
    pub payments: Vec<TenderCode>,
    /// The folder that the interface program watches, on the computer of this program.
    /// Empty: the file is downloaded by the user.
    #[serde(default)]
    pub command_folder: String,
    /// Where the interface program writes its answers.
    #[serde(default)]
    pub answer_folder: String,
    /// The operator of the register and his password, which SuccesM7DRV takes from the file.
    /// The other programs keep them in their own settings.
    #[serde(default = "first_operator")]
    pub operator: u8,
    #[serde(default = "factory_password")]
    pub password: String,
    /// "Preia client pe bon": every receipt names the customer of the sale.
    #[serde(default)]
    pub print_customer: bool,
    /// "Text": printed on every receipt, after the articles.
    #[serde(default)]
    pub text: String,
}

/// The longest free text of a receipt.
const TEXT_LENGTH: usize = 200;

fn first_operator() -> u8 {
    1
}

fn factory_password() -> String {
    "0".to_owned()
}

fn valid_operator(operator: u8) -> bool {
    (1..=10).contains(&operator)
}

fn valid_password(password: &str) -> bool {
    (1..=6).contains(&password.len()) && password.bytes().all(|b| b.is_ascii_digit())
}

impl Default for FiscalSettings {
    fn default() -> Self {
        let code = |units, group| VatGroupCode {
            rate: Percent::from_units(units),
            group,
        };
        FiscalSettings {
            protocol: FiscalProtocol::default(),
            // The groups that the reference program starts with.
            groups: vec![code(2_100, 1), code(1_100, 2), code(0, 3)],
            payments: Vec::new(),
            command_folder: String::new(),
            answer_folder: String::new(),
            operator: first_operator(),
            password: factory_password(),
            print_customer: false,
            text: String::new(),
        }
    }
}

/// One article of a receipt, with VAT included in the total.
#[derive(Debug, Clone)]
pub struct ReceiptLine {
    pub name: String,
    pub unit: String,
    pub quantity: Quantity,
    pub total: Money,
    pub rate: Percent,
}

/// The customer of a receipt with tax code; empty for any other receipt.
#[derive(Debug, Clone, Default)]
pub struct ReceiptCustomer {
    pub tax_code: String,
    pub name: String,
    pub address: String,
    /// What the receipt says about the customer in lines of text, when the settings ask.
    pub printed: Vec<String>,
}

/// Keeps what every register can print: plain letters, without the separators.
pub(crate) fn printable(text: &str, length: usize) -> String {
    text.chars()
        .filter_map(|c| match c {
            'ă' | 'â' => Some('a'),
            'Ă' | 'Â' => Some('A'),
            'î' => Some('i'),
            'Î' => Some('I'),
            'ș' | 'ş' => Some('s'),
            'Ș' | 'Ş' => Some('S'),
            'ț' | 'ţ' => Some('t'),
            'Ț' | 'Ţ' => Some('T'),
            '^' | ';' | ',' => Some(' '),
            c if c.is_ascii() && !c.is_control() => Some(c),
            _ => None,
        })
        .take(length)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// The text cut between words into lines of at most `length`.
fn wrapped(text: &str, length: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in printable(text, TEXT_LENGTH).split_whitespace() {
        match lines.last_mut() {
            Some(line) if line.len() + 1 + word.len() <= length => {
                line.push(' ');
                line.push_str(word);
            }
            // A word longer than a line is cut.
            _ => lines.push(word.chars().take(length).collect()),
        }
    }
    lines
}

/// The lines of free text: what names the customer, then the text of the settings. They stand
/// after the articles and before the payments, where each program takes them.
fn text_lines(settings: &FiscalSettings, customer: &ReceiptCustomer) -> Vec<String> {
    let protocol = settings.protocol;
    let length = match protocol {
        FiscalProtocol::Succesm7 => 28,
        _ => NAME_LENGTH,
    };
    // SuccesM7DRV prints the customer of a receipt with tax code from its own line.
    let named = match protocol {
        FiscalProtocol::Succesm7 if !customer.tax_code.is_empty() => &[][..],
        _ => &customer.printed[..],
    };
    named
        .iter()
        .chain([&settings.text])
        .flat_map(|text| wrapped(text, length))
        .map(|line| match protocol {
            FiscalProtocol::Fiscalnet => format!("TL^{line}"),
            FiscalProtocol::Fprint | FiscalProtocol::Dxprint => {
                format!("P,1,______,_,__;{line};;;;")
            }
            FiscalProtocol::Succesm7 => format!("2;{line}"),
        })
        .collect()
}

/// The lines that pay `due`. SuccesM7DRV takes a card last, without an amount.
fn payment_lines(settings: &FiscalSettings, due: Money, paid: &Paid) -> Result<Vec<String>> {
    let protocol = settings.protocol;
    let code = |tender: Tender| {
        let own = settings.payments.iter().find(|p| p.tender == tender);
        own.map_or_else(|| tender.code(protocol), |p| p.code)
    };
    let line = |tender: Tender, amount: Option<Money>| {
        let code = code(tender);
        match (protocol, amount) {
            (FiscalProtocol::Fiscalnet, amount) => {
                format!("P^{code}^{}", amount.unwrap_or(due).bani())
            }
            (FiscalProtocol::Fprint | FiscalProtocol::Dxprint, amount) => {
                format!("T,1,______,_,__;{code};{};;;;", amount.unwrap_or(due))
            }
            // Without an amount the register takes what is left.
            (FiscalProtocol::Succesm7, None) => format!("5;;{code};1;0"),
            (FiscalProtocol::Succesm7, Some(amount)) => {
                format!("5;{};{code};1;0", amount.bani())
            }
        }
    };
    let succes = protocol == FiscalProtocol::Succesm7;
    let mut parts = match paid {
        Paid::Whole(tender) => {
            return Ok(vec![line(*tender, (!succes).then_some(due))]);
        }
        Paid::Parts(parts) => parts.clone(),
    };
    let twice = |at: usize, tender| parts.iter().skip(at + 1).any(|p| p.0 == tender);
    if parts.iter().enumerate().any(|(at, p)| twice(at, p.0))
        || parts.iter().any(|p| p.1 <= Money::ZERO)
    {
        return Err(Error::OutOfRange("Sume încasate"));
    }
    let sum: Money = parts.iter().map(|p| p.1).sum();
    let cashless: Money = parts
        .iter()
        .filter(|p| p.0 != Tender::Cash)
        .map(|p| p.1)
        .sum();
    if sum < due {
        return Err(Error::Refused("Sumele încasate nu acoperă bonul"));
    }
    if cashless > due {
        return Err(Error::Refused(
            "Numai numerarul poate depăși totalul bonului, pentru că se dă rest",
        ));
    }
    // Cash comes after the others, so that the change is given from it.
    parts.sort_by_key(|p| match p.0 {
        Tender::Card if succes => 2,
        Tender::Cash => 1,
        _ => 0,
    });
    let card_last = succes && parts.iter().any(|p| p.0 == Tender::Card);
    Ok(parts
        .into_iter()
        .filter_map(|(tender, amount)| match tender {
            Tender::Card if card_last => Some(line(tender, None)),
            // The card takes what is left, so the cash says its share without the change.
            Tender::Cash if card_last => {
                let share = due - cashless;
                (!share.is_zero()).then(|| line(tender, Some(share)))
            }
            _ => Some(line(tender, Some(amount))),
        })
        .collect())
}

/// The text of the command file of one receipt. A negative total is a discount on the
/// subtotal.
pub fn receipt_file(
    settings: &FiscalSettings,
    customer: &ReceiptCustomer,
    lines: &[ReceiptLine],
    paid: impl Into<Paid>,
) -> Result<String> {
    let protocol = settings.protocol;
    let tax_code = printable(&customer.tax_code, NAME_LENGTH);
    let mut file = match protocol {
        FiscalProtocol::Succesm7 => succes_opening(settings, customer),
        _ if tax_code.is_empty() => Vec::new(),
        FiscalProtocol::Fiscalnet => vec![format!("CF^{tax_code}")],
        // The programs take digits, with or without `RO`, and no space.
        FiscalProtocol::Fprint | FiscalProtocol::Dxprint => {
            vec![format!("K,1,______,_,__;{};", tax_code.replace(' ', ""))]
        }
    };
    let length = match protocol {
        FiscalProtocol::Succesm7 => SUCCES_NAME_LENGTH,
        _ => NAME_LENGTH,
    };
    let mut total = Money::ZERO;
    let mut discount = Money::ZERO;
    for line in lines {
        if line.total.is_negative() {
            discount -= line.total;
            continue;
        }
        if line.total.is_zero() || line.quantity.units() <= 0 {
            return Err(Error::Refused(
                "Bonul fiscal nu poate avea linii fără valoare sau cu cantitate negativă",
            ));
        }
        let group = settings
            .groups
            .iter()
            .find(|g| g.rate == line.rate)
            .map(|g| g.group)
            .ok_or(Error::Report(vec![format!(
                "Cota de TVA {} nu are grupă pe casa de marcat",
                line.rate
            )]))?;
        let mut name = printable(&line.name, length);
        let mut quantity = line.quantity;
        // The price of one piece with VAT, in bani.
        let unit = divide(
            i128::from(line.total.bani()) * 1_000,
            i128::from(quantity.units()),
        );
        let mut price = Money::from_bani(i64::try_from(unit).map_err(|_| Error::TooLarge)?);
        let back = divide(
            i128::from(price.bani()) * i128::from(quantity.units()),
            1_000,
        );
        // When no unit price gives the total, the line goes as one piece.
        if back != i128::from(line.total.bani()) {
            name = printable(&format!("{quantity} x {name}"), length);
            quantity = Quantity::from_units(1_000);
            price = line.total;
        }
        total += line.total;
        let unit_name = match printable(&line.unit, NAME_LENGTH) {
            unit if unit.is_empty() => "buc".to_owned(),
            // SuccesM7DRV knows its units by their small letters; the others print what
            // the article says.
            unit if protocol == FiscalProtocol::Succesm7 => unit.to_lowercase(),
            unit => unit,
        };
        file.push(match protocol {
            FiscalProtocol::Fiscalnet => format!(
                "S^{name}^{}^{}^{unit_name}^{group}^1",
                price.bani(),
                quantity.units()
            ),
            // The registers take 6 characters of a unit. The `;` at the end keeps the reason
            // of a refusal apart from the unit.
            FiscalProtocol::Fprint | FiscalProtocol::Dxprint => {
                format!("S,1,______,_,__;{name};{price};{quantity};1;1;{group};0;0;{unit_name:.6};")
            }
            FiscalProtocol::Succesm7 => format!(
                "1;{name};{};{group};{};{quantity}",
                succes_unit(&unit_name),
                price.bani()
            ),
        });
    }
    // Without an article the total is zero.
    if discount >= total {
        return Err(Error::Refused("Bonul nu are ce să tipărească"));
    }
    if !discount.is_zero() {
        match protocol {
            FiscalProtocol::Fiscalnet => {
                file.push("ST^".to_owned());
                file.push(format!("DV^{}", discount.bani()));
            }
            // Not `T` with code 4, the old subtotal: that code now pays in value tickets.
            FiscalProtocol::Fprint | FiscalProtocol::Dxprint => {
                file.push("L,1,______,_,__;".to_owned());
                file.push(format!("C,1,______,_,__;3;{discount};;;;"));
            }
            // A discount, on the subtotal, of a value.
            FiscalProtocol::Succesm7 => {
                file.push("8".to_owned());
                file.push(format!("7;1;1;1;0;{};1", discount.bani()));
            }
        }
    }
    file.extend(text_lines(settings, customer));
    file.extend(payment_lines(settings, total - discount, &paid.into())?);
    if protocol == FiscalProtocol::Succesm7 && file.len() > SUCCES_LINES {
        return Err(Error::Refused(
            "SuccesM7DRV primește cel mult 200 de linii într-un bon",
        ));
    }
    Ok(file.join("\r\n") + "\r\n")
}

/// A Romanian fiscal code of a firm: 2 to 10 digits, with or without `RO`. A personal
/// code has 13.
fn of_a_firm(tax_code: &str) -> bool {
    let code = tax_code.trim().to_ascii_uppercase();
    let digits = code.strip_prefix("RO").unwrap_or(&code).trim();
    (2..=10).contains(&digits.len())
        && digits.bytes().all(|b| b.is_ascii_digit())
        && digits.bytes().any(|b| b != b'0')
}

fn parse_groups(text: &str) -> Option<Vec<VatGroupCode>> {
    text.split(',')
        .map(|pair| {
            let (rate, group) = pair.split_once('=')?;
            Some(VatGroupCode {
                rate: Percent::from_units(rate.parse().ok()?),
                group: group.parse().ok()?,
            })
        })
        .collect()
}

impl Ledger {
    pub fn fiscal_settings(&self) -> Result<FiscalSettings> {
        let mut settings = FiscalSettings::default();
        if let Some(protocol) = self
            .setting("fiscal_protocol")?
            .and_then(|p| FiscalProtocol::from_id(&p))
        {
            settings.protocol = protocol;
        }
        if let Some(groups) = self
            .setting("fiscal_groups")?
            .and_then(|t| parse_groups(&t))
        {
            settings.groups = groups;
        }
        if let Some(codes) = self.setting("fiscal_payments")? {
            settings.payments = codes
                .split(',')
                .filter_map(|pair| {
                    let (id, code) = pair.split_once('=')?;
                    let tender = TENDERS.iter().find(|t| t.1 == id)?.0;
                    let code = code.parse().ok()?;
                    Some(TenderCode { tender, code })
                })
                .collect();
        }
        settings.command_folder = self.setting("fiscal_command_folder")?.unwrap_or_default();
        settings.answer_folder = self.setting("fiscal_answer_folder")?.unwrap_or_default();
        if let Some(operator) = self
            .setting("fiscal_operator")?
            .and_then(|t| t.parse().ok())
            .filter(|o| valid_operator(*o))
        {
            settings.operator = operator;
        }
        if let Some(password) = self
            .setting("fiscal_password")?
            .filter(|p| valid_password(p))
        {
            settings.password = password;
        }
        settings.print_customer = self.setting("fiscal_print_customer")?.as_deref() == Some("1");
        settings.text = self.setting("fiscal_text")?.unwrap_or_default();
        Ok(settings)
    }

    pub fn save_fiscal_settings(&mut self, actor: &Actor, new: &FiscalSettings) -> Result<()> {
        let last_group = match new.protocol {
            FiscalProtocol::Succesm7 => 8,
            _ => 9,
        };
        if new.groups.is_empty()
            || new
                .groups
                .iter()
                .any(|g| !(1..=last_group).contains(&g.group))
        {
            return Err(Error::OutOfRange("Grupa de TVA"));
        }
        if new.payments.iter().any(|p| p.code > 9) {
            return Err(Error::OutOfRange("Codul de plată"));
        }
        if !valid_operator(new.operator) {
            return Err(Error::OutOfRange("Numărul operatorului"));
        }
        if !valid_password(&new.password) {
            return Err(Error::OutOfRange("Parola operatorului"));
        }
        if new.text.chars().count() > TEXT_LENGTH {
            return Err(Error::OutOfRange("Textul de pe bon"));
        }
        let old = self.fiscal_settings()?;
        let folders = [&new.command_folder, &new.answer_folder];
        if folders != [&old.command_folder, &old.answer_folder] {
            // A path on the computer of the program is for the Admin to give.
            if !actor.admin {
                return Err(Error::AdminOnly);
            }
            for folder in folders.into_iter().filter(|f| !f.is_empty()) {
                let path = std::path::Path::new(folder);
                if !(path.is_absolute() && path.is_dir()) {
                    return Err(Error::Invalid(format!(
                        "„{folder}” nu este un folder existent, cu calea completă"
                    )));
                }
            }
        }
        let tx = self.write()?;
        let protocol = new.protocol.id();
        let groups: Vec<String> = new
            .groups
            .iter()
            .map(|g| format!("{}={}", g.rate.units(), g.group))
            .collect();
        put_setting(&tx, "fiscal_protocol", protocol)?;
        put_setting(&tx, "fiscal_groups", &groups.join(","))?;
        let payments: Vec<String> = TENDERS
            .iter()
            .filter_map(|(tender, id)| {
                let own = new.payments.iter().find(|p| p.tender == *tender)?;
                Some(format!("{id}={}", own.code))
            })
            .collect();
        put_setting(&tx, "fiscal_payments", &payments.join(","))?;
        put_setting(&tx, "fiscal_command_folder", &new.command_folder)?;
        put_setting(&tx, "fiscal_answer_folder", &new.answer_folder)?;
        put_setting(&tx, "fiscal_operator", &new.operator.to_string())?;
        put_setting(&tx, "fiscal_password", &new.password)?;
        let print_customer = if new.print_customer { "1" } else { "0" };
        put_setting(&tx, "fiscal_print_customer", print_customer)?;
        put_setting(&tx, "fiscal_text", new.text.trim())?;
        log(&tx, actor, "setări casă de marcat", protocol)?;
        tx.commit()?;
        Ok(())
    }

    /// The command file of the receipt of a sale.
    pub fn document_receipt(&self, document: i64, paid: impl Into<Paid>) -> Result<String> {
        let header = self.document(document)?;
        if header.header.direction != crate::document::Direction::Out {
            return Err(Error::Refused("Bonul fiscal se tipărește pentru ieșiri"));
        }
        self.require_lei(document)?;
        let lines: Vec<ReceiptLine> = self
            .lines(document)?
            .into_iter()
            .map(|l| ReceiptLine {
                name: l.name,
                unit: l.unit,
                quantity: l.quantity,
                total: l.total,
                rate: l.rate,
            })
            .collect();
        let (mut customer, country) = self.conn.query_row(
            "SELECT tax_code, name, trim(address || ' ' || city), country
             FROM partner WHERE id = ?1",
            [header.header.partner],
            |r| {
                let customer = ReceiptCustomer {
                    tax_code: r.get(0)?,
                    name: r.get(1)?,
                    address: r.get(2)?,
                    printed: Vec::new(),
                };
                Ok((customer, r.get::<_, String>(3)?))
            },
        )?;
        // The fiscal code of a firm goes on every receipt, as in the reference program. A personal code
        // goes only on a receipt that the user marked as one with the customer's code.
        let settings = self.fiscal_settings()?;
        let mut printed = Vec::new();
        if settings.print_customer {
            printed.push(format!("Client: {}", customer.name));
            printed.push(customer.address.clone());
        }
        if header.header.kind != "C" && !(country == "RO" && of_a_firm(&customer.tax_code)) {
            customer = ReceiptCustomer::default();
        }
        customer.printed = printed;
        receipt_file(&settings, &customer, &lines, paid)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn line(name: &str, quantity: &str, total: &str, rate: &str) -> ReceiptLine {
        ReceiptLine {
            name: name.into(),
            unit: "BUC".into(),
            quantity: quantity.parse().unwrap(),
            total: total.parse().unwrap(),
            rate: rate.parse().unwrap(),
        }
    }

    #[test]
    fn writes_both_documented_formats() {
        let lines = [
            line("ARTICOL 1", "1", "6", "21"),
            line("Apă plată; 2 l", "2", "10", "11"),
            line("DISCOUNT", "-1", "-1", "21"),
        ];
        let mut settings = FiscalSettings::default();
        let customer = ReceiptCustomer {
            tax_code: "RO 123456".into(),
            ..ReceiptCustomer::default()
        };
        let text = receipt_file(&settings, &customer, &lines, Tender::Card).unwrap();
        assert_eq!(
            text,
            "CF^RO 123456\r\nS^ARTICOL 1^600^1000^BUC^1^1\r\n\
             S^Apa plata  2 l^500^2000^BUC^2^1\r\nST^\r\nDV^100\r\nP^2^1500\r\n"
        );
        settings.protocol = FiscalProtocol::Fprint;
        let nobody = ReceiptCustomer::default();
        let text = receipt_file(&settings, &nobody, &lines[..1], Tender::Cash).unwrap();
        assert_eq!(
            text,
            "S,1,______,_,__;ARTICOL 1;6.00;1.000;1;1;1;0;0;BUC;\r\n\
             T,1,______,_,__;0;6.00;;;;\r\n"
        );
    }

    #[test]
    fn prints_the_customer_and_the_free_text_before_the_payment() {
        let lines = [line("ARTICOL 1", "1", "6", "21")];
        let mut settings = FiscalSettings {
            text: "Vă mulțumim; reveniți cu drag și a doua oară".into(),
            ..FiscalSettings::default()
        };
        let customer = ReceiptCustomer {
            printed: vec!["Client: POPA ION".into(), String::new()],
            ..ReceiptCustomer::default()
        };
        let file = |settings: &FiscalSettings| {
            receipt_file(settings, &customer, &lines, Tender::Cash).unwrap()
        };
        assert_eq!(
            file(&settings),
            "S^ARTICOL 1^600^1000^BUC^1^1\r\nTL^Client: POPA ION\r\n\
             TL^Va multumim reveniti cu drag si a\r\nTL^doua oara\r\nP^1^600\r\n"
        );
        settings.protocol = FiscalProtocol::Dxprint;
        assert!(file(&settings).contains("\r\nP,1,______,_,__;Client: POPA ION;;;;\r\nP,1,"));
        settings.protocol = FiscalProtocol::Succesm7;
        assert!(file(&settings).contains("\r\n2;Client: POPA ION\r\n2;Va multumim reveniti cu"));
    }

    #[test]
    fn keeps_the_total_when_no_unit_price_gives_it() {
        let settings = FiscalSettings::default();
        let file = |lines: &[ReceiptLine]| {
            receipt_file(&settings, &ReceiptCustomer::default(), lines, Tender::Cash)
        };
        let text = file(&[line("X", "3", "10", "21")]).unwrap();
        assert!(text.starts_with("S^3.000 x X^1000^1000^BUC^1^1"), "{text}");
        assert!(file(&[line("Y", "1", "1", "9")]).is_err());
        assert!(file(&[]).is_err());
    }
}
