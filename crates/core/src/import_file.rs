//! Reads the files of an import: XML, DBF, CSV and spreadsheets. The files are untrusted: sizes,
//! depth and counts are limited, a DTD is refused and only the five XML entities and
//! character references are expanded.

use std::collections::BTreeMap;

use quick_xml::Reader;
use quick_xml::XmlVersion;
use quick_xml::escape::resolve_xml_entity;
use quick_xml::events::Event;

use crate::{Error, Result};

pub const FILE_LIMIT: usize = 5 * 1024 * 1024;
pub(crate) const RECORDS: usize = 20_000;
pub(crate) const LINES: usize = 5_000;
const ELEMENTS: usize = 400_000;
const DEPTH: usize = 8;
pub(crate) const TEXT: usize = 4_000;
pub(crate) const COLUMNS: usize = 255;
/// Cells of one file. Each takes many times the memory of its bytes in the file.
pub(crate) const CELLS: usize = 1_000_000;
/// All the fields that [`flat`] gives: a hundred thousand rows of thirty.
const ALL: usize = 3_000_000;
/// The longest text that [`flat`] looks at before it is cut, in bytes.
const LONGEST: usize = 1024 * 1024;
/// The longest name of a column, in characters.
const NAME: usize = 64;
/// The text of one file in memory. A small file can name one long text in many cells, and
/// every record carries the names of the columns.
const HELD: usize = 20 * 1024 * 1024;

/// Counts what a reader copies, and stops it at [`HELD`].
#[derive(Default)]
pub(crate) struct Held(usize);

impl Held {
    pub(crate) fn add(&mut self, bytes: usize) -> Result<()> {
        self.0 = self.0.saturating_add(bytes);
        if self.0 > HELD {
            Err(bad("Fișierul are prea multe date"))
        } else {
            Ok(())
        }
    }
}

/// The start of a text that fits in `limit` bytes.
pub(crate) fn cut(text: &str, limit: usize) -> &str {
    &text[..text.floor_char_boundary(limit)]
}

/// Short names, and not more cells than [`CELLS`] when every record has every column.
pub(crate) fn check_columns(columns: &[String], records: usize) -> Result<()> {
    if columns.iter().any(|c| c.chars().nth(NAME).is_some()) {
        return Err(bad(format!(
            "Numele unei coloane are peste {NAME} de caractere"
        )));
    }
    if records.saturating_mul(columns.len()) > CELLS {
        return Err(bad("Fișierul are prea multe câmpuri"));
    }
    Ok(())
}

/// The records of a table with these columns.
fn records(columns: &[String], rows: Vec<Vec<String>>) -> Result<Vec<Record>> {
    check_columns(columns, rows.len())?;
    let names: Vec<String> = columns.iter().map(|c| field_name(c)).collect();
    let named: usize = names.iter().map(String::len).sum();
    let mut held = Held::default();
    rows.into_iter()
        .map(|row| {
            held.add(named + row.iter().map(String::len).sum::<usize>())?;
            Ok(Record {
                fields: names.iter().cloned().zip(row).collect(),
                lines: Vec::new(),
            })
        })
        .collect()
}

/// The fields of one record by name, in small letters and without `_`.
pub type Fields = BTreeMap<String, String>;

#[derive(Debug, Default, Clone)]
pub struct Record {
    pub fields: Fields,
    /// The lines of an invoice.
    pub lines: Vec<Fields>,
}

#[derive(Debug, Default)]
pub struct FileData {
    /// The root element of an XML file, in small letters. Empty for DBF and CSV.
    pub root: String,
    /// The columns of a DBF or CSV file.
    pub columns: Vec<String>,
    pub records: Vec<Record>,
}

pub fn field_name(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '_' | ' ' | '.' | '-'))
        .flat_map(char::to_lowercase)
        .collect()
}

fn bad(text: impl Into<String>) -> Error {
    Error::Invalid(text.into())
}

