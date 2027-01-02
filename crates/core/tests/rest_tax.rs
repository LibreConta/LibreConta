//! The tax pages of the month closing: non-deductible purchases, the bonus of OUG
//! 153/2020, the micro rate, the register, declarations 107, 177, 392 and 700, and the
//! payment orders of declaration 100.
#![allow(clippy::unwrap_used)]

mod common;

use common::fiscal::{company, signed_books};
use common::{day, draft, header, lei, line, post, supplier, user};
use libreconta_core::document::{Deductibility, Direction, NewLine};
use libreconta_core::ledger::{Ledger, VatMode};
use libreconta_core::partner::{Partner, PartnerKind};
use libreconta_core::payroll_setup::Representative;
use libreconta_core::rest_tax::BonusInput;
use libreconta_core::rest_tax_forms::{
    Redirected, Request177, Sponsored, declaration_107_xml, declaration_177_xml,
};
use libreconta_core::tax::{Regime, TaxSettings};

fn signer() -> Representative {
    Representative {
        name: "Popescu".into(),
        first_name: "Ion".into(),
        function: "Administrator".into(),
    }
}

fn dump(name: &str, xml: &[u8]) {
    if let Ok(folder) = std::env::var("FISCAL_XML_DIR") {
        std::fs::write(format!("{folder}/{name}"), xml).unwrap();
    }
}

fn closed_until(ledger: &mut Ledger, month: &str) {
    while ledger.current_month().unwrap().to_string() != month {
        if ledger.closing_state().unwrap().vat_due {
            ledger.close_vat(&user(), false).unwrap();
        }
        if ledger.closing_state().unwrap().result_due {
            ledger.close_result(&user()).unwrap();
        }
        ledger.close_month(&user()).unwrap();
    }
}

/// A year with sales, capital, a reserve and a sponsorship, at the closing of December.
fn december(year: i32) -> Ledger {
    let mut ledger = if year == 2026 {
        signed_books()
    } else {
        let mut ledger = Ledger::in_memory().unwrap();
        ledger
            .validate_opening(&user(), format!("{year}-01").parse().unwrap())
            .unwrap();
        ledger
    };
    let date = |d: &str| format!("{year}-{d}");
    post(&mut ledger, &date("01-02"), "K", "5121", "1012", "1000");
    post(&mut ledger, &date("01-03"), "R", "5121", "1061", "200");
    post(&mut ledger, &date("02-10"), "V", "4111", "707", "400000");
    post(&mut ledger, &date("03-10"), "C", "607", "401", "100000");
    let beneficiary = Partner {
        name: "Asociația Exemplu".into(),
        tax_code: "98765438".into(),
        address: "Str. Lungă 3".into(),
        city: "Brașov".into(),
        county: "BV".into(),
        ..Partner::default()
    };
    let saved = ledger
        .save_partner(&user(), PartnerKind::Supplier, None, &beneficiary)
        .unwrap();
    let account = saved.account.unwrap().to_string();
    post(&mut ledger, &date("06-01"), "S1", "6582", &account, "3000");
    post(&mut ledger, &date("06-02"), "S2", "6582", "5121", "500");
    closed_until(&mut ledger, &format!("{year}-12"));
    ledger
}

#[test]
fn non_deductible_purchases_are_filled_in_and_can_be_taken_out() {
    let mut ledger = signed_books();
    let partner = supplier(&mut ledger);
    let purchase = header(Direction::In, "F1", partner, "2026-01-10");
    let fuel = NewLine {
        deductibility: Deductibility::Half,
        ..line("1", "200", "6022")
    };
    let gift = NewLine {
        deductibility: Deductibility::NonDeductible,
        ..line("1", "100", "628")
    };
    let id = draft(&mut ledger, &purchase, &[fuel, gift]);
    ledger.validate_documents(&user(), &[id]).unwrap();
    closed_until(&mut ledger, "2026-03");

    let found = ledger.non_deductible().unwrap();
    assert_eq!((found.half, found.full), (lei("110.50"), lei("121")));
    assert!(found.applied);
    let excluded = |ledger: &Ledger, account: &str| {
        let t = ledger.tax_statement().unwrap();
        t.rows
            .iter()
            .find(|r| r.account == account)
            .unwrap()
            .excluded
    };
    // The reference program fills in both at once, without a question.
    assert_eq!(excluded(&ledger, "6022"), lei("110.50"));
    assert_eq!(excluded(&ledger, "628"), lei("121"));

    ledger.apply_non_deductible(&user(), false).unwrap();
    assert_eq!(excluded(&ledger, "6022"), lei("0"));
    assert_eq!(excluded(&ledger, "628"), lei("0"));
    assert!(!ledger.non_deductible().unwrap().applied);

    ledger.apply_non_deductible(&user(), true).unwrap();
    assert_eq!(excluded(&ledger, "628"), lei("121"));
}

