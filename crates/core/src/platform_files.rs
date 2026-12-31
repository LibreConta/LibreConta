//! The files that platforms give their Romanian partners, read as sales for the import of
//! invoices: Booking.com, Amazon, Stripe, eMAG Marketplace, Uber, Uber Eats and Bolt. A file
//! is recognised by the names of its columns.
//!
//! The names come from these documents and published exports, read 28.12.2026:
//! - Booking.com payout report,
//!   <https://developers.booking.com/connectivity/docs/reconciliation-api/checking-the-status-and-downloading-the-payout-report>,
//!   and the CSV of the extranet;
//! - Amazon settlement report V2,
//!   <https://developer-docs.amazon/sp-api/docs/report-type-values-settlement>, and the date
//!   range report with English or German headings;
//! - Stripe itemized reports, <https://docs.stripe.com/reports/report-types/balance> and
//!   <https://docs.stripe.com/reports/report-types/payout-reconciliation>;
//! - eMAG Marketplace settlement,
//!   <https://ajutor.smartbill.ro/article/951-model-borderou-emag-pentru-import>, and the
//!   sales export;
//! - Uber payments, Uber Eats payment details, Bolt earnings and Bolt ride invoices.
//!
//! No sale gets a VAT rate that neither the file nor the user says. The commissions of the
//! platforms are not recorded: their sum is reported, for the invoice of the platform.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::NaiveDate;

use crate::catalog::check_vat;
use crate::decimal::{Percent, Quantity, divide};
use crate::fiscal::plain;
use crate::import::{Outcome, RowResult, optional};
use crate::import_file::{Fields, FileData, cut, field_name};
use crate::money::Money;
use crate::shop::{self, Buyer, Order, OrderLine, Source};
use crate::{Error, Result};

/// The Romanian rates, for a VAT in lei that the file gives as an amount.
const RATES: [i64; 6] = [0, 5, 9, 11, 19, 21];

const UNREADABLE: &str = "O sumă sau o dată din rând nu poate fi citită.";
const NO_RATE: &str = "Fișierul nu arată cota de TVA: alegeți „Cota TVA” și reluați.";
const NO_DATE: &str = "Fișierul nu arată data: alegeți „Data documentelor” și reluați.";
const WITHHELD: &str =
    "Amazon a reținut taxa acestei comenzi: introduceți factura manual, cu TVA-ul potrivit.";

/// What the import of a file needs besides the file.
pub(crate) struct Context<'a> {
    pub tax_code: &'a str,
    /// The company charges VAT.
    pub payer: bool,
    /// The rate that the user chose, for a file that does not say the VAT.
    pub rate: Option<Percent>,
    /// The date that the user chose, for a file without dates.
    pub date: Option<NaiveDate>,
}

pub(crate) struct Converted {
    pub data: FileData,
    /// Rows of the report for what is not taken.
    pub left: Vec<RowResult>,
    /// What the whole file says: its kind, its totals and what is not recorded.
    pub notes: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Platform {
    BookingPayout,
    BookingExtranet,
    AmazonSettlement,
    AmazonRange(&'static Range),
    Stripe,
    EmagSettlement,
    EmagSales,
    Uber,
    UberEats,
    BoltEarnings,
    BoltInvoices,
}

impl Platform {
    fn source(self) -> Source<'static> {
        let (title, prefix, platform) = match self {
            Platform::BookingPayout | Platform::BookingExtranet => ("Booking.com", "BK", "booking"),
            Platform::AmazonSettlement | Platform::AmazonRange(_) => ("Amazon", "AM", "amazon"),
            Platform::Stripe => ("Stripe", "ST", "stripe"),
            // Not `emag`: the orders of the online shop keep their own marks.
            Platform::EmagSettlement | Platform::EmagSales => ("eMAG", "EM", "emag-file"),
            Platform::Uber => ("Uber", "UB", "uber"),
            Platform::UberEats => ("Uber Eats", "UE", "ubereats"),
            Platform::BoltEarnings | Platform::BoltInvoices => ("Bolt", "BO", "bolt"),
        };
        Source {
            title,
            prefix,
            platform,
        }
    }

    fn file(self) -> &'static str {
        match self {
            Platform::BookingPayout => "raportul de plăți (payout) Booking.com",
            Platform::BookingExtranet => "plățile din extranetul Booking.com",
            Platform::AmazonSettlement => "decontarea (settlement V2) Amazon",
            Platform::AmazonRange(_) => "raportul pe interval de date Amazon",
            Platform::Stripe => "raportul detaliat Stripe",
            Platform::EmagSettlement => "borderoul de decontare eMAG Marketplace",
            Platform::EmagSales => "exportul de vânzări eMAG Marketplace",
            Platform::Uber => "plățile Uber (payments_order)",
            Platform::UberEats => "detaliile plăților Uber Eats",
            Platform::BoltEarnings => "câștigurile pe șofer Bolt",
            Platform::BoltInvoices => "registrul facturilor de cursă Bolt",
        }
    }

    /// The numbers of these files are those of invoices that exist.
    fn own_numbers(self) -> bool {
        matches!(self, Platform::EmagSales | Platform::BoltInvoices)
    }
}

/// The columns of a date range report of Amazon in one language.
#[derive(PartialEq, Eq)]
struct Range {
    date: &'static str,
    kind: &'static str,
    order: &'static str,
    description: &'static str,
    quantity: &'static str,
    /// The name, the amounts and the taxes of the goods, the shipping and the gift wrap.
    parts: [(
        &'static str,
        &'static [&'static str],
        &'static [&'static str],
    ); 3],
    fees: [&'static str; 3],
    withheld: &'static str,
    total: &'static str,
    /// The type of a payment to the bank.
    transfer: &'static str,
}

static ENGLISH: Range = Range {
    date: "datetime",
    kind: "type",
    order: "orderid",
    description: "description",
    quantity: "quantity",
    parts: [
        (
            "",
            &["productsales", "promotionalrebates"],
            &[
                "productsalestax",
                "promotionalrebatestax",
                "salestaxcollected",
            ],
        ),
        ("Transport", &["shippingcredits"], &["shippingcreditstax"]),
        (
            "Ambalare cadou",
            &["giftwrapcredits"],
            &["giftwrapcreditstax"],
        ),
    ],
    fees: ["sellingfees", "fbafees", "othertransactionfees"],
    withheld: "marketplacewithheldtax",
    total: "total",
    transfer: "transfer",
};

