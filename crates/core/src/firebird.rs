//! Reads the tables of a Firebird 3 database file without Firebird: no server, no password and
//! no write. The layout is the published one of the Firebird sources (`src/jrd/ods.h`, on-disk
//! structure 12). Only committed rows are given. What the database stores as code, its
//! procedures and triggers, is not read.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use chrono::{Days, NaiveDate, NaiveDateTime, NaiveTime};

use crate::{Error, Result};

const HEADER_PAGE: u8 = 1;
const TRANSACTIONS_PAGE: u8 = 3;
const POINTER_PAGE: u8 = 4;
const DATA_PAGE: u8 = 5;
const BLOB_PAGE: u8 = 8;
/// On-disk structure 12, with the flag that tells Firebird from InterBase.
const STRUCTURE: u16 = 0x8000 | 12;
const ENCRYPTED: u16 = 0x4 | 0x8;
const COMMITTED: u8 = 3;

/// Record flags: deleted, an older version, a further part, continued, a blob, and an older
/// version that is kept as differences.
const DELETED: u16 = 1;
const OLDER: u16 = 2;
const FRAGMENT: u16 = 4;
const CONTINUED: u16 = 8;
const BLOB: u16 = 16;
const DELTA: u16 = 32;
const LONG_TRANSACTION: u16 = 1024;
/// The same bit as `DELTA`, for a blob without segments.
const STREAM: u16 = 32;