#[test]
fn the_bonus_of_2025_adds_its_three_conditions() {
    let mut ledger = december(2025);
    // Equity of the books: 1000 + 200 + the result not yet closed.
    let input = BonusInput {
        previous: lei("1100"),
        base_2020: lei("500"),
        ..BonusInput::default()
    };
    ledger.save_bonus_input(&user(), &input).unwrap();
    let bonus = ledger.bonus().unwrap();
    assert_eq!(bonus.adjusted, lei("1200"));
    assert_eq!(bonus.subscribed, lei("1000"));
    // 2% for positive equity, 6% for a growth of 9.09%, 3% for more than 20% since 2020.
    assert_eq!(bonus.percent, 11);
    assert_eq!(bonus.steps.len(), 4);
    assert_eq!(bonus.value, lei_times(bonus.tax, 11));
    assert!(bonus.tax.bani() > 0);

    let input = BonusInput {
        equity: Some(lei("400")),
        ..input
    };
    ledger.save_bonus_input(&user(), &input).unwrap();
    assert_eq!(ledger.bonus().unwrap().percent, 0);
    assert!(december(2026).bonus().is_err());
}

/// Art. I (12) of OUG 153/2020: a micro company gets the percentage of the tax of the
/// whole year, also of the quarters that are already booked.
#[test]
fn the_bonus_of_a_micro_company_counts_the_earlier_quarters() {
    let mut ledger = Ledger::in_memory().unwrap();
    ledger
        .validate_opening(&user(), "2025-01".parse().unwrap())
        .unwrap();
    post(&mut ledger, "2025-01-02", "K", "5121", "1012", "1000");
    post(&mut ledger, "2025-09-30", "T3", "698", "4418", "4000");
    closed_until(&mut ledger, "2025-12");
    let settings = TaxSettings {
        regime: Regime::Micro,
        micro_rate: 1,
        since: None,
    };
    ledger.save_tax_settings(&user(), &settings).unwrap();
    assert_eq!(ledger.bonus().unwrap().tax, lei("4000"));
}

fn lei_times(amount: libreconta_core::money::Money, percent: i64) -> libreconta_core::money::Money {
    let bani = (amount.bani() * percent + 5_000) / 10_000 * 100;
    libreconta_core::money::Money::from_bani(bani)
}

#[test]
fn the_micro_rate_and_the_register() {
    let mut ledger = signed_books();
    let settings = TaxSettings {
        regime: Regime::Micro,
        micro_rate: 1,
        since: None,
    };
    post(&mut ledger, "2026-01-10", "V", "4111", "707", "1000");
    closed_until(&mut ledger, "2026-03");
    ledger.save_tax_settings(&user(), &settings).unwrap();
    let advice = ledger.micro_advice().unwrap();
    assert_eq!((advice.employees, advice.percent), (0, 1));
    assert!(advice.warning.is_some());
    assert_eq!(advice.income, lei("1000"));
    let month = "2026-03".parse().unwrap();
    let report = ledger.tax_report(month).unwrap();
    let find = |text: &str| report.figures.iter().find(|f| f.0 == text).unwrap().1;
    assert_eq!(report.title, "Calcul impozit pe venit");
    assert_eq!(report.blocks[0].turnover, lei("1000"));
    assert_eq!(find("Impozit pe venit"), lei("10"));
    assert_eq!(
        (report.from, report.to),
        (day("2026-01-01"), day("2026-03-31"))
    );

    let settings = TaxSettings {
        regime: Regime::Profit,
        ..settings
    };
    ledger.save_tax_settings(&user(), &settings).unwrap();
    let report = ledger.tax_report(month).unwrap();
    assert_eq!(report.title, "Registru de evidență fiscală");
    let last = report.figures.last().unwrap();
    assert_eq!(last.0, "Impozit pe profit de înregistrat");
}

