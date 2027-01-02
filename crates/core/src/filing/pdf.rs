//! What the current revision of a PDF names: its attached files and its signature, by
//! ISO 32000-1. A program that saves a PDF can append a revision and leave the old bytes, so only
//! what the last `startxref` leads to counts, through the cross-reference sections behind it.
//!
//! The files come from users and from the network: everything has a bound, and what does not
//! follow the standard is refused, not guessed.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::Read;
use std::rc::Rc;

use flate2::read::ZlibDecoder;

/// Why a PDF does not say what it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreadable {
    Broken,
    Encrypted,
    TooBig,
    /// A compression that is not followed.
    Filter,
    /// The current revision names several declarations, or several archives, that differ.
    Several,
}

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Unreadable::Broken => {
                "PDF-ul este stricat sau neterminat. Salvați-l din nou sau generați-l din nou"
            }
            Unreadable::Encrypted => "PDF-ul este criptat. Salvați-l fără protecție",
            Unreadable::TooBig => "PDF-ul este prea mare sau prea complicat pentru a fi citit",
            Unreadable::Filter => "PDF-ul are o compresie pe care programul nu o citește",
            Unreadable::Several => {
                "PDF-ul are atașate mai multe fișiere de același fel, diferite. Păstrați în el numai unul"
            }
        })
    }
}

type Result<T> = std::result::Result<T, Unreadable>;

use Unreadable::{Broken, TooBig};

/// Every saving in Adobe Reader adds a section.
const SECTIONS: usize = 512;
/// Entries of all cross-reference sections together. A declaration has some thousands.
const ENTRIES: usize = 500_000;
/// Arrays and dictionaries inside one another.
const DEPTH: u32 = 32;
/// Values inside one object: each takes far more memory than its bytes.
const ITEMS: usize = 500_000;
/// Unpacked cross-reference and object streams together; those of real files are small.
const STRUCTURE: u64 = 64 * 1024 * 1024;
/// What may be gone through besides once the file itself: some objects are read twice.
const AGAIN: u64 = 8 * 1024 * 1024;
/// Nodes of the tree of attached files, and fields of the form.
const NODES: usize = 20_000;
const FILES: usize = 256;

#[derive(Debug, Clone)]
pub(super) enum Object {
    Null,
    Bool,
    Int(i64),
    Real,
    Name(Vec<u8>),
    Text(Vec<u8>),
    Array(Vec<Object>),
    Dict(Dict),
    Ref(u32, u16),
}

#[derive(Debug, Clone, Default)]
pub(super) struct Dict(HashMap<Vec<u8>, Object>);

impl Dict {
    /// A key that is not there and one that says `null` are the same.
    pub(super) fn get(&self, key: &str) -> Option<&Object> {
        self.0
            .get(key.as_bytes())
            .filter(|value| !matches!(value, Object::Null))
    }

    fn is(&self, key: &str, name: &str) -> bool {
        matches!(self.get(key), Some(Object::Name(n)) if n == name.as_bytes())
    }
}

fn white(byte: u8) -> bool {
    matches!(byte, 0 | 9 | 10 | 12 | 13 | 32)
}

fn regular(byte: u8) -> bool {
    !white(byte) && !b"()<>[]{}/%".contains(&byte)
}

struct Lexer<'a> {
    data: &'a [u8],
    at: usize,
    /// Values that may still stand inside arrays and dictionaries.
    items: usize,
    /// The furthest place that was looked at before going back.
    far: usize,
}

impl<'a> Lexer<'a> {
    fn new(data: &'a [u8], at: usize) -> Lexer<'a> {
        Lexer {
            data,
            at: at.min(data.len()),
            items: ITEMS,
            far: 0,
        }
    }

    fn reached(&self) -> usize {
        self.far.max(self.at)
    }

    fn peek(&self) -> Option<u8> {
        self.data.get(self.at).copied()
    }

    fn rest(&self) -> &'a [u8] {
        self.data.get(self.at..).unwrap_or_default()
    }

    /// Passes white space and comments.
    fn space(&mut self) {
        while let Some(byte) = self.peek() {
            if byte == b'%' {
                while !matches!(self.peek(), None | Some(b'\r' | b'\n')) {
                    self.at += 1;
                }
            } else if white(byte) {
                self.at += 1;
            } else {
                break;
            }
        }
    }