static GERMAN: Range = Range {
    date: "datumuhrzeit",
    kind: "typ",
    order: "bestellnummer",
    description: "beschreibung",
    quantity: "menge",
    parts: [
        (
            "",
            &["umsätze", "rabatteauswerbeaktionen"],
            &["produktumsatzsteuer", "steueraufaktionsrabatte"],
        ),
        (
            "Transport",
            &["gutschriftfürversandkosten"],
            &["steueraufversandgutschrift"],
        ),
        (
            "Ambalare cadou",
            &["gutschriftfürgeschenkverpackung"],
            &["steueraufgeschenkverpackungsgutschriften"],
        ),
    ],
    fees: [
        "verkaufsgebühren",
        "gebührenzuversanddurchamazon",
        "anderetransaktionsgebühren",
    ],
    withheld: "einbehaltenesteueraufmarketplace",
    total: "gesamt",
    transfer: "übertrag",
};

/// The text from its line of column names on. A date range report of Amazon starts with
/// notes, and the payment report of Uber Eats with a line of descriptions.
pub(crate) fn from_heading(text: &str) -> &str {
    let mut at = 0;
    for line in text.split_inclusive('\n').take(20) {
        let start = plain(cut(line, 200));
        let headings = [
            "datetimesettlementid",
            "datumuhrzeitabrechnungsnummer",
            "storenamestoreidorderid",
        ];
        if headings.iter().any(|h| start.starts_with(h)) {
            return &text[at..];
        }
        at += line.len();
    }
    text
}

/// Uber names a column by the whole path of its sum, which can pass the limit of a name.
/// Such a name keeps its start and its end, which tell what it is.
pub(crate) fn shorten(columns: &mut [String]) {
    let uber = |name: &String| {
        let name = key(name);
        name.starts_with("paidtoyou") || name.starts_with("castiguriprimite")
    };
    if !columns.iter().any(uber) {
        return;
    }
    for name in columns.iter_mut().filter(|n| n.chars().count() > 64) {
        let letters: Vec<char> = name.chars().collect();
        let end = &letters[letters.len() - 31..];
        *name = letters[..32].iter().chain([&'…']).chain(end).collect();
    }
}

/// The name of a column as the readers know it: small letters and digits, without diacritics
/// and without the unit of `Name|LEI`. A percent sign stays, to tell a rate from its amount.
fn key(column: &str) -> String {
    let name = column.split('|').next().unwrap_or_default();
    let mut key = plain(name);
    if name.contains('%') {
        key.push('%');
    }
    key
}

fn detect(keys: &HashSet<String>) -> Option<Platform> {
    let all = |names: &[&str]| names.iter().all(|n| keys.contains(*n));
    let one = |names: &[&str]| names.iter().any(|n| keys.contains(*n));
    let some = |test: fn(&str) -> bool| keys.iter().any(|k| test(k));
    Some(match () {
        _ if all(&[
            "typetransactiontype",
            "referencenumber",
            "grossamount",
            "checkoutdate",
        ]) =>
        {
            Platform::BookingPayout
        }
        _ if all(&[
            "referencenumber",
            "checkout",
            "guestname",
            "amount",
            "commission",
            "net",
        ]) =>
        {
            Platform::BookingExtranet
        }
        _ if all(&[
            "settlementid",
            "totalamount",
            "transactiontype",
            "amounttype",
            "amountdescription",
            "amount",
        ]) =>
        {
            Platform::AmazonSettlement
        }
        _ if all(&["datetime", "settlementid", "productsales", "total"]) => {
            Platform::AmazonRange(&ENGLISH)
        }
        _ if all(&["datumuhrzeit", "abrechnungsnummer", "umsätze", "gesamt"]) => {
            Platform::AmazonRange(&GERMAN)
        }
        _ if all(&[
            "balancetransactionid",
            "reportingcategory",
            "currency",
            "gross",
            "fee",
            "net",
        ]) =>
        {
            Platform::Stripe
        }
        _ if one(&["tipfractie", "fractiontype"])
            && one(&["valoarefractie", "fractionvalue"])
            && one(&["idcomanda", "orderid"]) =>
        {
            Platform::EmagSettlement
        }
        _ if all(&[
            "numarcomanda",
            "seriefactura",
            "numarfactura",
            "valoarefaratva",
            "valoarecutva",
        ]) && some(|k| k.starts_with("cumparator")) =>
        {
            Platform::EmagSales
        }
        _ if one(&["paidtoyouyourearnings", "castiguriprimitecastiguriletale"])
            && some(|k| k.contains("uuid") || k.contains("identificator")) =>
        {
            Platform::Uber
        }
        _ if all(&["storename", "orderid", "salesincltax", "totalpayout"]) => Platform::UberEats,
        _ if one(&["driver", "sofer"])
            && one(&["netearnings", "castigurinete"])
            && one(&["grossearningstotal", "castiguribrutetotal"]) =>
        {
            Platform::BoltEarnings
        }
        _ if one(&["facturanumarul", "invoicenumber"])
            && one(&["tva", "vat"])
            && some(|k| {
                k == "numesofer"
                    || k == "drivername"
                    || k == "locdepreluare"
                    || k.starts_with("pickup")
            })
            && some(without_vat) =>
        {
            Platform::BoltInvoices
        }
        _ => return None,
    })
}

fn without_vat(key: &str) -> bool {
    key.contains("faratva") || key.contains("withoutvat") || key.contains("exclvat")
}

/// One row, by the names of its columns.
struct Row(HashMap<String, String>);

impl Row {
    fn of(fields: &Fields) -> Row {
        Row(fields
            .iter()
            .map(|(name, value)| (key(name), value.trim().to_owned()))
            .collect())
    }

    fn get(&self, name: &str) -> &str {
        self.0.get(name).map_or("", String::as_str)
    }

    /// The first of these columns that has something.
    fn first(&self, names: &[&str]) -> &str {
        names
            .iter()
            .map(|n| self.get(n))
            .find(|v| !v.is_empty())
            .unwrap_or_default()
    }

    /// The first column, by its name, that passes the test.
    fn find(&self, test: impl Fn(&str) -> bool) -> &str {
        self.0
            .iter()
            .filter(|(name, value)| test(name) && !value.is_empty())
            .min_by_key(|(name, _)| name.as_str())
            .map_or("", |(_, value)| value.as_str())
    }

    /// An empty cell is zero; an unreadable one is nothing.
    fn money(&self, name: &str) -> Option<Money> {
        amount(self.get(name))
    }

    fn sum(&self, names: &[&str]) -> Option<Money> {
        names
            .iter()
            .try_fold(Money::ZERO, |sum, n| Some(sum + self.money(n)?))
    }
}

fn amount(text: &str) -> Option<Money> {
    optional(text).ok().map(Option::unwrap_or_default)
}

