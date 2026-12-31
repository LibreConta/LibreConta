//! The interface programs of cash registers: the command file of each, its payment codes and
//! its answers. The expected lines follow the public documentation of each program; no
//! register is driven.
#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::path::PathBuf;

use common::fiscal::{document, partner, rated};
use common::{books, user};
use libreconta_core::Error;
use libreconta_core::cash_register::{
    FiscalProtocol, FiscalSettings, Paid, ReceiptCustomer, ReceiptLine, Tender, TenderCode,
    receipt_file,
};
use libreconta_core::document::Direction;
use libreconta_core::fiscal_drivers::{REGISTERS, read_answer};
use libreconta_core::ledger::Ledger;
use libreconta_core::options::CASH_REGISTERS;
use libreconta_core::partner::PartnerKind;

use FiscalProtocol::{Dxprint, Fiscalnet, Fprint, Succesm7};

fn settings(protocol: FiscalProtocol) -> FiscalSettings {
    FiscalSettings {
        protocol,
        ..FiscalSettings::default()
    }
}

fn item(name: &str, unit: &str, quantity: &str, total: &str, rate: &str) -> ReceiptLine {
    ReceiptLine {
        name: name.into(),
        unit: unit.into(),
        quantity: quantity.parse().unwrap(),
        total: total.parse().unwrap(),
        rate: rate.parse().unwrap(),
    }
}

fn firm() -> ReceiptCustomer {
    ReceiptCustomer {
        tax_code: "RO 98765446".into(),
        name: "Țesături și Confecții din Munți SRL Cluj".into(),
        address: "Str. Vasile Stroescu; Nr. 26, Sector 2".into(),
        ..ReceiptCustomer::default()
    }
}

/// Two articles at 21% and 11% and a discount of 1 leu.
fn basket() -> [ReceiptLine; 3] {
    [
        item("Cafea boabe", "Kg", "1.5", "60", "21"),
        item("Pâine", "bucată întreagă", "2", "10", "11"),
        item("DISCOUNT", "buc", "-1", "-1", "21"),
    ]
}

fn file(protocol: FiscalProtocol, customer: &ReceiptCustomer, tender: Tender) -> Vec<String> {
    let text = receipt_file(&settings(protocol), customer, &basket(), tender).unwrap();
    assert!(text.ends_with("\r\n") && text.is_ascii(), "{text}");
    text.trim_end().split("\r\n").map(str::to_owned).collect()
}

#[test]
fn succesm7_writes_numbered_commands_with_the_price_in_bani() {
    assert_eq!(
        file(Succesm7, &firm(), Tender::Card),
        [
            // Before the opening: name (32), tax code (21), address (28).
            "40;Tesaturi si Confectii din Munti;RO98765446;Str. Vasile Stroescu  Nr. 26",
            "0;1;0;1;I",
            // Name, unit code, VAT group, price in bani, quantity with a decimal point.
            "1;Cafea boabe;3;1;4000;1.500",
            "1;Paine;bucata;2;500;2.000",
            "8",
            "7;1;1;1;0;100;1",
            "5;;2;1;0",
        ]
    );
    // Without a customer there is no line 40 and no `I`.
    let plain = file(Succesm7, &ReceiptCustomer::default(), Tender::Cash);
    assert_eq!(plain[0], "0;1;0;1");
    assert_eq!(plain.last().unwrap(), "5;;1;1;0");
    let own = FiscalSettings {
        operator: 3,
        password: "4321".into(),
        ..settings(Succesm7)
    };
    let lines = basket();
    let text = receipt_file(&own, &ReceiptCustomer::default(), &lines, Tender::Cash).unwrap();
    assert!(text.starts_with("0;3;4321;1\r\n"), "{text}");
}

#[test]
fn succesm7_refuses_more_than_200_lines() {
    let lines = |count| vec![item("X", "buc", "1", "1", "21"); count];
    let make = |count| {
        receipt_file(
            &settings(Succesm7),
            &ReceiptCustomer::default(),
            &lines(count),
            Tender::Cash,
        )
    };
    // The opening, 198 articles and the payment.
    assert_eq!(make(198).unwrap().lines().count(), 200);
    assert!(matches!(make(199), Err(Error::Refused(_))));
}

