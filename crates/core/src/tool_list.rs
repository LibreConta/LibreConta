//! The list that ANAF keeps for DUKIntegrator, its free tool for declarations: which version each
//! file has and where it lies. The tool renews itself by the same list.

use std::collections::BTreeMap;

use crate::xml::{self, Node};
use crate::{Error, Result};

pub const LIST_URL: &str = "https://static.anaf.ro/static/10/Anaf/update5/versiuni.xml";
const HOST: &str = "static.anaf.ro/";
/// The program of the tool, in its folder.
pub const PROGRAM: &str = "DUKIntegrator.jar";
/// The declarations that LibreConta writes and that the tool knows.
pub const KINDS: [&str; 18] = [
    "D100", "D101", "D107", "D112", "D177", "D205", "D300", "D301", "D390", "D392", "D394", "D398",
    "D406", "D700", "D710", "S1002", "S1003", "S1005",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolFile {
    /// Always over HTTPS, whatever the list says.
    pub url: String,
    /// In the folder of the tool, as `lib/D300Pdf.jar`.
    pub place: String,
}

/// What checks one kind of declaration and makes its PDF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checker {
    pub validator: String,
    pub pdf: String,
    pub files: [ToolFile; 2],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolList {
    pub version: String,
    /// What every declaration needs.
    pub base: Vec<ToolFile>,
    pub kinds: BTreeMap<String, Checker>,
}

fn strange() -> Error {
    Error::Invalid("Lista fișierelor DUKIntegrator de la ANAF nu este cea așteptată".to_owned())
}

/// A file of ANAF's own server, with a plain name.
fn file(address: &str, folder: &str, wanted: Option<&str>) -> Result<ToolFile> {
    let address = address.trim();
    let rest = address
        .strip_prefix("https://")
        .or_else(|| address.strip_prefix("http://"))
        .filter(|rest| rest.starts_with(HOST))
        .ok_or_else(strange)?;
    let name = rest.rsplit('/').next().unwrap_or_default();
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
    let path = |c: char| plain(c) || c == '/';
    let good = !name.is_empty()
        && !name.starts_with('.')
        && name.chars().all(plain)
        && rest.chars().all(path)
        && !rest.contains("..")
        && wanted.is_none_or(|wanted| wanted == name);
    if !good {
        return Err(strange());
    }
    Ok(ToolFile {
        url: format!("https://{rest}"),
        place: format!("{folder}{name}"),
    })
}

/// A version stands in a file with `;` between its parts.
fn version(node: &Node, name: &str) -> Result<String> {
    let text = node.value(name);
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '.';
    if text.is_empty() || text.len() > 30 || !text.chars().all(plain) {
        return Err(strange());
    }
    Ok(text.to_owned())
}

impl ToolList {
    pub fn read(bytes: &[u8]) -> Result<ToolList> {
        let root = xml::parse(bytes)?;
        let tool = root.child("integrator").ok_or_else(strange)?;
        let mut base = Vec::new();
        for (group, folder, ending) in [
            ("iJars", "lib/", ".jar"),
            ("sJars", "lib/", ".jar"),
            ("zJars", "", ".jar"),
            ("cFisiere", "config/", ""),
        ] {
            for node in tool.child(group).into_iter().flat_map(|g| &g.children) {
                // The help of the tool lies there too.
                if node.text.trim().ends_with(ending) {
                    base.push(file(&node.text, folder, None)?);
                }
            }
        }
        if !base.iter().any(|f| f.place == PROGRAM) {
            return Err(strange());
        }
        let mut kinds = BTreeMap::new();
        for name in KINDS {
            let Some(node) = root.child("declaratii").and_then(|d| d.child(name)) else {
                continue;
            };
            let of = |field: &str, what: &str| {
                file(
                    node.value(field),
                    "lib/",
                    Some(&format!("{name}{what}.jar")),
                )
            };
            let checker = Checker {
                validator: version(node, "versiuneJ")?,
                pdf: version(node, "versiuneP")?,
                files: [of("JURL", "Validator")?, of("PURL", "Pdf")?],
            };
            kinds.insert(name.to_owned(), checker);
        }
        Ok(ToolList {
            version: version(tool, "versiune")?,
            base,
            kinds,
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const LIST: &str = r"<versiuni><integrator><versiune>1.4.18.3.3</versiune>
<iJars><jarURL>http://static.anaf.ro/static/10/Anaf/update5/ii/iText-5.0.4.jar</jarURL></iJars>
<zJars><jarURL>http://static.anaf.ro/static/10/Anaf/update5/zz9/DUKIntegrator.jar</jarURL>
<jarURL>http://static.anaf.ro/static/10/Anaf/update5/zz9/ajutor.chm</jarURL></zJars>
<cFisiere><fisierURL>http://static.anaf.ro/static/10/Anaf/update5/cc2/config.properties</fisierURL></cFisiere>
</integrator><declaratii>
<D300><versiuneJ>J12.0.1</versiuneJ><versiuneP>P9.0.0</versiuneP>
<JURL>http://static.anaf.ro/static/10/Anaf/update5/D300_27/D300Validator.jar</JURL>
<PURL>http://static.anaf.ro/static/10/Anaf/update5/D300_27/D300Pdf.jar</PURL></D300>
<B900><versiuneJ>x;y</versiuneJ></B900></declaratii></versiuni>";

    #[test]
    fn the_files_come_from_anaf_over_https_and_have_their_place() {
        let list = ToolList::read(LIST.as_bytes()).unwrap();
        assert_eq!(list.version, "1.4.18.3.3");
        let places: Vec<&str> = list.base.iter().map(|f| f.place.as_str()).collect();
        assert_eq!(
            places,
            ["lib/iText-5.0.4.jar", PROGRAM, "config/config.properties"]
        );
        let kind = &list.kinds["D300"];
        assert_eq!((&*kind.validator, &*kind.pdf), ("J12.0.1", "P9.0.0"));
        assert_eq!(kind.files[1].place, "lib/D300Pdf.jar");
        assert_eq!(
            kind.files[0].url,
            "https://static.anaf.ro/static/10/Anaf/update5/D300_27/D300Validator.jar"
        );
        assert_eq!(list.kinds.len(), 1, "only what the program writes");
    }

    #[test]
    fn a_list_with_another_server_or_a_strange_name_is_refused() {
        for (good, wrong) in [
            (
                "http://static.anaf.ro/static/10/Anaf/update5/D300_27/D300Pdf.jar",
                "http://static.anaf.ro.example.com/D300Pdf.jar",
            ),
            ("D300_27/D300Pdf.jar", "D300_27/../../D300Pdf.jar"),
            ("D300_27/D300Pdf.jar", "D300_27/D301Pdf.jar"),
            ("D300_27/D300Pdf.jar", "D300_27/D300Pdf.jar?x=1"),
            ("zz9/DUKIntegrator.jar", "zz9/Altul.jar"),
            ("ii/iText-5.0.4.jar", "ii/.jar"),
            ("J12.0.1", "J12;0"),
        ] {
            assert!(LIST.contains(good));
            let list = LIST.replacen(good, wrong, 1);
            assert!(ToolList::read(list.as_bytes()).is_err(), "{wrong}");
        }
        assert!(ToolList::read(b"<html>Eroare</html>").is_err());
    }
}