/// UTF-8, or else the Windows code page for central Europe, which old programs write.
pub(crate) fn decode(bytes: &[u8]) -> String {
    const HIGH: &str = "€\u{81}‚\u{83}„…†‡\u{88}‰Š‹ŚŤŽŹ\u{90}‘’“”•–—\u{98}™š›śťžź\
        \u{a0}ˇ˘Ł¤Ą¦§¨©Ş«¬\u{ad}®Ż°±˛ł´µ¶·¸ąş»Ľ˝ľż\
        ŔÁÂĂÄĹĆÇČÉĘËĚÍÎĎĐŃŇÓÔŐÖ×ŘŮÚŰÜÝŢß\
        ŕáâăäĺćçčéęëěíîďđńňóôőö÷řůúűüýţ˙";
    match std::str::from_utf8(bytes) {
        Ok(text) => text.trim_start_matches('\u{feff}').to_owned(),
        Err(_) => {
            let high: Vec<char> = HIGH.chars().collect();
            bytes
                .iter()
                .map(|&b| match b.checked_sub(0x80) {
                    Some(at) => high.get(usize::from(at)).copied().unwrap_or('?'),
                    None => char::from(b),
                })
                .collect()
        }
    }
}

#[derive(Default)]
struct Node {
    name: String,
    text: String,
    children: Vec<Node>,
}

impl Node {
    fn push(&mut self, text: &str) -> Result<()> {
        if self.text.len() + text.len() > TEXT {
            return Err(bad(format!("Textul din <{}> este prea lung", self.name)));
        }
        self.text.push_str(text);
        Ok(())
    }

    fn fields(&self) -> impl Iterator<Item = (String, String)> {
        self.children
            .iter()
            .filter(|c| c.children.is_empty())
            .map(|c| (field_name(&c.name), c.text.trim().to_owned()))
    }

    fn child(&self, name: &str) -> impl Iterator<Item = &Node> {
        self.children
            .iter()
            .filter(move |c| c.name.eq_ignore_ascii_case(name))
    }
}

fn broken() -> Error {
    bad("Fișierul XML nu este corect format")
}

/// The characters that an event of a text stands for.
fn content(event: &Event<'_>) -> Result<String> {
    Ok(match event {
        Event::Text(part) => part.xml_content(XmlVersion::Implicit1_0).into_owned(),
        Event::CData(part) => part.xml_content(XmlVersion::Implicit1_0).into_owned(),
        Event::GeneralRef(entity) => match entity.resolve_char_ref().map_err(|_| broken())? {
            Some(c) => c.to_string(),
            None => resolve_xml_entity(entity)
                .ok_or_else(|| {
                    bad("Fișierul folosește entități XML proprii, care nu sunt acceptate")
                })?
                .to_owned(),
        },
        _ => String::new(),
    })
}

fn no_dtd() -> Error {
    bad("Fișierele XML cu DOCTYPE nu sunt acceptate")
}

