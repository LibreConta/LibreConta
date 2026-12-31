//! Lines of one purchase or sale from a table file (CSV, TXT, DBF or XLSX), with the
//! columns named by the user. For purchases in currency the file can also carry what a
//! customs declaration gives for each line: transport, duty, commission, excise, VAT
//! base and tariff position.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};

use serde::{Deserialize, Serialize};

use crate::catalog::GroupCategory;
use crate::decimal::{Percent, Price, Quantity};
use crate::document::{Deductibility, Direction, NewLine};
use crate::fx::NewFxLine;
use crate::import_file::{FILE_LIMIT, Held, TEXT, check_columns, cut, field_name, read};
use crate::ledger::{Actor, Ledger, log};
use crate::money::Money;
use crate::xml::{self, Node};
use crate::{Error, Result};

/// What a column of the file can go to, and the header names taken for it.
const FIELDS: [(&str, &[&str]); 21] = [
    ("code", &["cod", "codarticol", "codprodus"]),
    ("barcode", &["codbare", "codbara", "ean"]),
    (
        "name",
        &[
            "denumire",
            "denumirearticol",
            "articol",
            "produs",
            "name",
            "descriere",
        ],
    ),
    ("unit", &["um", "unitate", "unitatedemasura"]),
    ("quantity", &["cantitate", "cant", "qty", "quantity"]),
    ("price", &["pret", "pretunitar", "price", "pretachizitie"]),
    ("value", &["valoare", "value", "suma"]),
    ("total", &["total", "valoarecutva"]),
    ("rate", &["cotatva", "tva%", "cota", "procenttva"]),
    ("vat", &["tva", "valoaretva", "sumatva"]),
    ("account", &["cont", "account"]),
    (
        "notes",
        &["informatii", "informatiisuplimentare", "observatii"],
    ),
    ("sale_price", &["pretvanzare", "pretvanzarecutva"]),
    ("tariff", &["pozitietarifara", "poztarifara", "codtarifar"]),
    ("transport", &["transport", "repartizat"]),
    ("duty", &["taxevamale", "taxavamala", "taxavama"]),
    ("commission", &["comision", "comisionvama", "comisionvamal"]),
    ("excise", &["accize", "acciza"]),
    ("vat_base", &["bazatva", "bazadetva"]),
    ("deductibility", &["nedeductibil"]),
    ("activity", &["activitate"]),
];