#[test]
fn dxprint_writes_the_customer_the_unit_and_a_discount_on_the_subtotal() {
    let expected = [
        "K,1,______,_,__;RO98765446;",
        "S,1,______,_,__;Cafea boabe;40.00;1.500;1;1;1;0;0;Kg;",
        // Six characters of the unit reach the register.
        "S,1,______,_,__;Paine;5.00;2.000;1;1;2;0;0;bucata;",
        // `T` with code 4 would pay in value tickets.
        "L,1,______,_,__;",
        "C,1,______,_,__;3;1.00;;;;",
        "T,1,______,_,__;1;69.00;;;;",
    ];
    assert_eq!(file(Dxprint, &firm(), Tender::Card), expected);
    // FiscalWire and Fisco read the same lines.
    assert_eq!(file(Fprint, &firm(), Tender::Card), expected);
    assert_eq!(Dxprint.file_name("7"), "bon-7.inp");
    assert_eq!(Succesm7.file_name("7"), "ONLINE_7.TXT");
    assert_eq!(Fiscalnet.file_name("7"), "bon-7.txt");
}

/// The payment line of card, cash, meal tickets, vouchers and credit.
fn payments(protocol: FiscalProtocol) -> Vec<String> {
    [
        Tender::Card,
        Tender::Cash,
        Tender::MealTickets,
        Tender::Voucher,
        Tender::Credit,
    ]
    .into_iter()
    .map(|tender| file(protocol, &ReceiptCustomer::default(), tender).pop())
    .map(Option::unwrap)
    .collect()
}

#[test]
fn fiscalnet_pays_with_its_own_codes() {
    assert_eq!(
        payments(Fiscalnet),
        ["P^2^6900", "P^1^6900", "P^4^6900", "P^6^6900", "P^3^6900"]
    );
}

#[test]
fn fiscalwire_and_fisco_pay_with_their_own_codes() {
    assert_eq!(
        payments(Fprint),
        [1, 0, 3, 5, 2].map(|code| format!("T,1,______,_,__;{code};69.00;;;;"))
    );
}

#[test]
fn dxprint_pays_with_its_own_codes() {
    assert_eq!(
        payments(Dxprint),
        [1, 0, 3, 5, 2].map(|code| format!("T,1,______,_,__;{code};69.00;;;;"))
    );
}

#[test]
fn succesm7_pays_with_its_own_codes() {
    assert_eq!(
        payments(Succesm7),
        [2, 1, 3, 4, 6].map(|code| format!("5;;{code};1;0"))
    );
}

#[test]
fn dxprint_and_fiscalwire_answers_tell_the_reason_of_a_refusal() {
    for protocol in [Dxprint, Fprint] {
        let read = |text: &str| read_answer(protocol, text);
        // The command file that was not run yet.
        assert_eq!(
            read("S,1,______,_,__;X;1.00;1.000;1;1;1;0;0;buc;\r\n"),
            None
        );
        assert_eq!(read(""), None);
        // Still being written: a line without its status.
        assert_eq!(read("S,1,DB47,1,Ok;X;\nT,1,______,_,__;0;;;;;\n"), None);
        let good = read("S,1,DB47,1,Ok;X;\nV,1,DB47,2,No;1;a;\nT,1,DB47,3,Ok;0;;;;;\n").unwrap();
        assert!(good.ok && good.error.is_empty(), "{good:?}");

        let bad = read(
            "S,1,DB47,1,Er;ITEM;100.00;1.000;1;1;5;0;0;buc;COTA_TVA_DEZACTIVATA,\n\
             T,1,DB47,2,Ok;0;;;;;\n",
        )
        .unwrap();
        assert!(!bad.ok);
        assert_eq!(bad.error, "COTA_TVA_DEZACTIVATA");
        // With the number of the error in place of `Er`.
        let numbered = read("T,1,DB47,1,Er-111024;0;;;;;\n").unwrap();
        assert!(!numbered.ok && numbered.error.starts_with("T,1,DB47,1,Er-111024"));
        let paper = read("T,1,DB47,1,Sd;0;;;;;\n").unwrap();
        assert!(!paper.ok && paper.error.contains(",Sd;"), "{paper:?}");
        // The message on the last line, as for missing paper.
        let message = read("T,1,______,_,__;0;;;;;\nLipsa hartie! Va rugam schimbati rola!\n");
        assert_eq!(
            message.unwrap().error,
            "Lipsa hartie! Va rugam schimbati rola!"
        );
    }
}

