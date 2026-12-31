//! Spreadsheets: XLSX and XLS (BIFF8) read as rows of text, and XLSX written. The files
//! are untrusted: sizes and counts are limited and a damaged file is refused.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::io::{Cursor, Read, Write};

use chrono::{Days, NaiveDate};
use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;

use crate::import_file::{CELLS, Held, check_columns, cut};
use crate::{Error, Result};

const ROWS: usize = 20_000;
const COLUMNS: usize = 255;
const TEXT: usize = 4_000;
const PART: u64 = 20 * 1024 * 1024;
const STRINGS: usize = 200_000;

/// One cell of a written sheet.
#[derive(Clone)]
pub enum Cell {
    Text(String),
    Number(String),
}

/// The cells of the first sheet by row and column.
#[derive(Default)]
struct Cells {
    text: BTreeMap<(usize, usize), String>,
    held: Held,
}

fn broken() -> Error {
    Error::Invalid("Fișierul Excel este deteriorat sau are alt format".to_owned())
}

fn too_large() -> Error {
    Error::Invalid("Fișierul Excel este prea mare".to_owned())
}

fn put(cells: &mut Cells, row: usize, column: usize, text: &str) -> Result<()> {
    if row > ROWS || column >= COLUMNS || cells.text.len() >= CELLS {
        return Err(too_large());
    }
    // One shared text can fill many cells: cut before the copy, and count the copies.
    let text = cut(text.trim(), TEXT);
    if !text.is_empty() {
        cells.held.add(text.len())?;
        cells.text.insert((row, column), text.to_owned());
    }
    Ok(())
}

/// The first row holds the names. Reading stops at the first column without a name and at
/// the first empty row.
fn table(mut cells: Cells) -> Result<Vec<Vec<String>>> {
    let width = (0..COLUMNS)
        .take_while(|&c| cells.text.contains_key(&(0, c)))
        .count();
    let mut row_of = |row: usize| -> Vec<String> {
        (0..width)
            .map(|c| cells.text.remove(&(row, c)).unwrap_or_default())
            .collect()
    };
    if width == 0 {
        return Err(Error::Invalid(
            "Primul rând al foii trebuie să aibă numele coloanelor, din prima celulă".to_owned(),
        ));
    }
    let header = row_of(0);
    check_columns(&header, 0)?;
    let mut rows = vec![header];
    for row in 1..=ROWS {
        let values = row_of(row);
        if values.iter().all(String::is_empty) {
            break;
        }
        if rows.len() * width > CELLS {
            return Err(too_large());
        }
        rows.push(values);
    }
    Ok(rows)
}

/// A number as Excel stores it, without the noise of binary fractions.
fn number(value: f64) -> String {
    if !value.is_finite() {
        return String::new();
    }
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0" } else { text }.to_owned()
}

/// The day of a serial number of Excel, in the 1900 or the 1904 system.
fn date(serial: f64, from_1904: bool) -> Option<String> {
    let base = if from_1904 {
        NaiveDate::from_ymd_opt(1904, 1, 1)?
    } else {
        NaiveDate::from_ymd_opt(1899, 12, 30)?
    };
    if !(1.0..2_958_466.0).contains(&serial) {
        return None;
    }
    let day = base.checked_add_days(Days::new(serial as u64))?;
    Some(day.format("%Y-%m-%d").to_string())
}

/// Whether a number format shows a date: a built-in one, or letters of a date outside
/// quotes and brackets.
fn is_date_format(id: u32, code: Option<&str>) -> bool {
    if (14..=17).contains(&id) || id == 22 {
        return true;
    }
    let Some(code) = code else { return false };
    let mut quoted = false;
    let mut bracket = false;
    // Excel allows 255 characters in a format.
    for c in code.chars().take(255) {
        match c {
            '"' => quoted = !quoted,
            '[' => bracket = true,
            ']' => bracket = false,
            'd' | 'D' | 'y' | 'Y' if !quoted && !bracket => return true,
            _ => {}
        }
    }
    false
}

fn attribute(start: &BytesStart<'_>, name: &str) -> String {
    start
        .attributes()
        .flatten()
        .find(|a| a.key.as_ref() == name)
        .and_then(|a| {
            a.normalized_value(XmlVersion::Implicit1_0)
                .ok()
                .map(|v| v.into_owned())
        })
        .unwrap_or_default()
}