    fn word(&mut self) -> &'a [u8] {
        let from = self.at;
        while self.peek().is_some_and(regular) {
            self.at += 1;
        }
        self.data.get(from..self.at).unwrap_or_default()
    }

    fn keyword(&mut self, wanted: &str) -> Result<()> {
        self.space();
        if self.word() == wanted.as_bytes() {
            Ok(())
        } else {
            Err(Broken)
        }
    }

    /// A whole number without a sign.
    fn number(&mut self) -> Result<u64> {
        self.space();
        let word = self.word();
        if word.is_empty() || !word.iter().all(u8::is_ascii_digit) {
            return Err(Broken);
        }
        std::str::from_utf8(word)
            .ok()
            .and_then(|w| w.parse().ok())
            .ok_or(Broken)
    }

    fn value(&mut self, depth: u32) -> Result<Object> {
        if depth > DEPTH {
            return Err(TooBig);
        }
        if depth > 0 {
            self.items = self.items.checked_sub(1).ok_or(TooBig)?;
        }
        self.space();
        match self.peek().ok_or(Broken)? {
            b'<' if self.rest().starts_with(b"<<") => self.dict(depth),
            b'<' => self.hexadecimal(),
            b'(' => self.literal(),
            b'[' => {
                self.at += 1;
                let mut items = Vec::new();
                loop {
                    self.space();
                    if self.peek() == Some(b']') {
                        self.at += 1;
                        return Ok(Object::Array(items));
                    }
                    items.push(self.value(depth + 1)?);
                }
            }
            b'/' => {
                self.at += 1;
                Ok(Object::Name(self.name()?))
            }
            _ => self.plain(),
        }
    }

    fn dict(&mut self, depth: u32) -> Result<Object> {
        self.at += 2;
        let mut entries = HashMap::new();
        loop {
            self.space();
            if self.rest().starts_with(b">>") {
                self.at += 2;
                return Ok(Object::Dict(Dict(entries)));
            }
            if self.peek() != Some(b'/') {
                return Err(Broken);
            }
            self.at += 1;
            let key = self.name()?;
            let value = self.value(depth + 1)?;
            // Two readers could take different ones.
            if entries.insert(key, value).is_some() {
                return Err(Broken);
            }
        }
    }

    /// After the `/`.
    fn name(&mut self) -> Result<Vec<u8>> {
        let word = self.word();
        let mut name = Vec::with_capacity(word.len());
        let mut at = 0;
        while let Some(&byte) = word.get(at) {
            at += 1;
            if byte != b'#' {
                name.push(byte);
                continue;
            }
            let code = word.get(at..at + 2).ok_or(Broken)?;
            let code = std::str::from_utf8(code).map_err(|_| Broken)?;
            name.push(u8::from_str_radix(code, 16).map_err(|_| Broken)?);
            at += 2;
        }
        Ok(name)
    }

    fn hexadecimal(&mut self) -> Result<Object> {
        self.at += 1;
        let (mut out, mut high) = (Vec::new(), None);
        loop {
            let byte = self.peek().ok_or(Broken)?;
            self.at += 1;
            if byte == b'>' {
                break;
            }
            if white(byte) {
                continue;
            }
            let digit = char::from(byte).to_digit(16).ok_or(Broken)?;
            let digit = u8::try_from(digit).map_err(|_| Broken)?;
            match high.take() {
                Some(high) => out.push(high << 4 | digit),
                None => high = Some(digit),
            }
        }
        // An odd digit stands before a zero.
        out.extend(high.map(|high| high << 4));
        Ok(Object::Text(out))
    }

    /// Text in brackets, with its escapes.
    fn literal(&mut self) -> Result<Object> {
        self.at += 1;
        let (mut out, mut depth) = (Vec::new(), 1_usize);
        loop {
            let byte = self.peek().ok_or(Broken)?;
            self.at += 1;
            match byte {
                b'\\' => {
                    let next = self.peek().ok_or(Broken)?;
                    self.at += 1;
                    match next {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'0'..=b'7' => {
                            let mut sum = u32::from(next - b'0');
                            for _ in 0..2 {
                                let Some(digit @ b'0'..=b'7') = self.peek() else {
                                    break;
                                };
                                sum = sum * 8 + u32::from(digit - b'0');
                                self.at += 1;
                            }
                            out.push((sum & 0xff) as u8);
                        }
                        // A line that goes on.
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.at += 1;
                            }
                        }
                        b'\n' => {}
                        other => out.push(other),
                    }
                }
                b'(' => {
                    depth += 1;
                    out.push(byte);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(Object::Text(out));
                    }
                    out.push(byte);
                }
                _ => out.push(byte),
            }
        }
    }

    /// A number, a reference, or one of the three words.
    fn plain(&mut self) -> Result<Object> {
        let word = self.word();
        match word {
            b"true" | b"false" => return Ok(Object::Bool),
            b"null" => return Ok(Object::Null),
            _ => {}
        }
        let digits = word
            .strip_prefix(b"+")
            .or_else(|| word.strip_prefix(b"-"))
            .unwrap_or(word);
        let dots = digits.iter().filter(|b| **b == b'.').count();
        if digits.len() == dots
            || dots > 1
            || !digits.iter().all(|b| b.is_ascii_digit() || *b == b'.')
        {
            return Err(Broken);
        }
        if dots == 1 {
            return Ok(Object::Real);
        }
        let number: i64 = std::str::from_utf8(word)
            .ok()
            .and_then(|w| w.parse().ok())
            .ok_or(Broken)?;
        // `12 0 R`
        let after = self.at;
        if word.iter().all(u8::is_ascii_digit)
            && let Ok(generation) = self.number()
            && self.keyword("R").is_ok()
        {
            let number = u32::try_from(number).map_err(|_| Broken)?;
            let generation = u16::try_from(generation).map_err(|_| Broken)?;
            return Ok(Object::Ref(number, generation));
        }
        self.far = self.reached();
        self.at = after;
        Ok(Object::Int(number))
    }
}