/// The day of `2026-03-05 14:30`, `05.03.2026`, `05/03/2026`, `5 Mar 2026` or
/// `Mar 5, 2026 1:00:00 AM PST`.
fn day(text: &str, month_first: bool) -> Option<NaiveDate> {
    let parse = |text: &str, format: &str| NaiveDate::parse_from_str(text, format).ok();
    let text = text.trim();
    if let Some(day) = text.get(..10).and_then(|d| parse(d, "%Y-%m-%d")) {
        return Some(day);
    }
    let mut words = text.split_whitespace();
    let first = words.next()?;
    if first.contains('.') {
        return parse(first, "%d.%m.%Y");
    }
    if first.contains('/') {
        let format = if month_first { "%m/%d/%Y" } else { "%d/%m/%Y" };
        return parse(first, format);
    }
    let three = [first, words.next()?, words.next()?].join(" ");
    parse(&three, "%d %b %Y").or_else(|| parse(&three, "%b %d, %Y"))
}

/// The currency as the file writes it; lei when it writes none.
fn currency(text: &str) -> String {
    let code = cut(text.trim(), 8).to_uppercase();
    if code.is_empty() || code == "LEI" {
        "RON".to_owned()
    } else {
        code
    }
}

#[derive(Clone, Copy)]
enum Tax {
    /// The file says nothing.
    Unknown,
    /// The tax that a platform collected: none says nothing about the rate.
    Collected(Money),
    /// The VAT of an invoice, and its rate when the file has it.
    Stated(Money, Option<Percent>),
}

struct Item {
    /// Rows with one key make one line.
    key: String,
    code: String,
    name: String,
    quantity: Quantity,
    /// With VAT.
    gross: Money,
    tax: Tax,
}

impl Item {
    fn one(name: impl Into<String>, gross: Money, tax: Tax) -> Item {
        let name = name.into();
        Item {
            key: name.clone(),
            code: String::new(),
            name,
            quantity: Quantity::from_units(1_000),
            gross,
            tax,
        }
    }
}

struct Sale {
    /// What numbers the sale after the letters of the platform.
    id: String,
    /// The number of the invoice, when the file has it.
    number: String,
    date: NaiveDate,
    currency: String,
    /// Money given back.
    refund: bool,
    buyer: Buyer,
    items: Vec<Item>,
    refused: Option<&'static str>,
}

impl Sale {
    fn add(&mut self, item: Item) {
        let Some(known) = self.items.iter_mut().find(|i| i.key == item.key) else {
            self.items.push(item);
            return;
        };
        known.gross += item.gross;
        known.quantity =
            Quantity::from_units(known.quantity.units().saturating_add(item.quantity.units()));
        known.tax = match (known.tax, item.tax) {
            (Tax::Collected(a), Tax::Collected(b)) => Tax::Collected(a + b),
            (Tax::Stated(a, x), Tax::Stated(b, y)) => Tax::Stated(a + b, x.filter(|_| x == y)),
            (tax, _) => tax,
        };
    }
}

/// Sums that are not recorded, by what they are and their currency.
type Sums = BTreeMap<(&'static str, String), Money>;

fn add(sums: &mut Sums, what: &'static str, currency: &str, amount: Money) {
    *sums.entry((what, currency.to_owned())).or_default() += amount;
}

/// What a file says.
#[derive(Default)]
struct Book {
    sales: Vec<Sale>,
    at: HashMap<(String, NaiveDate, String, bool), usize>,
    left: Vec<RowResult>,
    /// Commissions and fees: the platform invoices them.
    fees: Sums,
    others: Sums,
    notes: Vec<String>,
}

impl Book {
    /// The sale of an order on a day, a refund apart from it.
    fn sale(&mut self, id: &str, date: NaiveDate, currency: &str, refund: bool) -> &mut Sale {
        let key = (id.to_owned(), date, currency.to_owned(), refund);
        let at = *self.at.entry(key).or_insert_with(|| {
            self.sales.push(Sale {
                id: id.to_owned(),
                number: String::new(),
                date,
                currency: currency.to_owned(),
                refund,
                buyer: Buyer::default(),
                items: Vec::new(),
                refused: None,
            });
            self.sales.len() - 1
        });
        &mut self.sales[at]
    }

    fn leave(&mut self, label: String, message: impl Into<String>, outcome: Outcome) {
        self.left.push(RowResult {
            row: 0,
            label,
            outcome,
            message: message.into(),
            candidates: Vec::new(),
        });
    }

    /// Reads the rows. One that cannot be read is left with its place in the file.
    fn each(&mut self, rows: &[Row], mut read: impl FnMut(&mut Book, usize, &Row) -> Option<()>) {
        for (at, row) in rows.iter().enumerate() {
            if read(self, at, row).is_none() {
                self.leave(format!("Rândul {}", at + 2), UNREADABLE, Outcome::Failed);
            }
        }
    }
}

fn named(name: &str) -> Buyer {
    Buyer {
        name: name.to_owned(),
        ..Buyer::default()
    }
}

/// The buyer by name, or the one customer that stands for all of a platform.
fn buyer(name: &str, platform: &str) -> Buyer {
    match name.trim() {
        "" | "-" => named(&format!("Clienți {platform}")),
        name => named(name),
    }
}

/// The sales of a platform file as records of the import of invoices, or nothing when the
/// file is none of these.
pub(crate) fn invoices(data: &FileData, context: &Context<'_>) -> Result<Option<Converted>> {
    let keys: HashSet<String> = data.columns.iter().map(|c| key(&field_name(c))).collect();
    let Some(platform) = detect(&keys) else {
        return Ok(None);
    };
    if context.tax_code.is_empty() {
        return Err(Error::MissingField("Codul fiscal al societății"));
    }
    if let Some(rate) = context.rate {
        check_vat(rate)?;
    }
    let rows: Vec<Row> = data.records.iter().map(|r| Row::of(&r.fields)).collect();
    let mut book = Book::default();
    match platform {
        Platform::BookingPayout => booking_payout(&rows, &mut book),
        Platform::BookingExtranet => booking_extranet(&rows, &mut book),
        Platform::AmazonSettlement => amazon_settlement(&rows, &mut book),
        Platform::AmazonRange(columns) => amazon_range(columns, &rows, &mut book),
        Platform::Stripe => stripe(&rows, &mut book),
        Platform::EmagSettlement => emag_settlement(&rows, &mut book),
        Platform::EmagSales => emag_sales(&rows, &mut book),
        Platform::Uber => uber(&rows, context.date, &mut book),
        Platform::UberEats => uber_eats(&rows, &mut book),
        Platform::BoltEarnings => bolt_earnings(data, &rows, context.date, &mut book),
        Platform::BoltInvoices => bolt_invoices(&rows, &mut book),
    }
    Ok(Some(finish(platform, book, context)))
}

/// The value without VAT, the VAT and the rate of an amount with VAT.
fn split(
    item: &Item,
    lei: bool,
    context: &Context<'_>,
) -> std::result::Result<(Money, Money, Percent), &'static str> {
    const TOO_LARGE: &str = "O sumă este prea mare.";
    let stated = match item.tax {
        Tax::Stated(vat, rate) => Some((vat, rate)),
        Tax::Collected(vat) if !vat.is_zero() => Some((vat, None)),
        _ => None,
    };
    if let Some((vat, rate)) = stated {
        const UNEVEN: &str = "TVA-ul nu corespunde unei singure cote: introduceți factura manual.";
        let value = item.gross - vat;
        let percent = match rate {
            Some(rate) => rate.units() / 100,
            None if vat.is_zero() => 0,
            None if value.is_zero() => return Err(UNEVEN),
            None => {
                let sign = if value.is_negative() { -1 } else { 1 };
                let whole = divide(
                    sign * i128::from(vat.bani()) * 100,
                    sign * i128::from(value.bani()),
                );
                i64::try_from(whole).map_err(|_| UNEVEN)?
            }
        };
        if !(0..=100).contains(&percent) || lei && !RATES.contains(&percent) {
            return Err(UNEVEN);
        }
        let expected = value.scaled(percent, 100).map_err(|_| TOO_LARGE)?;
        if (expected - vat).abs().bani() > 2 {
            return Err(UNEVEN);
        }
        return Ok((value, vat, Percent::from_units(percent * 100)));
    }
    let rate = if context.payer {
        context.rate.ok_or(NO_RATE)?
    } else {
        Percent::ZERO
    };
    let value = item
        .gross
        .scaled(10_000, 10_000 + rate.units())
        .map_err(|_| TOO_LARGE)?;
    Ok((value, item.gross - value, rate))
}

