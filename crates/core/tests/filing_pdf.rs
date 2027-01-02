//! What a PDF says is what its current revision names: the files here are built byte by byte,
//! with the cross-references, the object streams and the appended revisions of real programs.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

use flate2::Compression;
use flate2::write::ZlibEncoder;
use libreconta_core::filing::read::{
    Shelf, Unreadable, archive_in, declaration_in, inside_pdf, is_signed, may_hold_signature,
    signer,
};
use libreconta_core::filing::{Filing, State};
use libreconta_core::ledger::{Actor, Ledger};

const POPESCU: &[u8] = include_bytes!("data/filing/popescu.der");

fn d300(sum: u32) -> String {
    format!(
        r#"<?xml version="1.0"?><declaratie300 xmlns="mfp:anaf:dgti:d300:declaratie:v12" luna="2" an="2026" cui="98765438" totalPlata_A="{sum}"/>"#
    )
}

fn deflated(data: &[u8]) -> Vec<u8> {
    let mut packed = ZlibEncoder::new(Vec::new(), Compression::default());
    packed.write_all(data).unwrap();
    packed.finish().unwrap()
}

#[derive(Clone, Copy)]
enum Entry {
    Free,
    At(usize),
    In(u32, u32),
}

/// A PDF that grows revision by revision, as when a program saves over it.
#[derive(Clone)]
struct Pdf {
    data: Vec<u8>,
    /// The entries of the revision that is being written.
    new: BTreeMap<u32, Entry>,
    previous: Option<usize>,
    size: u32,
    root: u32,
}

impl Pdf {
    /// With a page, so that other readers of PDF can be asked about the same files.
    fn new() -> Pdf {
        let mut pdf = Pdf {
            data: b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec(),
            new: BTreeMap::new(),
            previous: None,
            size: 1,
            root: 1,
        };
        pdf.object(98, "<</Type/Pages/Kids[99 0 R]/Count 1>>")
            .object(99, "<</Type/Page/Parent 98 0 R/MediaBox[0 0 99 99]>>");
        pdf
    }

    fn put(&mut self, number: u32, entry: Entry) {
        self.new.insert(number, entry);
        self.size = self.size.max(number + 1);
    }

    fn object(&mut self, number: u32, body: &str) -> &mut Pdf {
        self.put(number, Entry::At(self.data.len()));
        write!(self.data, "{number} 0 obj\n{body}\nendobj\n").unwrap();
        self
    }

    fn stream(&mut self, number: u32, keys: &str, data: &[u8]) -> &mut Pdf {
        self.put(number, Entry::At(self.data.len()));
        let length = data.len();
        write!(
            self.data,
            "{number} 0 obj\n<<{keys}/Length {length}>>stream\r\n"
        )
        .unwrap();
        self.data.extend(data);
        self.data.extend(b"\nendstream\nendobj\n");
        self
    }

    fn file(&mut self, number: u32, content: &[u8]) -> &mut Pdf {
        self.stream(
            number,
            "/Type/EmbeddedFile/Filter/FlateDecode",
            &deflated(content),
        )
    }

    /// Objects that are packed together in the stream `number`.
    fn packed(&mut self, number: u32, objects: &[(u32, &str)]) -> &mut Pdf {
        let (mut heads, mut bodies) = (String::new(), String::new());
        for (at, (own, body)) in objects.iter().enumerate() {
            heads += &format!("{own} {} ", bodies.len());
            bodies += body;
            bodies.push(' ');
            self.put(*own, Entry::In(number, u32::try_from(at).unwrap()));
        }
        let keys = format!(
            "/Type/ObjStm/N {}/First {}/Filter/FlateDecode",
            objects.len(),
            heads.len()
        );
        self.stream(number, &keys, &deflated((heads + &bodies).as_bytes()))
    }

    fn free(&mut self, number: u32) -> &mut Pdf {
        self.put(number, Entry::Free);
        self
    }

    fn ending(&mut self, start: usize) {
        write!(self.data, "startxref\n{start}\n%%EOF\n").unwrap();
        self.previous = Some(start);
        self.new.clear();
    }

    fn trailer(&self) -> String {
        let previous = self
            .previous
            .map_or(String::new(), |p| format!("/Prev {p}"));
        format!("/Size {}/Root {} 0 R{previous}", self.size, self.root)
    }

    /// Ends the revision with a cross-reference table.
    fn table(&mut self) -> Vec<u8> {
        self.table_with("")
    }

    fn table_with(&mut self, more: &str) -> Vec<u8> {
        let start = self.data.len();
        self.data.extend(b"xref\n0 1\n0000000000 65535 f \n");
        for (number, entry) in self.new.clone() {
            let line = match entry {
                Entry::At(at) => format!("{at:010} 00000 n "),
                Entry::Free => "0000000000 00001 f ".to_owned(),
                Entry::In(..) => continue,
            };
            write!(self.data, "{number} 1\n{line}\n").unwrap();
        }
        let trailer = self.trailer();
        write!(self.data, "trailer\n<<{trailer}{more}>>\n").unwrap();
        self.ending(start);
        self.data.clone()
    }