/// Where an object stands.
#[derive(Debug, Clone, Copy)]
enum Entry {
    Free,
    At(usize, u16),
    /// In an object stream, at this place of it.
    In(u32, u32),
}

type Section = (Vec<(u32, Entry)>, Dict);

/// A decoded object stream.
struct Packed {
    data: Vec<u8>,
    places: Vec<(u32, usize)>,
}

pub(super) struct Attachment {
    /// The name that the file specification gives it.
    pub(super) name: String,
    pub(super) data: Vec<u8>,
}

pub(super) struct Signature {
    /// Where the signed bytes end.
    pub(super) end: usize,
    pub(super) dict: Dict,
}

pub(super) struct Document<'a> {
    data: &'a [u8],
    entries: HashMap<u32, Entry>,
    trailer: Dict,
    /// How many cross-reference sections: one until somebody saves over it.
    pub(super) sections: usize,
    /// What may still be unpacked, for the whole file.
    room: u64,
    /// The part of it for cross-reference and object streams.
    structure: u64,
    /// The bytes that may still be gone through, white space and comments too: a file can name
    /// one long stretch of them many times.
    work: u64,
    entries_left: usize,
    packed: HashMap<u32, Rc<Packed>>,
    depth: u32,
}

/// `startxref`, the offset and `%%EOF`, with nothing after them: a revision that was begun and
/// not finished would make an older one look current.
fn last_section(data: &[u8]) -> Result<usize> {
    let at = data.windows(9).rposition(|w| w == b"startxref");
    let mut lexer = Lexer::new(data, at.ok_or(Broken)? + 9);
    let offset = lexer.number()?;
    while lexer.peek().is_some_and(white) {
        lexer.at += 1;
    }
    let end = lexer.rest().strip_prefix(b"%%EOF").ok_or(Broken)?;
    if !end.iter().all(|b| white(*b)) {
        return Err(Broken);
    }
    usize::try_from(offset).map_err(|_| Broken)
}

fn offset_of(value: &Object) -> Result<usize> {
    match value {
        Object::Int(n) => usize::try_from(*n).map_err(|_| Broken),
        _ => Err(Broken),
    }
}

