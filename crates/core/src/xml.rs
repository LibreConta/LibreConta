//! XML that the program writes and reads, and the ZIP files it arrives in.
//!
//! Written text is escaped. Read files are untrusted: no DTD, no own entities, and limits
//! on size, depth, elements and archive entries.

use std::io::{Cursor, Read};

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;

use crate::{Error, Result};

/// SPV accepts files up to 10 MB.
pub(crate) const XML_LIMIT: usize = 10 * 1024 * 1024;
const DEPTH_LIMIT: usize = 40;
const NODE_LIMIT: usize = 200_000;
/// The widest elements are forms of the yearly statements: `F30` of a micro entity has up to 558.
const ATTRIBUTE_LIMIT: usize = 1_000;

pub(crate) const ZIP_LIMIT: usize = 20 * 1024 * 1024;
const ZIP_ENTRIES: usize = 20;
const ZIP_TOTAL: u64 = 30 * 1024 * 1024;
const ZIP_NAME: usize = 200;

/// A document being written, indented by one space per level.
pub(crate) struct Writer {
    out: String,
    open: Vec<String>,
}

/// Escapes markup, and replaces the characters that XML 1.0 cannot carry.
fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\n' | '\r' | '\t' => out.push(' '),
            c if c < ' ' || c == '\u{fffe}' || c == '\u{ffff}' => out.push(' '),
            c => out.push(c),
        }
    }
}

impl Writer {
    pub fn new() -> Self {
        Writer {
            out: "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n".to_owned(),
            open: Vec::new(),
        }
    }

    fn tag<K: AsRef<str>, V: AsRef<str>>(&mut self, name: &str, attributes: &[(K, V)]) {
        self.out.push_str(&" ".repeat(self.open.len()));
        self.out.push('<');
        self.out.push_str(name);
        for (key, value) in attributes {
            self.out.push(' ');
            self.out.push_str(key.as_ref());
            self.out.push_str("=\"");
            escape(value.as_ref(), &mut self.out);
            self.out.push('"');
        }
    }

    pub fn open<K: AsRef<str>, V: AsRef<str>>(&mut self, name: &str, attributes: &[(K, V)]) {
        self.tag(name, attributes);
        self.out.push_str(">\n");
        self.open.push(name.to_owned());
    }

    pub fn start(&mut self, name: &str) {
        self.open::<&str, &str>(name, &[]);
    }

    pub fn empty<K: AsRef<str>, V: AsRef<str>>(&mut self, name: &str, attributes: &[(K, V)]) {
        self.tag(name, attributes);
        self.out.push_str("/>\n");
    }

    pub fn leaf_with<K: AsRef<str>, V: AsRef<str>>(
        &mut self,
        name: &str,
        attributes: &[(K, V)],
        text: &str,
    ) {
        self.tag(name, attributes);
        self.out.push('>');
        escape(text, &mut self.out);
        self.out.push_str("</");
        self.out.push_str(name);
        self.out.push_str(">\n");
    }

    pub fn leaf(&mut self, name: &str, text: &str) {
        self.leaf_with::<&str, &str>(name, &[], text);
    }

    /// A leaf only when there is something to say.
    pub fn optional(&mut self, name: &str, text: &str) {
        if !text.trim().is_empty() {
            self.leaf(name, text.trim());
        }
    }

    pub fn close(&mut self) {
        if let Some(name) = self.open.pop() {
            self.out.push_str(&" ".repeat(self.open.len()));
            self.out.push_str("</");
            self.out.push_str(&name);
            self.out.push_str(">\n");
        }
    }

    pub fn finish(mut self) -> String {
        while !self.open.is_empty() {
            self.close();
        }
        self.out
    }
}

/// An element of a read document. Names lose their namespace prefix.
#[derive(Debug, Clone, Default)]
pub(crate) struct Node {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub text: String,
    pub children: Vec<Node>,
}

impl Node {
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// The first element on a path like `Party/PostalAddress`.
    pub fn at(&self, path: &str) -> Option<&Node> {
        path.split('/')
            .try_fold(self, |node, name| node.child(name))
    }

    /// The text on a path, empty when the element is missing.
    pub fn value(&self, path: &str) -> &str {
        self.at(path).map_or("", |n| n.text.trim())
    }