/// Calls `visit` with each start of an element, its text and its end. Names lose their
/// prefix. A DTD and own entities are refused.
fn walk(xml: &str, mut visit: impl FnMut(Part<'_>) -> Result<()>) -> Result<()> {
    let mut reader = Reader::from_str(xml.strip_prefix('\u{feff}').unwrap_or(xml));
    loop {
        match reader.read_event().map_err(|_| broken())? {
            Event::Start(start) => visit(Part::Start(&start))?,
            Event::Empty(start) => {
                visit(Part::Start(&start))?;
                visit(Part::End(start.local_name().as_ref()))?;
            }
            Event::End(end) => visit(Part::End(end.local_name().as_ref()))?,
            Event::Text(text) => visit(Part::Text(&text.xml10_content()))?,
            Event::CData(text) => visit(Part::Text(&text))?,
            Event::GeneralRef(reference) => {
                let text = match reference.resolve_char_ref().map_err(|_| broken())? {
                    Some(c) => c.to_string(),
                    None => quick_xml::escape::resolve_predefined_entity(&reference)
                        .ok_or_else(broken)?
                        .to_owned(),
                };
                visit(Part::Text(&text))?;
            }
            Event::DocType(_) => return Err(broken()),
            Event::Eof => return Ok(()),
            Event::Decl(_) | Event::PI(_) | Event::Comment(_) => {}
        }
    }
}

enum Part<'a> {
    Start(&'a BytesStart<'a>),
    Text(&'a str),
    End(&'a str),
}

type Archive<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

/// One part of the package, or nothing when it is not there.
fn part(archive: &mut Archive<'_>, name: &str) -> Result<Option<String>> {
    let Some(index) = archive.index_for_name(name) else {
        return Ok(None);
    };
    let entry = archive.by_index(index).map_err(|_| broken())?;
    // The declared size is not trusted: reading stops at the limit.
    let mut content = Vec::new();
    entry
        .take(PART + 1)
        .read_to_end(&mut content)
        .map_err(|_| broken())?;
    if content.len() as u64 > PART {
        return Err(too_large());
    }
    String::from_utf8(content).map(Some).map_err(|_| broken())
}

/// The path of the first sheet of the workbook.
fn first_sheet(archive: &mut Archive<'_>) -> Result<(String, bool)> {
    let workbook = part(archive, "xl/workbook.xml")?.ok_or_else(broken)?;
    let mut id = String::new();
    let mut from_1904 = false;
    walk(&workbook, |event| {
        if let Part::Start(start) = event {
            match start.local_name().as_ref() {
                "sheet" if id.is_empty() => {
                    id = start
                        .attributes()
                        .flatten()
                        .find(|a| a.key.local_name().as_ref() == "id")
                        .map(|a| String::from_utf8_lossy(a.value.as_bytes()).into_owned())
                        .unwrap_or_default();
                }
                "workbookPr" => {
                    from_1904 = matches!(attribute(start, "date1904").as_str(), "1" | "true");
                }
                _ => {}
            }
        }
        Ok(())
    })?;
    let links = part(archive, "xl/_rels/workbook.xml.rels")?.ok_or_else(broken)?;
    let mut target = String::new();
    walk(&links, |event| {
        if let Part::Start(start) = event
            && attribute(start, "Id") == id
        {
            target = attribute(start, "Target");
        }
        Ok(())
    })?;
    if target.is_empty() {
        return Err(broken());
    }
    let path = match target.strip_prefix('/') {
        Some(absolute) => absolute.to_owned(),
        None => format!("xl/{target}"),
    };
    Ok((path, from_1904))
}

fn shared_strings(archive: &mut Archive<'_>) -> Result<Vec<String>> {
    let Some(xml) = part(archive, "xl/sharedStrings.xml")? else {
        return Ok(Vec::new());
    };
    let mut strings = Vec::new();
    let (mut current, mut in_text, mut phonetic) = (String::new(), false, false);
    walk(&xml, |event| {
        match event {
            Part::Start(start) => match start.local_name().as_ref() {
                "t" => in_text = !phonetic,
                "rPh" => phonetic = true,
                _ => {}
            },
            Part::Text(text) if in_text => current.push_str(cut(text, TEXT - current.len())),
            Part::Text(_) => {}
            Part::End(name) => match name {
                "t" => in_text = false,
                "rPh" => phonetic = false,
                "si" => {
                    if strings.len() == STRINGS {
                        return Err(too_large());
                    }
                    strings.push(std::mem::take(&mut current));
                }
                _ => {}
            },
        }
        Ok(())
    })?;
    Ok(strings)
}

/// For each cell style, whether it shows a date.
fn date_styles(archive: &mut Archive<'_>) -> Result<Vec<bool>> {
    let Some(xml) = part(archive, "xl/styles.xml")? else {
        return Ok(Vec::new());
    };
    let mut codes = BTreeMap::new();
    let mut styles = Vec::new();
    let mut cells = false;
    walk(&xml, |event| {
        match event {
            Part::Start(start) => match start.local_name().as_ref() {
                "numFmt" => {
                    if let Ok(id) = attribute(start, "numFmtId").parse::<u32>() {
                        codes.insert(id, attribute(start, "formatCode"));
                    }
                }
                "cellXfs" => cells = true,
                "xf" if cells && styles.len() < 10_000 => {
                    styles.push(attribute(start, "numFmtId").parse().unwrap_or(0));
                }
                _ => {}
            },
            Part::End("cellXfs") => cells = false,
            _ => {}
        }
        Ok(())
    })?;
    Ok(styles
        .into_iter()
        .map(|id: u32| is_date_format(id, codes.get(&id).map(String::as_str)))
        .collect())
}

/// `C7` is column 2.
fn column_of(reference: &str) -> Option<usize> {
    let letters = reference.bytes().take_while(u8::is_ascii_uppercase);
    let mut column = 0_usize;
    for letter in letters.take(4) {
        column = column * 26 + usize::from(letter - b'A') + 1;
    }
    column.checked_sub(1)
}

pub(crate) fn xlsx(bytes: &[u8]) -> Result<Vec<Vec<String>>> {
    table(xlsx_cells(bytes)?)
}

pub(crate) fn xls(file: &[u8]) -> Result<Vec<Vec<String>>> {
    table(xls_cells(file)?)
}

/// Every row that has a cell, for a sheet with other text above its table.
pub(crate) fn grid(bytes: &[u8], old: bool) -> Result<Vec<Vec<String>>> {
    let cells = if old {
        xls_cells(bytes)?
    } else {
        xlsx_cells(bytes)?
    };
    let mut rows: Vec<Vec<String>> = Vec::new();
    let (mut last, mut size) = (None, 0_usize);
    for ((row, column), text) in cells.text {
        if last != Some(row) {
            rows.push(Vec::new());
            last = Some(row);
        }
        if let Some(values) = rows.last_mut() {
            // The cells come in the order of their columns; the gaps are filled.
            size += column + 1 - values.len();
            if size > CELLS {
                return Err(too_large());
            }
            values.resize(column, String::new());
            values.push(text);
        }
    }
    Ok(rows)
}

fn xlsx_cells(bytes: &[u8]) -> Result<Cells> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| broken())?;
    if archive.len() > 2_000 {
        return Err(too_large());
    }
    let (path, from_1904) = first_sheet(&mut archive)?;
    let strings = shared_strings(&mut archive)?;
    let dates = date_styles(&mut archive)?;
    let sheet = part(&mut archive, &path)?.ok_or_else(broken)?;
    let mut cells = Cells::default();
    let (mut row, mut column) = (0_usize, 0_usize);
    let (mut next_row, mut next_column) = (0_usize, 0_usize);
    let (mut kind, mut style) = (String::new(), 0_usize);
    let (mut value, mut in_value) = (String::new(), false);
    walk(&sheet, |event| {
        match event {
            Part::Start(start) => match start.local_name().as_ref() {
                "row" => {
                    row = attribute(start, "r")
                        .parse::<usize>()
                        .ok()
                        .and_then(|r| r.checked_sub(1))
                        .unwrap_or(next_row);
                    next_row = row.saturating_add(1);
                    next_column = 0;
                }
                "c" => {
                    column = column_of(&attribute(start, "r")).unwrap_or(next_column);
                    next_column = column.saturating_add(1);
                    kind = attribute(start, "t");
                    style = attribute(start, "s").parse().unwrap_or(0);
                    value.clear();
                }
                "v" | "t" => in_value = true,
                _ => {}
            },
            Part::Text(text) if in_value => value.push_str(cut(text, TEXT - value.len())),
            Part::Text(_) => {}
            Part::End(name) => match name {
                "v" | "t" => in_value = false,
                "c" => {
                    let text = match kind.as_str() {
                        "s" => value
                            .parse::<usize>()
                            .ok()
                            .and_then(|i| strings.get(i))
                            .map(|s| Cow::Borrowed(s.as_str()))
                            .ok_or_else(broken)?,
                        "str" | "inlineStr" | "b" | "e" => Cow::Borrowed(value.as_str()),
                        _ => match value.parse::<f64>() {
                            Ok(n) if dates.get(style) == Some(&true) => {
                                Cow::Owned(date(n, from_1904).unwrap_or_else(|| number(n)))
                            }
                            Ok(n) => Cow::Owned(number(n)),
                            Err(_) => Cow::Borrowed(value.as_str()),
                        },
                    };
                    put(&mut cells, row, column, &text)?;
                }
                _ => {}
            },
        }
        Ok(())
    })?;
    Ok(cells)
}