    fn rows(&self) -> (String, Vec<u8>) {
        let mut index = String::new();
        let mut rows = Vec::new();
        for (number, entry) in &self.new {
            index += &format!("{number} 1 ");
            let (kind, one, two) = match *entry {
                Entry::Free => (0, 0, 1),
                Entry::At(at) => (1, u32::try_from(at).unwrap(), 0),
                Entry::In(stream, at) => (2, stream, at),
            };
            rows.push(kind);
            rows.extend(one.to_be_bytes());
            rows.extend(u16::try_from(two).unwrap().to_be_bytes());
        }
        (index, rows)
    }

    /// The stream of a cross-reference, with the PNG predictor `Up` or without.
    fn reference_stream(&mut self, number: u32, predictor: bool) -> usize {
        let start = self.data.len();
        self.put(number, Entry::At(start));
        let (index, mut rows) = self.rows();
        let mut parameters = "";
        if predictor {
            let mut before = [0_u8; 7];
            let mut packed = Vec::new();
            for row in rows.chunks(7) {
                packed.push(2);
                for (at, byte) in row.iter().enumerate() {
                    packed.push(byte.wrapping_sub(before[at]));
                }
                before.copy_from_slice(row);
            }
            rows = packed;
            parameters = "/DecodeParms<</Columns 7/Predictor 12>>";
        }
        let rows = deflated(&rows);
        let keys = format!(
            "/Type/XRef/W[1 4 2]/Index[{index}]/Filter/FlateDecode{parameters}{}",
            self.trailer()
        );
        let length = rows.len();
        write!(
            self.data,
            "{number} 0 obj\n<<{keys}/Length {length}>>stream\n"
        )
        .unwrap();
        self.data.extend(rows);
        self.data.extend(b"\nendstream\nendobj\n");
        start
    }

    fn cross_stream(&mut self, number: u32, predictor: bool) -> Vec<u8> {
        let start = self.reference_stream(number, predictor);
        self.ending(start);
        self.data.clone()
    }
}

const CATALOG: &str = "<</Type/Catalog/Pages 98 0 R/Names 2 0 R>>";
const NAMES: &str = "<</EmbeddedFiles 3 0 R>>";
const TREE: &str = "<</Names[(d300) 4 0 R]>>";

fn specification(name: &str, stream: u32) -> String {
    format!("<</Type/Filespec/F({name})/UF({name})/EF<</F {stream} 0 R/UF {stream} 0 R>>>>")
}

/// A document with one attached file, not yet ended.
fn attached(content: &str) -> Pdf {
    let mut pdf = Pdf::new();
    pdf.object(1, CATALOG)
        .object(2, NAMES)
        .object(3, TREE)
        .object(4, &specification("d300.xml", 5))
        .file(5, content.as_bytes());
    pdf
}

fn packed_in_streams(content: &str) -> Pdf {
    let mut pdf = Pdf::new();
    let specification = specification("d300.xml", 5);
    pdf.file(5, content.as_bytes()).packed(
        6,
        &[(1, CATALOG), (2, NAMES), (3, TREE), (4, &specification)],
    );
    pdf
}

fn holds(pdf: &[u8]) -> Option<String> {
    let found = declaration_in(pdf).unwrap();
    found.map(|(xml, _)| String::from_utf8(xml).unwrap())
}

fn refused(pdf: &[u8]) -> Unreadable {
    let why = declaration_in(pdf).unwrap_err();
    assert!(inside_pdf(pdf).is_none() && !is_signed(pdf) && signer(pdf).is_none());
    why
}

/// A file in which the programs that save over it leave every kind of cross-reference.
fn every_way() -> Vec<(&'static str, Vec<u8>)> {
    let xml = d300(5);
    let table = attached(&xml).table();
    let stream = attached(&xml).cross_stream(9, false);
    let predicted = attached(&xml).cross_stream(9, true);
    let packed = packed_in_streams(&xml).cross_stream(9, true);
    // For old and new readers: the packed objects are hidden from the old ones.
    let mut hybrid = packed_in_streams(&xml);
    let hidden = hybrid.reference_stream(9, false);
    for number in [1, 2, 3, 4] {
        hybrid.free(number);
    }
    let hybrid = hybrid.table_with(&format!("/XRefStm {hidden}"));
    // Some writers leave the hidden ones out of the table altogether.
    let mut silent = packed_in_streams(&xml);
    let hidden = silent.reference_stream(9, false);
    let silent = silent.table_with(&format!("/XRefStm {hidden}"));
    vec![
        ("table", table),
        ("stream", stream),
        ("predicted", predicted),
        ("packed", packed),
        ("hybrid", hybrid),
        ("silent", silent),
    ]
}

