//! The hours of a payroll line as computed by a real reference program session.
#![allow(clippy::unwrap_used)]

mod common;

use common::payroll::{february_payroll, popescu};
use common::{lei, user};
use libreconta_core::payroll::LineInput;
use libreconta_core::payroll_setup::PayrollSettings;

const REFERENCE: &str = include_str!("data/reference-overtime.tsv");

#[test]
fn hours_pay_equals_the_reference() {
    let mut rows = 0;
    for line in REFERENCE.lines().filter(|l| !l.starts_with('#')) {
        let [kind, hours, percent, pay] = line.split('\t').collect::<Vec<_>>()[..] else {
            panic!("{line}");
        };
        let (mut ledger, id) = february_payroll(&popescu("4050"));
        let hours = hours.parse().unwrap();
        let percent = Some(percent.parse().unwrap());
        let typed = match kind {
            "overtime_1" => LineInput {
                overtime_1: hours,
                overtime_1_percent: percent,
                ..LineInput::default()
            },
            _ => LineInput {
                night_hours: hours,
                night_percent: percent,
                ..LineInput::default()
            },
        };
        ledger.save_payroll_line(&user(), id, 1, &typed).unwrap();
        let line = &ledger.payroll_lines(id).unwrap()[0];
        assert_eq!(line.figures.extras, lei(pay), "{kind} {hours} h");
        assert_eq!(line.figures.gross, lei("4050") + lei(pay));
        assert_eq!(line.input, typed);
        rows += 1;
    }
    assert_eq!(rows, 3);
}

/// A new company pays the legal minimum: art. 123 and 142 Codul muncii for overtime, art.
/// 126 for night work. The percentages of overtime are of the whole hour.
#[test]
fn the_presets_are_the_legal_minimum() {
    let (mut ledger, id) = february_payroll(&popescu("4050"));
    let settings = ledger.payroll_settings().unwrap();
    let percents = |s: &PayrollSettings| [s.overtime_1, s.overtime_2, s.night].map(|p| p.units());
    assert_eq!(percents(&settings), [17_500, 20_000, 2_500]);
    assert_eq!(settings.bases, Some([true, true, false]));
    let typed = LineInput {
        overtime_1: 10,
        overtime_2: 10,
        night_hours: 10,
        ..LineInput::default()
    };
    ledger.save_payroll_line(&user(), id, 1, &typed).unwrap();
    let line = &ledger.payroll_lines(id).unwrap()[0];
    assert_eq!(line.hour_pay, [lei("443"), lei("506"), lei("63")]);
    // What was saved stays, also the choice of one base for all.
    let mut own = settings;
    own.bases = None;
    ledger.save_payroll_settings(&user(), &own).unwrap();
    assert_eq!(ledger.payroll_settings().unwrap(), own);
}