fn bytes_at(data: &[u8], at: usize, len: usize) -> Result<&[u8]> {
    at.checked_add(len)
        .and_then(|end| data.get(at..end))
        .ok_or_else(broken)
}

fn u16_at(data: &[u8], at: usize) -> Result<u16> {
    let b = bytes_at(data, at, 2)?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(data: &[u8], at: usize) -> Result<u32> {
    let b = bytes_at(data, at, 4)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn f64_at(data: &[u8], at: usize) -> Result<f64> {
    let mut b = [0; 8];
    b.copy_from_slice(bytes_at(data, at, 8)?);
    Ok(f64::from_le_bytes(b))
}

/// The end of a chain of sectors, and the largest ordinary sector number.
const LAST: u32 = 0xFFFF_FFFA;

/// The sectors of one chain of a compound file.
fn chain(table: &[u32], mut at: u32) -> Result<Vec<u32>> {
    let mut sectors = Vec::new();
    while at < LAST {
        // A chain longer than the file has sectors goes round.
        if sectors.len() > table.len() {
            return Err(broken());
        }
        sectors.push(at);
        at = *table.get(at as usize).ok_or_else(broken)?;
    }
    Ok(sectors)
}

/// The workbook stream of a compound file.
fn workbook(file: &[u8]) -> Result<Vec<u8>> {
    if !file.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) {
        return Err(broken());
    }
    let shift = u16_at(file, 30)?;
    if shift != 9 && shift != 12 {
        return Err(broken());
    }
    let size = 1_usize << shift;
    let sector = |n: u32| {
        let at = (n as usize + 1).checked_mul(size).ok_or_else(broken)?;
        // The last sector of some writers is short.
        file.get(at..file.len().min(at + size)).ok_or_else(broken)
    };
    let limit = file.len() / size + 1;
    let mut fat_sectors = Vec::new();
    for i in 0..109 {
        fat_sectors.push(u32_at(file, 76 + 4 * i)?);
    }
    let mut more = u32_at(file, 68)?;
    let mut seen = HashSet::new();
    while more < LAST {
        if !seen.insert(more) || seen.len() > limit {
            return Err(broken());
        }
        let data = sector(more)?;
        for i in 0..size / 4 - 1 {
            fat_sectors.push(u32_at(data, 4 * i)?);
        }
        more = u32_at(data, size - 4)?;
    }
    let mut table = Vec::new();
    for &n in fat_sectors.iter().filter(|&&n| n < LAST) {
        let data = sector(n)?;
        for i in 0..data.len() / 4 {
            table.push(u32_at(data, 4 * i)?);
        }
        if table.len() > limit + size {
            return Err(broken());
        }
    }
    let stream = |start: u32| -> Result<Vec<u8>> {
        let mut data = Vec::new();
        for n in chain(&table, start)? {
            data.extend_from_slice(sector(n)?);
            if data.len() > file.len() + size {
                return Err(broken());
            }
        }
        Ok(data)
    };
    let directory = stream(u32_at(file, 48)?)?;
    let entry = |wanted: &[&str]| {
        directory.as_chunks::<128>().0.iter().find_map(|e| {
            let length = usize::from(u16::from_le_bytes([e[64], e[65]])).min(64);
            let units: Vec<u16> = e[..length.saturating_sub(2)]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| u16::from_le_bytes(*p))
                .collect();
            let name = String::from_utf16_lossy(&units);
            (e[66] != 0 && wanted.contains(&name.as_str())).then(|| {
                let start = u32::from_le_bytes([e[116], e[117], e[118], e[119]]);
                let size = u32::from_le_bytes([e[120], e[121], e[122], e[123]]);
                (start, size as usize)
            })
        })
    };
    let (start, length) = entry(&["Workbook", "Book"]).ok_or_else(broken)?;
    if length > file.len() {
        return Err(broken());
    }
    let cutoff = u32_at(file, 56)? as usize;
    let mut data = if length < cutoff {
        // A short stream lives in pieces of 64 bytes inside the stream of the root.
        let (root, _) = entry(&["Root Entry"]).ok_or_else(broken)?;
        let pieces = stream(root)?;
        let mut small = Vec::new();
        for n in chain(&table, u32_at(file, 60)?)? {
            let data = sector(n)?;
            for i in 0..data.len() / 4 {
                small.push(u32_at(data, 4 * i)?);
            }
        }
        let mut data = Vec::new();
        for n in chain(&small, start)? {
            data.extend_from_slice(bytes_at(&pieces, n as usize * 64, 64)?);
        }
        data
    } else {
        stream(start)?
    };
    if data.len() < length {
        return Err(broken());
    }
    data.truncate(length);
    Ok(data)
}