    pub fn attribute(&self, name: &str) -> &str {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map_or("", |(_, value)| value.as_str())
    }
}

fn broken(what: &str) -> Error {
    Error::Invalid(format!("Fișierul XML nu poate fi citit: {what}"))
}

fn element(start: &BytesStart<'_>) -> Result<Node> {
    let mut node = Node {
        name: start.local_name().as_ref().to_owned(),
        ..Node::default()
    };
    for attribute in start.attributes() {
        let attribute = attribute.map_err(|_| broken("atribut greșit"))?;
        if node.attributes.len() == ATTRIBUTE_LIMIT {
            return Err(broken("prea multe atribute"));
        }
        // Only the five predefined entities resolve here.
        let value = attribute
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(|_| broken("entitate nepermisă"))?;
        node.attributes
            .push((attribute.key.as_ref().to_owned(), value.into_owned()));
    }
    Ok(node)
}

/// Reads a whole document and gives its root element.
pub(crate) fn parse(bytes: &[u8]) -> Result<Node> {
    if bytes.len() > XML_LIMIT {
        return Err(broken("fișierul este prea mare"));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| broken("nu este în UTF-8"))?;
    let mut reader = Reader::from_str(text.strip_prefix('\u{feff}').unwrap_or(text));
    let mut open: Vec<Node> = Vec::new();
    let mut root = None;
    let mut count = 0_usize;
    loop {
        let event = reader.read_event().map_err(|_| broken("sintaxă greșită"))?;
        let closed = match event {
            Event::Start(start) => {
                count += 1;
                if count > NODE_LIMIT || open.len() >= DEPTH_LIMIT {
                    return Err(broken("structură prea mare"));
                }
                open.push(element(&start)?);
                continue;
            }
            Event::Empty(start) => {
                count += 1;
                if count > NODE_LIMIT {
                    return Err(broken("structură prea mare"));
                }
                element(&start)?
            }
            Event::End(_) => open.pop().ok_or_else(|| broken("element închis greșit"))?,
            Event::Text(content) => {
                if let Some(node) = open.last_mut() {
                    node.text.push_str(&content.xml10_content());
                }
                continue;
            }
            Event::CData(content) => {
                if let Some(node) = open.last_mut() {
                    node.text.push_str(&content);
                }
                continue;
            }
            Event::GeneralRef(reference) => {
                let c = match reference
                    .resolve_char_ref()
                    .map_err(|_| broken("referință greșită"))?
                {
                    Some(c) => c.to_string(),
                    None => quick_xml::escape::resolve_predefined_entity(&reference)
                        .ok_or_else(|| broken("entitate nepermisă"))?
                        .to_owned(),
                };
                if let Some(node) = open.last_mut() {
                    node.text.push_str(&c);
                }
                continue;
            }
            Event::DocType(_) => return Err(broken("declarația DOCTYPE nu este permisă")),
            Event::Decl(_) | Event::PI(_) | Event::Comment(_) => continue,
            Event::Eof => break,
        };
        match open.last_mut() {
            Some(parent) => parent.children.push(closed),
            None if root.is_none() => root = Some(closed),
            None => return Err(broken("mai multe elemente rădăcină")),
        }
    }
    if !open.is_empty() {
        return Err(broken("document incomplet"));
    }
    root.ok_or_else(|| broken("document gol"))
}

fn bad_zip(what: &str) -> Error {
    Error::Invalid(format!("Arhiva ZIP nu poate fi citită: {what}"))
}

pub(crate) fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