fn finish(platform: Platform, book: Book, context: &Context<'_>) -> Converted {
    let source = platform.source();
    let Book {
        sales,
        mut left,
        fees,
        others,
        notes: own,
        ..
    } = book;
    let mut records = Vec::new();
    // Per currency: the sales, their total and the part that was given back.
    let mut totals: BTreeMap<String, (usize, Money, Money)> = BTreeMap::new();
    let mut foreign = false;
    for sale in sales {
        if sale.items.iter().all(|i| i.gross.is_zero()) {
            continue;
        }
        let total: Money = sale.items.iter().map(|i| i.gross).sum();
        let found = totals.entry(sale.currency.clone()).or_default();
        found.0 += 1;
        found.1 += total;
        if total.is_negative() {
            found.2 += total;
        }
        let lei = sale.currency == "RON";
        foreign |= !lei;
        let lines: std::result::Result<Vec<OrderLine>, &str> = sale
            .items
            .iter()
            .filter(|i| !i.gross.is_zero())
            .map(|item| {
                let (value, vat, rate) = split(item, lei, context)?;
                let sign = if item.gross.is_negative() { -1 } else { 1 };
                // A row without a quantity sells one.
                let units = match item.quantity.units().saturating_abs() {
                    0 => 1_000,
                    units => units,
                };
                Ok(OrderLine {
                    code: item.code.clone(),
                    name: item.name.clone(),
                    quantity: Quantity::from_units(sign * units),
                    value,
                    vat,
                    rate: Some(rate),
                })
            })
            .collect();
        let given_back = (sale.refund || total.is_negative()) && !platform.own_numbers();
        let suffix = if given_back { "-S" } else { "" };
        let id = format!("{}{suffix}", sale.id);
        let lines = match sale.refused.map_or(lines, Err) {
            Ok(lines) => lines,
            Err(reason) => {
                left.push(RowResult {
                    row: 0,
                    label: format!("{} {id}", source.title),
                    outcome: Outcome::Failed,
                    message: format!("{reason} (total {total} {})", sale.currency),
                    candidates: Vec::new(),
                });
                continue;
            }
        };
        let order = Order {
            id,
            invoice: if sale.number.is_empty() {
                String::new()
            } else {
                format!("{}{suffix}", sale.number)
            },
            date: sale.date,
            currency: sale.currency,
            total: Some(total),
            buyer: sale.buyer,
            lines,
            notes: Vec::new(),
        };
        records.push(shop::record(source, [context.tax_code, ""], &order, false));
    }

    let mut notes = vec![format!("Fișier recunoscut: {}.", platform.file())];
    for (currency, (count, total, given_back)) in &totals {
        notes.push(format!(
            "Vânzări în fișier: {count}, total {total} {currency} (din care stornări \
             {given_back} {currency})."
        ));
    }
    for ((what, currency), sum) in fees.iter().filter(|(_, sum)| !sum.is_zero()) {
        notes.push(format!(
            "{what}: {sum} {currency}. Nu sunt înregistrate: introduceți factura platformei."
        ));
    }
    for ((what, currency), sum) in others.iter().filter(|(_, sum)| !sum.is_zero()) {
        notes.push(format!("{what}: {sum} {currency}, nepreluat."));
    }
    if foreign {
        notes.push(
            "Vânzările în valută intră în documentele în valută, la cursul din program pentru \
             data lor. Verificați tipul lor de TVA."
                .to_owned(),
        );
    }
    notes.extend(own);
    Converted {
        data: FileData {
            root: "facturi".to_owned(),
            columns: Vec::new(),
            records,
        },
        left,
        notes,
    }
}

fn booking_payout(rows: &[Row], book: &mut Book) {
    const FEE: &str = "Comision Booking.com (suma brută minus suma tranzacției)";
    let mut net = false;
    book.each(rows, |book, _, row| {
        let kind = row.get("typetransactiontype");
        let reference = row.get("referencenumber");
        let currency = currency(row.get("transactioncurrency"));
        if !kind.eq_ignore_ascii_case("reservation") {
            let sum = row.money("transactionamount")?;
            book.leave(
                format!("Booking.com {reference}"),
                format!(
                    "Tipul „{}” nu este o rezervare: introduceți-l manual ({sum} {currency}).",
                    cut(kind, 40)
                ),
                Outcome::Skipped,
            );
            return Some(());
        }
        let gross = row.money("grossamount")?;
        if reference.is_empty() {
            return None;
        }
        let date = day(row.first(&["checkoutdate", "issuedate"]), false)?;
        if row.get("payouttype").eq_ignore_ascii_case("net") {
            net = true;
            let taken = gross - row.money("transactionamount")?;
            add(&mut book.fees, FEE, &currency, taken);
        }
        let name = format!(
            "Servicii de cazare {} - {}",
            row.get("checkindate"),
            row.get("checkoutdate")
        );
        let sale = book.sale(reference, date, &currency, gross.is_negative());
        sale.buyer = buyer("", "Booking.com");
        sale.add(Item::one(name, gross, Tax::Unknown));
        Some(())
    });
    if !net {
        book.notes.push(
            "Raportul nu arată comisionul: introduceți factura de comision a platformei."
                .to_owned(),
        );
    }
}