#[test]
fn the_nrb_file_gives_the_number_of_the_receipt_and_of_the_z_report() {
    let dxprint = read_answer(
        Dxprint,
        "OK;Z=38|NR=503|UNIQUE_ID=bon.txt|2018_07_09_17_00_04_312\r\n",
    )
    .unwrap();
    assert!(dxprint.ok);
    assert_eq!((dxprint.z.as_str(), dxprint.number.as_str()), ("38", "503"));
    // FiscalWire adds the number within the report and the payments.
    let wire = read_answer(
        Fprint,
        "\u{feff}OK;Z=14|NR=59|UNIQUE_ID=a.inp|2021_01_25_12_13_35_642|BF=1\n\
         NumeTipPlata=CASH;CodTipPlata=0;Suma=0.10;\n",
    )
    .unwrap();
    assert_eq!((wire.z.as_str(), wire.number.as_str()), ("14", "59"));
    let given_up = read_answer(Fprint, "CANCELED;||UNIQUE_ID=a.inp|2021_01_25|\n").unwrap();
    assert!(!given_up.ok);
    let fisco = "[Answer]\r\nSlipNumber=1959\r\nnZrep=42\r\nnFNum=200\r\n";
    let fisco = read_answer(Fprint, fisco).unwrap();
    assert_eq!((fisco.z.as_str(), fisco.number.as_str()), ("42", "1959"));
    assert!(fisco.ok);
}

#[test]
fn succesm7_answers_are_read_from_the_error_file() {
    let read = |text: &str| read_answer(Succesm7, text);
    let good = read("0 OK\r\n# 13 , 7\r\n00.00,00.00,00.00,-,-,-\r\n").unwrap();
    assert!(good.ok && good.error.is_empty(), "{good:?}");
    assert_eq!(good.number, "7");
    // An error after the payment: the register ends the receipt, which counts as printed.
    let warned = read(
        "0 OK\n# 7,3\n19.00,09.00,05.00\nCAPAC DESCHIS. ELIMINA EROAREA SI BONUL SE VA FINALIZA \
         AUTOMAT\n",
    )
    .unwrap();
    assert!(warned.ok && warned.error.starts_with("CAPAC DESCHIS"));
    assert_eq!(warned.number, "3");
    let bad = read("1 ERROR\n8045;Nu pot deschide portul serial\n").unwrap();
    assert!(!bad.ok);
    assert_eq!(bad.error, "8045;Nu pot deschide portul serial");
    assert!(!read("1 Error\n").unwrap().ok);
    // The command file itself, or an empty one, is no answer.
    assert_eq!(read("0;1;0;1\r\n1;X;2;1;100;1.000\r\n"), None);
    assert_eq!(read(""), None);
}

/// A sale of 121 lei to a firm, and the folders of the interface program.
struct Till {
    ledger: Ledger,
    sale: i64,
    commands: PathBuf,
    answers: PathBuf,
    _folder: tempfile::TempDir,
}

fn till(protocol: FiscalProtocol, answers: bool) -> Till {
    let folder = tempfile::tempdir().unwrap();
    let commands = folder.path().join("bonuri");
    let answer_folder = folder.path().join("raspuns");
    fs::create_dir_all(&commands).unwrap();
    fs::create_dir_all(&answer_folder).unwrap();
    let mut ledger = books();
    let to = partner(
        &mut ledger,
        PartnerKind::Customer,
        "CLIENT SRL",
        "RO1243",
        "RO",
    );
    let sale = document(
        &mut ledger,
        Direction::Out,
        "C",
        "1",
        to,
        "2026-01-10",
        &[rated("100", "707", "21")],
    );
    let new = FiscalSettings {
        command_folder: commands.display().to_string(),
        answer_folder: if answers {
            answer_folder.display().to_string()
        } else {
            String::new()
        },
        ..settings(protocol)
    };
    ledger.save_fiscal_settings(&user(), &new).unwrap();
    assert_eq!(ledger.fiscal_settings().unwrap(), new);
    Till {
        ledger,
        sale,
        commands,
        answers: answer_folder,
        _folder: folder,
    }
}

