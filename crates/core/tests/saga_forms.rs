//! The editable forms of ANAF, filled from companies taken over from SAGA C, against what SAGA C
//! itself writes for the same books. Its files and databases are not part of the program:
//! `SAGA_DB_DIR` names the databases, and the files stand beside them in `formulare`.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use common::forms::fields;
use common::user;
use libreconta_core::company::{Companies, Company};
use libreconta_core::d100::Obligation;
use libreconta_core::d205::D205Row;
use libreconta_core::d710::Correction;
use libreconta_core::declaration::Fields;
use libreconta_core::fiscal_change::FiscalChange;
use libreconta_core::ledger::{Ledger, Settings, VatMode};
use libreconta_core::numbering::{NumberKind, NumberRange};
use libreconta_core::period::Month;
use libreconta_core::rest_tax_forms::{Redirected, Request177, Sponsored};
use libreconta_core::statements::{EntityType, GeneralData};
use libreconta_core::tax_files::Request700;
use tempfile::TempDir;

fn reference() -> PathBuf {
    let folder = std::env::var_os("SAGA_DB_DIR").expect("SAGA_DB_DIR");
    Path::new(&folder).join("../formulare")
}

/// What differs, one line for each field: the way, what stands here, what SAGA C has.
fn differences(ours: &str, folder: &str, file: &str) -> Vec<String> {
    let theirs = fs::read_to_string(reference().join(folder).join(file)).unwrap();
    let (ours, theirs) = (fields(ours), fields(&theirs));
    let mut ways: Vec<&String> = ours.keys().chain(theirs.keys()).collect();
    ways.sort();
    ways.dedup();
    let of = |map: &BTreeMap<String, String>, way| map.get(way).cloned().unwrap_or_default();
    ways.into_iter()
        .filter(|way| of(&ours, *way) != of(&theirs, *way))
        .map(|way| format!("{way}: {:?} / {:?}", of(&ours, way), of(&theirs, way)))
        .collect()
}

/// Company `code` of a moment of SAGA C, taken over into a folder of its own, which goes away with
/// the first value.
fn taken(moment: &str, code: &str) -> (TempDir, Company, Ledger) {
    let moment = PathBuf::from(std::env::var_os("SAGA_DB_DIR").unwrap()).join(moment);
    let saga = tempfile::tempdir().unwrap();
    fs::create_dir(saga.path().join(code)).unwrap();
    fs::copy(moment.join("config.fdb"), saga.path().join("config.fdb")).unwrap();
    fs::copy(
        moment.join(format!("{code}.fdb")),
        saga.path().join(code).join("cont_baza.fdb"),
    )
    .unwrap();
    let here = tempfile::tempdir().unwrap();
    let mut companies = Companies::open(here.path()).unwrap();
    let found = companies.saga_companies(saga.path()).unwrap();
    let found = found.iter().find(|f| f.code == code).unwrap();
    let report = companies.take_from_saga(&user(), found, None).unwrap();
    let company = companies.get(&report.code).unwrap();
    let ledger = companies.ledger(&report.code).unwrap();
    (here, company, ledger)
}

/// The names that were typed in SAGA C before a form was made.
fn signed(ledger: &mut Ledger) {
    let mut declarant = ledger.declarant().unwrap();
    declarant.last_name = "EXEMPLU".into();
    declarant.first_name = "ANA".into();
    declarant.function = "ADMINISTRATOR".into();
    ledger.save_declarant(&user(), &declarant).unwrap();
}

/// The address and the telephone that SAGA C had when the later forms were made.
fn typed_address(company: &mut Company, ledger: &mut Ledger) {
    company.county = "CLUJ".into();
    company.city = "CLUJ-NAPOCA".into();
    company.street = "EXEMPLULUI".into();
    company.number = "1".into();
    company.address = "Str. EXEMPLULUI, nr. 1".into();
    let mut declarant = ledger.declarant().unwrap();
    declarant.phone = "0264000000".into();
    ledger.save_declarant(&user(), &declarant).unwrap();
}