fn booking_extranet(rows: &[Row], book: &mut Book) {
    book.each(rows, |book, _, row| {
        let kind = row.get("type");
        let reference = row.get("referencenumber");
        let currency = currency(row.get("currency"));
        let gross = row.money("amount")?;
        if !kind.is_empty() && !kind.eq_ignore_ascii_case("reservation") {
            book.leave(
                format!("Booking.com {reference}"),
                format!(
                    "Tipul „{}” nu este o rezervare: introduceți-l manual ({gross} {currency}).",
                    cut(kind, 40)
                ),
                Outcome::Skipped,
            );
            return Some(());
        }
        // The platform writes what it keeps with a minus.
        let commission = row.money("commission")?;
        let service = row.money("paymentsservicefee")?;
        add(
            &mut book.fees,
            "Comision Booking.com",
            &currency,
            -commission,
        );
        add(
            &mut book.fees,
            "Taxă Booking.com pentru serviciul de plată",
            &currency,
            -service,
        );
        let rest = row.money("net")? - gross - commission - service;
        add(
            &mut book.others,
            "Diferență între suma netă și sumele din rând",
            &currency,
            rest,
        );
        // A cancelled stay without a fee sells nothing.
        if gross.is_zero() {
            return Some(());
        }
        if reference.is_empty() {
            return None;
        }
        let date = day(row.get("checkout"), false)?;
        let name = format!(
            "Servicii de cazare {} - {}",
            row.get("checkin"),
            row.get("checkout")
        );
        let sale = book.sale(reference, date, &currency, gross.is_negative());
        sale.buyer = buyer(row.get("guestname"), "Booking.com");
        sale.add(Item::one(name, gross, Tax::Unknown));
        Some(())
    });
}

/// The first row of a settlement says its total; each other row one amount.
fn amazon_settlement(rows: &[Row], book: &mut Book) {
    const FEES: &str = "Comisioane și taxe Amazon";
    let header =
        |row: &Row| row.get("transactiontype").is_empty() && !row.get("totalamount").is_empty();
    // The currency and the total of each settlement, and the sum of its rows.
    let mut settlements: BTreeMap<String, (String, Option<Money>, Money)> = rows
        .iter()
        .filter(|r| header(r))
        .map(|r| {
            let found = (
                currency(r.get("currency")),
                r.money("totalamount"),
                Money::ZERO,
            );
            (r.get("settlementid").to_owned(), found)
        })
        .collect();
    // Orders whose tax Amazon kept.
    let mut withheld: HashSet<String> = HashSet::new();
    book.each(rows, |book, _, row| {
        if header(row) {
            return Some(());
        }
        let settlement = settlements.get_mut(row.get("settlementid"));
        let value = row.money("amount")?;
        let currency = match &settlement {
            Some(found) if row.get("currency").is_empty() => found.0.clone(),
            _ => currency(row.get("currency")),
        };
        if let Some(found) = settlement {
            found.2 += value;
        }
        let order = row.get("orderid");
        let transaction = row.get("transactiontype").to_ascii_lowercase();
        let kind = row.get("amounttype");
        let description = row.get("amountdescription");
        if kind == "ItemWithheldTax" {
            if !value.is_zero() {
                withheld.insert(order.to_owned());
            }
            add(
                &mut book.others,
                "Taxă reținută de Amazon",
                &currency,
                value,
            );
        } else if (kind == "ItemPrice" || kind == "Promotion") && !order.is_empty() {
            let lower = description.to_ascii_lowercase();
            let sku = row.get("sku");
            let (part, name, code) = if lower.contains("shipping") {
                ("Transport", "Transport".to_owned(), "")
            } else if lower.contains("giftwrap") {
                ("Ambalare", "Ambalare cadou".to_owned(), "")
            } else {
                ("", format!("Produse Amazon {sku}").trim().to_owned(), sku)
            };
            let quantity = if kind == "ItemPrice" && lower == "principal" {
                optional(row.get("quantitypurchased"))
                    .ok()?
                    .unwrap_or_default()
            } else {
                Quantity::ZERO
            };
            let tax = if lower.contains("tax") {
                value
            } else {
                Money::ZERO
            };
            let date = day(row.first(&["posteddate", "posteddatetime"]), false)?;
            let refund = transaction.contains("refund") || transaction.contains("chargeback");
            let sale = book.sale(order, date, &currency, refund);
            sale.buyer = buyer("", "Amazon");
            sale.add(Item {
                key: format!("{part} {code}"),
                code: code.to_owned(),
                name,
                quantity,
                gross: value,
                tax: Tax::Collected(tax),
            });
        } else if kind == "ItemFees" || transaction == "servicefee" || description.contains("Fee") {
            add(&mut book.fees, FEES, &currency, -value);
        } else {
            add(
                &mut book.others,
                "Alte sume din decontarea Amazon",
                &currency,
                value,
            );
        }
        Some(())
    });
    for sale in &mut book.sales {
        if withheld.contains(&sale.id) {
            sale.refused = Some(WITHHELD);
        }
    }
    for (currency, total, sum) in settlements.into_values() {
        if total.is_some_and(|total| total != sum) {
            book.notes.push(format!(
                "Atenție: rândurile decontării fac {sum} {currency}, iar totalul ei este \
                 {} {currency}.",
                total.unwrap_or_default()
            ));
        }
    }
}

/// The currency of a marketplace of Amazon.
fn marketplace_currency(marketplace: &str) -> Option<&'static str> {
    let name = marketplace.to_ascii_lowercase();
    // The longer endings come first: `.com` ends several of them.
    [
        (".com.au", "AUD"),
        (".com.mx", "MXN"),
        (".com.tr", "TRY"),
        (".com.be", "EUR"),
        (".co.uk", "GBP"),
        (".co.jp", "JPY"),
        (".com", "USD"),
        (".ca", "CAD"),
        (".de", "EUR"),
        (".fr", "EUR"),
        (".it", "EUR"),
        (".es", "EUR"),
        (".nl", "EUR"),
        (".ie", "EUR"),
        (".pl", "PLN"),
        (".se", "SEK"),
    ]
    .into_iter()
    .find(|(end, _)| name.starts_with("amazon") && name.ends_with(end))
    .map(|(_, code)| code)
}

