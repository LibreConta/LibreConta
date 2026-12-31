//! The README counts the list of functions, so both must say the same.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const STATES: [&str; 5] = [
    "făcut",
    "făcut, de confirmat",
    "făcut în parte",
    "nefăcut",
    "fără obiect",
];

#[test]
fn the_readme_counts_the_list_of_functions() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let list = fs::read_to_string(root.join("docs/parity/parity.csv")).unwrap();
    let mut counted: BTreeMap<&str, usize> = BTreeMap::new();
    for line in list.lines().skip(1) {
        let state = line.split("\",\"").nth(1).unwrap();
        assert!(STATES.contains(&state), "{line}");
        *counted.entry(state).or_default() += 1;
    }
    let readme = fs::read_to_string(root.join("README.md")).unwrap();
    for state in STATES {
        let row = format!("| {state} | ");
        let told = readme.lines().find_map(|l| l.strip_prefix(&row)).unwrap();
        let told: usize = told
            .split(' ')
            .next()
            .unwrap()
            .replace('.', "")
            .parse()
            .unwrap();
        assert_eq!(told, counted[state], "{state}");
    }
}