/// The name of the root of an XML file and the records in it, one after the other, so that the
/// file can be larger than one that [`read_import`] takes. What stands deeper than the fields of a
/// record is left out, and a text that is too long is cut.
pub(crate) fn flat(bytes: &[u8], most: usize) -> Result<(String, Vec<Fields>)> {
    let text = decode(bytes);
    let mut reader = Reader::from_str(&text);
    let mut root = None;
    let mut rows = Vec::new();
    let mut row = Fields::new();
    let mut cells = 0;
    let (mut depth, mut name, mut value) = (0_usize, String::new(), String::new());
    loop {
        let event = reader.read_event().map_err(|_| broken())?;
        match &event {
            Event::Start(start) | Event::Empty(start) => {
                if start.name().as_ref().len() > NAME || row.len() > COLUMNS {
                    return Err(broken());
                }
                cells += usize::from(depth == 2);
                if cells > ALL {
                    return Err(bad("Fișierul are prea multe câmpuri"));
                }
                let own = field_name(start.name().as_ref());
                match depth {
                    0 if root.is_none() => root = Some(own),
                    0 => return Err(broken()),
                    1 => row.clear(),
                    2 => (name, value) = (own, String::new()),
                    _ => {}
                }
                if matches!(event, Event::Start(_)) {
                    depth += 1;
                } else if depth == 2 {
                    row.insert(std::mem::take(&mut name), String::new());
                }
            }
            Event::End(_) => {
                depth = depth.checked_sub(1).ok_or_else(broken)?;
                match depth {
                    2 => {
                        let value = cut(value.trim(), TEXT).to_owned();
                        row.insert(std::mem::take(&mut name), value);
                    }
                    1 if rows.len() == most => {
                        return Err(bad("Fișierul are prea multe înregistrări"));
                    }
                    1 => rows.push(std::mem::take(&mut row)),
                    _ => {}
                }
            }
            Event::Text(_) | Event::CData(_) | Event::GeneralRef(_) => {
                if event.len() > LONGEST {
                    return Err(bad("Un text din fișier este prea lung"));
                }
                if depth == 3 && value.len() <= 2 * TEXT {
                    value.push_str(&content(&event)?);
                }
            }
            Event::DocType(_) => return Err(no_dtd()),
            Event::Eof => break,
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) => {}
        }
    }
    if depth > 0 {
        return Err(broken());
    }
    Ok((root.ok_or_else(broken)?, rows))
}

fn tree(text: &str) -> Result<Node> {
    let mut reader = Reader::from_str(text);
    let mut open: Vec<Node> = vec![Node::default()];
    let mut count = 0;
    loop {
        let event = reader.read_event().map_err(|_| broken())?;
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(start) | Event::Empty(start) => {
                count += 1;
                if count > ELEMENTS || open.len() > DEPTH {
                    return Err(bad("Fișierul XML este prea mare sau prea adânc"));
                }
                let name = start.name().as_ref().to_owned();
                if name.len() > 64 {
                    return Err(broken());
                }
                let node = Node {
                    name,
                    ..Node::default()
                };
                if empty {
                    open.last_mut().ok_or_else(broken)?.children.push(node);
                } else {
                    open.push(node);
                }
            }
            Event::End(_) => {
                let node = open.pop().ok_or_else(broken)?;
                open.last_mut().ok_or_else(broken)?.children.push(node);
            }
            Event::Text(_) | Event::CData(_) | Event::GeneralRef(_) => {
                open.last_mut()
                    .ok_or_else(broken)?
                    .push(&content(&event)?)?;
            }
            Event::DocType(_) => {
                return Err(no_dtd());
            }
            Event::Eof => break,
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) => {}
        }
    }
    let document = open.pop().filter(|_| open.is_empty()).ok_or_else(broken)?;
    document.children.into_iter().next().ok_or_else(broken)
}

fn xml(bytes: &[u8]) -> Result<FileData> {
    let root = tree(&decode(bytes))?;
    let name = field_name(&root.name);
    let element = match name.as_str() {
        "facturi" => "Factura",
        "comenzi" => "Comanda",
        "incasari" | "plati" | "furnizori" | "clienti" | "articole" => "Linie",
        _ => return Err(bad(format!("Rădăcina <{}> nu este cunoscută", root.name))),
    };
    let mut records = Vec::new();
    for node in root.child(element) {
        let mut record = Record {
            fields: node.fields().collect(),
            lines: Vec::new(),
        };
        if element != "Linie" {
            record
                .fields
                .extend(node.child("Antet").flat_map(Node::fields));
            record.lines = node
                .child("Detalii")
                .flat_map(|d| d.child("Continut"))
                .flat_map(|c| c.child("Linie"))
                .map(|line| line.fields().collect())
                .collect();
            if record.lines.len() > LINES {
                return Err(bad("Un document are prea multe linii"));
            }
        }
        records.push(record);
        if records.len() > RECORDS {
            return Err(bad("Fișierul are prea multe înregistrări"));
        }
    }
    Ok(FileData {
        root: name,
        columns: Vec::new(),
        records,
    })
}