fn amazon_range(columns: &Range, rows: &[Row], book: &mut Book) {
    const FEES: &str = "Comisioane și taxe Amazon";
    // Rows without a marketplace are in the currency of the file, when it has one.
    let found: HashSet<&str> = rows
        .iter()
        .filter_map(|r| marketplace_currency(r.get("marketplace")))
        .collect();
    let usual = match found.iter().next() {
        Some(code) if found.len() == 1 => code,
        _ => "(moneda contului)",
    };
    book.each(rows, |book, _, row| {
        if row.get(columns.kind).to_lowercase() == columns.transfer {
            return Some(());
        }
        let mut parts = Vec::new();
        for (name, amounts, taxes) in columns.parts {
            let tax = row.sum(taxes)?;
            parts.push((name, row.sum(amounts)? + tax, tax));
        }
        let goods: Money = parts.iter().map(|p| p.1).sum();
        let fees = row.sum(&columns.fees)?;
        let withheld = row.money(columns.withheld)?;
        let total = row.money(columns.total)?;
        let currency = marketplace_currency(row.get("marketplace"));
        let shown = currency.unwrap_or(usual);
        add(&mut book.fees, FEES, shown, -fees);
        add(&mut book.others, "Taxă reținută de Amazon", shown, withheld);
        let order = row.get(columns.order);
        let sells = !order.is_empty() && parts.iter().any(|p| !p.1.is_zero());
        let other = total - fees - withheld - if sells { goods } else { Money::ZERO };
        add(
            &mut book.others,
            "Alte sume din raportul Amazon",
            shown,
            other,
        );
        if !sells {
            return Some(());
        }
        let Some(currency) = currency else {
            book.leave(
                format!("Amazon {order}"),
                format!("Moneda nu reiese din coloana marketplace (total {goods})."),
                Outcome::Failed,
            );
            return Some(());
        };
        let date = day(row.get(columns.date), false)?;
        let sku = row.get("sku");
        let quantity: Quantity = optional(row.get(columns.quantity))
            .ok()?
            .unwrap_or_default();
        let sale = book.sale(order, date, currency, goods.is_negative());
        sale.buyer = buyer("", "Amazon");
        if !withheld.is_zero() {
            sale.refused = Some(WITHHELD);
        }
        for (part, gross, tax) in parts.into_iter().filter(|p| !p.1.is_zero()) {
            let product = part.is_empty();
            let name = if product {
                match row.get(columns.description) {
                    "" => "Produse Amazon",
                    text => text,
                }
            } else {
                part
            };
            let code = if product { sku } else { "" };
            sale.add(Item {
                key: format!("{part} {code}"),
                code: code.to_owned(),
                name: name.to_owned(),
                quantity: if product { quantity } else { Quantity::ZERO },
                gross,
                tax: Tax::Collected(tax),
            });
        }
        Some(())
    });
}

fn stripe(rows: &[Row], book: &mut Book) {
    const FEES: &str = "Comisioane Stripe";
    book.each(rows, |book, _, row| {
        let category = row.get("reportingcategory").to_ascii_lowercase();
        let currency = currency(row.get("currency"));
        let gross = row.money("gross")?;
        let fee = row.money("fee")?;
        add(&mut book.fees, FEES, &currency, fee);
        let rest = row.money("net")? - gross + fee;
        add(
            &mut book.others,
            "Diferență între suma netă și suma brută minus comision",
            &currency,
            rest,
        );
        let refund = match category.as_str() {
            // A refund that failed is money that stays with the sale.
            "charge" | "refund_failure" => false,
            "refund" | "partial_capture_reversal" | "charge_failure" => true,
            "fee" => {
                add(&mut book.fees, FEES, &currency, -gross);
                return Some(());
            }
            "payout" | "payout_reversal" => {
                add(
                    &mut book.others,
                    "Transferuri către bancă (nu sunt vânzări)",
                    &currency,
                    gross,
                );
                return Some(());
            }
            _ => {
                add(
                    &mut book.others,
                    "Alte mișcări Stripe (dispute și altele)",
                    &currency,
                    gross,
                );
                book.leave(
                    format!("Stripe {}", row.get("balancetransactionid")),
                    format!(
                        "Categoria „{}” nu este o vânzare: {gross} {currency}.",
                        cut(&category, 40)
                    ),
                    Outcome::Skipped,
                );
                return Some(());
            }
        };
        let transaction = row.get("balancetransactionid");
        if transaction.is_empty() {
            return None;
        }
        let date = day(
            row.first(&["createdutc", "created", "availableonutc", "availableon"]),
            false,
        )?;
        // The invoice of Stripe Billing numbers its charge.
        let invoice = if category == "charge" {
            row.get("invoicenumber")
        } else {
            ""
        };
        let id = if invoice.is_empty() {
            transaction
        } else {
            invoice
        };
        let name = match row.get("description") {
            "" => "Vânzare prin Stripe",
            text => text,
        };
        let sale = book.sale(id, date, &currency, refund);
        sale.number = invoice.to_owned();
        let name_of_buyer = row.get("customername");
        sale.buyer = buyer(name_of_buyer, "Stripe");
        // The customer that stands for many has no address of one of them.
        if !name_of_buyer.is_empty() {
            sale.buyer.email = row.get("customeremail").to_owned();
        }
        sale.add(Item::one(name, gross, Tax::Unknown));
        Some(())
    });
}