const ROWS: usize = 5_000;
const CELLS: usize = 64;
/// The largest part of an XLSX archive that is read.
const PART: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct DetailOptions {
    /// Field to column name. A field that is absent takes the usual column, if any.
    pub mapping: BTreeMap<String, String>,
    /// For stocked articles.
    pub warehouse: Option<i64>,
    /// For lines that match no article and give no account.
    pub account: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DetailReport {
    pub columns: Vec<String>,
    pub fields: Vec<&'static str>,
    pub mapping: BTreeMap<&'static str, String>,
    /// The lines read, and how many of them matched an article.
    pub lines: usize,
    pub matched: usize,
    /// The names that matched no article; they become free lines.
    pub unmatched: Vec<String>,
}

fn bad(text: impl Into<String>) -> Error {
    Error::Invalid(text.into())
}

/// The column of a cell reference such as `B7`.
fn column_of(reference: &str) -> usize {
    reference
        .bytes()
        .take_while(u8::is_ascii_alphabetic)
        .take(3)
        .fold(0, |n, b| {
            n * 26 + usize::from(b.to_ascii_uppercase() - b'A') + 1
        })
        .saturating_sub(1)
}

/// All the text runs below an element.
fn text_of(node: &Node, out: &mut String) {
    if node.name == "t" {
        out.push_str(&node.text);
    }
    for child in &node.children {
        // The phonetic guide of East Asian text is not part of the value.
        if child.name != "rPh" {
            text_of(child, out);
        }
    }
}

/// A number as a spreadsheet stores it, without the noise of binary fractions.
fn plain_number(text: &str) -> String {
    match text.trim().parse::<f64>() {
        Ok(number) if number.is_finite() && number.abs() < 1e13 => {
            let fixed = format!("{number:.6}");
            fixed.trim_end_matches('0').trim_end_matches('.').to_owned()
        }
        _ => text.trim().to_owned(),
    }
}

/// The first sheet of an XLSX workbook.
fn xlsx(bytes: &[u8]) -> Result<Table> {
    let broken = |_| bad("Fișierul XLSX nu poate fi citit");
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(broken)?;
    let mut part = |name: &str| -> Result<Option<Node>> {
        let Ok(entry) = archive.by_name(name) else {
            return Ok(None);
        };
        let mut content = Vec::new();
        entry.take(PART + 1).read_to_end(&mut content)?;
        if content.len() as u64 > PART {
            return Err(Error::TooLarge);
        }
        xml::parse(&content).map(Some)
    };
    let mut shared = Vec::new();
    if let Some(strings) = part("xl/sharedStrings.xml")? {
        for item in strings.all("si") {
            let mut text = String::new();
            text_of(item, &mut text);
            shared.push(cut(&text, TEXT).to_owned());
        }
    }
    let sheet = part("xl/worksheets/sheet1.xml")?
        .ok_or_else(|| bad("Fișierul XLSX nu are prima foaie de calcul"))?;
    let mut rows = Vec::new();
    // One shared text can fill many cells.
    let mut held = Held::default();
    for row in sheet
        .child("sheetData")
        .into_iter()
        .flat_map(|d| d.all("row"))
    {
        let mut cells = Vec::new();
        for (at, cell) in row.all("c").enumerate() {
            let reference = cell.attribute("r");
            let column = if reference.is_empty() {
                at
            } else {
                column_of(reference)
            };
            if column >= CELLS {
                continue;
            }
            let value = cell.value("v");
            let text = match cell.attribute("t") {
                "s" => value
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| shared.get(i))
                    .map_or(Cow::Borrowed(""), |s| Cow::Borrowed(s.as_str())),
                "inlineStr" => {
                    let mut text = String::new();
                    text_of(cell, &mut text);
                    Cow::Owned(text)
                }
                "str" => Cow::Borrowed(value),
                _ if value.is_empty() => Cow::Borrowed(""),
                _ => Cow::Owned(plain_number(value)),
            };
            let text = cut(text.trim(), TEXT);
            held.add(text.len())?;
            if cells.len() <= column {
                cells.resize(column + 1, String::new());
            }
            text.clone_into(&mut cells[column]);
        }
        if cells.iter().any(|c| !c.is_empty()) {
            if rows.len() > ROWS {
                return Err(Error::TooLarge);
            }
            rows.push(cells);
        }
    }
    if rows.is_empty() {
        return Err(bad("Fișierul nu are rânduri"));
    }
    let columns = rows.remove(0);
    check_columns(&columns, rows.len())?;
    Ok(Table { columns, rows })
}

pub fn read_table(name: &str, bytes: &[u8]) -> Result<Table> {
    if bytes.len() > FILE_LIMIT {
        return Err(bad("Fișierul depășește 5 MB"));
    }
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".xlsx") {
        return xlsx(bytes);
    }
    if lower.ends_with(".xml") || lower.ends_with(".xls") {
        return Err(bad("Salvați tabelul ca XLSX, CSV, TXT sau DBF"));
    }
    let data = read(name, bytes)?;
    if data.records.len() > ROWS {
        return Err(Error::TooLarge);
    }
    // Columns of one name share a value, which is copied for each of them.
    let names: Vec<String> = data.columns.iter().map(|c| field_name(c)).collect();
    let mut held = Held::default();
    let rows = data
        .records
        .iter()
        .map(|record| {
            names
                .iter()
                .map(|name| {
                    let value = record.fields.get(name).map_or("", String::as_str);
                    held.add(value.len())?;
                    Ok(value.to_owned())
                })
                .collect()
        })
        .collect::<Result<_>>()?;
    Ok(Table {
        columns: data.columns,
        rows,
    })
}

/// `1.234,56` and `1,234.56` alike; the last separator is the decimal one.
fn decimal_text(text: &str) -> String {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    match (compact.rfind(','), compact.rfind('.')) {
        (Some(comma), Some(dot)) if comma > dot => compact.replace('.', "").replace(',', "."),
        (Some(_), Some(_)) => compact.replace(',', ""),
        _ => compact.replace(',', "."),
    }
}

fn matched_column(columns: &[String], usual: &[&str]) -> Option<usize> {
    let plain: Vec<String> = columns
        .iter()
        .map(|c| {
            field_name(c)
                .replace(['ă', 'â'], "a")
                .replace('î', "i")
                .replace(['ș', 'ş'], "s")
                .replace(['ț', 'ţ'], "t")
        })
        .collect();
    usual
        .iter()
        .find_map(|name| plain.iter().position(|c| c == name))
}