#[test]
fn every_kind_of_cross_reference_leads_to_the_attachment() {
    for (kind, pdf) in every_way() {
        let (xml, name) = inside_pdf(&pdf).unwrap_or_else(|| panic!("{kind}"));
        assert_eq!(xml, d300(5).as_bytes(), "{kind}");
        assert_eq!(name.as_deref(), Some("d300"), "{kind}");
        assert!(!is_signed(&pdf) && archive_in(&pdf).unwrap().is_none());
    }
}

#[test]
fn an_attachment_that_was_replaced_is_not_read_again() {
    for stream in [false, true] {
        let mut pdf = attached(&d300(1));
        let end = |pdf: &mut Pdf| {
            if stream {
                pdf.cross_stream(20, true)
            } else {
                pdf.table()
            }
        };
        let first = end(&mut pdf);
        assert_eq!(holds(&first), Some(d300(1)));
        // "DEBLOCARE": the tree has nothing; the old bytes stay where they were.
        pdf.object(3, "<</Names[]>>");
        let unlocked = end(&mut pdf);
        assert_eq!(&unlocked[..first.len()], &first[..]);
        assert_eq!(holds(&unlocked), None);
        // Validated once more, with other amounts, in a new object.
        pdf.object(3, "<</Names[(d300) 7 0 R]>>")
            .object(7, &specification("d300.xml", 8))
            .file(8, d300(2).as_bytes());
        let again = end(&mut pdf);
        assert_eq!(holds(&again), Some(d300(2)));
        // A third time in the same objects.
        pdf.file(8, d300(3).as_bytes());
        assert_eq!(holds(&end(&mut pdf)), Some(d300(3)));
    }
}

#[test]
fn an_attachment_that_was_removed_is_none() {
    let old = attached(&d300(1));
    let removed: [&dyn Fn(&mut Pdf); 5] = [
        &|pdf| {
            pdf.object(1, "<</Type/Catalog/Pages 98 0 R>>");
        },
        &|pdf| {
            pdf.object(2, "<</JavaScript 3 0 R>>");
        },
        &|pdf| {
            pdf.free(3);
        },
        &|pdf| {
            pdf.free(5);
        },
        // The name of the file stays, without its content.
        &|pdf| {
            pdf.object(4, "<</Type/Filespec/F(d300.xml)>>");
        },
    ];
    for (at, remove) in removed.iter().enumerate() {
        let mut pdf = old.clone();
        pdf.table();
        remove(&mut pdf);
        let pdf = pdf.table();
        assert_eq!(declaration_in(&pdf), Ok(None), "{at}");
        assert!(inside_pdf(&pdf).is_none(), "{at}");
    }
}

#[test]
fn two_declarations_that_differ_are_no_answer() {
    let mut pdf = attached(&d300(1));
    pdf.object(3, "<</Kids[10 0 R 11 0 R]>>")
        .object(10, "<</Names[(a) 4 0 R]>>")
        .object(11, "<</Names[(b) 7 0 R]>>")
        .object(7, &specification("b.xml", 8))
        .file(8, d300(1).as_bytes());
    let same = pdf.clone().table();
    assert_eq!(holds(&same), Some(d300(1)), "the same content twice is one");
    pdf.file(8, d300(2).as_bytes());
    let differ = pdf.clone().table();
    assert_eq!(refused(&differ), Unreadable::Several);
    assert!(
        declaration_in(&differ)
            .unwrap_err()
            .to_string()
            .contains("mai multe")
    );
    // One that a reader would open by `/F` and another by `/UF`.
    let mut two = attached(&d300(1));
    two.object(4, "<</F(d300.xml)/EF<</F 5 0 R/UF 8 0 R>>>>")
        .file(8, d300(2).as_bytes());
    assert_eq!(refused(&two.table()), Unreadable::Several);

    // A ZIP and a note stand beside the declaration.
    let mut pdf = attached(&d300(1));
    pdf.object(3, "<</Names[(d300) 4 0 R (z) 7 0 R (n) 9 0 R]>>")
        .object(7, &specification("acte.zip", 8))
        .file(8, b"PK\x03\x04 acte")
        .object(9, &specification("Erori si avertizari.txt", 10))
        .file(10, b"ATENTIE");
    let pdf = pdf.table();
    assert_eq!(holds(&pdf), Some(d300(1)));
    assert_eq!(archive_in(&pdf).unwrap().unwrap(), b"PK\x03\x04 acte");
}

/// `[0 a b c]` of the fixed width that a signer leaves for itself and fills in at the end.
const RANGE: &str = "[0 0000000000 0000000000 0000000000]";