fn emag_settlement(rows: &[Row], book: &mut Book) {
    book.each(rows, |book, _, row| {
        let written = row.first(&["tipfractie", "fractiontype"]);
        let kind = plain(written);
        let order = row.first(&["idcomanda", "orderid"]);
        let value = amount(row.first(&["valoarefractie", "fractionvalue"]))?;
        if kind.is_empty() && order.is_empty() {
            return Some(());
        }
        let has = |words: &[&str]| words.iter().any(|w| kind.contains(w));
        // `Ramburs` is a payment on delivery; `rambursare` gives money back.
        let gross = if has(&["comision", "commission"]) {
            add(&mut book.fees, "Comision eMAG", "RON", value.abs());
            return Some(());
        } else if has(&["retur", "refund", "storn", "rambursare"]) {
            -value.abs()
        } else if has(&["incasare", "cashing", "collect"]) {
            value
        } else {
            add(
                &mut book.others,
                "Fracții eMAG de tip necunoscut",
                "RON",
                value,
            );
            book.leave(
                format!("eMAG {order}"),
                format!(
                    "Tipul de fracție „{}” nu este cunoscut: {value} RON.",
                    cut(written, 60)
                ),
                Outcome::Skipped,
            );
            return Some(());
        };
        if order.is_empty() {
            return None;
        }
        let date = day(
            row.first(&[
                "datafinalizarecomanda",
                "orderfinalizationdate",
                "datacomanda",
                "orderdate",
            ]),
            false,
        )?;
        let sale = book.sale(order, date, "RON", gross.is_negative());
        sale.buyer = buyer(row.first(&["numeclient", "clientname"]), "eMAG");
        let name = format!("Vânzare prin eMAG, comanda {order}");
        sale.add(Item::one(name, gross, Tax::Unknown));
        Some(())
    });
    book.notes.push(
        "Borderoul eMAG arată banii încasați. Dacă facturile acestor vânzări sunt deja în \
         program, nu importați borderoul."
            .to_owned(),
    );
}

fn emag_sales(rows: &[Row], book: &mut Book) {
    book.each(rows, |book, at, row| {
        let number = format!("{}{}", row.get("seriefactura"), row.get("numarfactura"));
        if row.get("numarfactura").is_empty() {
            return None;
        }
        let value = row.money("valoarefaratva")?;
        let gross = row.money("valoarecutva")?;
        let rate: Option<Percent> = optional(row.get("cotatva%").trim_end_matches('%'))
            .ok()?
            // `0.19` is not read as a percent: the amounts give the rate then.
            .filter(|r: &Percent| r.units() == 0 || r.units() >= 100);
        let quantity: Quantity = optional(row.get("cantitate")).ok()?.unwrap_or_default();
        let date = day(row.get("data"), false)?;
        let mut client = buyer(row.find(|k| k.starts_with("cumparator")), "eMAG");
        // Persons often have a dash or zeros, which must not make them one partner.
        let code = row.get("cnpcui");
        if code.chars().any(|c| c.is_ascii_digit() && c != '0') {
            client.tax_code = code.to_owned();
        }
        let sale = book.sale(&number, date, "RON", false);
        sale.number.clone_from(&number);
        sale.buyer = client;
        sale.add(Item {
            key: at.to_string(),
            code: row.get("partnumber").to_owned(),
            name: row.get("denumireprodus").to_owned(),
            quantity,
            gross,
            tax: Tax::Stated(gross - value, rate),
        });
        Some(())
    });
}

/// The column with the time of each ride: `vs reporting`, or else the only one with times.
fn uber_date_column(rows: &[Row]) -> Option<String> {
    let first = rows.first()?;
    if first.0.contains_key("vsreporting") {
        return Some("vsreporting".to_owned());
    }
    let is_time = |text: &str| {
        text.len() >= 16 && text.get(10..11) == Some(" ") && day(text, false).is_some()
    };
    let mut found = first.0.keys().filter(|name| {
        let mut values = rows.iter().map(|r| r.get(name)).filter(|v| !v.is_empty());
        values.clone().next().is_some() && values.all(is_time)
    });
    found.next().cloned().filter(|_| found.next().is_none())
}

fn uber(rows: &[Row], chosen: Option<NaiveDate>, book: &mut Book) {
    const EARNINGS: [&str; 2] = ["paidtoyouyourearnings", "castiguriprimitecastiguriletale"];
    const FARE: [&str; 2] = [
        "paidtoyouyourearningsfare",
        "castiguriprimitecastiguriletaletarif",
    ];
    const TIP: [&str; 2] = [
        "paidtoyouyourearningstip",
        "castiguriprimitecastiguriletalebacsis",
    ];
    const SERVICE: [&str; 2] = [
        "paidtoyouyourearningsservicefee",
        "castiguriprimitecastiguriletaletaxadeservicii",
    ];
    let column = uber_date_column(rows);
    book.each(rows, |book, at, row| {
        let earnings = amount(row.first(&EARNINGS))?;
        let fare = amount(row.first(&FARE))?;
        let tip = amount(row.first(&TIP))?;
        let service = if row.first(&SERVICE).is_empty() {
            // Only the parts of the fee, such as `Other fees : Platform fee`.
            row.0
                .iter()
                .filter(|(name, _)| {
                    ["servicefee", "platformfee", "taxadeservicii"]
                        .iter()
                        .any(|end| name.ends_with(end))
                })
                .try_fold(Money::ZERO, |sum, (_, value)| Some(sum + amount(value)?))?
        } else {
            amount(row.first(&SERVICE))?
        };
        add(&mut book.fees, "Taxe de serviciu Uber", "RON", -service);
        add(&mut book.others, "Bacșiș Uber", "RON", tip);
        add(
            &mut book.others,
            "Alte sume din câștigurile Uber",
            "RON",
            earnings - fare - tip - service,
        );
        if fare.is_zero() {
            return Some(());
        }
        let trip = row.get("tripuuid");
        let trip = if trip.is_empty() || trip.to_ascii_uppercase().contains("UNKNOWN") {
            row.get("transactionuuid")
        } else {
            trip
        };
        let id = if trip.is_empty() {
            (at + 2).to_string()
        } else {
            trip.to_owned()
        };
        let date = match column.as_deref().map(|c| row.get(c)) {
            Some(text) if !text.is_empty() => day(text, false)?,
            _ => match chosen {
                Some(date) => date,
                None => {
                    book.leave(format!("Uber {id}"), NO_DATE, Outcome::Failed);
                    return Some(());
                }
            },
        };
        let sale = book.sale(&id, date, "RON", false);
        sale.buyer = buyer("", "Uber");
        sale.add(Item::one(
            "Transport de persoane (Uber)",
            fare,
            Tax::Unknown,
        ));
        Some(())
    });
    book.notes.push(
        "Fișierul nu scrie moneda: sumele sunt luate în lei. Uber emite facturile curselor în \
         numele societății: importați fie acele facturi, fie acest fișier."
            .to_owned(),
    );
}

/// Whether the slashed dates of a file have the month first, and whether it shows that.
fn month_first(rows: &[Row], names: &[&str]) -> (bool, bool) {
    let mut slashed = false;
    for text in rows.iter().flat_map(|r| names.iter().map(|n| r.get(n))) {
        let mut parts = text.split('/').map(|p| p.parse::<u32>().unwrap_or(0));
        if let (Some(a), Some(b)) = (parts.next(), parts.next()) {
            slashed = true;
            if a > 12 {
                return (false, true);
            }
            if b > 12 {
                return (true, true);
            }
        }
    }
    // The order of the published layout.
    (true, !slashed)
}