/// A table of dBase III and its relatives. Memo fields are not read.
fn dbf(bytes: &[u8]) -> Result<FileData> {
    let broken = || bad("Fișierul DBF este deteriorat sau nu este DBF");
    let number = |at: usize, width: usize| -> Result<usize> {
        let part = bytes.get(at..at + width).ok_or_else(broken)?;
        Ok(part.iter().rev().fold(0, |n, &b| n * 256 + usize::from(b)))
    };
    let count = number(4, 4)?;
    let header = number(8, 2)?;
    let length = number(10, 2)?;
    if count > RECORDS {
        return Err(bad("Fișierul are prea multe înregistrări"));
    }
    let mut columns = Vec::new();
    let mut width = 1;
    let mut at = 32;
    while *bytes.get(at).ok_or_else(broken)? != 0x0D {
        let field = bytes.get(at..at + 32).ok_or_else(broken)?;
        let name: Vec<u8> = field[..11]
            .iter()
            .copied()
            .take_while(|&b| b != 0)
            .collect();
        let size = usize::from(field[16]);
        if size == 0 {
            return Err(broken());
        }
        columns.push((decode(&name).trim().to_owned(), field[11], width, size));
        width += size;
        at += 32;
        if columns.len() > COLUMNS {
            return Err(broken());
        }
    }
    let all = count
        .checked_mul(length)
        .and_then(|n| n.checked_add(header));
    if columns.is_empty() || width > length || all.is_none_or(|n| n > bytes.len()) || header <= at {
        return Err(broken());
    }
    if count * columns.len() > CELLS {
        return Err(bad("Fișierul are prea multe câmpuri"));
    }
    let mut rows = Vec::new();
    for row in bytes[header..].chunks_exact(length).take(count) {
        // A star marks a deleted record.
        if row[0] == b'*' {
            continue;
        }
        let values = columns
            .iter()
            .map(|(_, kind, from, size)| {
                let text = decode(&row[*from..*from + *size]);
                let text = text.trim_matches([' ', '\0']);
                match kind {
                    b'D' if text.len() == 8 && text.is_ascii() => {
                        format!("{}-{}-{}", &text[..4], &text[4..6], &text[6..])
                    }
                    b'L' => match text {
                        "T" | "t" | "Y" | "y" => "Da".to_owned(),
                        _ => "Nu".to_owned(),
                    },
                    b'M' => String::new(),
                    _ => text.to_owned(),
                }
            })
            .collect();
        rows.push(values);
    }
    let columns: Vec<String> = columns.into_iter().map(|c| c.0).collect();
    Ok(FileData {
        root: String::new(),
        records: records(&columns, rows)?,
        columns,
    })
}

/// The rows of a CSV text at one separator, without the empty ones.
pub(crate) fn split(text: &str, separator: char, most: usize) -> Result<Vec<Vec<String>>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row = vec![String::new()];
    let mut quoted = false;
    let mut cells = 0;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let cell = row.last_mut().ok_or_else(|| bad("Fișier CSV greșit"))?;
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                push(cell, '"')?;
            }
            '"' if quoted => quoted = false,
            '"' if cell.is_empty() => quoted = true,
            '\r' if !quoted => {}
            '\n' if !quoted => {
                rows.push(std::mem::replace(&mut row, vec![String::new()]));
                if rows.len() > most {
                    return Err(bad("Fișierul are prea multe înregistrări"));
                }
            }
            c if c == separator && !quoted => {
                cells += 1;
                if cells > CELLS {
                    return Err(bad("Fișierul are prea multe câmpuri"));
                }
                if row.len() >= COLUMNS {
                    return Err(bad("Fișierul are prea multe coloane"));
                }
                row.push(String::new());
            }
            c => push(cell, c)?,
        }
    }
    if quoted {
        return Err(bad("Fișierul CSV are ghilimele neînchise"));
    }
    rows.push(row);
    rows.retain(|r| r.iter().any(|c| !c.trim().is_empty()));
    Ok(rows)
}