/// Adds a signature field with its signature, ends the revision and fills in what is signed.
fn signed(pdf: &mut Pdf, object: u32) -> Vec<u8> {
    let hex: String = POPESCU.iter().map(|b| format!("{b:02x}")).collect();
    let field = object + 1;
    let form = object + 2;
    pdf.object(
        object,
        &format!("<</Type/Sig/Cert<{hex}>/Contents<00000000>/ByteRange{RANGE}>>"),
    )
    .object(field, &format!("<</FT/Sig/T(semnatura)/V {object} 0 R>>"))
    .object(form, &format!("<</SigFlags 3/Fields[{field} 0 R]>>"))
    .object(
        1,
        &format!("<</Type/Catalog/Pages 98 0 R/Names 2 0 R/AcroForm {form} 0 R>>"),
    );
    let mut bytes = pdf.table();
    let find = |from: usize, bytes: &[u8], what: &[u8]| {
        from + bytes[from..]
            .windows(what.len())
            .position(|w| w == what)
            .unwrap()
    };
    let at = find(0, &bytes, RANGE.as_bytes());
    let contents = find(0, &bytes[..at], b"/Contents<00000000>") + 9;
    let after = contents + 10;
    let range = format!("[0 {contents:010} {after:010} {:010}]", bytes.len() - after);
    bytes[at..at + RANGE.len()].copy_from_slice(range.as_bytes());
    pdf.data.clone_from(&bytes);
    bytes
}

#[test]
fn a_signature_counts_for_what_the_file_says_now() {
    let mut pdf = attached(&d300(1));
    pdf.table();
    let first = signed(&mut pdf, 10);
    assert!(is_signed(&first) && may_hold_signature(&first));
    assert_eq!(signer(&first).unwrap(), POPESCU);
    assert_eq!(holds(&first), Some(d300(1)));

    // Saved over with something else: what was signed is still what the file says.
    let mut noted = pdf.clone();
    let noted = noted.object(20, "<</Note(vazut)>>").table();
    assert!(is_signed(&noted) && signer(&noted).is_some());

    // The attachment changes after the signature: the signature is not for it.
    let mut changed = pdf.clone();
    let changed = changed.file(5, d300(9).as_bytes()).table();
    assert_eq!(holds(&changed), Some(d300(9)));
    assert!(!is_signed(&changed) && signer(&changed).is_none());
    assert!(may_hold_signature(&changed), "and it must not be lost");
    let mut removed = pdf.clone();
    assert!(!is_signed(&removed.object(3, "<</Names[]>>").table()));

    // Signed once more after the change.
    let mut again = pdf.clone();
    again.file(5, d300(9).as_bytes()).table();
    let again = signed(&mut again, 30);
    assert!(is_signed(&again));
    assert_eq!(holds(&again), Some(d300(9)));

    // The signature is taken out of the field.
    let mut cleared = pdf.clone();
    assert!(!is_signed(&cleared.object(11, "<</FT/Sig>>").table()));
}

#[test]
fn the_right_of_adobe_to_save_a_form_is_no_signature() {
    let mut pdf = attached(&d300(1));
    pdf.object(
        10,
        "<</Type/Sig/Contents<00>/ByteRange[0 10 20 30]/Filter/Adobe.PPKLite>>",
    )
    .object(11, "<</UR3 10 0 R>>")
    .object(12, "<</Fields[]/SigFlags 2>>")
    .object(
        1,
        "<</Type/Catalog/Pages 98 0 R/Names 2 0 R/AcroForm 12 0 R/Perms 11 0 R>>",
    );
    let pdf = pdf.table();
    assert!(!is_signed(&pdf) && signer(&pdf).is_none());
    assert_eq!(holds(&pdf), Some(d300(1)));
}

#[test]
fn a_file_without_any_cross_reference_must_hold_one_declaration() {
    let bare = |xml: &[String]| {
        let mut out = b"%PDF-1.4\n".to_vec();
        for (at, xml) in xml.iter().enumerate() {
            write!(
                out,
                "{at} 0 obj<</Type/EmbeddedFile>>stream\n{xml}\nendstream endobj\n"
            )
            .unwrap();
        }
        out
    };
    assert_eq!(holds(&bare(&[d300(1)])), Some(d300(1)));
    assert_eq!(refused(&bare(&[d300(1), d300(2)])), Unreadable::Several);
    // One declaration and no more: not the same twice, not after twenty other streams, not
    // outside a stream, not in a stream without the mark of a file, not beside one that is cut.
    assert_eq!(refused(&bare(&[d300(1), d300(1)])), Unreadable::Several);
    let mut many = vec!["<a/>".to_owned(); 20];
    many.extend([d300(1), d300(2)]);
    assert_eq!(refused(&bare(&many)), Unreadable::TooBig);
    let one = bare(&[d300(1)]);
    for more in [
        format!("7 0 obj<<>>stream\n{}\nendstream endobj\n", d300(2)),
        format!("7 0 obj({})endobj\n", d300(2)),
        format!("7 0 obj<<>> %\nstream\n{}\nendstream endobj\n", d300(2)),
    ] {
        let mut two = one.clone();
        two.extend(more.bytes());
        assert_eq!(refused(&two), Unreadable::Several, "{more}");
    }
    let mut cut = one.clone();
    cut.extend(b"7 0 obj<</Filter/FlateDecode>>stream\nxx\nendstream endobj\n");
    assert_eq!(refused(&cut), Unreadable::Broken);

    // Cut off, or with none at all.
    let whole = bare(&[d300(1)]);
    assert_eq!(refused(&whole[..whole.len() - 4]), Unreadable::Broken);
    assert_eq!(refused(&bare(&["<a/>".to_owned()])), Unreadable::Broken);
    // A real program writes a line of binary bytes first: its file was cut off.
    let mut real = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    real.extend(&whole[9..]);
    assert_eq!(refused(&real), Unreadable::Broken);
    // With a cross-reference that does not work, the bytes are not searched.
    for mark in ["xref\n", "trailer\n<<>>\n", "startxref\n5\n%%EOF\n"] {
        let mut broken = whole.clone();
        broken.extend(mark.as_bytes());
        assert_eq!(refused(&broken), Unreadable::Broken, "{mark}");
    }
}

