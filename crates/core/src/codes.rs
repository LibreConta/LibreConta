//! The code lists an item refers to: the Combined Nomenclature (NC) and the common
//! procurement vocabulary (CPV), with quick search.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

const NC: &str = include_str!("../data/nc-2026.tsv");
const CPV: &str = include_str!("../data/cpv-2008.tsv");

/// Enough for a list that a user reads.
const SHOWN: usize = 200;

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CodeList {
    Nc,
    Cpv,
}

#[derive(Debug, Clone, Serialize)]
pub struct Code {
    pub code: &'static str,
    pub name: &'static str,
}

/// Small letters without diacritics, in either of their two Romanian forms.
fn plain(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'ă' | 'â' => 'a',
            'î' => 'i',
            'ș' | 'ş' => 's',
            'ț' | 'ţ' => 't',
            c => c,
        })
        .collect()
}

type Indexed = Vec<(Code, String)>;

fn read(data: &'static str) -> Indexed {
    data.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('\t'))
        .map(|(code, name)| (Code { code, name }, plain(name)))
        .collect()
}

static LISTS: LazyLock<[Indexed; 2]> = LazyLock::new(|| [read(NC), read(CPV)]);

/// The codes that start with the typed digits, or whose name holds all the typed words.
pub fn search_codes(list: CodeList, query: &str) -> Vec<Code> {
    let entries = &LISTS[list as usize];
    let query = query.trim();
    let digits: String = query.chars().filter(|c| !c.is_whitespace()).collect();
    let by_code = !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit() || c == '-');
    let words: Vec<String> = plain(query).split_whitespace().map(str::to_owned).collect();
    entries
        .iter()
        .filter(|(code, name)| {
            if by_code {
                code.code.starts_with(&digits)
            } else {
                words.iter().all(|w| name.contains(w))
            }
        })
        .map(|(code, _)| code.clone())
        .take(SHOWN)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_lists_are_searched_by_code_and_by_words() {
        assert_eq!(LISTS[0].len(), 9_800);
        assert_eq!(LISTS[1].len(), 9_454);
        let found = search_codes(CodeList::Nc, "0101 21");
        assert_eq!(found[0].code, "01012100");
        let found = search_codes(CodeList::Cpv, "produse agricole");
        assert!(found.iter().any(|c| c.code == "03000000-1"));
        assert!(search_codes(CodeList::Cpv, "nimic de felul acesta").is_empty());
    }
}