#[test]
fn declarations_107_and_177_of_december() {
    let mut ledger = december(2026);
    let d = ledger.declaration_107(None).unwrap();
    assert_eq!(d.unnamed, lei("500"));
    assert_eq!(d.lines.len(), 1);
    let line = &d.lines[0];
    assert_eq!(line.amount, lei("3000"));
    assert_eq!(line.address, "Str. Lungă 3, Brașov, BV");
    // The limit of the sponsorship is 0.75% of the turnover: 3 000 of 3 500 spent.
    assert_eq!(line.deducted, lei("3000"));
    let xml = declaration_107_xml(&company(), &signer(), &d).unwrap();
    dump("d107.xml", &xml);
    let text = String::from_utf8(xml).unwrap();
    assert!(text.contains("<entit denE=\"Asociația Exemplu\""), "{text}");

    let typed = Sponsored {
        reported: lei("10"),
        ..line.clone()
    };
    ledger
        .save_declaration_107(&user(), None, std::slice::from_ref(&typed))
        .unwrap();
    assert_eq!(ledger.declaration_107(None).unwrap().lines, vec![typed]);
    ledger.save_declaration_107(&user(), None, &[]).unwrap();
    assert!(!ledger.declaration_107(None).unwrap().typed);

    let d = ledger.declaration_177(None).unwrap();
    assert_eq!(d.used, lei("3000"));
    assert_eq!(d.maximum, lei("3000"));
    assert_eq!(d.remaining, lei("0"));
    // Without sponsorship in the books the whole limit is free.
    let mut typed = libreconta_core::tax::TaxInput {
        sponsorship: Some(lei("0")),
        ..Default::default()
    };
    ledger.save_tax_input(&user(), &typed).unwrap();
    typed.sponsorship = None;
    let beneficiary = Redirected {
        kind: 1,
        tax_code: "98765438".into(),
        name: "Asociația Exemplu".into(),
        address: "Str. Lungă 3, Brașov".into(),
        contract: "1 / 10.11.2026".into(),
        iban: "RO49 AAAA 1B31 0075 9384 0000".into(),
        amount: lei("1000"),
    };
    let request = Request177 {
        previous: lei("0"),
        beneficiaries: vec![beneficiary],
    };
    ledger
        .save_declaration_177(&user(), None, &request)
        .unwrap();
    let d = ledger.declaration_177(None).unwrap();
    assert_eq!(d.remaining, lei("3000"));
    let xml = declaration_177_xml(&company(), &signer(), &d).unwrap();
    dump("d177.xml", &xml);
    assert!(String::from_utf8(xml).unwrap().contains("sumaB=\"1000\""));
    let mut over = d;
    over.request.beneficiaries[0].amount = lei("4000");
    assert!(declaration_177_xml(&company(), &signer(), &over).is_err());
}