#[test]
fn a_broken_file_says_that_it_cannot_be_read() {
    let good = attached(&d300(1)).table();
    // A revision that was begun and not finished hides what the file says now.
    for more in ["7 0 obj\n<<", "x"] {
        let mut begun = good.clone();
        begun.extend(more.as_bytes());
        assert_eq!(refused(&begun), Unreadable::Broken);
    }
    let mut padded = good.clone();
    padded.extend(b"\r\n\0\0\n");
    assert_eq!(holds(&padded), Some(d300(1)));

    let start = good.windows(10).rposition(|w| w == b"startxref\n").unwrap();
    for offset in [
        "0",
        "7",
        "999999999",
        "99999999999999999999999999",
        "-3",
        "",
    ] {
        let mut wrong = good[..start].to_vec();
        write!(wrong, "startxref\n{offset}\n%%EOF").unwrap();
        assert_eq!(refused(&wrong), Unreadable::Broken, "{offset}");
    }
    assert_eq!(refused(b"%PDF-1.4"), Unreadable::Broken);
    assert_eq!(refused(b""), Unreadable::Broken);

    let mut locked = attached(&d300(1));
    assert_eq!(
        refused(&locked.table_with("/Encrypt 9 0 R")),
        Unreadable::Encrypted
    );
    let mut other = attached(&d300(1));
    other.stream(5, "/Filter/LZWDecode", b"abc");
    assert_eq!(refused(&other.table()), Unreadable::Filter);
}

#[test]
fn loops_and_numbers_that_do_not_fit_end() {
    // `/Prev` that leads back.
    let mut pdf = attached(&d300(1));
    let start = pdf.data.len();
    pdf.previous = Some(start);
    assert_eq!(refused(&pdf.table()), Unreadable::Broken);
    // Two sections that name each other: the second `/Prev` is patched into the first.
    let mut pdf = attached(&d300(1));
    let first = pdf.data.len();
    pdf.previous = Some(99_999_999);
    pdf.table();
    let second = pdf.data.len();
    let mut both = pdf.table();
    let at = both.windows(8).position(|w| w == b"99999999").unwrap();
    both[at..at + 8].copy_from_slice(format!("{second:08}").as_bytes());
    assert!(first < second);
    assert_eq!(refused(&both), Unreadable::Broken);

    for tree in ["<</Kids[3 0 R]>>", "<</Kids[10 0 R]>>"] {
        let mut pdf = attached(&d300(1));
        pdf.object(3, tree).object(10, "<</Kids[3 0 R]>>");
        assert_eq!(refused(&pdf.table()), Unreadable::Broken, "{tree}");
    }
    // A stream whose length is itself, and an object stream that holds its own length.
    let mut pdf = attached(&d300(1));
    pdf.object(5, "<</Length 5 0 R>>stream\nx\nendstream");
    assert_eq!(refused(&pdf.table()), Unreadable::Broken);
    let mut pdf = packed_in_streams(&d300(1));
    pdf.object(
        6,
        "<</Type/ObjStm/N 1/First 4/Length 7 0 R>>stream\n7 0 5\nendstream",
    );
    pdf.put(7, Entry::In(6, 0));
    assert_eq!(refused(&pdf.cross_stream(9, false)), Unreadable::Broken);

    // Deeper than any real file, which would end the program without a bound.
    let deep = format!("<</Names {}", "[".repeat(200_000));
    let mut pdf = attached(&d300(1));
    pdf.object(3, &deep);
    assert_eq!(refused(&pdf.table()), Unreadable::TooBig);
    let mut pdf = attached(&d300(1));
    for number in 100..200 {
        pdf.object(number, &format!("<</Kids[{} 0 R]>>", number + 1));
    }
    pdf.object(3, "<</Kids[100 0 R]>>");
    assert_eq!(refused(&pdf.table()), Unreadable::TooBig);

    // A few bytes of a file that unpack to more values than any object has.
    let mut pdf = attached(&d300(1));
    let list = format!("3 0 <</Names[{}]>>", "0 ".repeat(600_000));
    pdf.stream(
        6,
        "/Type/ObjStm/N 1/First 4/Filter/FlateDecode",
        &deflated(list.as_bytes()),
    );
    pdf.put(3, Entry::In(6, 0));
    assert_eq!(refused(&pdf.cross_stream(9, false)), Unreadable::TooBig);

    // More revisions than any saving makes.
    let mut pdf = attached(&d300(1));
    pdf.table();
    for _ in 0..600 {
        pdf.table();
    }
    assert_eq!(refused(&pdf.data), Unreadable::TooBig);

    for keys in [
        "/W[1 4 2]/Size 5/Index[0 4000000000]",
        "/W[1 9 2]/Size 5",
        "/W[0 0 0]/Size 5",
        "/W[1 4 2]/Size 99999999999",
        "/W[1 4 2]/Size -1",
        "/W[1 4 2]/Size 5/Index[18446744073709551615 2]",
    ] {
        let mut pdf = attached(&d300(1));
        let start = pdf.data.len();
        write!(
            pdf.data,
            "9 0 obj\n<</Type/XRef{keys}/Root 1 0 R/Length 7>>stream\n\0\0\0\0\0\0\0\nendstream\nendobj\n"
        )
        .unwrap();
        pdf.ending(start);
        refused(&pdf.data);
    }
}