#[test]
#[ignore = "needs SAGA_DB_DIR, databases of SAGA C"]
fn the_forms_hold_what_saga_c_writes_in_them() {
    let (_here, mut company, mut ledger) = taken("tools-1", "0001");
    company.city = "CLUJ-NAPOCA".into();
    company.caen = "4690".into();
    signed(&mut ledger);

    // What SAGA C had at that moment and these books do not: an amount typed over in its screen,
    // and no address. Without a county it takes the first of the list, which is not copied here.
    let february = Month::new(2026, 2).unwrap();
    let filled = ledger.form_300(&company, february).unwrap();
    assert_eq!(filled.form_name, "D300_1234_2026_02.pdf");
    assert_eq!(
        differences(&filled.packet, "d300", "D300_IMPORT.XML"),
        [
            r#"date/livrari/r19/c2: "656" / "700""#,
            r#"date/livrari/r9/c2: "556" / "600""#,
            r#"identifCntr/adresa/judet: "" / "1""#,
            r#"identifCntr/adresa/loc: "CLUJ-NAPOCA" / """#,
            r#"identifCntr/caen1: "4690" / """#,
        ]
    );
    let march = Month::new(2026, 3).unwrap();
    let filled = ledger.form_390(&company, march).unwrap();
    assert_eq!(
        differences(&filled.packet, "d390", "D390_IMPORT.XML"),
        [r#"body1/dd3/adresa: "CLUJ-NAPOCA" / """#]
    );

    // The yearly statements at the end of 2025, for a micro entity. The books of this moment start in
    // 2026, so the program has no statements of 2025 from them, and the reference program shows an empty
    // year: empty books that start in 2025 stand for it, with the company of the same moment.
    company.county = "Cluj".into();
    company.street = "EXEMPLULUI".into();
    company.number = "1".into();
    let mut year = Ledger::in_memory().unwrap();
    year.validate_opening(&user(), "2025-01".parse().unwrap())
        .unwrap();
    let general = GeneralData {
        entity: Some(EntityType::Micro),
        ownership: "35".into(),
        administrator: "EXEMPLU ANA".into(),
        prepared_by: "EXEMPLU ANA".into(),
        capacity: "11".into(),
        phone: "0264000000".into(),
        ..GeneralData::default()
    };
    year.save_general_data(&user(), &general).unwrap();
    let end = NaiveDate::from_ymd_opt(2025, 12, 31).unwrap();
    let filled = year.form_statements(&company, end, None).unwrap();
    assert_eq!(filled.form_name, "S1005_1234_2025_12.pdf");
    let (mut zeros, other): (Vec<String>, Vec<String>) =
        differences(&filled.packet, "bilant", "Bilant_SC_122025_IMPORT.XML")
            .into_iter()
            .partition(|line| line.ends_with(r#": "" / "0""#));
    // The reference program writes 0 in these rows of form 20 of the larger entities, which a micro
    // entity does not see, and in rows 41 and 42 of the short balance sheet (profit and loss).
    let seen_by_others = [
        1..=1,
        4..=4,
        9..=9,
        12..=12,
        14..=18,
        20..=21,
        23..=27,
        29..=37,
        39..=66,
        68..=70,
        304..=305,
        307..=317,
    ];
    let mut expected: Vec<String> = seen_by_others
        .into_iter()
        .flatten()
        .flat_map(|row| [format!("R{row:02}/C1"), format!("R{row:02}/C2")])
        .chain(["C1[38]", "C1[39]", "C2[38]", "C2[39]"].map(|cell| format!("F10S/{cell}")))
        .map(|way| format!(r#"{way}: "" / "0""#))
        .collect();
    expected.sort();
    zeros.sort();
    assert_eq!(zeros, expected);
    let mut other = other;
    other.sort();
    let mut known = [
        // The form writes these itself when it opens: titles, years and dates of the columns, and the
        // capacity of who prepared in words. Here stands nothing, or the text that the form already has.
        r#"F10L/F10_info/F10_data: "" / "la data de  31.12.2025""#,
        r#"F10L/F10_info/F10_titlu: "" / "BILANT""#,
        r#"F10L/F10_info/Table1/F10_r1/C1: "Sold la:" / """#,
        r#"F10L/SEMNATURI/CALIT: "" / "11--DIRECTOR ECONOMIC""#,
        r#"F10L/Table1/F10_r1/C1: "" / "01.01.2025""#,
        r#"F10L/Table1/F10_r1/C2: "" / "31.12.2025""#,
        r#"F10S/C1: "" / "01.01.2025""#,
        r#"F10S/C2: "" / "31.12.2025""#,
        r#"F10S/SEMNATURI/CALIT: "" / "11--DIRECTOR ECONOMIC""#,
        r#"F20_data: "" / "la data de 31.12.2025""#,
        r#"F20_data[2]: "" / "la data de 31.12.2025""#,
        r#"F20_r1/C1: "Precedent" / "2024""#,
        r#"F20_r1/C2: "Curent" / "2025""#,
        r#"F20_titlu: "" / "CONTUL DE PROFIT SI PIERDERE""#,
        r#"F20_titlu[2]: "" / "CONTUL DE PROFIT SI PIERDERE""#,
        r#"F40/SEMNATURI/CALIT: "" / "11--DIRECTOR ECONOMIC""#,
        r#"SEMNATURI/CALIT: "" / "11--DIRECTOR ECONOMIC""#,
        r#"SEMNATURI[2]/CALIT: "" / "11--DIRECTOR ECONOMIC""#,
        r#"SEMNATURI[3]/CALIT: "" / "11--DIRECTOR ECONOMIC""#,
        r#"Table1/F20_r1/C1: "Exerciţiul financiar" / "Exercitiul financiar""#,
        r#"date_identificare/an_r: "" / "2025""#,
        r#"date_identificare/anc: "" / "2025""#,
        r#"date_identificare/anp: "" / "2024""#,
        r#"date_identificare/per1: "" / "01.01.2025""#,
        r#"date_identificare/per2: "" / "31.12.2025""#,
        r#"date_identificare/per3: "" / "31.12.2024""#,
        // The form has no such field: a CALITATEA under the signatures and more in the head and among the
        // titles. The reference program takes them along in its data.
        r#"F10L/SEMNATURI/CALITATEA: "" / "11""#,
        r#"F10S/F10_info[2]/Table1/F20_r1/C1: "" / "Exercitiul financiar""#,
        r#"F10S/F10_info[2]/Table1/F20_r1/C2: "" / "2025""#,
        r#"F10S/SEMNATURI/CALITATEA: "" / "11""#,
        r#"F40/SEMNATURI/CALITATEA: "" / "11""#,
        r#"SEMNATURI/CALITATEA: "" / "11""#,
        r#"SEMNATURI[2]/CALITATEA: "" / "11""#,
        r#"SEMNATURI[3]/CALITATEA: "" / "11""#,
        r#"Table1/F20_r1/C2: "" / "2025""#,
        r#"Table1[2]/F20_r1/C2: "" / "2025""#,
        r#"date_identificare/an_i: "" / "2025""#,
        r#"date_identificare/an_r1: "" / "2025""#,
        r#"date_identificare/d_trim: "" / "4""#,
        // The form's own value, which the reference program leaves out for these two.
        r#"date_identificare/audit1: "N" / """#,
        r#"date_identificare/audit4: "N" / """#,
        // The reference program writes 0, with the phone typed in the general data.
        r#"date_identificare/TELEFON: "0264000000" / "0""#,
        // Form 30, row 3: with nothing booked the entity has neither profit nor loss, and our file counts
        // it there. The reference program leaves the row empty.
        r#"Table1[3]/R03/C1: "1" / """#,
    ];
    known.sort();
    assert_eq!(other, known);
}

#[test]
#[ignore = "needs SAGA_DB_DIR, databases of SAGA C"]
fn the_tax_forms_hold_what_saga_c_writes_in_them() {
    let (_here, company, mut ledger) = taken("year-1", "0001");
    // SAGA C was given 250 for 107, the profit tax that is exempt. The program does not offer
    // that obligation, which is no longer declared; 620 is typed instead, whose budget account
    // is not the single one either.
    let typed = Obligation {
        code: 620,
        due_amount: "250".parse().unwrap(),
        taken: true,
        ..Obligation::default()
    };
    let january = Month::new(2027, 1).unwrap();
    let filled = ledger.form_100(&company, january, &[typed]).unwrap();
    assert_eq!(filled.form_name, "D100_1234_2027_01.pdf");
    // The row is that of the other obligation: its name, budget account and payment reference.
    // `td_nrCrt` is a field that ANAF's form no longer has.
    assert_eq!(
        differences(&filled.packet, "d100", "D100_IMPORT.XML"),
        [
            r#"subB/COD_BUGETAR: "20A031800X" / "XXXXXXXXXX""#,
            r#"subB/COD_IMP: "011.(620)--Impozit pe ven. din transferul proprietatilor imobiliare din patrimoniul personal" / "000.(107)--Impozit pe profit scutit""#,
            r#"subB/NR_JUSTIFICATIV: "10620010127250227000038" / "10107010127250227100039""#,
            r#"subB/td_nrCrt: "" / "1""#,
        ]
    );

    // SAGA C says that the corrected rows are typed by hand and fills only the head. The program
    // knows them, so it fills them too: the row and the total of the right amounts are all that
    // differs.
    let correction = Correction {
        code: 604,
        due_initial: "100".parse().unwrap(),
        due: "250".parse().unwrap(),
        ..Correction::default()
    };
    let december = Month::new(2026, 12).unwrap();
    let filled = ledger.form_710(&company, december, &[correction]).unwrap();
    assert_eq!(filled.form_name, "D100_1234_2026_12.pdf");
    assert_eq!(filled.packet_name, "D100.xdp");
    assert_eq!(
        differences(&filled.packet, "d710", "D100_IMPORT.XML"),
        [
            r#"SUMA1: "250" / "0""#,
            r#"subB/COD_BUGETAR: "5503XXXXXX" / """#,
            r#"subB/COD_IMP: "006.(604)--Impozit pe ven. din dividende distribuite persoanelor fizice" / """#,
            r#"subB/NR_JUSTIFICATIV: "10604011226250127000040" / """#,
            r#"subB/SCADENTA: "25.01.2027" / """#,
            r#"subB/SCADENTA2: "25.01.2027" / """#,
            r#"subB/SUMA01C: "250" / """#,
            r#"subB/SUMA01I: "100" / """#,
            r#"subB/SUMA02C: "0" / """#,
            r#"subB/SUMA02I: "0" / """#,
            r#"subB/SUMA03C: "250" / """#,
            r#"subB/SUMA03I: "100" / """#,
        ]
    );

    // The company pays the yearly profit tax, obligation 104, as SAGA C was told.
    ledger.save_profit_payer(&user(), 104).unwrap();
    let filled = ledger.form_101(&company, Some(2026), false).unwrap();
    assert_eq!(filled.form_name, "D101_1234_2026_12.pdf");
    assert_eq!(
        differences(&filled.packet, "d101", "D101_IMPORT.XML"),
        [
            // Who pays the yearly tax declares no quarter of it in declaration 100 (art. 41 (5)),
            // so the program takes nothing into row 50; SAGA C takes the 62 that March booked.
            // Row 53 follows from it.
            r#"Table4/R50/C1: "" / "62""#,
            r#"Table4/R53/C1: "" / "62""#,
            // SAGA C writes some fields twice, and others that ANAF's newest form no longer has.
            r#"subform1/an_i[2]: "" / "2026""#,
            r#"subform1/data_i: "" / "01.01.2026""#,
            r#"subform1/data_s: "" / "31.12.2026""#,
            r#"subform1/lichid1: "" / "00""#,
            r#"subform1/luna_i[2]: "" / "1""#,
            // SAGA C leaves a sample number in place; this is that of the return.
            r#"subform1/nrevid: "11104011226250627000041" / "11103011217250318000037""#,
            // The official file of the program has 25 June for every payer, and the script of
            // ANAF's form for the years from 2022 too.
            r#"subform1/scadenta: "25.06.2027" / "25.02.2027""#,
            r#"subform1/situatii: "" / "1""#,
            r#"subform5/nrevid: "" / "1110401122625.027000035""#,
            r#"subform5/scadenta: "" / "25.02.2027""#,
            // The control sum, a field of the newest form.
            r#"subform5/totalPlata_A: "2799" / """#,
        ]
    );

    // The books of that moment have no sponsorship, and SAGA C fills only the head. The
    // program asks for a beneficiary, without which there is nothing to declare.
    let beneficiary = Sponsored {
        name: "Asociația Exemplu".into(),
        tax_code: "98765438".into(),
        amount: "500".parse().unwrap(),
        ..Sponsored::default()
    };
    ledger
        .save_declaration_107(&user(), Some(2026), &[beneficiary])
        .unwrap();
    let filled = ledger.form_107(&company, Some(2026)).unwrap();
    assert_eq!(filled.form_name, "D107_1234_2026_12.pdf");
    assert_eq!(
        differences(&filled.packet, "d107", "D107_IMPORT.XML"),
        [
            // The beneficiary typed above, and the totals of its amounts.
            r#"Gap2/TVal1: "500" / """#,
            r#"entitati/sub2/Val1: "500" / """#,
            r#"entitati/sub2/Val2: "0" / """#,
            r#"entitati/sub2/Val3: "0" / """#,
            r#"entitati/sub2/cifE: "98765438" / """#,
            r#"entitati/sub2/denE: "Asociația Exemplu" / """#,
            // SAGA C writes some fields twice.
            r#"subform1/an_i[2]: "" / "2026""#,
            r#"subform1/an_r1[2]: "" / "2026""#,
            // The budget account of the tax, which the form has a field for.
            r#"subform1/codbug: "5503XXXXXX" / """#,
            // Fields that ANAF's newest form no longer has.
            r#"subform1/d_anulare: "" / "0""#,
            r#"subform1/d_reg: "" / "0""#,
            r#"subform1/data_i: "" / "01.01.2026""#,
            r#"subform1/data_s: "" / "31.12.2026""#,
            r#"subform1/luna_i[2]: "" / "1""#,
            // The payment reference of obligation 104 due on 25 February; that of SAGA C is
            // broken, and its second one is a sample.
            r#"subform1/nrevid: "10104011226250227000036" / "1010401122625.027000034""#,
            r#"subform1/nrevid[2]: "" / "10103011218250319000038""#,
            // The control sum of the totals.
            r#"subform1/totalPlata_A: "500" / """#,
        ]
    );

    // A request without a beneficiary is none, so one is typed; SAGA C fills only the head.
    let request = Request177 {
        previous: Default::default(),
        beneficiaries: vec![Redirected {
            kind: 1,
            tax_code: "98765438".into(),
            name: "Asociația Exemplu".into(),
            amount: "100".parse().unwrap(),
            ..Redirected::default()
        }],
    };
    ledger
        .save_declaration_177(&user(), Some(2026), &request)
        .unwrap();
    let filled = ledger.form_177(&company, Some(2026)).unwrap();
    assert_eq!(filled.form_name, "D177_1234_2026_12.pdf");
    assert_eq!(
        differences(&filled.packet, "d177", "D177_IMPORT.XML"),
        [
            // Without an address SAGA C writes the word before a number that is not there.
            r#"contribuabil/adresa/linia1: "" / "nr.""#,
            // The type of payer, a field that ANAF's newest form no longer has.
            r#"contribuabil/tip: "" / "1""#,
            // Whole lei, as in the official file.
            r#"dataSit/sumaMax: "0" / "0.00""#,
            r#"dataSit/sumaRest: "0" / "0.00""#,
            // The beneficiary typed above.
            r#"date/RB: "1" / """#,
            r#"date/beneficiar/CheckBox2: "1" / """#,
            r#"date/beneficiar/cifBnf: "98765438" / """#,
            r#"date/beneficiar/contract/suma: "100" / """#,
            r#"date/beneficiar/denS: "Asociația Exemplu" / """#,
            r#"date/nrCrtAmef/nA: "1" / """#,
        ]
    );
}

#[test]
#[ignore = "needs SAGA_DB_DIR, databases of SAGA C"]
fn declaration_112_holds_what_saga_c_writes_in_it() {
    let (_here, company, mut ledger) = taken("payflags-1", "0002");
    signed(&mut ledger);
    let february = Month::new(2026, 2).unwrap();
    let payroll = ledger.payrolls().unwrap();
    let payroll = payroll.iter().find(|p| p.month == february).unwrap().id;
    // SAGA C makes the declaration also from a payroll that is not validated; here there is none
    // before that.
    assert!(ledger.form_112(&company, payroll).is_err());
    ledger.validate_payroll(&user(), payroll).unwrap();
    let filled = ledger.form_112(&company, payroll).unwrap();
    assert_eq!(filled.form_name, "D112_1235_2026_02.pdf");
    assert_eq!(filled.form.bytes, 315_829);
    let mut expected = [
        // In these books IONESCU ANA has the unemployment switch of SAGA C off. Here every contract of
        // who is not a pensioner is insured (Legea 76/2002): the official XML says so, and its base.
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaA/A_9: "2025" / "0""#,
        r#"sbfrmPage1Asig[2]/sfmDateIdentif/Asig_so: "1" / "2""#,
        // The field asks for the gross income of the contract, which the official XML holds. SAGA C
        // leaves 0.
        r#"sbfrmPage1Asig/sbfrmSectiuneaA/A_sal2: "3787" / "0""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaA/A_sal2: "2025" / "0""#,
        // The address is that of the official XML, which names the county alone.
        r#"sbfrmPage1Ang/sfmIdentif/adrFisc: "CLUJ" / "jud. CLUJ""#,
        r#"sbfrmPage1Ang/sfmIdentif2/adrSoc: "CLUJ" / "jud. CLUJ""#,
        // The books have no CAEN code: SAGA C writes 0000, here it stays empty.
        r#"sbfrmPage1Ang/sfmIdentif/caen: "" / "0000""#,
        // The source of the CAM field of the second page, which SAGA C leaves at the 1 of the form.
        // Written so that a company that owes no CAM does not get 1.
        r#"sbfrmPage1Ang/sfmIdentif/datCAM: "1" / """#,
        // The form computes these when it opens: section F from the income of the persons, the days of
        // the month, the number of a section C.
        r#"Variabile/tfNZC: "" / "28""#,
        r#"Variabile/tfNZL: "" / "20""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaF/sbfrmF1/F1_deplata: "" / "200""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaF/sbfrmF1/F1_suma: "" / "200""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaF/sbfrmF1/F1_suma_ded: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaF/sbfrmF1/F1_suma_scut: "" / "0""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaC/SectiuneaC/ID_C: "" / "1""#,
        r#"sbfrmPage1Asig/sfmButoane/tfNZL: "" / "20""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaC/SectiuneaC/ID_C: "" / "2""#,
        r#"sbfrmPage1Asig[2]/sfmButoane/tfNZL: "" / "20""#,
        // Invisible counts that the check of the form makes itself.
        r#"sbfrmPage1Ang/sfmSectB/T1: "" / "2""#,
        r#"sbfrmPage1Ang/sfmSectB/T4: "" / "2""#,
        // A person in section A: SAGA C repeats the minimum base of section A in the hidden section B.
        // Here each amount stands in one field.
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaB/sbfrmSectiuneaB4/B4_5P: "" / "3750""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaB/sbfrmSectiuneaB4/B4_6D: "" / "172""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaB/sbfrmSectiuneaB4/B4_6P: "" / "375""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaB/sbfrmSectiuneaB4/B4_7P: "" / "3750""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaB/sbfrmSectiuneaB4/B4_8D: "" / "432""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaB/sbfrmSectiuneaB4/B4_8P: "" / "938""#,
        // SAGA C writes this field twice; the form has it once, and it is filled.
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sfmSectC2/c2_11[2]: "" / "0""#,
        // The form of ANAF has no such field: SAGA C writes it into its data all the same.
        r#"Variabile/S_oug85: "" / "0""#,
        r#"Variabile/S_plcomp: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sbfrmC345/C4_scutita_so: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sbfrmC345/C5_baza: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sbfrmC345/C5_ct: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sbfrmC6/C6_baza: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sbfrmC6/C6_ct: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sbfrmC7/C7_baza: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sbfrmC7/C7_ct: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sfmSectC1/c1_6: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sfmSectC1/c1_sp: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sfmSectC1/c1_t: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sfmSectC1/c1_t1: "" / "5812""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sfmSectC1/c1_t2: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sfmSectC1/c1_t3: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sfmSectC2/c2_110: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sfmSectC2/c2_120: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sfmSectC2/c2_130: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sfmSectC2/c2_7: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sfmSectC2/c2_8: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaC/sfmSectC2/c2_9: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaD/D1: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaD/D4: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaE/E1_ct: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaE/E_Aj_nr: "" / "0""#,
        r#"sbfrmPage1Ang/sbfrmSectiuneaE/E_Aj_suma: "" / "0""#,
        r#"sbfrmPage1Ang/sfmIdentif/d_rec0: "" / "0""#,
        r#"sbfrmPage1Ang/sfmIdentif/dat: "" / "1""#,
        r#"sbfrmPage1Ang/sfmIdentif2/caen: "" / "0000""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaA/A_10: "" / "4050""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaA/A_20: "" / "3532""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaA/Asig_ci: "" / "1""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaA/Asig_so: "" / "1""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaA/asigExc: "" / "0""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaA/asigScu: "" / "0""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaA/tichete_A: "" / "255""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaB/Asig_ci: "" / "1""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaB/Asig_so: "" / "1""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaB/asigExc: "" / "0""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaB/asigScu: "" / "0""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaB/sbfrmSectiuneaB3/B3_7D: "" / "0""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaC/Asig_ci: "" / "0""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaC/Asig_so: "" / "0""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaC/SectiuneaC/C_6: "" / "0""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaC/SectiuneaC/C_7: "" / "0""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaC/asigScu: "" / "0""#,
        r#"sbfrmPage1Asig/sbfrmSectiuneaE/sbfrmSectiuneaE3/E3_17: "" / "0""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaA/A_10: "" / "2025""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaA/A_20: "" / "2025""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaA/Asig_ci: "" / "1""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaA/Asig_so: "" / "2""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaA/asigExc: "" / "2""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaA/asigScu: "" / "0""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaA/tichete_A: "" / "0""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaB/Asig_ci: "" / "1""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaB/Asig_so: "" / "2""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaB/asigExc: "" / "2""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaB/asigScu: "" / "0""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaB/sbfrmSectiuneaB3/B3_7D: "" / "0""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaC/Asig_ci: "" / "0""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaC/Asig_so: "" / "0""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaC/SectiuneaC/C_6: "" / "0""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaC/SectiuneaC/C_7: "" / "0""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaC/asigScu: "" / "0""#,
        r#"sbfrmPage1Asig[2]/sbfrmSectiuneaE/sbfrmSectiuneaE3/E3_17: "" / "0""#,
    ];
    let mut found = differences(&filled.packet, "d112", "D112_202606_IMPORT.XML");
    expected.sort_unstable();
    found.sort_unstable();
    assert_eq!(found, expected);
}

#[test]
#[ignore = "needs SAGA_DB_DIR, databases of SAGA C"]
fn the_form_of_205_holds_what_saga_c_writes_in_it() {
    let (_here, mut company, mut ledger) = taken("tools-1", "0001");
    typed_address(&mut company, &mut ledger);
    // The person typed in the screen of SAGA C.
    let person = D205Row {
        year: 2026,
        kind: "08".into(),
        name: "EXEMPLU ANA".into(),
        cnp: "1800101120017".into(),
        regime: 2,
        base: "1000".parse().unwrap(),
        tax: "1000".parse().unwrap(),
        paid: "1000".parse().unwrap(),
        ..D205Row::default()
    };
    ledger.save_d205_row(&user(), None, &person).unwrap();

    let filled = ledger.form_205(&company, 2026, false, None).unwrap();
    assert_eq!(filled.form_name, "D205_1234_2026_12.pdf");
    assert_eq!(
        differences(&filled.packet, "d205", "D205_IMPORT.XML"),
        [
            // The address as the official XML of the program joins it.
            r#"ID1/adresa: "Str. EXEMPLULUI, nr. 1, CLUJ-NAPOCA, CLUJ" / "CLUJ-NAPOCA str. EXEMPLULUI nr. 1 jud. CLUJ""#,
            // Not in ANAF's form any more.
            r#"ID2/bifa_txt: "" / "0""#,
            // 1 is not a choice of the form; 2, final tax, is what the XML says.
            r#"T3/repet1/NATURA: "2" / "1""#,
            // The rate, which the form works out itself: 16% for dividends of 2026, not 1.
            r#"T3/repet1/PIMP: "" / "1""#,
            // The form has its own code, D205_A4.0.0; SAGA C writes an old one over it.
            r#"uC/universalCode: "" / "D205_V1.0.1""#,
        ]
    );
}

/// SAGA C made the 301 for a VAT payer, which is refused here. The books are taken as those of a
/// company outside VAT, so that the same purchase stands in both files.
#[test]
#[ignore = "needs SAGA_DB_DIR, databases of SAGA C"]
fn return_301_has_the_shape_of_what_saga_c_writes() {
    let (_here, mut company, mut ledger) = taken("tools-1", "0001");
    typed_address(&mut company, &mut ledger);
    company.caen = "4690".into();
    let march = Month::new(2026, 3).unwrap();
    assert!(ledger.form_301(&company, march).is_err());
    let settings = Settings {
        vat: VatMode::None,
        ..ledger.settings().unwrap()
    };
    ledger.save_settings(&user(), &settings).unwrap();

    let filled = ledger.form_301(&company, march).unwrap();
    assert_eq!(filled.form_name, "D301_1234_2026_03.pdf");
    // The two boxes of the form that SAGA C does not fill or fills under a name that the form
    // does not have (`mnt` for `mtn`), and the box that only ANAF's newer form has. Our amounts
    // in lei are those of the official file, whole; the form shows both with two decimals. The
    // address is written as in our official file.
    assert_eq!(
        differences(&filled.packet, "d301", "D301_IMPORT.XML"),
        [
            r#"body0/header/d_recN: "0" / """#,
            r#"body0/header/mnt: "" / "0""#,
            r#"body0/header/mtn: "0" / """#,
            r#"body0/sub1/text_adresa: "Str. EXEMPLULUI, nr. 1, CLUJ-NAPOCA, CLUJ" / "CLUJ-NAPOCA str. EXEMPLULUI nr. 1 jud. CLUJ""#,
            r#"body1/Table1/rx1/BAZA_IMPOZITARE: "500" / "500.00""#,
            r#"body1/Table1/rx1/TVA_DATORAT: "105" / "105.00""#,
        ]
    );
}

#[test]
#[ignore = "needs SAGA_DB_DIR, databases of SAGA C"]
fn the_form_of_392_holds_what_saga_c_writes_in_it() {
    let (_here, company, ledger) = taken("year-1", "0001");
    let filled = ledger.form_392(&company, Some(2026)).unwrap();
    assert_eq!(filled.form_name, "D392_1234_2026_12.pdf");
    // Both round each sum to whole lei, half up: 755.50 is 756, and 158.66 is 159. The sale F2
    // of 20.01.2026, 1500 with 315 VAT to a buyer without a tax code, was booked as a note
    // (4111 = 707). Our sales journal holds it; SAGA C leaves it out of its 392.
    assert_eq!(
        differences(&filled.packet, "d392", "D392_IMPORT.XML"),
        [
            // ANAF's form has the two VAT cells inside D392A; SAGA C writes them beside it.
            r#"D392A/coloana2/tva1_L: "159" / """#,
            r#"D392A/coloana2/tva2_L: "315" / """#,
            r#"D392A/val2_L: "1500" / "0""#,
            r#"cap3/cifra_afaceri: "2256" / "756""#,
            r#"coloana2/tva1_L: "" / "159""#,
            r#"coloana2/tva2_L: "" / "0""#,
            r#"titlu/totalPlata_A: "2256" / "756""#,
        ]
    );
}

#[test]
#[ignore = "needs SAGA_DB_DIR, databases of SAGA C"]
fn return_394_holds_what_saga_c_writes_in_it() {
    let (_here, mut company, mut ledger) = taken("tools-1", "0001");
    typed_address(&mut company, &mut ledger);
    company.caen = "4690".into();
    // What else was typed in SAGA C before it made the file.
    signed(&mut ledger);
    let range = NumberRange {
        id: 0,
        kind: NumberKind::Sale,
        year: 2026,
        first: "1".into(),
        last: "100".into(),
        user: String::new(),
        mode: String::new(),
        marked: false,
    };
    ledger.save_number_range(&user(), None, &range).unwrap();
    let typed: Fields = [
        ("rep_name", "EXEMPLU ANA"),
        ("rep_address", "CLUJ-NAPOCA"),
        ("rep_quality", "ADMINISTRATOR"),
        ("rep_code", "1234"),
        ("rep_phone", "0264000000"),
        ("prep_name", "EXEMPLU ANA"),
        ("prep_quality", "CONTABIL"),
        ("prep_code", "1234"),
        ("prep_person", "1"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    ledger
        .save_declaration_fields(&user(), "394", "2026-02", &typed)
        .unwrap();

    let filled = ledger
        .form_394(&company, Month::new(2026, 2).unwrap())
        .unwrap();
    assert_eq!(filled.form_name, "D394_1234_2026_02.pdf");
    // The address is written as in our official file. SAGA C leaves section C empty, which the
    // form would fill on VALIDARE; it is shown at once. It puts the two partners registered for
    // VAT in D, the section of those who are not. Its control sum adds the VAT, which the form's
    // own script leaves out.
    assert_eq!(
        differences(&filled.packet, "d394", "D394_IMPORT.XML"),
        [
            r#"body1/sub_dateDeIdentificare/adresa: "Str. EXEMPLULUI, nr. 1, CLUJ-NAPOCA, CLUJ" / "CLUJ-NAPOCA str. EXEMPLULUI nr. 1 jud. CLUJ""#,
            r#"bodyC/Crepet/cota: "21" / """#,
            r#"bodyC/Crepet/tabel/AI/baza: "100" / """#,
            r#"bodyC/Crepet/tabel/AI/facturi: "1" / """#,
            r#"bodyC/Crepet/tabel/AI/tva: "21" / """#,
            r#"bodyC/Crepet/tabel/AN/baza: "720" / """#,
            r#"bodyC/Crepet/tabel/AN/facturi: "5" / """#,
            r#"bodyC/Crepet/tabel/AN/tva: "151" / """#,
            r#"bodyC/Crepet/tabel/C/baza: "100" / """#,
            r#"bodyC/Crepet/tabel/C/facturi: "1" / """#,
            r#"bodyC/Crepet/tabel/C/tva: "21" / """#,
            r#"bodyC/Crepet/tabel/L/baza: "556" / """#,
            r#"bodyC/Crepet/tabel/L/facturi: "2" / """#,
            r#"bodyC/Crepet/tabel/L/tva: "117" / """#,
            r#"bodyC/nrCUI: "2" / """#,
            r#"bodyD/nrCUI: "" / "2""#,
            r#"bodyH/H/totalPlata_A: "1478" / "1788""#,
        ]
    );
}

#[test]
#[ignore = "needs SAGA_DB_DIR, databases of SAGA C"]
fn the_form_of_700_holds_what_saga_c_writes_in_it() {
    let (_here, company, mut ledger) = taken("year-1", "0001");
    let day = |text: &str| text.parse().unwrap();
    // SAGA C makes it from the page of the yearly turnover: the quarter stays the tax period.
    // Here that is a recorded change of the period, with the turnover from the sales journal.
    let change = FiscalChange {
        id: 0,
        kind: "vat".into(),
        value: "quarterly".into(),
        effective: day("2027-01-01"),
        note: String::new(),
    };
    let change = ledger
        .save_fiscal_change(&user(), None, &change, day("2027-01-01"))
        .unwrap();
    let turnover = ledger
        .vat_turnover(day("2026-01-01"), day("2026-12-31"))
        .unwrap();
    let request = Request700 {
        change,
        reason: "quarter".into(),
        date: Some(day("2027-01-01")),
        turnover: Some(turnover),
        ..Request700::default()
    };
    let filled = ledger.form_700(&company, &request).unwrap();
    assert_eq!(filled.form_name, "D700_1234_2027_01.pdf");
    assert!(filled.packet.contains("<Form1>"));
    assert_eq!(
        differences(&filled.packet, "d700", "D700_IMPORT.XML"),
        // The sale F2 again, which was booked as a note: see the 392.
        [r#"inf2_B/CifAf_2b1181: "2256" / "756""#]
    );
}