/// No record of SAGA C comes near this; a damaged length does.
const RECORD_LIMIT: usize = 1 << 20;
const BLOB_LIMIT: usize = 64 << 20;
/// A chain of versions or fragments that is longer goes in circles.
const CHAIN_LIMIT: usize = 100_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Text(String),
    /// A whole number and the power of ten it is multiplied with: 12.50 is (1250, -2).
    Number(i64, i8),
    Real(f64),
    Date(NaiveDate),
    Time(NaiveTime),
    Moment(NaiveDateTime),
    Bool(bool),
    Blob(BlobId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlobId {
    relation: u16,
    number: u64,
}

#[derive(Debug, Clone, Copy)]
struct Field {
    kind: u8,
    scale: i8,
    length: usize,
    sub_type: i16,
    offset: usize,
}

/// A table with the names of its columns, in the order of their numbers.
#[derive(Debug, Clone)]
pub struct Table {
    /// The number that the pages of the table carry.
    pub id: u16,
    pub name: String,
    /// The name of a column and its number in the records.
    pub columns: Vec<(String, usize)>,
}

pub struct Row {
    pub values: Vec<Value>,
}

pub struct Database {
    file: RefCell<File>,
    pages: u32,
    page_size: usize,
    /// The pointer pages of each table, and the pages with the state of the transactions.
    pointers: HashMap<u16, Vec<u32>>,
    transactions: Vec<Vec<u8>>,
    /// The layouts of the records of each table, by format number.
    formats: HashMap<(u16, u8), Vec<Field>>,
    tables: BTreeMap<String, Table>,
    /// The data pages of a table by their sequence, for its blobs.
    sequences: RefCell<HashMap<u16, HashMap<u32, u32>>>,
}

fn damaged(what: &str) -> Error {
    Error::Invalid(format!("Fișierul bazei de date este deteriorat ({what})"))
}

fn u16_at(bytes: &[u8], at: usize) -> Result<u16> {
    match bytes.get(at..at + 2) {
        Some(b) => Ok(u16::from_le_bytes([b[0], b[1]])),
        None => Err(damaged("pagină scurtă")),
    }
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32> {
    match bytes.get(at..at + 4) {
        Some(b) => Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
        None => Err(damaged("pagină scurtă")),
    }
}

fn i64_at(bytes: &[u8], at: usize) -> Result<i64> {
    let slice = bytes.get(at..at + 8).ok_or_else(|| damaged("rând scurt"))?;
    let mut eight = [0; 8];
    eight.copy_from_slice(slice);
    Ok(i64::from_le_bytes(eight))
}

/// Undoes the compression of a record: a count above zero is followed by that many bytes, one
/// below zero by a byte to repeat.
fn expand(packed: &[u8], out: &mut Vec<u8>) -> Result<()> {
    let mut at = 0;
    while let Some(&control) = packed.get(at) {
        at += 1;
        let count = i8::from_le_bytes([control]);
        let size = usize::from(count.unsigned_abs());
        if out.len() + size > RECORD_LIMIT {
            return Err(damaged("rând prea lung"));
        }
        if count > 0 {
            // The last run can be cut by the padding of the record.
            let end = (at + size).min(packed.len());
            out.extend_from_slice(&packed[at..end]);
            at += size;
        } else if count < 0 {
            let Some(&byte) = packed.get(at) else { break };
            out.resize(out.len() + size, byte);
            at += 1;
        }
    }
    Ok(())
}

/// Makes the older version of a record from the newer one and their differences: a count below
/// zero keeps that many bytes, one above zero replaces them.
fn older_version(newer: &[u8], differences: &[u8]) -> Vec<u8> {
    let mut out = newer.to_vec();
    let (mut at, mut place) = (0, 0);
    while let Some(&control) = differences.get(at) {
        at += 1;
        let count = i8::from_le_bytes([control]);
        let size = usize::from(count.unsigned_abs());
        if count > 0 {
            let end = (at + size).min(differences.len());
            let part = &differences[at..end];
            if out.len() < place + part.len() {
                out.resize(place + part.len(), 0);
            }
            out[place..place + part.len()].copy_from_slice(part);
            at += size;
        }
        place += size;
    }
    out
}

/// Text in the character set of its column. SAGA C writes the Windows letters of Central Europe.
fn text(bytes: &[u8], character_set: i16) -> String {
    let set = character_set & 0xff;
    let known_utf8 = matches!(set, 3 | 4);
    match std::str::from_utf8(bytes) {
        Ok(text) if known_utf8 || text.is_ascii() || set != 51 => text.to_owned(),
        _ => bytes.iter().map(|&b| windows_1250(b)).collect(),
    }
}

/// The upper half of code page 1250, `U+0080` and up; what it leaves out stays as it is.
fn windows_1250(byte: u8) -> char {
    const UPPER: &str = "€\u{81}‚\u{83}„…†‡\u{88}‰Š‹ŚŤŽŹ\u{90}‘’“”•–—\u{98}™š›śťžź\u{a0}ˇ˘Ł¤Ą¦§¨©Ş«¬\u{ad}®Ż°±˛ł´µ¶·¸ąş»Ľ˝ľżŔÁÂĂÄĹĆÇČÉĘËĚÍÎĎĐŃŇÓÔŐÖ×ŘŮÚŰÜÝŢßŕáâăäĺćçčéęëěíîďđńňóôőö÷řůúűüýţ˙";
    match byte {
        0..0x80 => char::from(byte),
        _ => UPPER
            .chars()
            .nth(usize::from(byte - 0x80))
            .unwrap_or(char::REPLACEMENT_CHARACTER),
    }
}

/// Days since 17 November 1858.
fn date(days: i32) -> Option<NaiveDate> {
    let start = NaiveDate::from_ymd_opt(1858, 11, 17)?;
    match u64::try_from(days) {
        Ok(days) => start.checked_add_days(Days::new(days)),
        Err(_) => start.checked_sub_days(Days::new(u64::from(days.unsigned_abs()))),
    }
}

/// Ten-thousandths of a second since midnight.
fn time(units: u32) -> Option<NaiveTime> {
    NaiveTime::from_num_seconds_from_midnight_opt(units / 10_000, units % 10_000 * 100_000)
}

impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut head = [0; 128];
        file.read_exact(&mut head).map_err(|_| not_firebird())?;
        let page_size = usize::from(u16_at(&head, 16)?);
        let version = u16_at(&head, 18)?;
        if head[0] != HEADER_PAGE
            || version & 0x8000 == 0
            || !page_size.is_power_of_two()
            || !(1024..=32_768).contains(&page_size)
        {
            return Err(not_firebird());
        }
        if version != STRUCTURE {
            return Err(Error::Invalid(format!(
                "Baza de date are structura {} a Firebird. Se poate prelua structura 12 (Firebird \
                 3): deschideți întâi societatea în ultima versiune a programului vechi",
                version & 0x7fff
            )));
        }
        if u16_at(&head, 42)? & ENCRYPTED != 0 {
            return Err(Error::Refused("Baza de date este criptată"));
        }
        let pages = u32::try_from(size / page_size as u64).map_err(|_| Error::TooLarge)?;
        let mut database = Database {
            file: RefCell::new(file),
            pages,
            page_size,
            pointers: HashMap::new(),
            transactions: Vec::new(),
            formats: HashMap::new(),
            tables: BTreeMap::new(),
            sequences: RefCell::default(),
        };
        database.pointers.insert(0, vec![u32_at(&head, 20)?]);
        database.read_pages()?;
        database.read_tables()?;
        Ok(database)
    }

    fn page(&self, number: u32, kind: u8) -> Result<Vec<u8>> {
        if number >= self.pages {
            return Err(damaged("pagină lipsă: fișierul este incomplet"));
        }
        let mut page = vec![0; self.page_size];
        let mut file = self.file.borrow_mut();
        file.seek(SeekFrom::Start(u64::from(number) * self.page_size as u64))?;
        file.read_exact(&mut page)?;
        if page[0] != kind {
            return Err(damaged("pagină de alt fel"));
        }
        Ok(page)
    }

    /// `RDB$PAGES`: where the pointer pages of the tables and the transactions are.
    fn read_pages(&mut self) -> Result<()> {
        let layout = system_layout(4, &[(9, 4), (8, 2), (9, 4), (8, 2)]);
        self.formats.insert((0, 0), layout);
        let mut pointers: BTreeMap<(u16, i64), u32> = BTreeMap::new();
        let mut inventory: BTreeMap<i64, u32> = BTreeMap::new();
        // Which rows are committed is not known yet: every row of this table is, because
        // Firebird writes it before the page is used.
        self.scan(0, false, &mut |row| {
            let number = |at: usize| match row.values.get(at) {
                Some(Value::Number(n, _)) => *n,
                _ => 0,
            };
            let (page, relation) = (number(0), number(1));
            let (Ok(page), Ok(relation)) = (u32::try_from(page), u16::try_from(relation)) else {
                return Err(damaged("lista paginilor"));
            };
            match u8::try_from(number(3)) {
                Ok(POINTER_PAGE) => {
                    pointers.insert((relation, number(2)), page);
                }
                Ok(TRANSACTIONS_PAGE) => {
                    inventory.insert(number(2), page);
                }
                _ => {}
            }
            Ok(())
        })?;
        for ((relation, _), page) in pointers {
            let list = self.pointers.entry(relation).or_default();
            if !list.contains(&page) {
                list.push(page);
            }
        }
        for page in inventory.into_values() {
            let page = self.page(page, TRANSACTIONS_PAGE)?;
            self.transactions.push(page[20..].to_vec());
        }
        if self.transactions.is_empty() {
            return Err(damaged("lista tranzacțiilor"));
        }
        Ok(())
    }

    /// The names of the tables and of their columns, and the layouts of the records.
    fn read_tables(&mut self) -> Result<()> {
        const BLOBS: (u8, usize) = (17, 8);
        const SHORT: (u8, usize) = (8, 2);
        const NAME: (u8, usize) = (1, 31);
        let relations = system_layout(
            4,
            &[BLOBS, BLOBS, BLOBS, SHORT, SHORT, SHORT, SHORT, SHORT, NAME],
        );
        self.formats.insert((6, 0), relations);
        let mut names: HashMap<String, u16> = HashMap::new();
        self.scan(6, true, &mut |row| {
            if let (Some(Value::Number(id, _)), Some(Value::Text(name))) =
                (row.values.get(3), row.values.get(8))
                && let Ok(id) = u16::try_from(*id)
            {
                names.insert(name.clone(), id);
            }
            Ok(())
        })?;

        let fields = system_layout(
            4,
            &[
                NAME,
                NAME,
                NAME,
                NAME,
                NAME,
                (3, 129),
                SHORT,
                BLOBS,
                SHORT,
                SHORT,
            ],
        );
        self.formats.insert((5, 0), fields);
        let mut tables: BTreeMap<String, Table> = BTreeMap::new();
        self.scan(5, true, &mut |row| {
            if let (Some(Value::Text(column)), Some(Value::Text(table)), Some(Value::Number(at, _))) =
                (row.values.first(), row.values.get(1), row.values.get(9))
                && let (Some(&id), Ok(at)) = (names.get(table), usize::try_from(*at))
                && !table.starts_with("RDB$")
                && !table.starts_with("MON$")
                && !table.starts_with("SEC$")
            {
                let entry = tables.entry(table.clone()).or_insert_with(|| Table {
                    id,
                    name: table.clone(),
                    columns: Vec::new(),
                });
                entry.columns.push((column.clone(), at));
            }
            Ok(())
        })?;
        for table in tables.values_mut() {
            table.columns.sort_by_key(|c| c.1);
        }

        self.formats
            .insert((8, 0), system_layout(4, &[SHORT, SHORT, BLOBS]));
        let mut stored = Vec::new();
        self.scan(8, true, &mut |row| {
            if let [
                Value::Number(id, _),
                Value::Number(format, _),
                Value::Blob(blob),
            ] = row.values[..]
                && let (Ok(id), Ok(format)) = (u16::try_from(id), u8::try_from(format))
            {
                stored.push((id, format, blob));
            }
            Ok(())
        })?;
        for (id, format, blob) in stored {
            let layout = record_layout(&self.blob(blob)?)?;
            self.formats.insert((id, format), layout);
        }
        self.tables = tables;
        Ok(())
    }

    pub fn tables(&self) -> impl Iterator<Item = &Table> {
        self.tables.values()
    }

    pub fn table(&self, name: &str) -> Option<&Table> {
        self.tables.get(name)
    }

    /// How many characters a text column holds, in the present form of the table.
    pub fn text_length(&self, table: &Table, column: &str) -> Option<usize> {
        let at = table.columns.iter().find(|c| c.0 == column)?.1;
        let newest = self
            .formats
            .keys()
            .filter(|(id, _)| *id == table.id)
            .max()?;
        let field = self.formats.get(newest)?.get(at)?;
        match field.kind {
            1 => Some(field.length),
            // A text of varying length has its length before it.
            3 => field.length.checked_sub(2),
            _ => None,
        }
    }

    /// Gives every committed row of a table to `each`, in the order of the file.
    pub fn rows(&self, table: &Table, each: &mut dyn FnMut(Row) -> Result<()>) -> Result<()> {
        self.scan(table.id, true, each)
    }

    fn committed(&self, transaction: u64) -> bool {
        if transaction == 0 {
            return true;
        }
        let per_page = (self.page_size as u64 - 20) * 4;
        let page = usize::try_from(transaction / per_page).ok();
        let at = transaction % per_page;
        page.and_then(|p| self.transactions.get(p))
            .and_then(|p| p.get(usize::try_from(at / 4).ok()?))
            .is_some_and(|states| states >> (at % 4 * 2) & 3 == COMMITTED)
    }

    fn data_pages(&self, relation: u16) -> Result<Vec<u32>> {
        let mut found = Vec::new();
        for &pointer in self.pointers.get(&relation).into_iter().flatten() {
            let page = self.page(pointer, POINTER_PAGE)?;
            let count = usize::from(u16_at(&page, 24)?);
            if u16_at(&page, 26)? != relation {
                return Err(damaged("pagină a altei tabele"));
            }
            for at in 0..count {
                let data = u32_at(&page, 32 + at * 4)?;
                if data != 0 {
                    found.push(data);
                }
            }
        }
        Ok(found)
    }

    fn scan(
        &self,
        relation: u16,
        check: bool,
        each: &mut dyn FnMut(Row) -> Result<()>,
    ) -> Result<()> {
        for number in self.data_pages(relation)? {
            let page = self.page(number, DATA_PAGE)?;
            for line in 0..u16_at(&page, 22)? {
                let Some(record) = slot(&page, line)? else {
                    continue;
                };
                let flags = u16_at(record, 10)?;
                if flags & (OLDER | FRAGMENT | BLOB) != 0 {
                    continue;
                }
                if let Some((format, data)) = self.version(record, check)? {
                    each(self.row(relation, format, &data)?)?;
                }
            }
        }
        Ok(())
    }

    /// The version of a record that the last committed transaction left, or nothing when it
    /// deleted the record or nobody committed it.
    fn version(&self, record: &[u8], check: bool) -> Result<Option<(u8, Vec<u8>)>> {
        let mut current = record.to_vec();
        let mut newer: Option<Vec<u8>> = None;
        for _ in 0..CHAIN_LIMIT {
            let flags = u16_at(&current, 10)?;
            let mut transaction = u64::from(u32_at(&current, 0)?);
            if flags & LONG_TRANSACTION != 0 {
                transaction |= u64::from(u16_at(&current, 14)?) << 32;
            }
            let seen = !check || self.committed(transaction);
            if seen && flags & DELETED != 0 {
                return Ok(None);
            }
            let content = self.content(&current)?;
            // The flag of the newer version says that this one holds only differences.
            let data = match &newer {
                Some(newer) => older_version(newer, &content),
                None => content,
            };
            if seen {
                return Ok(Some((current[12], data)));
            }
            let (page, line) = (u32_at(&current, 4)?, u16_at(&current, 8)?);
            if page == 0 {
                return Ok(None);
            }
            newer = (flags & DELTA != 0).then_some(data);
            let page = self.page(page, DATA_PAGE)?;
            current = slot(&page, line)?
                .ok_or_else(|| damaged("versiune lipsă"))?
                .to_vec();
        }
        Err(damaged("versiuni în cerc"))
    }

    /// The content of a record with its further parts, each of which is packed on its own.
    fn content(&self, record: &[u8]) -> Result<Vec<u8>> {
        let mut part = record.to_vec();
        let mut content = Vec::new();
        for _ in 0..CHAIN_LIMIT {
            let flags = u16_at(&part, 10)?;
            let start = match flags {
                f if f & CONTINUED != 0 => 22,
                f if f & LONG_TRANSACTION != 0 => 16,
                _ => 13,
            };
            let packed = part.get(start..).ok_or_else(|| damaged("rând scurt"))?;
            expand(packed, &mut content)?;
            if flags & CONTINUED == 0 {
                return Ok(content);
            }
            let page = self.page(u32_at(&part, 16)?, DATA_PAGE)?;
            part = slot(&page, u16_at(&part, 20)?)?
                .ok_or_else(|| damaged("rând întrerupt"))?
                .to_vec();
        }
        Err(damaged("rând în cerc"))
    }

    fn row(&self, relation: u16, format: u8, data: &[u8]) -> Result<Row> {
        // The tables of Firebird itself have one layout.
        let format = if relation < 128 { 0 } else { format };
        let layout = self
            .formats
            .get(&(relation, format))
            .ok_or_else(|| damaged("format de rând necunoscut"))?;
        let values = layout
            .iter()
            .enumerate()
            .map(|(at, field)| {
                let null = data.get(at / 8).is_none_or(|b| b >> (at % 8) & 1 == 1);
                if null || field.kind == 0 {
                    return Ok(Value::Null);
                }
                value(field, data)
            })
            .collect::<Result<_>>()?;
        Ok(Row { values })
    }

    /// The content of a blob, without the lengths of its segments.
    pub fn blob(&self, id: BlobId) -> Result<Vec<u8>> {
        let per_page = ((self.page_size - 28) / 17) as u64;
        let sequence = u32::try_from(id.number / per_page).map_err(|_| damaged("text lung"))?;
        let line = u16::try_from(id.number % per_page).map_err(|_| damaged("text lung"))?;
        let number = self.page_of(id.relation, sequence)?;
        let page = self.page(number, DATA_PAGE)?;
        let record = slot(&page, line)?.ok_or_else(|| damaged("text lung lipsă"))?;
        let flags = u16_at(record, 10)?;
        if flags & BLOB == 0 {
            return Err(damaged("text lung"));
        }
        let (level, rest) = (record[12], record.get(28..).unwrap_or_default());
        let mut content = Vec::new();
        if level == 0 {
            content.extend_from_slice(rest);
        } else {
            let mut pages = numbers(rest);
            if level == 2 {
                let mut all = Vec::new();
                for page in pages {
                    let page = self.page(page, BLOB_PAGE)?;
                    let length = usize::from(u16_at(&page, 24)?);
                    all.extend(numbers(page.get(28..28 + length).unwrap_or_default()));
                }
                pages = all;
            }
            for number in pages {
                let page = self.page(number, BLOB_PAGE)?;
                let length = usize::from(u16_at(&page, 24)?);
                content.extend_from_slice(page.get(28..28 + length).unwrap_or_default());
                if content.len() > BLOB_LIMIT {
                    return Err(Error::TooLarge);
                }
            }
        }
        if flags & STREAM != 0 {
            return Ok(content);
        }
        let mut out = Vec::with_capacity(content.len());
        let mut at = 0;
        while at + 2 <= content.len() {
            let length = usize::from(u16_at(&content, at)?);
            let end = (at + 2 + length).min(content.len());
            out.extend_from_slice(&content[at + 2..end]);
            at = end;
        }
        Ok(out)
    }

    fn page_of(&self, relation: u16, sequence: u32) -> Result<u32> {
        if !self.sequences.borrow().contains_key(&relation) {
            let mut map = HashMap::new();
            for number in self.data_pages(relation)? {
                let page = self.page(number, DATA_PAGE)?;
                map.insert(u32_at(&page, 16)?, number);
            }
            self.sequences.borrow_mut().insert(relation, map);
        }
        self.sequences
            .borrow()
            .get(&relation)
            .and_then(|m| m.get(&sequence))
            .copied()
            .ok_or_else(|| damaged("text lung lipsă"))
    }
}