#[test]
fn what_is_gone_through_again_and_again_is_counted() {
    const LONG: usize = 1 << 20;
    let names: String = (0..1_000).map(|at| format!("(n{at}) 4 0 R ")).collect();
    let tree = format!("<</Names[{names}]>>");
    let space = " ".repeat(LONG);
    let comment = format!("%{}\n", "x".repeat(LONG));
    let file = specification("d300.xml", 5);
    // White space or a comment before a header, and white space after a number, which could
    // begin a reference, are gone through at each reading.
    let named = "<</UF 6 0 R/EF<</F 5 0 R>>>>".to_owned();
    for (before, fourth, sixth) in [
        (space.as_str(), file.clone(), None),
        (comment.as_str(), file.clone(), None),
        ("", format!("{file}{space}"), None),
        ("", named, Some(format!("1{space}"))),
    ] {
        let mut pdf = attached(&d300(1));
        pdf.object(3, &tree);
        let at = pdf.data.len();
        pdf.data.extend(before.bytes());
        pdf.object(4, &fourth);
        if !before.is_empty() {
            pdf.put(4, Entry::At(at));
        }
        if let Some(sixth) = sixth {
            pdf.object(6, &sixth);
        }
        assert_eq!(refused(&pdf.table()), Unreadable::TooBig);
    }
    // Read once, a long stretch is no fault.
    let mut pdf = attached(&d300(1));
    let at = pdf.data.len();
    pdf.data.extend(space.bytes());
    pdf.object(4, &file).put(4, Entry::At(at));
    assert_eq!(holds(&pdf.table()), Some(d300(1)));

    // Every section of a hybrid file names a stream: the same long one, five hundred times.
    for filter in ["", "/Filter/FlateDecode"] {
        let mut pdf = attached(&d300(1));
        // Packed blocks that give nothing take their time all the same.
        let mut rows = if filter.is_empty() {
            Vec::new()
        } else {
            let mut empty = vec![0x78, 0x01];
            empty.extend([0, 0, 0, 0xff, 0xff].repeat(LONG / 5));
            empty.extend([1, 0, 0, 0xff, 0xff, 0, 0, 0, 1]);
            empty
        };
        let before = if filter.is_empty() { LONG } else { 0 };
        let stream = pdf.data.len();
        pdf.data.extend(" ".repeat(before).bytes());
        let length = rows.len();
        write!(
            pdf.data,
            "9 0 obj\n<</Type/XRef/W[1 4 2]/Size 0{filter}/Length {length}>>stream\n"
        )
        .unwrap();
        pdf.data.append(&mut rows);
        pdf.data.extend(b"\nendstream\nendobj\n");
        let more = format!("/XRefStm {stream}");
        pdf.table_with(&more);
        for _ in 0..500 {
            pdf.table_with(&more);
        }
        assert_eq!(refused(&pdf.data), Unreadable::TooBig, "{filter}");
    }
}

/// Numbers that look random, the same at every run.
fn numbers() -> impl FnMut(usize) -> usize {
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    move |below| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        usize::try_from(seed % below as u64).unwrap()
    }
}

#[test]
fn a_file_that_is_cut_is_not_taken_for_an_older_one() {
    let mut pdf = attached(&d300(1));
    let first = pdf.table();
    pdf.file(5, d300(2).as_bytes());
    let second = pdf.table();
    pdf.object(3, "<</Names[]>>");
    let third = pdf.cross_stream(20, true);
    let answers = [
        (first.len(), Some(d300(1))),
        (second.len(), Some(d300(2))),
        (third.len(), None),
    ];
    for end in 0..=third.len() {
        let cut = &third[..end];
        // The line break after `%%EOF` is not needed.
        let whole = answers
            .iter()
            .find(|(len, _)| *len == end || len - 1 == end);
        match (declaration_in(cut), whole) {
            (Ok(found), Some((_, wanted))) => {
                assert_eq!(found.map(|d| d.0), wanted.clone().map(String::into_bytes));
            }
            (Err(_), None) => {}
            (said, _) => panic!("cut at {end}: {said:?}"),
        }
    }
}