impl Ledger {
    /// Adds the lines of a file to an unvalidated document; `preview` adds nothing.
    pub fn import_lines(
        &mut self,
        actor: &Actor,
        document: i64,
        name: &str,
        bytes: &[u8],
        options: &DetailOptions,
        preview: bool,
    ) -> Result<DetailReport> {
        let table = read_table(name, bytes)?;
        let mut mapping = BTreeMap::new();
        let mut at = BTreeMap::new();
        for (field, usual) in FIELDS {
            let found = match options.mapping.get(field) {
                Some(column) => table.columns.iter().position(|c| c == column),
                None => matched_column(&table.columns, usual),
            };
            if let Some(found) = found {
                mapping.insert(field, table.columns[found].clone());
                at.insert(field, found);
            }
        }
        let mut report = DetailReport {
            columns: table.columns.clone(),
            fields: FIELDS.iter().map(|f| f.0).collect(),
            mapping,
            lines: 0,
            matched: 0,
            unmatched: Vec::new(),
        };
        let has = |field: &str| at.contains_key(field);
        // Without these the columns are asked for first.
        if !(has("name") || has("code") || has("barcode")) || !has("quantity") {
            return Ok(report);
        }
        let tx = self.write()?;
        let header = self.document(document)?;
        self.open_document(actor, &header)?;
        let currency = self.currency_of(document)?.is_some();
        let direction = header.header.direction;
        let items = self.items()?;
        // The articles are found by barcode or code, the first one of each. A name alone
        // binds nothing, as in the reference program.
        let mut by_barcode = HashMap::new();
        let mut by_code = HashMap::new();
        for item in &items {
            by_barcode
                .entry(item.barcode.to_ascii_lowercase())
                .or_insert(item);
            by_code
                .entry(item.code.to_ascii_lowercase())
                .or_insert(item);
        }
        let types = self.item_types()?;
        let activities = self.groups(GroupCategory::Activities)?;
        let tariffs = self.tariff_positions(document)?;
        if !currency {
            self.require_lei(document)?;
        }
        for (number, row) in table.rows.iter().enumerate() {
            let value = |field: &str| {
                at.get(field)
                    .and_then(|&i| row.get(i))
                    .map_or("", |v| v.trim())
            };
            let place = format!("Rândul {}", number + 2);
            fn parsed<T: std::str::FromStr>(
                text: &str,
                place: &str,
                field: &str,
            ) -> Result<Option<T>> {
                if text.is_empty() {
                    return Ok(None);
                }
                decimal_text(text).parse().map(Some).map_err(|_| {
                    bad(format!(
                        "{place}: valoarea „{text}” de la {field} nu este un număr"
                    ))
                })
            }
            if value("name").is_empty() && value("code").is_empty() && value("barcode").is_empty() {
                continue;
            }
            let Some(quantity) = parsed::<Quantity>(value("quantity"), &place, "cantitate")? else {
                continue;
            };
            let wanted = |field: &str| {
                Some(value(field))
                    .filter(|v| !v.is_empty())
                    .map(str::to_ascii_lowercase)
            };
            let article = wanted("barcode")
                .and_then(|w| by_barcode.get(&w))
                .or_else(|| wanted("code").and_then(|w| by_code.get(&w)))
                .copied();
            // Only an article of a type that this side uses. A blocked one is refused with its row
            // when the line is written.
            let article = article.filter(|a| {
                types.iter().any(|t| {
                    t.code == a.item_type
                        && match direction {
                            Direction::In => t.purchasable,
                            Direction::Out => t.sellable,
                        }
                })
            });
            let price = parsed::<Price>(value("price"), &place, "preț")?;
            let amount = parsed::<Money>(value("value"), &place, "valoare")?;
            // A file may give only the amount with VAT; the value follows from it.
            let total = match amount {
                Some(_) => None,
                None => parsed::<Money>(value("total"), &place, "total")?,
            };
            let mut line = NewLine {
                total,
                name: value("name").to_owned(),
                unit: value("unit").to_owned(),
                rate: parsed::<Percent>(value("rate").trim_end_matches('%'), &place, "cotă")?,
                quantity,
                price: price.unwrap_or_default(),
                value: amount,
                vat: parsed::<Money>(value("vat"), &place, "TVA")?,
                account: match value("account") {
                    "" => None,
                    text => Some(text.parse()?),
                },
                notes: value("notes").to_owned(),
                sale_price: parsed::<Price>(value("sale_price"), &place, "preț vânzare")?,
                deductibility: match value("deductibility") {
                    "I" => Deductibility::NonDeductible,
                    "N50" => Deductibility::Half,
                    _ => Deductibility::Full,
                },
                ..NewLine::default()
            };
            if price.is_none() && amount.is_none() && total.is_none() {
                return Err(bad(format!("{place}: lipsește prețul sau valoarea")));
            }
            match article {
                Some(article) => {
                    report.matched += 1;
                    let kind = types.iter().find(|t| t.code == article.item_type);
                    line.item_type = Some(article.item_type.clone());
                    line.item = Some(article.id);
                    if kind.is_some_and(|t| !t.unstocked) {
                        line.warehouse = options.warehouse;
                    }
                }
                None => {
                    report.unmatched.push(line.name.clone());
                    if line.account.is_none() {
                        line.account = options
                            .account
                            .as_deref()
                            .filter(|a| !a.is_empty())
                            .map(str::parse)
                            .transpose()?;
                    }
                    if line.account.is_none() {
                        return Err(bad(format!(
                            "{place}: articolul „{}” nu există. Alegeți un cont pentru \
                             articolele necunoscute",
                            line.name
                        )));
                    }
                }
            }
            let activity = match value("activity") {
                "" => None,
                text => Some(
                    activities
                        .iter()
                        .find(|a| {
                            a.code.eq_ignore_ascii_case(text)
                                || a.name.to_lowercase() == text.to_lowercase()
                        })
                        .map(|a| a.id)
                        .ok_or_else(|| {
                            bad(format!("{place}: activitatea {text} nu este definită"))
                        })?,
                ),
            };
            let named = |error: Error| match error {
                Error::Database(_) | Error::Io(_) => error,
                other => bad(format!("{place}: {other}")),
            };
            let written = if currency {
                let tariff = match value("tariff") {
                    "" => None,
                    code => Some(
                        tariffs
                            .iter()
                            .find(|t| t.code == code)
                            .map(|t| t.id)
                            .ok_or_else(|| {
                                bad(format!("{place}: poziția tarifară {code} nu este definită"))
                            })?,
                    ),
                };
                let new = NewFxLine {
                    line,
                    transport: parsed(value("transport"), &place, "transport")?,
                    duty: parsed(value("duty"), &place, "taxe vamale")?,
                    commission: parsed(value("commission"), &place, "comision")?,
                    excise: parsed(value("excise"), &place, "accize")?,
                    vat_base: parsed(value("vat_base"), &place, "bază TVA")?,
                    tariff,
                };
                self.write_fx_line(&tx, &header, None, &new, true)
                    .map_err(named)?
            } else {
                let made = self
                    .append_line(&tx, actor, &header, None, &line, Some(&line))
                    .map_err(named)?;
                self.follow_packaging(&tx, actor, document, &made)?;
                made.id
            };
            if activity.is_some() {
                self.put_line_activity(&tx, written, activity)?;
            }
            report.lines += 1;
        }
        if report.lines == 0 {
            return Err(bad("Fișierul nu are linii de importat"));
        }
        if currency {
            self.spread_tariffs(&tx, document)?;
        }
        if !preview {
            let detail = format!("{} {} linii", header.header.number, report.lines);
            log(&tx, actor, "import linii", &detail)?;
            tx.commit()?;
        }
        Ok(report)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn reads_the_first_sheet_of_a_workbook() {
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        archive.start_file("xl/sharedStrings.xml", options).unwrap();
        archive
            .write_all(
                b"<sst><si><t>Denumire</t></si><si><r><t>Cant</t></r><r><t>itate</t></r></si></sst>",
            )
            .unwrap();
        archive
            .start_file("xl/worksheets/sheet1.xml", options)
            .unwrap();
        archive
            .write_all(
                b"<worksheet><sheetData><row><c r=\"A1\" t=\"s\"><v>0</v></c>\
                  <c r=\"C1\" t=\"s\"><v>1</v></c></row><row><c r=\"A2\" t=\"inlineStr\">\
                  <is><t>Surub</t></is></c><c r=\"C2\"><v>33.299999999999997</v></c></row>\
                  </sheetData></worksheet>",
            )
            .unwrap();
        let bytes = archive.finish().unwrap().into_inner();
        let table = read_table("x.XLSX", &bytes).unwrap();
        assert_eq!(table.columns, ["Denumire", "", "Cantitate"]);
        assert_eq!(table.rows, [["Surub", "", "33.3"]]);
        assert_eq!(decimal_text("1.234,56"), "1234.56");
        assert_eq!(decimal_text("1,234.56"), "1234.56");
    }
}