fn not_firebird() -> Error {
    Error::Refused("Fișierul nu este o bază de date Firebird")
}

fn numbers(bytes: &[u8]) -> Vec<u32> {
    let (fours, _) = bytes.as_chunks();
    fours
        .iter()
        .map(|four| u32::from_le_bytes(*four))
        .filter(|n| *n != 0)
        .collect()
}

/// One record of a data page; nothing when its place is free.
fn slot(page: &[u8], line: u16) -> Result<Option<&[u8]>> {
    let at = 24 + usize::from(line) * 4;
    let (offset, length) = (
        usize::from(u16_at(page, at)?),
        usize::from(u16_at(page, at + 2)?),
    );
    if offset == 0 || length == 0 {
        return Ok(None);
    }
    match page.get(offset..offset + length) {
        Some(record) if length >= 13 => Ok(Some(record)),
        _ => Err(damaged("rând în afara paginii")),
    }
}

/// The layout of a table of Firebird itself, from the kinds and lengths of its first columns.
fn system_layout(start: usize, columns: &[(u8, usize)]) -> Vec<Field> {
    let mut offset = start;
    columns
        .iter()
        .map(|&(kind, length)| {
            let align = match kind {
                1 => 1,
                3 => 2,
                _ => length,
            };
            offset = offset.next_multiple_of(align);
            let field = Field {
                kind,
                scale: 0,
                length,
                sub_type: 3,
                offset,
            };
            offset += length;
            field
        })
        .collect()
}

