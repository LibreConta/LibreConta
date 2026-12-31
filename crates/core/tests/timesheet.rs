//! The kept timesheet of a payroll (`Foaie colectivă de prezență`), with the figures seen in
//! The reference program on 28.12.2026: February 2026, POPESCU with medical leave from 16 to 20.
#![allow(clippy::unwrap_used)]

mod common;

use common::payroll::{hire, popescu};
use common::{books, day, lei, user};
use libreconta_core::employee::{Employee, Leave, LeaveKind};
use libreconta_core::ledger::Ledger;
use libreconta_core::sick::SickLeave;
use libreconta_core::timesheet::{Hours, SheetRow};

fn hours(text: &str) -> Hours {
    text.parse().unwrap()
}

/// The payroll of the recorded session.
fn session() -> (Ledger, i64, i64) {
    let mut ledger = books();
    let first = hire(&mut ledger, &popescu("4050"));
    let second = Employee {
        name: "IONESCU".into(),
        first_name: "ANA".into(),
        job: "Casier".into(),
        cnp: "2900202410018".into(),
        daily_hours: 4,
        contract_number: "2".into(),
        ..popescu("2025")
    };
    hire(&mut ledger, &second);
    let leave = SickLeave {
        employee: first,
        series: "A".into(),
        number: "1".into(),
        granted: Some(day("2026-02-16")),
        code: "01".into(),
        diagnosis: "999".into(),
        place: 1,
        from: Some(day("2026-02-16")),
        to: Some(day("2026-02-20")),
        base_days: Some(120),
        base_income: Some(lei("24300")),
        ..SickLeave::default()
    };
    ledger.save_sick_leave(&user(), None, &leave).unwrap();
    let month = "2026-02".parse().unwrap();
    let id = ledger.create_payroll(&user(), month, None).unwrap().id;
    (ledger, first, id)
}

fn first_row(ledger: &Ledger, payroll: i64) -> SheetRow {
    ledger.timesheet(payroll).unwrap().rows[0].row.clone()
}

/// `Lucrat 120, Nelucrat 40, Bo 40` and `Lucrat 80`; in the print 200 worked and 40 not.
#[test]
fn the_sheet_of_the_recorded_payroll_has_the_totals_of_the_reference() {
    let (mut ledger, _, id) = session();
    assert!(!ledger.timesheet(id).unwrap().stored);
    let sheet = ledger.refresh_timesheet(&user(), id).unwrap();
    assert!(sheet.stored);
    let ill = &sheet.rows[0].totals;
    assert_eq!((ill.worked, ill.missed), (hours("120"), hours("40")));
    assert_eq!(ill.codes.get("BO"), Some(&hours("40")));
    assert_eq!(sheet.rows[1].totals.worked, hours("80"));
    assert_eq!(sheet.rows[1].row.job, "Casier");
    assert_eq!(
        (sheet.totals.worked, sheet.totals.missed),
        (hours("200"), hours("40"))
    );
    assert!(sheet.notes.is_empty(), "{:?}", sheet.notes);
    // 1, 7, 8, 14, 15, 21, 22 and 28 February are free.
    assert_eq!(sheet.free.iter().filter(|f| **f).count(), 8);
}