#[test]
fn the_values_of_392_and_700_follow_the_journals_and_the_typing() {
    let mut ledger = signed_books();
    let payer = common::fiscal::partner(
        &mut ledger,
        PartnerKind::Customer,
        "Plătitor SRL",
        "RO98765438",
        "RO",
    );
    let person = common::fiscal::partner(&mut ledger, PartnerKind::Customer, "Persoană", "", "RO");
    for (number, partner, value) in [("1", payer, "1000"), ("2", person, "200")] {
        let sale = header(Direction::Out, number, partner, "2026-02-10");
        let id = draft(&mut ledger, &sale, &[line("1", value, "707")]);
        ledger.validate_documents(&user(), &[id]).unwrap();
    }
    ledger
        .save_exchange_rate(&user(), "EUR", day("2026-12-31"), "5.0000".parse().unwrap())
        .unwrap();
    closed_until(&mut ledger, "2026-12");

    let value = |ledger: &Ledger, key: &str| {
        let values = ledger.year_values(None).unwrap();
        values
            .fields
            .iter()
            .find(|f| f.key == key)
            .unwrap()
            .value
            .clone()
    };
    let values = ledger.year_values(None).unwrap();
    assert_eq!(values.form, "392A");
    assert_eq!(value(&ledger, "turnover"), "1200");
    assert_eq!(value(&ledger, "out_payers_base"), "1000");
    assert_eq!(value(&ledger, "out_payers_vat"), "210");
    assert_eq!(value(&ledger, "out_others_base"), "200");
    assert_eq!(value(&ledger, "out_others_vat"), "42");
    assert_eq!(value(&ledger, "quarter_ceiling"), "500000");
    assert_eq!(value(&ledger, "period"), "trimestru");
    assert!(values.fields.iter().all(|f| !f.guidance.is_empty()));

    let file = ledger.declaration_392_xml(&company(), None).unwrap();
    common::fiscal::keep("d392", &file);
    for part in [
        r#"tip_AB="1""#,
        r#"cifra_afaceri="1200""#,
        r#"val1_L="1000""#,
        r#"tva2_L="42""#,
    ] {
        assert!(file.xml.contains(part), "{part} {}", file.xml);
    }

    let typed = [("turnover".to_owned(), "600000".to_owned())].into();
    ledger.save_year_values(&user(), None, &typed).unwrap();
    assert_eq!(value(&ledger, "turnover"), "600000");
    let notices = ledger.year_values(None).unwrap().notices.join(" ");
    assert!(notices.contains("nu se depune"), "{notices}");
    ledger.refresh_year_values(&user(), None).unwrap();
    assert_eq!(value(&ledger, "turnover"), "1200");
    let wrong = [("alt".to_owned(), "1".to_owned())].into();
    assert!(ledger.save_year_values(&user(), None, &wrong).is_err());
}

/// ANAF's form takes what the official file refuses, so that it can be put right there, and has
/// a block for each beneficiary.
#[test]
fn the_form_of_declaration_107_has_a_block_for_each_beneficiary() {
    let mut ledger = december(2026);
    let lines = [
        Sponsored {
            name: "Asociația Exemplu".into(),
            tax_code: "RO 98765438".into(),
            address: "Str. Lungă 3, Brașov".into(),
            amount: lei("3000"),
            reported: lei("10"),
            deducted: lei("2500"),
        },
        Sponsored {
            name: "Fundația Exemplu".into(),
            tax_code: "11".into(),
            amount: lei("500"),
            ..Sponsored::default()
        },
    ];
    ledger.save_declaration_107(&user(), None, &lines).unwrap();
    let d = ledger.declaration_107(None).unwrap();
    assert!(declaration_107_xml(&company(), &signer(), &d).is_err());

    let filer = libreconta_core::company::Company {
        county: "AB".into(),
        city: "Alba Iulia".into(),
        street: "Exemplului".into(),
        number: "1".into(),
        ..company()
    };
    let filled = ledger.form_107(&filer, None).unwrap();
    dump("d107.xdp", filled.packet.as_bytes());
    assert!(filled.form_name.ends_with("_2026_12.pdf"));
    let packet = &filled.packet;
    assert_eq!(packet.matches("<entitati>").count(), 2, "{packet}");
    for field in [
        "<oblig1>103</oblig1>",
        "<scadenta>25.06.2027</scadenta>",
        "<judetP>01</judetP><locP>Alba Iulia</locP><strP>Exemplului</strP><nrP>1</nrP>",
        "<cifE>98765438</cifE><adrE>Str. Lungă 3, Brașov</adrE><Val1>3000</Val1><Val2>10</Val2><Val3>2500</Val3>",
        "<denE>Fundația Exemplu</denE><cifE>11</cifE><adrE></adrE><Val1>500</Val1><Val2>0</Val2><Val3>0</Val3>",
        "<TVal1>3500</TVal1><TVal2>10</TVal2><TVal3>2500</TVal3>",
    ] {
        assert!(packet.contains(field), "{field}\n{packet}");
    }

    // Who pays the yearly tax has an obligation and a due day of its own.
    ledger.save_profit_payer(&user(), 104).unwrap();
    let filled = ledger.form_107(&filer, None).unwrap();
    for field in [
        "<oblig1>104</oblig1>",
        "<nrevid>10104011226250227000036</nrevid>",
        "<scadenta>25.02.2027</scadenta>",
    ] {
        assert!(filled.packet.contains(field), "{field}\n{}", filled.packet);
    }

    let mut without = signed_books();
    closed_until(&mut without, "2026-12");
    let nothing = without.form_107(&filer, None).unwrap_err();
    assert!(nothing.to_string().contains("sponsorizări"), "{nothing}");
}