/// What the user says about a table of text or of a spreadsheet.
#[derive(Debug, Clone, Copy, Default)]
pub struct Layout {
    /// Between the cells of a CSV or TXT file; without one, the most frequent of `,` `;` and
    /// tab in the first line.
    pub separator: Option<char>,
    /// The first line is a record too, and the columns are "Coloana 1", "Coloana 2" and so on.
    pub unnamed: bool,
}

/// The rows with a line of names before them, when the file has none.
fn headed(mut rows: Vec<Vec<String>>, layout: Layout) -> Vec<Vec<String>> {
    if layout.unnamed {
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        rows.insert(0, (1..=width).map(|n| format!("Coloana {n}")).collect());
    }
    rows
}

/// A first line of names, then the records.
fn csv(bytes: &[u8], layout: Layout) -> Result<FileData> {
    let text = decode(bytes);
    let text = crate::platform_files::from_heading(&text);
    let first = text.lines().next().unwrap_or_default();
    let separator = layout.separator.unwrap_or_else(|| {
        [';', ',', '\t']
            .into_iter()
            .max_by_key(|&c| first.matches(c).count())
            .unwrap_or(',')
    });
    let mut rows = headed(split(text, separator, RECORDS + 1)?, layout).into_iter();
    let mut columns: Vec<String> = rows
        .next()
        .ok_or_else(|| bad("Fișierul este gol"))?
        .iter()
        .map(|c| c.trim().to_owned())
        .collect();
    crate::platform_files::shorten(&mut columns);
    let rows = rows
        .map(|row| row.into_iter().map(|v| v.trim().to_owned()).collect())
        .collect();
    Ok(FileData {
        root: String::new(),
        records: records(&columns, rows)?,
        columns,
    })
}

fn push(cell: &mut String, c: char) -> Result<()> {
    if cell.len() + c.len_utf8() > TEXT {
        return Err(bad("Un câmp este prea lung"));
    }
    cell.push(c);
    Ok(())
}

/// The rows of a spreadsheet, the first one with the names of the columns.
pub(crate) fn spreadsheet(mut rows: Vec<Vec<String>>) -> Result<FileData> {
    let data = rows.split_off(rows.len().min(1));
    let columns = rows.pop().unwrap_or_default();
    Ok(FileData {
        root: String::new(),
        records: records(&columns, data)?,
        columns,
    })
}

/// The format follows the extension of the name. The name is used for nothing else.
pub fn read(name: &str, bytes: &[u8]) -> Result<FileData> {
    read_laid(name, bytes, Layout::default())
}

/// `read` for a table whose layout the user chose.
pub fn read_laid(name: &str, bytes: &[u8], layout: Layout) -> Result<FileData> {
    if bytes.len() > FILE_LIMIT {
        return Err(bad("Fișierul depășește 5 MB"));
    }
    let extension = name.rsplit_once('.').map_or("", |(_, e)| e);
    match extension.to_ascii_lowercase().as_str() {
        "xml" => xml(bytes),
        "dbf" => dbf(bytes),
        "csv" | "txt" => csv(bytes, layout),
        "xlsx" => crate::sheet::xlsx(bytes).and_then(|rows| spreadsheet(headed(rows, layout))),
        "xls" => crate::sheet::xls(bytes).and_then(|rows| spreadsheet(headed(rows, layout))),
        _ => Err(bad(
            "Se pot importa fișiere XLSX, XLS, XML, DBF, CSV și TXT",
        )),
    }
}