fn uber_eats(rows: &[Row], book: &mut Book) {
    let (first, shown) = month_first(rows, &["orderdate", "payoutdate"]);
    book.each(rows, |book, _, row| {
        let gross = row.sum(&[
            "salesincltax",
            "ordererroradjustmentsincltax",
            "priceadjustmentsexcltax",
            "taxonpriceadjustments",
            "offersonitemsincltax",
            "deliveryofferredemptionsincltax",
            "deliveryfee",
            "taxondeliveryfee",
            "bagfee",
        ])?;
        let tax = row.sum(&[
            "taxonsales",
            "taxonordererroradjustments",
            "taxonpriceadjustments",
            "taxonoffersonitems",
            "taxondeliveryofferredemptions",
            "taxondeliveryfee",
        ])?;
        let fees = row.sum(&[
            "marketplacefee",
            "taxonmarketplacefee",
            "deliverynetworkfee",
            "taxondeliverynetworkfee",
            "orderprocessingfee",
            "offerredemptionfee",
        ])?;
        let tips = row.money("tips")?;
        let payout = row.money("totalpayout")?;
        let order = row.get("orderid");
        let sold = if order.is_empty() { Money::ZERO } else { gross };
        add(&mut book.fees, "Comisioane Uber Eats", "RON", -fees);
        add(&mut book.others, "Bacșiș Uber Eats", "RON", tips);
        add(
            &mut book.others,
            "Alte sume din plata Uber Eats (reclame, ajustări)",
            "RON",
            payout - sold - fees - tips,
        );
        if sold.is_zero() {
            return Some(());
        }
        let date = day(row.get("orderdate"), first)?;
        let name = format!("Comandă Uber Eats, {}", row.get("storename"));
        let sale = book.sale(order, date, "RON", sold.is_negative());
        sale.buyer = buyer("", "Uber Eats");
        sale.add(Item::one(name, sold, Tax::Collected(tax)));
        Some(())
    });
    book.notes
        .push("Fișierul nu scrie moneda: sumele sunt luate în lei.".to_owned());
    if !shown {
        book.notes
            .push("Datele sunt citite ca LL/ZZ/AAAA (luna întâi).".to_owned());
    }
}

/// One row for each driver over a period that the file does not name.
fn bolt_earnings(data: &FileData, rows: &[Row], chosen: Option<NaiveDate>, book: &mut Book) {
    const GROSS: [&str; 2] = ["grossearningstotal", "castiguribrutetotal"];
    // The unit stands after the name of the column: `Gross earnings (total)|LEI`.
    let unit = data
        .columns
        .iter()
        .find(|c| GROSS.contains(&key(c).as_str()))
        .and_then(|c| c.split_once('|'))
        .map_or("", |(_, unit)| unit);
    let money = currency(unit);
    let mut shown: Sums = BTreeMap::new();
    let mut undated = false;
    book.each(rows, |book, at, row| {
        let driver = row.first(&["driver", "sofer"]);
        if driver.is_empty() {
            return Some(());
        }
        let gross = amount(row.first(&GROSS))?;
        let commission = amount(row.first(&["commissions", "comisioane"]))?;
        add(&mut book.fees, "Comision Bolt", &money, commission.abs());
        let tips = amount(row.find(|k| k.starts_with("tip") || k.starts_with("bacsis")))?;
        add(&mut shown, "bacșiș", &money, tips);
        let campaigns = amount(row.first(&["campaignearnings", "castiguridincampanii"]))?;
        add(&mut shown, "câștiguri din campanii", &money, campaigns);
        let cash = amount(row.first(&["cashcollected", "numerarincasat"]))?;
        add(&mut shown, "numerar încasat", &money, cash);
        let Some(date) = chosen else {
            undated = true;
            return Some(());
        };
        let id = date.format("%Y%m%d").to_string();
        let sale = book.sale(&id, date, &money, false);
        sale.buyer = buyer("", "Bolt");
        sale.add(Item {
            key: at.to_string(),
            ..Item::one(format!("Curse Bolt, șofer {driver}"), gross, Tax::Unknown)
        });
        Some(())
    });
    if undated {
        book.leave("Bolt".to_owned(), NO_DATE, Outcome::Failed);
    }
    for ((what, currency), sum) in shown.iter().filter(|(_, sum)| !sum.is_zero()) {
        book.notes.push(format!(
            "Din raport, {what}: {sum} {currency}. Verificați dacă intră în câștigurile brute."
        ));
    }
    if unit.is_empty() {
        book.notes
            .push("Fișierul nu scrie moneda: sumele sunt luate în lei.".to_owned());
    }
}

fn bolt_invoices(rows: &[Row], book: &mut Book) {
    book.each(rows, |book, at, row| {
        let number = row.first(&["facturanumarul", "invoicenumber"]);
        if number.is_empty() {
            return None;
        }
        let value = amount(row.find(without_vat))?;
        let vat = amount(row.first(&["tva", "vat"]))?;
        let gross = value + vat;
        let price = amount(row.first(&["pretcursa", "rideprice", "tripprice", "price"]))?;
        let near = |a: Money| (price - a).abs().bani() <= 1;
        if !price.is_zero() && !near(gross) && !near(value) {
            book.leave(
                format!("Bolt {number}"),
                format!("Prețul cursei ({price}) nu se potrivește cu {value} plus TVA {vat}."),
                Outcome::Failed,
            );
            return Some(());
        }
        let date = day(row.first(&["data", "date"]), false)?;
        let company = row.first(&["numecompanie", "companyname"]);
        let mut client = if company.is_empty() {
            buyer(row.first(&["beneficiar", "recipient", "customer"]), "Bolt")
        } else {
            named(company)
        };
        if !company.is_empty() {
            let vat_code = row.find(|k| k == "codtvacompanie" || k.starts_with("companyvat"));
            client.tax_code = if vat_code.is_empty() {
                row.find(|k| k == "codunicdeinregistrare" || k.starts_with("companyregistration"))
            } else {
                vat_code
            }
            .to_owned();
            client.address = row.first(&["adresacompaniei", "companyaddress"]).to_owned();
        }
        let money = currency(row.first(&["moneda", "currency"]));
        let ride = row.first(&["datacursei", "ridedate", "tripdate"]);
        let name = format!("Transport de persoane, cursă Bolt {ride}");
        let sale = book.sale(number, date, &money, false);
        sale.number = number.to_owned();
        sale.buyer = client;
        sale.add(Item {
            key: at.to_string(),
            ..Item::one(name.trim(), gross, Tax::Stated(vat, None))
        });
        Some(())
    });
}