/// 8 hours typed on Saturday the 7th: `Lucrat 128, Sambata 8`; `Ore supl.` 5 is not added.
#[test]
fn a_typed_sheet_is_kept_until_it_is_made_again() {
    let (mut ledger, first, id) = session();
    ledger.refresh_timesheet(&user(), id).unwrap();
    // The sheet of a validated payroll can still be typed over.
    ledger.validate_payroll(&user(), id).unwrap();
    let before = ledger.payroll_lines(id).unwrap()[0].figures;
    let mut row = first_row(&ledger, id);
    row.days[6] = "8".into();
    row.days[1] = "5n".into();
    row.overtime = 5;
    row.start_hour = "08:30".into();
    ledger
        .save_timesheet_row(&user(), id, Some(row.id), &row)
        .unwrap();
    let sheet = ledger.timesheet(id).unwrap();
    let kept = &sheet.rows[0];
    assert_eq!(
        (kept.row.days[1].as_str(), kept.row.start_hour.as_str()),
        ("5N", "08:30")
    );
    assert!(kept.row.typed);
    assert_eq!(kept.totals.worked, hours("125"));
    assert_eq!(kept.totals.saturday, hours("8"));
    assert_eq!(kept.totals.overtime, 5);
    assert_eq!(kept.totals.codes.get("N"), Some(&hours("3")));
    // Nothing of it reaches the pay.
    assert_eq!(ledger.payroll_lines(id).unwrap()[0].figures, before);
    let made = ledger.refresh_timesheet(&user(), id).unwrap();
    assert_eq!(made.rows[0].totals.worked, hours("120"));
    assert_eq!(made.rows[0].row.employee, Some(first));
}

#[test]
fn a_person_is_added_once_and_taken_off() {
    let (mut ledger, first, id) = session();
    ledger.refresh_timesheet(&user(), id).unwrap();
    let guest = SheetRow {
        name: "VIZITATOR".into(),
        norm: 8,
        days: vec![String::new(); 28],
        ..SheetRow::default()
    };
    let saved = ledger
        .save_timesheet_row(&user(), id, None, &guest)
        .unwrap();
    assert_eq!(ledger.timesheet(id).unwrap().rows.len(), 3);
    let twice = SheetRow {
        employee: Some(first),
        ..guest.clone()
    };
    assert!(
        ledger
            .save_timesheet_row(&user(), id, None, &twice)
            .is_err()
    );
    let short = SheetRow {
        days: vec!["8".into(); 27],
        ..guest
    };
    assert!(
        ledger
            .save_timesheet_row(&user(), id, None, &short)
            .is_err()
    );
    ledger.delete_timesheet_row(&user(), id, saved.id).unwrap();
    assert_eq!(ledger.timesheet(id).unwrap().rows.len(), 2);
    assert!(
        ledger
            .delete_timesheet_row(&user(), id + 1, saved.id)
            .is_err()
    );
    // The sheet goes with its payroll.
    ledger.delete_payroll(&user(), id).unwrap();
    assert!(ledger.timesheet(id).is_err());
}

#[test]
fn leave_has_its_code_and_hours_without_a_day_are_named() {
    let (mut ledger, first, id) = session();
    let leave = Leave {
        id: 0,
        employee: first,
        kind: LeaveKind::Reduced50,
        from: day("2026-02-02"),
        to: day("2026-02-03"),
        note: String::new(),
    };
    ledger.save_leave(&user(), None, &leave).unwrap();
    let annual = Leave {
        kind: LeaveKind::Annual,
        from: day("2026-02-05"),
        to: day("2026-02-08"),
        ..leave
    };
    ledger.save_leave(&user(), None, &annual).unwrap();
    ledger.refresh_payroll(&user(), id).unwrap();
    let sheet = ledger.refresh_timesheet(&user(), id).unwrap();
    let row = &sheet.rows[0];
    assert_eq!(
        row.row.days[..8],
        ["", "4RT", "4RT", "8", "CO", "CO", "", ""]
    );
    assert_eq!(row.totals.codes.get("CO"), Some(&hours("16")));
    assert_eq!(row.totals.codes.get("RT"), Some(&hours("8")));
    assert!(sheet.notes.is_empty(), "{:?}", sheet.notes);

    // 24 hours of unpaid leave typed on the line name no day.
    let mut input = ledger.payroll_lines(id).unwrap()[0].input;
    input.unpaid_hours = 24;
    ledger
        .save_payroll_line(&user(), id, first, &input)
        .unwrap();
    let sheet = ledger.refresh_timesheet(&user(), id).unwrap();
    assert_eq!(sheet.notes.len(), 1);
    assert!(
        sheet.notes[0].contains("72 ore lucrate în stat și 96 pe foaie"),
        "{:?}",
        sheet.notes
    );
}