impl<'a> Document<'a> {
    /// `room` is the most that is unpacked for the whole file.
    pub(super) fn open(data: &'a [u8], room: u64) -> Result<Document<'a>> {
        if !data.starts_with(b"%PDF-") {
            return Err(Broken);
        }
        let mut document = Document {
            data,
            entries: HashMap::new(),
            trailer: Dict::default(),
            sections: 0,
            room,
            structure: STRUCTURE,
            work: (data.len() as u64).saturating_add(AGAIN),
            entries_left: ENTRIES,
            packed: HashMap::new(),
            depth: 0,
        };
        let mut next = Some(last_section(data)?);
        let mut seen = HashSet::new();
        while let Some(offset) = next {
            if !seen.insert(offset) {
                return Err(Broken);
            }
            if document.sections == SECTIONS {
                return Err(TooBig);
            }
            let (entries, trailer) = document.section(offset)?;
            // A newer section is read first, and it wins.
            for (number, entry) in entries {
                document.entries.entry(number).or_insert(entry);
            }
            next = trailer.get("Prev").map(offset_of).transpose()?;
            if document.sections == 0 {
                document.trailer = trailer;
            }
            document.sections += 1;
        }
        if document.trailer.get("Encrypt").is_some() {
            return Err(Unreadable::Encrypted);
        }
        Ok(document)
    }

    fn charge(&mut self, bytes: usize) -> Result<()> {
        self.work = self.work.checked_sub(bytes as u64).ok_or(TooBig)?;
        Ok(())
    }

    /// Reads one value and counts what it took.
    fn value(&mut self, lexer: &mut Lexer) -> Result<Object> {
        let from = lexer.at;
        let value = lexer.value(0)?;
        self.charge(lexer.reached().saturating_sub(from))?;
        Ok(value)
    }

    fn dictionary(&mut self, lexer: &mut Lexer) -> Result<Dict> {
        match self.value(lexer)? {
            Object::Dict(dict) => Ok(dict),
            _ => Err(Broken),
        }
    }

    fn section(&mut self, offset: usize) -> Result<Section> {
        let mut lexer = Lexer::new(self.data, offset);
        let from = lexer.at;
        lexer.space();
        if !lexer.rest().starts_with(b"xref") {
            self.charge(lexer.at - from)?;
            return self.stream_section(offset);
        }
        lexer.at += 4;
        let (mut used, mut free) = (Vec::new(), Vec::new());
        loop {
            lexer.space();
            if lexer.rest().starts_with(b"trailer") {
                lexer.at += 7;
                break;
            }
            let (first, count) = (lexer.number()?, lexer.number()?);
            for at in 0..count {
                self.entries_left = self.entries_left.checked_sub(1).ok_or(TooBig)?;
                let place = lexer.number()?;
                let generation = u16::try_from(lexer.number()?).map_err(|_| Broken)?;
                let number = first.checked_add(at).and_then(|n| u32::try_from(n).ok());
                let number = number.ok_or(Broken)?;
                lexer.space();
                match lexer.word() {
                    b"n" => {
                        let place = usize::try_from(place).map_err(|_| Broken)?;
                        used.push((number, Entry::At(place, generation)));
                    }
                    b"f" => free.push((number, Entry::Free)),
                    _ => return Err(Broken),
                }
            }
        }
        self.charge(lexer.reached().saturating_sub(from))?;
        let trailer = self.dictionary(&mut lexer)?;
        // A file for old and new readers: the objects that are hidden from the old ones are
        // free in the table and stand in a stream.
        if let Some(stream) = trailer.get("XRefStm") {
            let (hidden, _) = self.stream_section(offset_of(stream)?)?;
            used.extend(hidden);
        }
        used.extend(free);
        Ok((used, trailer))
    }

    fn stream_section(&mut self, offset: usize) -> Result<Section> {
        let (_, value, start) = self.indirect(offset)?;
        let (Object::Dict(dict), Some(start)) = (value, start) else {
            return Err(Broken);
        };
        if !dict.is("Type", "XRef") {
            return Err(Broken);
        }
        // Nothing can be looked up yet, so the length stands here.
        let length = offset_of(dict.get("Length").ok_or(Broken)?)?;
        let data = self.structural(&dict, start, length)?;
        let numbers = |key: &str| -> Result<Vec<u64>> {
            let Some(Object::Array(items)) = dict.get(key) else {
                return Err(Broken);
            };
            items.iter().map(|n| Ok(offset_of(n)? as u64)).collect()
        };
        let widths = numbers("W")?;
        let [first, second, third] = widths[..] else {
            return Err(Broken);
        };
        if widths.iter().any(|w| *w > 8) || second == 0 {
            return Err(Broken);
        }
        let size = offset_of(dict.get("Size").ok_or(Broken)?)? as u64;
        let index = match dict.get("Index") {
            None => vec![0, size],
            Some(_) => numbers("Index")?,
        };
        if !index.len().is_multiple_of(2) {
            return Err(Broken);
        }
        let mut rows = data.chunks_exact((first + second + third) as usize);
        let field = |row: &[u8], from: u64, width: u64| {
            let bytes = row.get(from as usize..(from + width) as usize);
            bytes
                .unwrap_or_default()
                .iter()
                .fold(0_u64, |n, b| n << 8 | u64::from(*b))
        };
        let mut entries = Vec::new();
        for &[first_number, count] in index.as_chunks::<2>().0 {
            for at in 0..count {
                self.entries_left = self.entries_left.checked_sub(1).ok_or(TooBig)?;
                let row = rows.next().ok_or(Broken)?;
                let number = first_number
                    .checked_add(at)
                    .and_then(|n| u32::try_from(n).ok());
                let number = number.ok_or(Broken)?;
                let kind = if first == 0 { 1 } else { field(row, 0, first) };
                let (one, two) = (field(row, first, second), field(row, first + second, third));
                let entry = match kind {
                    1 => Entry::At(
                        usize::try_from(one).map_err(|_| Broken)?,
                        u16::try_from(two).map_err(|_| Broken)?,
                    ),
                    2 => Entry::In(
                        u32::try_from(one).map_err(|_| Broken)?,
                        u32::try_from(two).map_err(|_| Broken)?,
                    ),
                    // Free, and what a later standard may add: no object.
                    _ => Entry::Free,
                };
                entries.push((number, entry));
            }
        }
        Ok((entries, dict))
    }

    /// `12 0 obj` with its value, and where its stream begins when it has one.
    fn indirect(&mut self, offset: usize) -> Result<((u64, u64), Object, Option<usize>)> {
        let mut lexer = Lexer::new(self.data, offset);
        let from = lexer.at;
        let header = (lexer.number()?, lexer.number()?);
        lexer.keyword("obj")?;
        let value = lexer.value(0)?;
        lexer.space();
        let mut start = None;
        if lexer.rest().starts_with(b"stream") {
            lexer.at += 6;
            if lexer.peek() == Some(b'\r') {
                lexer.at += 1;
            }
            if lexer.peek() == Some(b'\n') {
                lexer.at += 1;
            }
            start = Some(lexer.at);
        }
        self.charge(lexer.reached().saturating_sub(from))?;
        Ok((header, value, start))
    }

    /// An object of the current revision: `null` when it names none.
    fn object(&mut self, number: u32, generation: u16) -> Result<(Object, Option<usize>)> {
        match self.entries.get(&number).copied() {
            Some(Entry::At(offset, own)) if own == generation => {
                let (header, value, stream) = self.indirect(offset)?;
                if header != (u64::from(number), u64::from(generation)) {
                    return Err(Broken);
                }
                Ok((value, stream))
            }
            Some(Entry::In(stream, at)) if generation == 0 => {
                let packed = self.packed(stream)?;
                let (own, place) = *packed.places.get(at as usize).ok_or(Broken)?;
                if own != number {
                    return Err(Broken);
                }
                let value = self.value(&mut Lexer::new(&packed.data, place))?;
                Ok((value, None))
            }
            _ => Ok((Object::Null, None)),
        }
    }

    fn resolve(&mut self, value: &Object) -> Result<Object> {
        match value {
            Object::Ref(number, generation) => Ok(self.object(*number, *generation)?.0),
            direct => Ok(direct.clone()),
        }
    }

    /// The value of a key, followed when it is a reference.
    fn entry(&mut self, dict: &Dict, key: &str) -> Result<Object> {
        match dict.get(key) {
            Some(value) => self.resolve(value),
            None => Ok(Object::Null),
        }
    }

    /// The same, for a key that holds a dictionary or nothing.
    fn under(&mut self, dict: &Dict, key: &str) -> Result<Option<Dict>> {
        match self.entry(dict, key)? {
            Object::Dict(dict) => Ok(Some(dict)),
            Object::Null => Ok(None),
            _ => Err(Broken),
        }
    }

    /// The decoded bytes of a stream that begins at `start`.
    fn stream(&mut self, dict: &Dict, start: usize) -> Result<Vec<u8>> {
        let length = self.length(dict)?;
        self.decode(dict, start, length, self.room)
    }

    fn length(&mut self, dict: &Dict) -> Result<usize> {
        // A length can be an object, but not one that needs its own length to be read.
        if self.depth == 4 {
            return Err(Broken);
        }
        self.depth += 1;
        let length = self.entry(dict, "Length");
        self.depth -= 1;
        offset_of(&length?)
    }

    /// A cross-reference or object stream.
    fn structural(&mut self, dict: &Dict, start: usize, length: usize) -> Result<Vec<u8>> {
        let data = self.decode(dict, start, length, self.structure.min(self.room))?;
        self.structure = self.structure.saturating_sub(data.len() as u64);
        Ok(data)
    }

    /// `most` is what may come out.
    fn decode(&mut self, dict: &Dict, start: usize, length: usize, most: u64) -> Result<Vec<u8>> {
        let end = start.checked_add(length).ok_or(Broken)?;
        let raw = self.data.get(start..end).ok_or(Broken)?;
        let mut lexer = Lexer::new(self.data, end);
        lexer.space();
        // Packed bytes can give nothing and still take their time, each time they are named.
        self.charge(length.saturating_add(lexer.at - end))?;
        if !lexer.rest().starts_with(b"endstream") {
            return Err(Broken);
        }
        let mut filters = match self.entry(dict, "Filter")? {
            Object::Array(items) => items,
            one => vec![one],
        };
        filters.retain(|f| !matches!(f, Object::Null));
        match filters.as_slice() {
            [] => {
                if raw.len() as u64 > most {
                    return Err(TooBig);
                }
                self.room = self.room.saturating_sub(raw.len() as u64);
                Ok(raw.to_vec())
            }
            [Object::Name(name)] if name == b"FlateDecode" => {
                let mut data = Vec::new();
                let mut unpacked = ZlibDecoder::new(raw).take(most.saturating_add(1));
                unpacked.read_to_end(&mut data).map_err(|_| Broken)?;
                if data.len() as u64 > most {
                    return Err(TooBig);
                }
                self.room = self.room.saturating_sub(data.len() as u64);
                let parameters = match self.entry(dict, "DecodeParms")? {
                    Object::Array(items) => items.into_iter().next().unwrap_or(Object::Null),
                    one => one,
                };
                match self.resolve(&parameters)? {
                    Object::Dict(parameters) => predicted(data, &parameters),
                    _ => Ok(data),
                }
            }
            _ => Err(Unreadable::Filter),
        }
    }

    fn packed(&mut self, number: u32) -> Result<Rc<Packed>> {
        if let Some(packed) = self.packed.get(&number) {
            return Ok(packed.clone());
        }
        // An object stream is never inside another one.
        let Some(&Entry::At(offset, _)) = self.entries.get(&number) else {
            return Err(Broken);
        };
        let (header, value, start) = self.indirect(offset)?;
        let (Object::Dict(dict), Some(start)) = (value, start) else {
            return Err(Broken);
        };
        if header.0 != u64::from(number) || !dict.is("Type", "ObjStm") {
            return Err(Broken);
        }
        let count = offset_of(dict.get("N").ok_or(Broken)?)?;
        let first = offset_of(dict.get("First").ok_or(Broken)?)?;
        if count > ITEMS {
            return Err(TooBig);
        }
        let length = self.length(&dict)?;
        let data = self.structural(&dict, start, length)?;
        // The objects inside are read as those of the file are.
        self.work = self.work.saturating_add(data.len() as u64);
        let mut lexer = Lexer::new(&data, 0);
        let mut places = Vec::new();
        for _ in 0..count {
            let number = u32::try_from(lexer.number()?).map_err(|_| Broken)?;
            let place = usize::try_from(lexer.number()?).map_err(|_| Broken)?;
            places.push((number, first.checked_add(place).ok_or(Broken)?));
        }
        self.charge(lexer.reached())?;
        let packed = Rc::new(Packed { data, places });
        self.packed.insert(number, packed.clone());
        Ok(packed)
    }

    fn catalog(&mut self) -> Result<Dict> {
        let root = self.trailer.get("Root").cloned().ok_or(Broken)?;
        match self.resolve(&root)? {
            Object::Dict(dict) => Ok(dict),
            _ => Err(Broken),
        }
    }

    /// The files in `/Names /EmbeddedFiles`, each stream once.
    pub(super) fn attachments(&mut self) -> Result<Vec<Attachment>> {
        let catalog = self.catalog()?;
        let Some(names) = self.under(&catalog, "Names")? else {
            return Ok(Vec::new());
        };
        let Some(tree) = names.get("EmbeddedFiles") else {
            return Ok(Vec::new());
        };
        let mut nodes = vec![(tree.clone(), 0)];
        let (mut seen, mut streams, mut files) = (HashSet::new(), HashSet::new(), Vec::new());
        let mut left = NODES;
        while let Some((node, depth)) = nodes.pop() {
            left = left.checked_sub(1).ok_or(TooBig)?;
            if let Object::Ref(number, _) = node
                && !seen.insert(number)
            {
                return Err(Broken);
            }
            let node = match self.resolve(&node)? {
                Object::Dict(node) => node,
                Object::Null => continue,
                _ => return Err(Broken),
            };
            match self.entry(&node, "Kids")? {
                Object::Array(kids) => {
                    if depth >= DEPTH || kids.len() + nodes.len() > left {
                        return Err(TooBig);
                    }
                    // The first is taken first, as it stands in the tree.
                    nodes.extend(kids.into_iter().rev().map(|kid| (kid, depth + 1)));
                }
                Object::Null => {}
                _ => return Err(Broken),
            }
            let pairs = match self.entry(&node, "Names")? {
                Object::Array(pairs) => pairs,
                Object::Null => continue,
                _ => return Err(Broken),
            };
            if !pairs.len().is_multiple_of(2) {
                return Err(Broken);
            }
            for pair in pairs.as_chunks::<2>().0 {
                left = left.checked_sub(1).ok_or(TooBig)?;
                self.file(&pair[0], &pair[1], &mut streams, &mut files)?;
            }
        }
        Ok(files)
    }

    /// What one file specification holds.
    fn file(
        &mut self,
        key: &Object,
        specification: &Object,
        streams: &mut HashSet<(u32, u16)>,
        files: &mut Vec<Attachment>,
    ) -> Result<()> {
        let specification = match self.resolve(specification)? {
            Object::Dict(specification) => specification,
            Object::Null => return Ok(()),
            _ => return Err(Broken),
        };
        // One without its content only names a file elsewhere.
        let Some(embedded) = self.under(&specification, "EF")? else {
            return Ok(());
        };
        let mut name = self.entry(&specification, "UF")?;
        if !matches!(name, Object::Text(_)) {
            name = self.entry(&specification, "F")?;
        }
        if !matches!(name, Object::Text(_)) {
            name = self.resolve(key)?;
        }
        let name = match name {
            Object::Text(bytes) => text(&bytes),
            _ => String::new(),
        };
        // Readers differ in which of these they open, so each one counts.
        for key in ["UF", "F", "Unix", "Mac", "DOS"] {
            let Some(value) = embedded.get(key) else {
                continue;
            };
            let &Object::Ref(number, generation) = value else {
                return Err(Broken);
            };
            if !streams.insert((number, generation)) {
                continue;
            }
            match self.object(number, generation)? {
                (Object::Dict(dict), Some(start)) => {
                    if files.len() == FILES {
                        return Err(TooBig);
                    }
                    let data = self.stream(&dict, start)?;
                    files.push(Attachment {
                        name: name.clone(),
                        data,
                    });
                }
                (Object::Null, _) => {}
                _ => return Err(Broken),
            }
        }
        Ok(())
    }

    /// The signature of a field of the form that reaches furthest. The signature with which Adobe
    /// gives a form the right to be saved stands in `/Perms` and in no field.
    pub(super) fn signature(&mut self) -> Result<Option<Signature>> {
        let catalog = self.catalog()?;
        let Some(form) = self.under(&catalog, "AcroForm")? else {
            return Ok(None);
        };
        let Object::Array(fields) = self.entry(&form, "Fields")? else {
            return Ok(None);
        };
        if fields.len() > NODES {
            return Err(TooBig);
        }
        // Whether the field, or one above it, is one of signatures.
        let mut fields: Vec<(Object, bool, u32)> =
            fields.into_iter().map(|f| (f, false, 0)).collect();
        let (mut seen, mut left) = (HashSet::new(), NODES);
        let mut found: Option<Signature> = None;
        while let Some((field, signs, depth)) = fields.pop() {
            left = left.checked_sub(1).ok_or(TooBig)?;
            if let Object::Ref(number, _) = field
                && !seen.insert(number)
            {
                continue;
            }
            let Object::Dict(field) = self.resolve(&field)? else {
                continue;
            };
            let signs = match field.get("FT") {
                Some(_) => field.is("FT", "Sig"),
                None => signs,
            };
            if let Object::Array(kids) = self.entry(&field, "Kids")? {
                if depth >= DEPTH || kids.len() + fields.len() > left {
                    return Err(TooBig);
                }
                fields.extend(kids.into_iter().map(|kid| (kid, signs, depth + 1)));
            }
            if !signs {
                continue;
            }
            let Some(dict) = self.under(&field, "V")? else {
                continue;
            };
            // A time stamp is nobody's signature.
            if dict.is("Type", "DocTimeStamp") || dict.is("SubFilter", "ETSI.RFC3161") {
                continue;
            }
            let Some(end) = self.signed_end(&dict)? else {
                continue;
            };
            if found.as_ref().is_none_or(|other| other.end < end) {
                found = Some(Signature { end, dict });
            }
        }
        Ok(found)
    }

    /// `/ByteRange [0 a b c]`: everything from the start to `b + c`, but the signature itself.
    fn signed_end(&mut self, signature: &Dict) -> Result<Option<usize>> {
        let Object::Array(range) = self.entry(signature, "ByteRange")? else {
            return Ok(None);
        };
        let range: Vec<usize> = range.iter().filter_map(|n| offset_of(n).ok()).collect();
        let [0, gap, after, count] = range[..] else {
            return Ok(None);
        };
        let end = after.checked_add(count);
        Ok(end.filter(|end| gap <= after && *end <= self.data.len()))
    }

    /// A value of a dictionary of this file: a text, or the first of a list of texts.
    pub(super) fn first_text(&mut self, dict: &Dict, key: &str) -> Result<Option<Vec<u8>>> {
        let mut value = self.entry(dict, key)?;
        if let Object::Array(items) = value {
            value = match items.first() {
                Some(first) => self.resolve(first)?,
                None => Object::Null,
            };
        }
        Ok(match value {
            Object::Text(bytes) => Some(bytes),
            _ => None,
        })
    }
}

/// The PNG predictors, which cross-reference streams use.
fn predicted(data: Vec<u8>, parameters: &Dict) -> Result<Vec<u8>> {
    let number = |key: &str, without: usize| match parameters.get(key) {
        Some(value) => offset_of(value),
        None => Ok(without),
    };
    let predictor = number("Predictor", 1)?;
    if predictor == 1 {
        return Ok(data);
    }
    if !(10..=15).contains(&predictor) {
        return Err(Unreadable::Filter);
    }
    let columns = number("Columns", 1)?;
    let (colors, bits) = (number("Colors", 1)?, number("BitsPerComponent", 8)?);
    if !(1..=1 << 20).contains(&columns) || !(1..=32).contains(&colors) || !(1..=16).contains(&bits)
    {
        return Err(Broken);
    }
    let row = (columns * colors * bits).div_ceil(8);
    let pixel = (colors * bits).div_ceil(8);
    if !data.len().is_multiple_of(row + 1) {
        return Err(Broken);
    }
    let mut out: Vec<u8> = Vec::with_capacity(data.len() / (row + 1) * row);
    for line in data.chunks_exact(row + 1) {
        let start = out.len();
        for at in 0..row {
            let byte = line[at + 1];
            let left = if at >= pixel {
                out[start + at - pixel]
            } else {
                0
            };
            let up = if start >= row {
                out[start + at - row]
            } else {
                0
            };
            let corner = if start >= row && at >= pixel {
                out[start + at - row - pixel]
            } else {
                0
            };
            let guess = match line[0] {
                0 => 0,
                1 => left,
                2 => up,
                3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                4 => paeth(left, up, corner),
                _ => return Err(Broken),
            };
            out.push(byte.wrapping_add(guess));
        }
    }
    Ok(out)
}

fn paeth(left: u8, up: u8, corner: u8) -> u8 {
    let guess = i16::from(left) + i16::from(up) - i16::from(corner);
    let off = |byte: u8| (guess - i16::from(byte)).abs();
    if off(left) <= off(up) && off(left) <= off(corner) {
        left
    } else if off(up) <= off(corner) {
        up
    } else {
        corner
    }
}

/// A text of a PDF: UTF-16 or UTF-8 behind its mark, or else one byte for each letter. The
/// names that matter here are plain, so the few letters that PDF places differently do not.
fn text(bytes: &[u8]) -> String {
    if let Some(wide) = bytes.strip_prefix(&[0xfe, 0xff]) {
        let units = wide
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u16::from_be_bytes(*p));
        return char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect();
    }
    if let Some(utf8) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return String::from_utf8_lossy(utf8).into_owned();
    }
    bytes.iter().map(|b| char::from(*b)).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// What is unpacked for a whole file has one bound, for all its streams together.
    #[test]
    fn no_more_is_unpacked_than_there_is_room_for() {
        let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), Default::default());
        std::io::Write::write_all(&mut packed, &[b' '; 1000]).unwrap();
        let packed = packed.finish().unwrap();
        let mut data = b"%PDF-1.7\n".to_vec();
        let place = data.len();
        let mut objects = vec![
            "<</Names 2 0 R>>".to_owned(),
            "<</EmbeddedFiles<</Names[(a) 3 0 R]>>>>".to_owned(),
            "<</EF<</F 4 0 R>>>>".to_owned(),
        ];
        let mut places = Vec::new();
        for (at, object) in objects.drain(..).enumerate() {
            places.push(data.len());
            data.extend(format!("{} 0 obj\n{object}\nendobj\n", at + 1).bytes());
        }
        places.push(data.len());
        let length = packed.len();
        data.extend(format!("4 0 obj\n<</Filter/FlateDecode/Length {length}>>stream\n").bytes());
        data.extend(&packed);
        data.extend(b"\nendstream\nendobj\n");
        let start = data.len();
        data.extend(b"xref\n0 5\n0000000000 65535 f \n");
        for place in places {
            data.extend(format!("{place:010} 00000 n \n").bytes());
        }
        data.extend(format!("trailer\n<</Root 1 0 R>>\nstartxref\n{start}\n%%EOF").bytes());
        assert!(place < start);
        let files = |room| Document::open(&data, room)?.attachments().map(|f| f.len());
        assert_eq!(files(1000), Ok(1));
        assert_eq!(files(999), Err(TooBig));
    }

    #[test]
    fn a_length_that_cannot_be_read_does_not_count_against_the_next_one() {
        let data = b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\nstartxref\n9\n%%EOF";
        let mut document = Document {
            data,
            entries: HashMap::from([(1, Entry::At(999, 0))]),
            trailer: Dict::default(),
            sections: 1,
            room: 1000,
            structure: 1000,
            work: 1000,
            entries_left: 10,
            packed: HashMap::new(),
            depth: 0,
        };
        // The object with the length is broken; then one that is no number.
        for length in [Object::Ref(1, 0), Object::Bool] {
            let dict = Dict(HashMap::from([(b"Length".to_vec(), length)]));
            for _ in 0..9 {
                assert_eq!(document.length(&dict), Err(Broken));
                assert_eq!(document.depth, 0);
            }
        }
    }
}