fn kept(ledger: &Ledger) -> Vec<String> {
    ledger
        .operation_log(100)
        .unwrap()
        .into_iter()
        .filter(|l| l.action == "număr bon fiscal")
        .map(|l| l.detail)
        .collect()
}

#[test]
fn a_dxprint_receipt_is_marked_and_keeps_its_numbers() {
    let mut till = till(Dxprint, true);
    let sent = till
        .ledger
        .send_receipt(&user(), till.sale, Tender::Cash)
        .unwrap();
    assert!(sent.name.ends_with(".inp"), "{}", sent.name);
    assert!(sent.text.starts_with("K,1,______,_,__;RO1243;\r\n"));
    assert_eq!(
        fs::read_to_string(till.commands.join(&sent.name)).unwrap(),
        sent.text
    );
    let stem = sent.name.strip_suffix(".inp").unwrap();
    let answer = |till: &mut Till| till.ledger.receipt_answer(&user(), till.sale).unwrap();
    assert!(!answer(&mut till).found);
    // The copy with the statuses is there first, the `.nrb` file only for a printed receipt.
    let copy = sent.text.replace("______,_,__", "DB47,1,Er");
    fs::write(till.answers.join(&sent.name), copy).unwrap();
    assert!(!answer(&mut till).ok);
    assert!(!till.ledger.document_extra(till.sale).unwrap().receipt_made);
    fs::write(
        till.answers.join(format!("{stem}.nrb")),
        format!("OK;Z=38|NR=503|UNIQUE_ID={}|2026_01_10\r\n", sent.name),
    )
    .unwrap();
    let printed = answer(&mut till);
    assert!(printed.ok, "{printed:?}");
    assert_eq!((printed.z.as_str(), printed.number.as_str()), ("38", "503"));
    assert!(till.ledger.document_extra(till.sale).unwrap().receipt_made);
    assert_eq!(
        kept(&till.ledger),
        [format!("{}: bon 503, Z 38", sent.name)]
    );
}

#[test]
fn a_succesm7_receipt_is_answered_in_the_folder_of_the_driver() {
    // No folder of answers: the driver writes beside the command file.
    let mut till = till(Succesm7, false);
    let sent = till
        .ledger
        .send_receipt(&user(), till.sale, Tender::Card)
        .unwrap();
    assert!(
        sent.name.starts_with("ONLINE_") && sent.name.ends_with(".TXT"),
        "{}",
        sent.name
    );
    assert!(
        sent.text
            .starts_with("40;CLIENT SRL;RO1243;Str. B 2 Cluj-Napoca\r\n0;1;0;1;I\r\n"),
        "{}",
        sent.text
    );
    let read = |till: &mut Till| till.ledger.receipt_answer(&user(), till.sale).unwrap();
    assert!(!read(&mut till).found);
    let answer = sent.name.replacen("ONLINE", "ERROR", 1);
    fs::write(till.commands.join(answer), "0 OK\r\n# 2,1\r\n").unwrap();
    let printed = read(&mut till);
    assert!(printed.ok && printed.number == "1", "{printed:?}");
    assert!(till.ledger.document_extra(till.sale).unwrap().receipt_made);
}

#[test]
fn every_register_of_the_company_settings_names_its_programs() {
    let listed: Vec<&str> = REGISTERS.iter().map(|r| r.register).collect();
    let mut known = CASH_REGISTERS[1..].to_vec();
    known.sort_unstable();
    let mut sorted = listed.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, known);
    for register in &REGISTERS {
        for protocol in [Fiscalnet, Fprint, Dxprint, Succesm7] {
            let mut till = till(protocol, true);
            let mut options = till.ledger.options().unwrap();
            options.cash_register = register.register.into();
            till.ledger.save_options(&user(), &options).unwrap();
            let sent = till.ledger.send_receipt(&user(), till.sale, Tender::Cash);
            assert_eq!(
                sent.is_ok(),
                register.programs.contains(&protocol),
                "{} with {protocol:?}: {sent:?}",
                register.register
            );
        }
    }
}