/// ANAF's form takes what the official file refuses, so that it can be put right there.
#[test]
fn the_form_of_request_177_has_the_amounts_and_a_block_for_each_beneficiary() {
    let mut ledger = december(2026);
    // Without a sponsorship in the books the whole limit of 3 000 is free.
    let tax = libreconta_core::tax::TaxInput {
        sponsorship: Some(lei("0")),
        ..Default::default()
    };
    ledger.save_tax_input(&user(), &tax).unwrap();
    let nobody = ledger.form_177(&company(), None).unwrap_err();
    assert!(nobody.to_string().contains("beneficiar"), "{nobody}");

    let request = Request177 {
        previous: lei("100"),
        beneficiaries: vec![
            Redirected {
                kind: 1,
                tax_code: "98765438".into(),
                name: "Asociația Exemplu".into(),
                address: "Str. Lungă 3, Brașov".into(),
                contract: "1 / 10.11.2026".into(),
                iban: "ro49 aaaa 1b31 0075 9384 0000".into(),
                amount: lei("1000"),
            },
            // No contract, a wrong account, and more than is left to redirect.
            Redirected {
                kind: 3,
                tax_code: "11".into(),
                name: "Fundația Exemplu".into(),
                iban: "RO00".into(),
                amount: lei("5000"),
                ..Redirected::default()
            },
        ],
    };
    ledger
        .save_declaration_177(&user(), None, &request)
        .unwrap();
    let d = ledger.declaration_177(None).unwrap();
    assert!(declaration_177_xml(&company(), &signer(), &d).is_err());

    let filer = libreconta_core::company::Company {
        county: "CJ".into(),
        city: "Cluj-Napoca".into(),
        address: "Str. Unu, nr. 1".into(),
        ..company()
    };
    let filled = ledger.form_177(&filer, None).unwrap();
    dump("d177.xdp", filled.packet.as_bytes());
    assert!(filled.form_name.ends_with("_2026_12.pdf"));
    let packet = &filled.packet;
    assert_eq!(packet.matches("<date>").count(), 2, "{packet}");
    for field in [
        "<an_r>2026</an_r><luna_r>12</luna_r><incA>01.01.2026</incA><sfA>31.12.2026</sfA>",
        "<judet>12</judet><loc>Cluj-Napoca</loc><linia1>Str. Unu, nr. 1</linia1>",
        "<sumaMax>3000</sumaMax><sumaAnt>100</sumaAnt><sumaRest>2900</sumaRest>",
        "<nA>1</nA></nrCrtAmef><RB>1</RB><beneficiar><denS>Asociația Exemplu</denS><cifBnf>98765438</cifBnf>",
        "<nrData>1 / 10.11.2026</nrData><iban>RO49AAAA1B31007593840000</iban><suma>1000</suma></contract><CheckBox2>1</CheckBox2>",
        "<nA>2</nA></nrCrtAmef><RB>3</RB><beneficiar><denS>Fundația Exemplu</denS>",
        "<nrData></nrData><iban>RO00</iban><suma>5000</suma>",
    ] {
        assert!(packet.contains(field), "{field}\n{packet}");
    }
}