/// The records of a BIFF stream from `at`, as type and content.
fn records(data: &[u8], mut at: usize) -> impl Iterator<Item = (u16, &[u8])> {
    std::iter::from_fn(move || {
        let kind = u16_at(data, at).ok()?;
        let length = usize::from(u16_at(data, at + 2).ok()?);
        let content = bytes_at(data, at + 4, length).ok()?;
        at += 4 + length;
        Some((kind, content))
    })
}

/// Reads across a record and the records that continue it.
struct Continued<'a> {
    parts: Vec<&'a [u8]>,
    part: usize,
    at: usize,
}

impl Continued<'_> {
    fn left(&self) -> usize {
        self.parts.get(self.part).map_or(0, |p| p.len() - self.at)
    }

    fn byte(&mut self) -> Result<u8> {
        while self.left() == 0 {
            if self.part >= self.parts.len() {
                return Err(broken());
            }
            self.part += 1;
            self.at = 0;
        }
        let byte = self.parts[self.part][self.at];
        self.at += 1;
        Ok(byte)
    }

    fn word(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes([self.byte()?, self.byte()?]))
    }

    fn long(&mut self) -> Result<u32> {
        Ok(u32::from(self.word()?) | u32::from(self.word()?) << 16)
    }

    fn skip(&mut self, count: usize) -> Result<()> {
        for _ in 0..count {
            self.byte()?;
        }
        Ok(())
    }

    /// A string whose characters may go on in the next record, which starts with its own
    /// width flag.
    fn string(&mut self) -> Result<String> {
        let count = usize::from(self.word()?);
        let flags = self.byte()?;
        let runs = if flags & 8 != 0 { self.word()? } else { 0 };
        let extra = if flags & 4 != 0 { self.long()? } else { 0 };
        let mut wide = flags & 1 != 0;
        let mut units = Vec::with_capacity(count.min(TEXT));
        for _ in 0..count {
            if self.left() == 0 {
                wide = self.byte()? & 1 != 0;
            }
            let unit = if wide {
                self.word()?
            } else {
                u16::from(self.byte()?)
            };
            if units.len() < TEXT {
                units.push(unit);
            }
        }
        self.skip(usize::from(runs) * 4 + extra as usize)?;
        Ok(String::from_utf16_lossy(&units))
    }
}