#[test]
fn no_damage_to_a_file_stops_the_program() {
    let mut files: Vec<Vec<u8>> = every_way().into_iter().map(|(_, pdf)| pdf).collect();
    let mut pdf = attached(&d300(1));
    pdf.table();
    signed(&mut pdf, 10);
    pdf.file(5, d300(2).as_bytes());
    files.push(pdf.cross_stream(20, true));
    let mut next = numbers();
    let started = Instant::now();
    for whole in &files {
        for _ in 0..1_500 {
            let mut damaged = whole.clone();
            for _ in 0..=next(4) {
                if damaged.is_empty() {
                    break;
                }
                let at = next(damaged.len());
                match next(6) {
                    0 => damaged[at] ^= 1 << next(8),
                    1 => damaged[at] = b"0123456789<>[]()/ R"[next(19)],
                    2 => {
                        damaged.remove(at);
                    }
                    3 => damaged.insert(at, b"0<[(/ "[next(6)]),
                    4 => {
                        let end = at + next(damaged.len() - at);
                        let part = damaged[at..end].to_vec();
                        let to = next(damaged.len());
                        damaged.splice(to..to, part);
                    }
                    _ => damaged.truncate(at.max(1)),
                }
            }
            // Only that it answers.
            let _ = (
                declaration_in(&damaged),
                is_signed(&damaged),
                signer(&damaged),
            );
            let _ = archive_in(&damaged);
        }
    }
    let took = started.elapsed();
    assert!(took < Duration::from_secs(120), "{took:?}");
}

/// A form as ANAF publishes it: one revision, the right to save it, nothing attached.
fn blank() -> Pdf {
    let mut pdf = Pdf::new();
    pdf.object(1, CATALOG).object(2, "<</JavaScript 9 0 R>>");
    pdf.table();
    pdf
}

/// The same, after Reader has saved it with the XML that "Validare" attached.
fn validated(pdf: &mut Pdf, xml: &str) -> Vec<u8> {
    pdf.object(2, NAMES)
        .object(3, "<</Names[(D300.xml) 4 0 R]>>")
        .object(4, &specification("D300.xml", 5))
        .file(5, xml.as_bytes())
        .table()
}

const PLACE: &str = "formulare/D300/Februarie2026";
const FORM: &str = "formulare/D300/Februarie2026/D300_98765438_2026_02.pdf";
const NAME: &str = "D300_98765438_2026-02";

/// Writes a file `minutes` after the start of the test.
fn put(folder: &Path, place: &str, bytes: &[u8], minutes: u64) {
    let path = folder.join(place);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    let at = std::time::SystemTime::now() - Duration::from_secs(86_400 - minutes * 60);
    let file = std::fs::File::options().append(true).open(path).unwrap();
    file.set_modified(at).unwrap();
}

fn rows(ledger: &mut Ledger, folder: &Path) -> Vec<Filing> {
    ledger
        .filings_found(&Shelf::default().look(folder))
        .unwrap();
    ledger.filings().unwrap()
}

fn row(ledger: &mut Ledger, folder: &Path) -> Filing {
    let mut rows = rows(ledger, folder);
    assert_eq!(rows.len(), 1, "{rows:?}");
    rows.remove(0)
}

#[test]
fn the_validated_forms_are_listed_and_no_other_ones() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let good = validated(&mut blank(), &d300(5));
    put(folder, FORM, &good, 1);
    // Moved aside by the program, beside the forms, and in a folder that is no month.
    for place in [
        "formulare/D300/Februarie2026/D300_98765438_2026_02-modificat-1.pdf",
        "formulare/vechi.pdf",
        "formulare/D300/vechi.pdf",
        "formulare/D300/Februarie2026/alt/vechi.pdf",
        "alt/formulare/D300/Februarie2026/vechi.pdf",
    ] {
        put(folder, place, &validated(&mut blank(), &d300(7)), 2);
    }
    // Not validated: as it came, and saved over without an attachment.
    put(
        folder,
        "formulare/D390/Februarie2026/D390_98765438_2026_02.pdf",
        &blank().data,
        1,
    );
    let mut unlocked = blank();
    validated(&mut unlocked, &d300(1));
    let unlocked = unlocked.object(3, "<</Names[]>>").table();
    let march = "formulare/D300/Martie2026/D300_98765438_2026_03.pdf";
    put(folder, march, &unlocked, 1);
    // A form that was cut off while it was saved.
    let april = "formulare/D300/Aprilie2026/D300_98765438_2026_04.pdf";
    put(folder, april, &good[..good.len() - 20], 1);

    let mut ledger = Ledger::in_memory().unwrap();
    let one = row(&mut ledger, folder);
    assert_eq!(
        (one.name.as_str(), one.state, one.pdf, one.xml, one.signed),
        (NAME, State::Valid, true, false, false)
    );
    assert_eq!(
        (one.kind.as_str(), one.period.as_str()),
        ("D300", "2026-02")
    );
    assert_eq!(one.pdf_path, folder.join(FORM));

    let mut shelf = Shelf::default();
    shelf.look(folder);
    let unread: Vec<_> = shelf
        .unread(folder)
        .into_iter()
        .map(|u| (u.kind, u.period, u.form, u.why))
        .collect();
    let said = |period: &str, why| ("D300".to_owned(), period.to_owned(), true, why);
    assert_eq!(
        unread,
        [
            said("2026-04", Some(Unreadable::Broken)),
            said("2026-03", None),
        ]
    );
    // One that has changed since is not spoken of.
    put(folder, april, &good, 3);
    assert_eq!(shelf.unread(folder).len(), 1);
}