/// The layout that Firebird keeps for each format of a table.
fn record_layout(blob: &[u8]) -> Result<Vec<Field>> {
    let count = usize::from(u16_at(blob, 0)?);
    (0..count)
        .map(|n| {
            let at = 2 + n * 12;
            let part = blob.get(at..at + 12).ok_or_else(|| damaged("format"))?;
            Ok(Field {
                kind: part[0],
                scale: i8::from_le_bytes([part[1]]),
                length: usize::from(u16_at(part, 2)?),
                sub_type: i16::from_le_bytes([part[4], part[5]]),
                offset: u32_at(part, 8)? as usize,
            })
        })
        .collect()
}

fn value(field: &Field, data: &[u8]) -> Result<Value> {
    // A column that came after the record was written is empty in it.
    let Some(bytes) = data.get(field.offset..field.offset + field.length) else {
        return Ok(Value::Null);
    };
    let int = |size: usize| -> i64 {
        let negative = bytes[size - 1] & 0x80 != 0;
        let mut eight = [if negative { 0xff } else { 0 }; 8];
        eight[..size].copy_from_slice(&bytes[..size]);
        i64::from_le_bytes(eight)
    };
    let fits = |size: usize| bytes.len() >= size;
    Ok(match field.kind {
        1 => Value::Text(text(bytes, field.sub_type).trim_end().to_owned()),
        2 => {
            let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
            Value::Text(text(&bytes[..end], field.sub_type))
        }
        3 if fits(2) => {
            let length = usize::from(u16_at(bytes, 0)?);
            let content = bytes.get(2..2 + length).ok_or_else(|| damaged("text"))?;
            Value::Text(text(content, field.sub_type).trim_end().to_owned())
        }
        8 if fits(2) => Value::Number(int(2), field.scale),
        9 if fits(4) => Value::Number(int(4), field.scale),
        19 if fits(8) => Value::Number(int(8), field.scale),
        11 if fits(4) => Value::Real(f32::from_bits(u32_at(bytes, 0)?).into()),
        12 if fits(8) => Value::Real(f64::from_bits(i64_at(bytes, 0)?.cast_unsigned())),
        14 if fits(4) => date(u32_at(bytes, 0)?.cast_signed()).map_or(Value::Null, Value::Date),
        15 if fits(4) => time(u32_at(bytes, 0)?).map_or(Value::Null, Value::Time),
        16 if fits(8) => {
            let day = date(u32_at(bytes, 0)?.cast_signed());
            let clock = time(u32_at(bytes, 4)?);
            match (day, clock) {
                (Some(day), Some(clock)) => Value::Moment(day.and_time(clock)),
                _ => Value::Null,
            }
        }
        17 if fits(8) => {
            let relation = u16_at(bytes, 0)?;
            let number = u64::from(bytes[3]) << 32 | u64::from(u32_at(bytes, 4)?);
            if relation == 0 && number == 0 {
                return Ok(Value::Null);
            }
            Value::Blob(BlobId { relation, number })
        }
        21 if fits(1) => Value::Bool(bytes[0] != 0),
        kind => {
            return Err(Error::Invalid(format!(
                "Baza de date are un tip de coloană necunoscut ({kind})"
            )));
        }
    })
}