/// A number packed in 30 bits, as an integer or the top of a double.
fn rk(value: u32) -> f64 {
    let number = if value & 2 != 0 {
        f64::from((value as i32) >> 2)
    } else {
        f64::from_bits(u64::from(value & 0xFFFF_FFFC) << 32)
    };
    if value & 1 != 0 {
        number / 100.0
    } else {
        number
    }
}

fn xls_cells(file: &[u8]) -> Result<Cells> {
    let data = workbook(file)?;
    let mut strings = Vec::new();
    let mut formats = BTreeMap::new();
    let mut styles: Vec<u32> = Vec::new();
    let mut from_1904 = false;
    let mut sheet = None;
    let mut globals = records(&data, 0).peekable();
    let Some((0x0809, start)) = globals.next() else {
        return Err(broken());
    };
    if u16_at(start, 0)? != 0x0600 {
        return Err(Error::Invalid(
            "Fișierul XLS este de o versiune veche. Salvați-l ca XLSX".to_owned(),
        ));
    }
    while let Some((kind, content)) = globals.next() {
        match kind {
            0x000A => break,
            0x002F => {
                return Err(Error::Invalid(
                    "Fișierul este protejat cu parolă".to_owned(),
                ));
            }
            0x0022 => from_1904 = u16_at(content, 0)? == 1,
            0x041E => {
                let mut reader = Continued {
                    parts: vec![content],
                    part: 0,
                    at: 2,
                };
                formats.insert(u32::from(u16_at(content, 0)?), reader.string()?);
            }
            0x00E0 => styles.push(u32::from(u16_at(content, 2)?)),
            // The first sheet of cells, not a chart or a macro sheet.
            0x0085 if sheet.is_none() && content.get(5) == Some(&0) => {
                sheet = Some(u32_at(content, 0)? as usize);
            }
            0x00FC => {
                let mut parts = vec![content];
                while let Some(&(0x003C, more)) = globals.peek() {
                    parts.push(more);
                    globals.next();
                }
                let unique = u32_at(content, 4)? as usize;
                if unique > STRINGS {
                    return Err(too_large());
                }
                let mut reader = Continued {
                    parts,
                    part: 0,
                    at: 8,
                };
                for _ in 0..unique {
                    strings.push(reader.string()?);
                }
            }
            _ => {}
        }
    }
    let shown = |value: f64, style: u16| -> String {
        let id = styles.get(usize::from(style)).copied().unwrap_or(0);
        if is_date_format(id, formats.get(&id).map(String::as_str))
            && let Some(day) = date(value, from_1904)
        {
            return day;
        }
        number(value)
    };
    let mut cells = Cells::default();
    // The cell of a formula whose text result follows in its own record.
    let mut waiting = None;
    for (kind, content) in records(&data, sheet.ok_or_else(broken)?).skip(1) {
        let place = || -> Result<(usize, usize, u16)> {
            Ok((
                usize::from(u16_at(content, 0)?),
                usize::from(u16_at(content, 2)?),
                u16_at(content, 4)?,
            ))
        };
        let text_at = |at: usize| {
            Continued {
                parts: vec![content],
                part: 0,
                at,
            }
            .string()
        };
        match kind {
            0x000A => break,
            0x00FD => {
                let (row, column, _) = place()?;
                let index = u32_at(content, 6)? as usize;
                put(
                    &mut cells,
                    row,
                    column,
                    strings.get(index).ok_or_else(broken)?,
                )?;
            }
            0x0203 => {
                let (row, column, style) = place()?;
                put(&mut cells, row, column, &shown(f64_at(content, 6)?, style))?;
            }
            0x027E => {
                let (row, column, style) = place()?;
                let value = rk(u32_at(content, 6)?);
                put(&mut cells, row, column, &shown(value, style))?;
            }
            0x00BD => {
                let row = usize::from(u16_at(content, 0)?);
                let first = usize::from(u16_at(content, 2)?);
                for i in 0..content.len().saturating_sub(6) / 6 {
                    let style = u16_at(content, 4 + 6 * i)?;
                    let value = rk(u32_at(content, 6 + 6 * i)?);
                    put(&mut cells, row, first + i, &shown(value, style))?;
                }
            }
            0x0204 => {
                let (row, column, _) = place()?;
                put(&mut cells, row, column, &text_at(6)?)?;
            }
            0x0006 => {
                let (row, column, style) = place()?;
                if u16_at(content, 12)? != 0xFFFF {
                    put(&mut cells, row, column, &shown(f64_at(content, 6)?, style))?;
                } else if content.get(6) == Some(&0) {
                    waiting = Some((row, column));
                }
            }
            0x0207 => {
                if let Some((row, column)) = waiting.take() {
                    put(&mut cells, row, column, &text_at(0)?)?;
                }
            }
            _ => {}
        }
    }
    Ok(cells)
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if c < ' ' || matches!(c, '\u{fffe}' | '\u{ffff}') => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn reference(row: usize, mut column: usize) -> String {
    let mut letters = Vec::new();
    loop {
        letters.push(char::from(b'A' + (column % 26) as u8));
        if column < 26 {
            break;
        }
        column = column / 26 - 1;
    }
    letters.iter().rev().collect::<String>() + &(row + 1).to_string()
}

/// A workbook with one sheet of these rows.
pub fn write_xlsx(name: &str, rows: &[Vec<Cell>]) -> Result<Vec<u8>> {
    const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
    const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    const LINKS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    const KIND: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    let mut sheet = format!("{HEAD}<worksheet xmlns=\"{MAIN}\"><sheetData>");
    for (at, row) in rows.iter().enumerate() {
        sheet.push_str(&format!("<row r=\"{}\">", at + 1));
        for (column, cell) in row.iter().enumerate() {
            let place = reference(at, column);
            match cell {
                Cell::Text(text) => sheet.push_str(&format!(
                    "<c r=\"{place}\" t=\"inlineStr\"><is><t>{}</t></is></c>",
                    escape(text)
                )),
                Cell::Number(value) => {
                    sheet.push_str(&format!("<c r=\"{place}\"><v>{}</v></c>", escape(value)))
                }
            }
        }
        sheet.push_str("</row>");
    }
    sheet.push_str("</sheetData></worksheet>");
    let types = format!(
        "{HEAD}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" \
         ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         <Override PartName=\"/xl/workbook.xml\" ContentType=\"{KIND}.sheet.main+xml\"/>\
         <Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"{KIND}.worksheet+xml\"/>\
         </Types>"
    );
    let root = format!(
        "{HEAD}<Relationships xmlns=\"{PACKAGE}\"><Relationship Id=\"rId1\" \
         Type=\"{LINKS}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"
    );
    let workbook = format!(
        "{HEAD}<workbook xmlns=\"{MAIN}\" xmlns:r=\"{LINKS}\"><sheets>\
         <sheet name=\"{}\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>",
        escape(name)
    );
    let parts = format!(
        "{HEAD}<Relationships xmlns=\"{PACKAGE}\"><Relationship Id=\"rId1\" \
         Type=\"{LINKS}/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>"
    );
    let failed = || Error::Refused("Fișierul Excel nu poate fi scris");
    let mut out = Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut out);
    let options = zip::write::SimpleFileOptions::default();
    for (path, content) in [
        ("[Content_Types].xml", &types),
        ("_rels/.rels", &root),
        ("xl/workbook.xml", &workbook),
        ("xl/_rels/workbook.xml.rels", &parts),
        ("xl/worksheets/sheet1.xml", &sheet),
    ] {
        zip.start_file(path, options).map_err(|_| failed())?;
        zip.write_all(content.as_bytes())?;
    }
    zip.finish().map_err(|_| failed())?;
    Ok(out.into_inner())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn text(value: &str) -> Cell {
        Cell::Text(value.to_owned())
    }

    #[test]
    fn written_sheets_are_read_back_up_to_the_first_gap() {
        let rows = vec![
            vec![
                text("cod"),
                text("denumire"),
                text("pret"),
                text(""),
                text("x"),
            ],
            vec![text("1"), text("Ană & <co>"), Cell::Number("12.50".into())],
            vec![],
            vec![text("2"), text("după rândul gol")],
        ];
        let file = write_xlsx("Stoc", &rows).unwrap();
        assert_eq!(
            xlsx(&file).unwrap(),
            [
                vec!["cod", "denumire", "pret"],
                vec!["1", "Ană & <co>", "12.5"]
            ]
        );
    }

    #[test]
    fn damaged_files_are_refused() {
        for bytes in [&b""[..], b"PK\x03\x04junk", &[0xD0, 0xCF, 0x11, 0xE0]] {
            assert!(xlsx(bytes).is_err());
            assert!(xls(bytes).is_err());
        }
        let mut header = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
        header.resize(512, 0);
        header[30] = 9;
        assert!(xls(&header).is_err());
    }

    fn record(kind: u16, content: &[u8]) -> Vec<u8> {
        let mut out = kind.to_le_bytes().to_vec();
        out.extend((content.len() as u16).to_le_bytes());
        out.extend(content);
        out
    }

    fn cell(row: u16, column: u16, style: u16, rest: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        for part in [row, column, style] {
            out.extend(part.to_le_bytes());
        }
        out.extend(rest);
        out
    }

    /// A workbook stream of BIFF8 with the record kinds that the reader knows. The shared
    /// string "cantitate" goes on in a continuation record.
    fn biff() -> Vec<u8> {
        let bof = |kind: u16| {
            let mut content = 0x0600_u16.to_le_bytes().to_vec();
            content.extend(kind.to_le_bytes());
            content.resize(16, 0);
            record(0x0809, &content)
        };
        let xf = |format: u16| {
            let mut content = vec![0, 0];
            content.extend(format.to_le_bytes());
            content.resize(20, 0);
            record(0x00E0, &content)
        };
        let mut globals = bof(5);
        let mut format = 164_u16.to_le_bytes().to_vec();
        format.extend([10, 0, 0]);
        format.extend(b"dd.mm.yyyy");
        globals.extend(record(0x041E, &format));
        globals.extend(xf(0));
        globals.extend(xf(164));
        let mut sst = 3_u32.to_le_bytes().to_vec();
        sst.extend(3_u32.to_le_bytes());
        for text in ["cod", "pret"] {
            sst.extend((text.len() as u16).to_le_bytes());
            sst.push(0);
            sst.extend(text.as_bytes());
        }
        sst.extend([9, 0, 0]);
        sst.extend(b"cant");
        let more = [&[0_u8][..], b"itate"].concat();
        let sheets_at = |length: usize| {
            let mut content = (length as u32).to_le_bytes().to_vec();
            content.extend([0, 0, 1, 0, b'S']);
            record(0x0085, &content)
        };
        let mut tail = record(0x00FC, &sst);
        tail.extend(record(0x003C, &more));
        tail.extend(record(0x000A, &[]));
        let start = globals.len() + sheets_at(0).len() + tail.len();
        globals.extend(sheets_at(start));
        globals.extend(tail);
        let mut sheet = bof(0x10);
        for (column, index) in [(0_u16, 0_u32), (1, 1), (2, 2)] {
            sheet.extend(record(0x00FD, &cell(0, column, 0, &index.to_le_bytes())));
        }
        let mut header = cell(0, 3, 0, &[4, 0, 0]);
        header.extend(b"data");
        sheet.extend(record(0x0204, &header));
        sheet.extend(record(
            0x027E,
            &cell(1, 0, 0, &((7_u32 << 2) | 2).to_le_bytes()),
        ));
        sheet.extend(record(0x0203, &cell(1, 1, 0, &2.5_f64.to_le_bytes())));
        // Columns 2 and 3 of the second row: a number and a date in one record.
        let mut several = vec![1, 0, 2, 0];
        for (style, value) in [(0_u16, 40_u32), (1, 46_023)] {
            several.extend(style.to_le_bytes());
            several.extend(((value << 2) | 2).to_le_bytes());
        }
        several.extend([3, 0]);
        sheet.extend(record(0x00BD, &several));
        let mut number = cell(2, 0, 0, &8.0_f64.to_le_bytes());
        number.extend([0; 6]);
        sheet.extend(record(0x0006, &number));
        let mut text = cell(2, 1, 0, &[0, 0, 0, 0, 0, 0, 0xFF, 0xFF]);
        text.extend([0; 6]);
        sheet.extend(record(0x0006, &text));
        sheet.extend(record(0x0207, &[2, 0, 0, b'o', b'k']));
        sheet.extend(record(0x000A, &[]));
        globals.extend(sheet);
        globals
    }

    /// A compound file of 512-byte sectors that holds the stream as `Workbook`: inside
    /// the mini stream when it is short.
    fn compound(stream: &[u8]) -> Vec<u8> {
        const END: u32 = 0xFFFF_FFFE;
        let short = stream.len() < 4096;
        let sectors = stream.len().div_ceil(512);
        // Sector 0 is the FAT, 1 the directory, 2 the mini FAT, then the data.
        let mut fat = vec![0xFFFF_FFFD_u32, END, END];
        for at in 0..sectors {
            fat.push(if at + 1 == sectors {
                END
            } else {
                (at + 4) as u32
            });
        }
        fat.resize(128, 0xFFFF_FFFF);
        let entry = |name: &str, kind: u8, start: u32, size: usize| {
            let mut out: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let length = out.len() as u16 + 2;
            out.resize(64, 0);
            out.extend(length.to_le_bytes());
            out.push(kind);
            out.resize(116, 0);
            out.extend(start.to_le_bytes());
            out.extend((size as u32).to_le_bytes());
            out.resize(128, 0);
            out
        };
        let mut directory = if short {
            let mut all = entry("Root Entry", 5, 3, sectors * 512);
            all.extend(entry("Workbook", 2, 0, stream.len()));
            all
        } else {
            let mut all = entry("Root Entry", 5, END, 0);
            all.extend(entry("Workbook", 2, 3, stream.len()));
            all
        };
        directory.resize(512, 0);
        let pieces = stream.len().div_ceil(64);
        let mut mini: Vec<u32> = (0..pieces)
            .map(|at| {
                if at + 1 == pieces {
                    END
                } else {
                    (at + 1) as u32
                }
            })
            .collect();
        mini.resize(128, 0xFFFF_FFFF);
        let mut header = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
        header.resize(30, 0);
        header.extend(9_u16.to_le_bytes());
        header.resize(48, 0);
        header.extend(1_u32.to_le_bytes());
        header.resize(56, 0);
        header.extend(4096_u32.to_le_bytes());
        header.extend(2_u32.to_le_bytes());
        header.extend(1_u32.to_le_bytes());
        header.extend(END.to_le_bytes());
        header.resize(76, 0);
        header.extend(0_u32.to_le_bytes());
        header.resize(512, 0xFF);
        let mut file = header;
        file.extend(fat.iter().flat_map(|n| n.to_le_bytes()));
        file.extend(directory);
        file.extend(mini.iter().flat_map(|n| n.to_le_bytes()));
        let mut data = stream.to_vec();
        data.resize(sectors * 512, 0);
        file.extend(data);
        file
    }

    #[test]
    fn an_old_workbook_is_read_from_both_kinds_of_streams() {
        let expected = [
            vec!["cod", "pret", "cantitate", "data"],
            vec!["7", "2.5", "40", "2026-01-01"],
            vec!["8", "ok", "", ""],
        ];
        let stream = biff();
        assert!(stream.len() < 4096);
        assert_eq!(xls(&compound(&stream)).unwrap(), expected);
        let mut long = stream;
        long.resize(5_000, 0);
        assert_eq!(xls(&compound(&long)).unwrap(), expected);
    }

    #[test]
    fn dates_and_numbers_of_excel() {
        assert_eq!(date(46_022.0, false).as_deref(), Some("2025-12-31"));
        assert_eq!(number(0.1 + 0.2), "0.3");
        assert_eq!(number(5_940_000_000_820.0), "5940000000820");
        assert!(is_date_format(164, Some("dd/mm/yyyy")));
        assert!(!is_date_format(164, Some("#,##0.00 \"mdy\"")));
        assert_eq!(reference(0, 27), "AB1");
        assert_eq!(column_of("AB7"), Some(27));
        // 1234 as an integer with a hundredth flag, and 1.5 as the top of a double.
        assert!((rk((1234 << 2) | 3) - 12.34).abs() < 1e-9);
        assert!((rk(0x3FF8_0000) - 1.5).abs() < 1e-9);
    }
}
