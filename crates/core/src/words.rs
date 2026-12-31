//! An amount written in Romanian, as receipts and payment documents need it.

use crate::money::Money;

const UNITS: [&str; 20] = [
    "zero",
    "unu",
    "doi",
    "trei",
    "patru",
    "cinci",
    "șase",
    "șapte",
    "opt",
    "nouă",
    "zece",
    "unsprezece",
    "doisprezece",
    "treisprezece",
    "paisprezece",
    "cincisprezece",
    "șaisprezece",
    "șaptesprezece",
    "optsprezece",
    "nouăsprezece",
];
const TENS: [&str; 10] = [
    "",
    "",
    "douăzeci",
    "treizeci",
    "patruzeci",
    "cincizeci",
    "șaizeci",
    "șaptezeci",
    "optzeci",
    "nouăzeci",
];

/// The gender of the counted noun changes the words for 1 and 2.
#[derive(Clone, Copy, PartialEq)]
enum Gender {
    /// `leu`, `ban`.
    Masculine,
    /// `mie`.
    Feminine,
    /// `milion`, `miliard`: `un milion`, `două milioane`.
    Neuter,
}

/// 1 to 999, without the noun.
fn below_thousand(n: u64, gender: Gender) -> Vec<String> {
    let mut words = Vec::new();
    match n / 100 {
        0 => {}
        1 => words.push("o sută".to_owned()),
        2 => words.push("două sute".to_owned()),
        hundreds => words.push(format!("{} sute", UNITS[hundreds as usize])),
    }
    let rest = n % 100;
    let unit = |u: u64| match (u, gender) {
        (1, Gender::Feminine) => "una".to_owned(),
        (2, Gender::Feminine | Gender::Neuter) => "două".to_owned(),
        (12, Gender::Feminine | Gender::Neuter) => "douăsprezece".to_owned(),
        _ => UNITS[u as usize].to_owned(),
    };
    if (1..20).contains(&rest) {
        words.push(unit(rest));
    } else if rest >= 20 {
        words.push(TENS[(rest / 10) as usize].to_owned());
        if !rest.is_multiple_of(10) {
            words.push(format!("și {}", unit(rest % 10)));
        }
    }
    words
}

/// Numbers whose last two digits are 0 or at least 20 take `de` before the noun.
fn takes_de(n: u64) -> bool {
    n >= 20 && (n.is_multiple_of(100) || n % 100 >= 20)
}

/// `n` with its noun: `un leu`, `doi lei`, `o sută de lei`.
fn counted(n: u64, gender: Gender, one: &str, many: &str) -> Vec<String> {
    if n == 1 {
        let article = if gender == Gender::Feminine {
            "o"
        } else {
            "un"
        };
        return vec![format!("{article} {one}")];
    }
    let mut words = if n == 0 {
        vec!["zero".to_owned()]
    } else {
        below_thousand(n, gender)
    };
    if takes_de(n) {
        words.push("de".to_owned());
    }
    words.push(many.to_owned());
    words
}

fn number(n: u64, noun_one: &str, noun_many: &str) -> String {
    if n < 1_000 {
        return counted(n, Gender::Masculine, noun_one, noun_many).join(" ");
    }
    let mut words = Vec::new();
    for (size, gender, one, many) in [
        (1_000_000_000, Gender::Neuter, "miliard", "miliarde"),
        (1_000_000, Gender::Neuter, "milion", "milioane"),
        (1_000, Gender::Feminine, "mie", "mii"),
    ] {
        let part = n / size % 1_000;
        // Above the billions, the billions themselves may pass a thousand.
        let part = if size == 1_000_000_000 {
            n / size
        } else {
            part
        };
        if part >= 1_000 {
            words.push(number(part, one, many));
        } else if part > 0 {
            words.extend(counted(part, gender, one, many));
        }
    }
    let rest = n % 1_000;
    if rest > 0 {
        words.extend(below_thousand(rest, Gender::Masculine));
        if takes_de(rest) {
            words.push("de".to_owned());
        }
    } else {
        words.push("de".to_owned());
    }
    words.push(noun_many.to_owned());
    words.join(" ")
}

/// `o mie două sute de lei și 50 de bani`. The currency is lei unless a code is given.
pub fn amount_in_words(amount: Money, currency: Option<&str>) -> String {
    let sign = if amount.is_negative() { "minus " } else { "" };
    let bani = amount.bani().unsigned_abs();
    let (whole, cents) = (bani / 100, bani % 100);
    match currency {
        None => {
            let lei = number(whole, "leu", "lei");
            match cents {
                0 => format!("{sign}{lei}"),
                1 => format!("{sign}{lei} și un ban"),
                _ => {
                    let de = if takes_de(cents) { " de" } else { "" };
                    format!("{sign}{lei} și {cents}{de} bani")
                }
            }
        }
        Some(code) => format!("{sign}{} și {cents:02}/100", number(whole, code, code)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_romanian_numbers_with_their_agreement() {
        for (bani, words) in [
            (0, "zero lei"),
            (100, "un leu"),
            (200, "doi lei"),
            (1_900, "nouăsprezece lei"),
            (2_000, "douăzeci de lei"),
            (2_100, "douăzeci și unu de lei"),
            (10_100, "o sută unu lei"),
            (12_000, "o sută douăzeci de lei"),
            (100_000, "o mie de lei"),
            (100_100, "o mie unu lei"),
            (200_000, "două mii de lei"),
            (1_200_000, "douăsprezece mii de lei"),
            (2_100_000, "douăzeci și una de mii de lei"),
            (100_000_000, "un milion de lei"),
            (250_000_000, "două milioane cinci sute de mii de lei"),
            (2_100_000_500, "douăzeci și unu de milioane cinci lei"),
            (121_001, "o mie două sute zece lei și un ban"),
            (550, "cinci lei și 50 de bani"),
            (505, "cinci lei și 5 bani"),
            (-200, "minus doi lei"),
        ] {
            assert_eq!(amount_in_words(Money::from_bani(bani), None), words);
        }
        assert_eq!(
            amount_in_words(Money::from_bani(12_105), Some("EUR")),
            "o sută douăzeci și unu de EUR și 05/100"
        );
    }
}