/// ANAF's form takes the 392 with what is still missing, and each sum stands in its cell.
#[test]
fn the_form_of_392_opens_with_gaps() {
    let mut ledger = signed_books();
    let mut with =
        |kind, name: &str, code: &str| common::fiscal::partner(&mut ledger, kind, name, code, "RO");
    let payer = with(PartnerKind::Customer, "Plătitor SRL", "RO98765438");
    let person = with(PartnerKind::Customer, "Persoană", "");
    let supplier = with(PartnerKind::Supplier, "Furnizor SRL", "RO990000005");
    let farmer = with(PartnerKind::Supplier, "Producător", "");
    for (direction, number, partner, value, account) in [
        (Direction::Out, "1", payer, "1000", "707"),
        (Direction::Out, "2", person, "200", "707"),
        (Direction::In, "3", supplier, "500", "628"),
        (Direction::In, "4", farmer, "300", "628"),
    ] {
        let mut new = line("1", value, account);
        if partner == farmer {
            new.rate = Some("0".parse().unwrap());
        }
        let id = draft(
            &mut ledger,
            &header(direction, number, partner, "2026-02-10"),
            &[new],
        );
        ledger.validate_documents(&user(), &[id]).unwrap();
    }
    ledger
        .save_exchange_rate(&user(), "EUR", day("2026-12-31"), "5.0000".parse().unwrap())
        .unwrap();

    let early = ledger.form_392(&company(), Some(2026)).unwrap_err();
    assert!(early.to_string().contains("decembrie"), "{early}");
    closed_until(&mut ledger, "2026-12");

    let mut lacking = company();
    lacking.caen.clear();
    let typed = [("out_others_base".to_owned(), "cam 200".to_owned())].into();
    ledger.save_year_values(&user(), None, &typed).unwrap();
    assert!(ledger.declaration_392_xml(&lacking, None).is_err());
    let filled = ledger.form_392(&lacking, None).unwrap();
    assert_eq!(filled.form_name, "D392_98765438_2026_12.pdf");
    assert!(filled.form.url.ends_with("D392_XML_2019_230120.pdf"));
    for part in [
        "<tip392>1</tip392><an_r>2026</an_r><luna_r>12</luna_r><d_rec>0</d_rec>",
        "<tel1>0264000000</tel1><fax1></fax1><email1>office@exemplu.ro</email1>",
        "<cif>98765438</cif><CAEN></CAEN>",
        "<cifra_afaceri>1200</cifra_afaceri>",
        // What is not a number is shown as it was typed, to be put right there.
        "<D392A><val1_L>1000</val1_L><val2_L>cam 200</val2_L>\
         <coloana2><tva1_L>210</tva1_L><tva2_L>42</tva2_L></coloana2></D392A>",
        "<D392B><val1_A>0</val1_A><val2_A>0</val2_A><tva1_A>0</tva1_A></D392B>",
    ] {
        assert!(filled.packet.contains(part), "{part} {}", filled.packet);
    }

    // A company that is not registered for VAT files B, with what it bought.
    let mut settings = ledger.settings().unwrap();
    settings.vat = VatMode::None;
    ledger.save_settings(&user(), &settings).unwrap();
    let filled = ledger.form_392(&company(), None).unwrap();
    for part in [
        "<tip392>2</tip392>",
        "<D392B><val1_A>500</val1_A><val2_A>300</val2_A><tva1_A>105</tva1_A></D392B>",
    ] {
        assert!(filled.packet.contains(part), "{part} {}", filled.packet);
    }
}

/// From the page of the yearly turnover, without a recorded change: the quarter stays.
#[test]
fn the_form_of_700_takes_the_turnover_of_the_year() {
    let mut ledger = december(2026);
    let typed = [("turnover".to_owned(), "123456".to_owned())];
    ledger
        .save_year_values(&user(), None, &typed.into_iter().collect())
        .unwrap();
    for (today, folder) in [("2026-12-31", "2027-01"), ("2027-02-03", "2027-02")] {
        let filled = ledger
            .form_700_of_year(&company(), None, day(today))
            .unwrap();
        assert_eq!(filled.month.to_string(), folder);
        assert!(filled.packet.contains(
            "<Bifa_2b118>1</Bifa_2b118><CifAf_2b1181>123456</CifAf_2b1181><Per_2b1182>02</Per_2b1182>"
        ));
    }
}