#[test]
fn settings_that_succesm7_cannot_take_are_refused() {
    let mut ledger = books();
    let mut group = settings(Succesm7);
    group.groups[0].group = 9;
    let operator = FiscalSettings {
        operator: 11,
        ..settings(Succesm7)
    };
    let password = |text: &str| FiscalSettings {
        password: text.into(),
        ..settings(Succesm7)
    };
    for wrong in [
        group,
        operator,
        password(""),
        password("1234567"),
        password("12;3"),
    ] {
        assert!(
            matches!(
                ledger.save_fiscal_settings(&user(), &wrong),
                Err(Error::OutOfRange(_))
            ),
            "{wrong:?}"
        );
    }
}

#[test]
fn a_receipt_is_paid_in_parts_and_cash_gives_the_change() {
    let lines = [item("Produs", "BUC", "1", "32.67", "21")];
    let amount = |text: &str| text.parse().unwrap();
    let paid = |parts: &[(Tender, &str)]| {
        Paid::Parts(parts.iter().map(|(t, a)| (*t, amount(a))).collect())
    };
    let text = |settings: &FiscalSettings, parts: &[(Tender, &str)]| {
        let file = receipt_file(settings, &ReceiptCustomer::default(), &lines, paid(parts));
        let payment = |l: &&str| l.starts_with("P^") || l.starts_with("T,") || l.starts_with("5;");
        file.map(|f| {
            f.lines()
                .filter(payment)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
    };
    let both = [(Tender::Cash, "30"), (Tender::Card, "10")];
    let net = settings(Fiscalnet);
    assert_eq!(text(&net, &both).unwrap(), ["P^2^1000", "P^1^3000"]);
    assert_eq!(
        text(&settings(Fprint), &both).unwrap(),
        ["T,1,______,_,__;1;10.00;;;;", "T,1,______,_,__;0;30.00;;;;"]
    );
    // The card comes last and takes the rest; the cash says its share.
    assert_eq!(
        text(&settings(Succesm7), &both).unwrap(),
        ["5;2267;1;1;0", "5;;2;1;0"]
    );
    assert!(text(&net, &[(Tender::Cash, "30")]).is_err(), "not covered");
    assert!(
        text(&net, &[(Tender::Card, "40")]).is_err(),
        "no change from a card"
    );
    assert!(text(&net, &[(Tender::Cash, "40"), (Tender::Cash, "1")]).is_err());
    // A register programmed otherwise takes its own numbers.
    let own = FiscalSettings {
        payments: vec![TenderCode {
            tender: Tender::Card,
            code: 3,
        }],
        ..net
    };
    assert_eq!(text(&own, &both).unwrap(), ["P^3^1000", "P^1^3000"]);
    let mut ledger = books();
    ledger.save_fiscal_settings(&user(), &own).unwrap();
    assert_eq!(ledger.fiscal_settings().unwrap(), own);
}

#[test]
fn a_firm_gets_its_fiscal_code_on_every_receipt_and_a_person_does_not() {
    let mut ledger = books();
    let mut first_line = |code: &str, number: &str| {
        let to = partner(&mut ledger, PartnerKind::Customer, number, code, "RO");
        let sale = document(
            &mut ledger,
            Direction::Out,
            "",
            number,
            to,
            "2026-01-10",
            &[rated("100", "707", "21")],
        );
        let text = ledger.document_receipt(sale, Tender::Cash).unwrap();
        text.lines().next().unwrap().to_owned()
    };
    assert_eq!(first_line("RO1243", "1"), "CF^RO1243");
    assert!(first_line("1800101070019", "2").starts_with("S^"));
    assert!(first_line("", "3").starts_with("S^"));
}
