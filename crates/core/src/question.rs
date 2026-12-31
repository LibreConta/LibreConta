//! The questions that the user has already answered with yes. One operation can ask more than
//! one, and a yes counts only for the question that was shown. The server sets the answers
//! for the thread that serves the request.

use std::cell::RefCell;

thread_local! {
    static AGREED: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// Runs `work` with the keys of the questions answered so far. `None` agrees to all of them.
pub fn agreed<T>(keys: Option<Vec<String>>, work: impl FnOnce() -> T) -> T {
    struct Reset(Option<Vec<String>>);
    impl Drop for Reset {
        fn drop(&mut self) {
            AGREED.set(self.0.take());
        }
    }
    let _reset = Reset(AGREED.replace(keys));
    work()
}

/// What stands for a question in the answer of the browser: FNV-1a of its text.
pub fn key(question: &str) -> String {
    let hash = question
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{hash:016x}")
}

/// The starts of the questions at which the reference program stands on "Da". Every other one stands on "Nu".
const EXPECTED: [&str; 4] = [
    "Există un contract activ cu același CNP",
    "Codul IBAN ",
    "Codul de bare ",
    "S-a înregistrat o cheltuială pe credit",
];

/// Whether Enter at this question means yes, as in the reference program.
pub fn expects_yes(question: &str) -> bool {
    EXPECTED.iter().any(|start| question.starts_with(start))
}

pub(crate) fn covers(question: &str) -> bool {
    AGREED.with_borrow(|keys| {
        keys.as_ref()
            .is_none_or(|keys| keys.contains(&key(question)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_means_yes_only_where_the_reference_stands_on_it() {
        assert!(expects_yes(
            "Există un contract activ cu același CNP la codul 000001. Continuați?"
        ));
        assert!(!expects_yes("Luna 2026-01 este închisă. Continuați?"));
    }

    #[test]
    fn a_yes_counts_for_its_own_question() {
        assert!(covers("orice"));
        agreed(Some(vec![key("prima")]), || {
            assert!(covers("prima"));
            assert!(!covers("a doua"));
        });
        assert!(covers("a doua"));
    }
}