#[test]
fn a_form_and_the_xml_of_the_same_month_are_one_declaration_and_the_newer_wins() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let mut ledger = Ledger::in_memory().unwrap();
    let xml = format!("{NAME}.xml");
    let content = |filing: &Filing| {
        if filing.xml {
            std::fs::read(filing.xml_path()).unwrap()
        } else {
            let pdf = std::fs::read(&filing.pdf_path).unwrap();
            inside_pdf(&pdf).unwrap().0
        }
    };
    let mut form = blank();
    put(folder, &xml, d300(5).as_bytes(), 1);
    put(folder, FORM, &validated(&mut form, &d300(6)), 2);
    let one = row(&mut ledger, folder);
    assert_eq!(
        (one.name.as_str(), one.xml, one.conflict),
        (NAME, false, false)
    );
    assert_eq!(content(&one), d300(6).as_bytes());

    // "Generare XML" once more.
    put(folder, &xml, d300(7).as_bytes(), 3);
    assert_eq!(content(&row(&mut ledger, folder)), d300(7).as_bytes());

    // The program takes the XML out of the form for DUKIntegrator, and the form is changed
    // after that: the copy is not the declaration any more.
    put(folder, FORM, &validated(&mut form, &d300(8)), 4);
    put(folder, &xml, d300(8).as_bytes(), 5);
    let one = row(&mut ledger, folder);
    assert!(one.xml && one.pdf, "{one:?}");
    put(folder, FORM, &validated(&mut form, &d300(9)), 6);
    let one = row(&mut ledger, folder);
    assert_eq!((one.xml, one.conflict, one.signed), (false, false, false));
    assert_eq!(content(&one), d300(9).as_bytes());
    // Validated once more with the same amounts: the XML beside it is the older file.
    put(folder, &xml, d300(9).as_bytes(), 7);
    put(folder, FORM, &validated(&mut form, &d300(9)), 8);
    assert!(!row(&mut ledger, folder).xml);

    // A PDF that somebody signed after it, with other content: a person has to choose.
    std::fs::remove_file(folder.join(&xml)).unwrap();
    let mut other = attached(&d300(2));
    other.table();
    put(folder, &format!("{NAME}.pdf"), &signed(&mut other, 10), 9);
    let one = row(&mut ledger, folder);
    assert!(one.conflict && !one.signed, "{one:?}");
    assert!(one.may_go(true).is_err());
}

#[test]
fn a_form_that_was_sent_and_validated_again_does_not_go_without_a_word() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let mut ledger = Ledger::in_memory().unwrap();
    let admin = Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: false,
    };
    // Signed in Reader, which appends the signature.
    let mut form = blank();
    validated(&mut form, &d300(5));
    let first = signed(&mut form, 10);
    put(folder, FORM, &first, 1);
    let one = row(&mut ledger, folder);
    assert_eq!(
        (one.state, one.signer.as_str()),
        (State::Signed, "Popescu Ana")
    );
    ledger
        .filing_goes(&admin, one.id, "Popescu Ana", false, &one.digest)
        .unwrap();
    // The copy of what was sent, as the program keeps it, is the same row.
    put(folder, "depuse/1100000005.pdf", &first, 2);
    assert_eq!(row(&mut ledger, folder).id, one.id);

    // "DEBLOCARE", other amounts, "Validare": the old signature is not for them.
    form.object(3, "<</Names[]>>").table();
    put(folder, FORM, &validated(&mut form, &d300(6)), 3);
    let changed = row(&mut ledger, folder);
    assert_eq!(changed.id, one.id);
    assert!(changed.changed && !changed.signed, "{changed:?}");
    let refused = changed.may_go(false).unwrap_err().to_string();
    assert!(refused.contains("altă variantă"), "{refused}");

    // Books that never heard of the sending learn it from the copy, on the same row.
    let mut other = Ledger::in_memory().unwrap();
    std::fs::remove_file(folder.join(PLACE).join("D300_98765438_2026_02.pdf")).unwrap();
    assert_eq!(row(&mut other, folder).name, NAME);
}