/// The XML and PDF files of an archive, held in memory. Nothing is written to disk.
pub(crate) fn unzip(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    if bytes.len() > ZIP_LIMIT {
        return Err(bad_zip("fișierul este prea mare"));
    }
    let mut archive =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| bad_zip("format greșit"))?;
    if archive.len() > ZIP_ENTRIES {
        return Err(bad_zip("prea multe fișiere"));
    }
    let mut files = Vec::new();
    let mut total = 0_u64;
    for at in 0..archive.len() {
        let entry = archive
            .by_index(at)
            .map_err(|_| bad_zip("intrare greșită"))?;
        let name = entry
            .name()
            .map_err(|_| bad_zip("nume de fișier greșit"))?
            .into_owned();
        let lower = name.to_ascii_lowercase();
        if name.len() > ZIP_NAME
            || name.contains(['/', '\\'])
            || name.contains("..")
            || name.chars().any(char::is_control)
            || !(lower.ends_with(".xml") || lower.ends_with(".pdf"))
        {
            return Err(bad_zip("conține un fișier cu nume nepermis"));
        }
        // The declared size is not trusted: reading stops at the limit.
        let mut content = Vec::new();
        entry
            .take(XML_LIMIT as u64 + 1)
            .read_to_end(&mut content)
            .map_err(|_| bad_zip("un fișier este deteriorat"))?;
        total += content.len() as u64;
        if content.len() > XML_LIMIT || total > ZIP_TOTAL {
            return Err(bad_zip("conținutul este prea mare"));
        }
        files.push((name, content));
    }
    Ok(files)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn writes_escaped_text() {
        let mut w = Writer::new();
        w.open("a", &[("name", "Tom & \"Jerry\" <1>\u{1}")]);
        w.leaf("b", "x > y & 'z'\nnext");
        w.optional("c", "  ");
        let text = w.finish();
        assert_eq!(
            text,
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <a name=\"Tom &amp; &quot;Jerry&quot; &lt;1&gt; \">\n \
             <b>x &gt; y &amp; &apos;z&apos; next</b>\n</a>\n"
        );
        let root = parse(text.as_bytes()).unwrap();
        assert_eq!(root.value("b"), "x > y & 'z' next");
        assert_eq!(root.attribute("name"), "Tom & \"Jerry\" <1> ");
    }

    #[test]
    fn takes_elements_as_wide_as_the_statements_and_no_wider() {
        let element = |wide: usize| {
            let attributes: String = (0..wide).map(|at| format!(" a{at}=\"1\"")).collect();
            format!("<F30{attributes}/>")
        };
        let root = parse(element(ATTRIBUTE_LIMIT).as_bytes()).unwrap();
        assert_eq!(root.attributes.len(), ATTRIBUTE_LIMIT);
        assert!(root.attributes.len() >= 558);
        assert!(parse(element(ATTRIBUTE_LIMIT + 1).as_bytes()).is_err());
    }

    #[test]
    fn refuses_hostile_documents() {
        for text in [
            "<!DOCTYPE a [<!ENTITY x \"y\">]><a>&x;</a>",
            "<!DOCTYPE a SYSTEM \"file:///etc/passwd\"><a/>",
            "<a>&unknown;</a>",
            "<a b=\"&unknown;\"/>",
            "<a><b></a>",
            "<a/><a/>",
            "",
            "<a>",
        ] {
            assert!(parse(text.as_bytes()).is_err(), "{text}");
        }
        let deep = "<a>".repeat(100) + &"</a>".repeat(100);
        assert!(parse(deep.as_bytes()).is_err());
        assert!(parse(&[b' '; XML_LIMIT + 1]).is_err());
        assert!(parse(&[b'<', b'a', b'>', 0xff, b'<', b'/', b'a', b'>']).is_err());
        assert_eq!(
            parse(b"<x:a>1&amp;&#65;<![CDATA[<]]></x:a>").unwrap().text,
            "1&A<"
        );
    }

    fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut out);
        let options = zip::write::SimpleFileOptions::default();
        for (name, content) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(content).unwrap();
        }
        zip.finish().unwrap();
        out.into_inner()
    }

    #[test]
    fn archives_have_limits() {
        let good = archive(&[("1.xml", b"<a/>")]);
        assert!(is_zip(&good));
        assert_eq!(unzip(&good).unwrap()[0].1, b"<a/>");
        assert!(unzip(&archive(&[("../1.xml", b"")])).is_err());
        assert!(unzip(&archive(&[("a/1.xml", b"")])).is_err());
        assert!(unzip(&archive(&[("1.exe", b"")])).is_err());
        let many: Vec<String> = (0..21).map(|n| format!("{n}.xml")).collect();
        let many: Vec<(&str, &[u8])> = many.iter().map(|n| (n.as_str(), &b""[..])).collect();
        assert!(unzip(&archive(&many)).is_err());
        let bomb = vec![b' '; XML_LIMIT + 1];
        assert!(unzip(&archive(&[("1.xml", &bomb)])).is_err());
        assert!(unzip(b"PK\x03\x04junk").is_err());
    }
}
