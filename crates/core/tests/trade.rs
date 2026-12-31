#![allow(clippy::unwrap_used)]

use libreconta_core::Error;
use libreconta_core::account::{Function, Symbol};
use libreconta_core::catalog::{
    Group, GroupCategory, Item, ItemType, STANDARD_VAT, Warehouse, WarehouseKind,
    barcode_from_code, sale_prices,
};
use libreconta_core::decimal::{Percent, Price, Quantity};
use libreconta_core::ledger::{Actor, Ledger};
use libreconta_core::master::List;
use libreconta_core::partner::{Agent, DeliveryAddress, Partner, PartnerKind, PartnerStatus};

const SUPPLIER: PartnerKind = PartnerKind::Supplier;
const CUSTOMER: PartnerKind = PartnerKind::Customer;

fn admin() -> Actor {
    Actor {
        name: "ADMIN".into(),
        admin: true,
        confirmed: true,
    }
}

/// An administrator who has not answered any question yet.
fn asked() -> Actor {
    Actor {
        confirmed: false,
        ..admin()
    }
}

fn books() -> Ledger {
    Ledger::in_memory().unwrap()
}

fn sym(text: &str) -> Symbol {
    text.parse().unwrap()
}

fn price(text: &str) -> Price {
    text.parse().unwrap()
}

fn partner(name: &str) -> Partner {
    Partner {
        name: name.into(),
        ..Partner::default()
    }
}

fn item(name: &str) -> Item {
    Item {
        name: name.into(),
        item_type: "01".into(),
        ..Item::default()
    }
}

fn group(code: &str) -> Group {
    Group {
        code: code.into(),
        name: format!("Grupa {code}"),
        ..Group::default()
    }
}

fn add(ledger: &mut Ledger, kind: PartnerKind, partner: &Partner) -> Partner {
    ledger.save_partner(&admin(), kind, None, partner).unwrap()
}

#[test]
fn partner_codes_follow_the_highest_number_of_their_own_list() {
    let mut ledger = books();
    assert_eq!(add(&mut ledger, SUPPLIER, &partner("A")).code, "00001");
    assert_eq!(add(&mut ledger, CUSTOMER, &partner("B")).code, "00001");

    let typed = Partner {
        code: "00007".into(),
        ..partner("C")
    };
    add(&mut ledger, SUPPLIER, &typed);
    let letters = Partner {
        code: "ABC".into(),
        ..partner("D")
    };
    add(&mut ledger, SUPPLIER, &letters);
    assert_eq!(ledger.next_code(List::Suppliers).unwrap(), "00008");
    assert_eq!(ledger.next_code(List::Customers).unwrap(), "00002");

    assert!(matches!(
        ledger.save_partner(&admin(), SUPPLIER, None, &typed),
        Err(Error::DuplicateCode(c)) if c == "00007"
    ));
    for code in ["a b", "x';--", "1234567890123456789"] {
        let bad = Partner {
            code: code.into(),
            ..partner("E")
        };
        assert!(
            matches!(
                ledger.save_partner(&admin(), SUPPLIER, None, &bad),
                Err(Error::InvalidCode(_))
            ),
            "{code}"
        );
    }
    assert!(matches!(
        ledger.save_partner(&admin(), SUPPLIER, None, &partner("  ")),
        Err(Error::MissingField("Denumire"))
    ));
    assert_eq!(ledger.partners(SUPPLIER).unwrap().len(), 3);
}

#[test]
fn a_changed_partner_keeps_its_code_and_its_kind() {
    let mut ledger = books();
    let saved = add(&mut ledger, SUPPLIER, &partner("A"));
    let change = Partner {
        code: "99999".into(),
        name: "A nou".into(),
        ..saved.clone()
    };
    let changed = ledger
        .save_partner(&admin(), SUPPLIER, Some(saved.id), &change)
        .unwrap();
    assert_eq!(changed.code, "00001");
    assert_eq!(ledger.partners(SUPPLIER).unwrap(), [changed]);
    assert!(matches!(
        ledger.save_partner(&admin(), CUSTOMER, Some(saved.id), &change),
        Err(Error::UnknownRecord("Clientul"))
    ));
    assert!(matches!(
        ledger.delete_partner(&admin(), CUSTOMER, saved.id),
        Err(Error::UnknownRecord(_))
    ));
}

#[test]
fn partner_accounts_are_created_with_the_type_of_the_parent() {
    let mut ledger = books();
    let supplier = add(&mut ledger, SUPPLIER, &partner("Furnizor SRL"));
    let customer = add(&mut ledger, CUSTOMER, &partner("Client SRL"));
    assert_eq!(supplier.account, Some(sym("401.00001")));
    assert_eq!(customer.account, Some(sym("4111.00001")));
    for (symbol, name, function) in [
        ("401.00001", "Furnizor SRL", Function::Liability),
        ("4111.00001", "Client SRL", Function::Asset),
    ] {
        let account = ledger.account(&sym(symbol)).unwrap();
        assert_eq!((account.name.as_str(), account.function), (name, function));
    }

    let assets = Partner {
        account: Some(sym("404.00001")),
        ..supplier.clone()
    };
    ledger
        .save_partner(&admin(), SUPPLIER, Some(supplier.id), &assets)
        .unwrap();
    assert_eq!(
        ledger.account(&sym("404.00001")).unwrap().name,
        "Furnizor SRL"
    );

    let unknown = Partner {
        account: Some(sym("499.1")),
        ..partner("X")
    };
    assert!(matches!(
        ledger.save_partner(&admin(), SUPPLIER, None, &unknown),
        Err(Error::UnknownAccount(s)) if s == "499"
    ));
    assert_eq!(ledger.partners(SUPPLIER).unwrap().len(), 1);

    assert!(matches!(
        ledger.delete_account(&admin(), &sym("404.00001")),
        Err(Error::InUse(_))
    ));
    ledger
        .delete_partner(&admin(), SUPPLIER, supplier.id)
        .unwrap();
    ledger.account(&sym("404.00001")).unwrap();
    ledger.delete_account(&admin(), &sym("404.00001")).unwrap();
}

#[test]
fn a_wrong_control_digit_is_a_question() {
    let mut ledger = books();
    let wrong = Partner {
        tax_code: "ro1234".into(),
        ..partner("A")
    };
    assert!(matches!(
        ledger.save_partner(&asked(), SUPPLIER, None, &wrong),
        Err(Error::Confirm(q)) if q.contains("RO1234")
    ));
    assert!(ledger.partners(SUPPLIER).unwrap().is_empty());
    assert!(
        ledger.account(&sym("401.00001")).is_err(),
        "nothing is kept"
    );
    assert_eq!(add(&mut ledger, SUPPLIER, &wrong).tax_code, "RO1234");

    for (country, tax_code) in [("RO", "RO1235"), ("RO", ""), ("de", "DE123456789")] {
        let right = Partner {
            country: country.into(),
            tax_code: tax_code.into(),
            ..partner("B")
        };
        ledger
            .save_partner(&asked(), CUSTOMER, None, &right)
            .unwrap_or_else(|e| panic!("{tax_code}: {e}"));
    }
    let countries: Vec<String> = ledger
        .partners(CUSTOMER)
        .unwrap()
        .into_iter()
        .map(|p| p.country)
        .collect();
    assert_eq!(countries, ["RO", "RO", "DE"]);
    let bad = Partner {
        country: "Germania".into(),
        ..partner("C")
    };
    assert!(matches!(
        ledger.save_partner(&admin(), CUSTOMER, None, &bad),
        Err(Error::OutOfRange(_))
    ));
}

#[test]
fn partner_details_depend_on_the_kind() {
    let mut ledger = books();
    let full = Partner {
        tax_code: "1960101410019".into(),
        delegate: "Ion".into(),
        discount: "5".parse().unwrap(),
        balance_limit: "100".parse().unwrap(),
        due_days: 30,
        status: PartnerStatus::Warning,
        tax_kind: "drepturi de autor".into(),
        addresses: vec![
            DeliveryAddress {
                code: "D1".into(),
                address: "Strada 1".into(),
                ..DeliveryAddress::default()
            },
            DeliveryAddress {
                code: "D2".into(),
                address: "Strada 2".into(),
                ..DeliveryAddress::default()
            },
        ],
        ..partner("A")
    };
    let customer = add(&mut ledger, CUSTOMER, &full);
    let supplier = add(&mut ledger, SUPPLIER, &full);
    assert_eq!(
        ledger.partners(CUSTOMER).unwrap(),
        std::slice::from_ref(&customer)
    );
    assert_eq!(
        ledger.partners(SUPPLIER).unwrap(),
        std::slice::from_ref(&supplier)
    );
    assert_eq!(customer.addresses, full.addresses);
    assert_eq!(customer.tax_kind, "");
    assert_eq!(supplier.tax_kind, "drepturi de autor");
    assert_eq!((supplier.delegate.as_str(), supplier.due_days), ("", 30));
    assert!(supplier.addresses.is_empty());

    let fewer = Partner {
        addresses: full.addresses[1..].to_vec(),
        ..customer.clone()
    };
    ledger
        .save_partner(&admin(), CUSTOMER, Some(customer.id), &fewer)
        .unwrap();
    assert_eq!(
        ledger.partners(CUSTOMER).unwrap()[0].addresses,
        fewer.addresses
    );
    ledger
        .delete_partner(&admin(), CUSTOMER, customer.id)
        .unwrap();

    for (text, status) in [
        ("active", PartnerStatus::Active),
        ("blocked", PartnerStatus::Blocked),
        ("warning", PartnerStatus::Warning),
        ("affiliate", PartnerStatus::Affiliate),
    ] {
        let value = Partner {
            status,
            ..partner(text)
        };
        let saved = add(&mut ledger, CUSTOMER, &value);
        let listed = ledger.partners(CUSTOMER).unwrap();
        assert!(listed.contains(&saved), "{text}");
    }

    let too_much = Partner {
        discount: Percent::from_units(10_001),
        ..partner("Z")
    };
    assert!(matches!(
        ledger.save_partner(&admin(), CUSTOMER, None, &too_much),
        Err(Error::OutOfRange(_))
    ));
}

#[test]
fn a_used_agent_cannot_be_deleted() {
    let mut ledger = books();
    let agent = Agent {
        name: "Pop Ana".into(),
        vehicle: "B 01 ABC".into(),
        ..Agent::default()
    };
    let agent = ledger.save_agent(&admin(), None, &agent).unwrap();
    assert_eq!(agent.code, "00001");
    let with_agent = Partner {
        agent: Some(agent.id),
        ..partner("A")
    };
    let customer = add(&mut ledger, CUSTOMER, &with_agent);
    assert!(matches!(
        ledger.delete_agent(&admin(), agent.id),
        Err(Error::InUse(what)) if what == "agentul 00001 Pop Ana"
    ));
    ledger
        .delete_partner(&admin(), CUSTOMER, customer.id)
        .unwrap();
    ledger.delete_agent(&admin(), agent.id).unwrap();
    assert!(matches!(
        ledger.save_partner(&admin(), CUSTOMER, None, &with_agent),
        Err(Error::UnknownRecord("Agentul"))
    ));
}

#[test]
fn groups_form_a_tree_and_used_groups_stay() {
    let mut ledger = books();
    let items = GroupCategory::Items;
    let save = |ledger: &mut Ledger, category, code| {
        ledger.save_group(&admin(), category, None, &group(code))
    };
    assert!(matches!(
        save(&mut ledger, items, "1.1"),
        Err(Error::UnknownRecord("Grupa părinte"))
    ));
    let parent = save(&mut ledger, items, "1").unwrap();
    let child = save(&mut ledger, items, "1.1").unwrap();
    let other = save(&mut ledger, items, "10").unwrap();
    for code in ["", "1.", ".1", "1..1", "a b"] {
        assert!(save(&mut ledger, items, code).is_err(), "{code:?}");
    }
    assert!(matches!(
        save(&mut ledger, items, "1"),
        Err(Error::DuplicateCode(_))
    ));
    // The same code is free in another list.
    save(&mut ledger, GroupCategory::Suppliers, "1").unwrap();
    let codes: Vec<String> = ledger
        .groups(items)
        .unwrap()
        .into_iter()
        .map(|g| g.code)
        .collect();
    assert_eq!(codes, ["1", "1.1", "10"]);

    assert!(matches!(
        ledger.delete_group(&admin(), items, parent.id),
        Err(Error::HasSubgroups(c)) if c == "1"
    ));
    let used = Item {
        group: Some(child.id),
        ..item("A")
    };
    let used = ledger.save_item(&admin(), None, &used).unwrap();
    assert!(matches!(
        ledger.delete_group(&admin(), items, child.id),
        Err(Error::InUse(_))
    ));
    ledger.delete_item(&admin(), used.id).unwrap();
    ledger.delete_group(&admin(), items, child.id).unwrap();
    ledger.delete_group(&admin(), items, parent.id).unwrap();
    ledger.delete_group(&admin(), items, other.id).unwrap();
}

#[test]
fn a_record_takes_only_a_group_of_its_own_list() {
    let mut ledger = books();
    let activity = Group {
        caen: "4730".into(),
        ..group("1")
    };
    let activity = ledger
        .save_group(&admin(), GroupCategory::Activities, None, &activity)
        .unwrap();
    assert_eq!(activity.caen, "4730");
    let project = Group {
        caen: "4730".into(),
        ..group("P")
    };
    let project = ledger
        .save_group(&admin(), GroupCategory::Projects, None, &project)
        .unwrap();
    assert_eq!(project.caen, "", "only activities have a CAEN code");

    let wrong = Partner {
        group: Some(activity.id),
        ..partner("A")
    };
    assert!(matches!(
        ledger.save_partner(&admin(), SUPPLIER, None, &wrong),
        Err(Error::UnknownRecord("Grupa"))
    ));
    let wrong = Item {
        activity: Some(project.id),
        ..item("A")
    };
    assert!(ledger.save_item(&admin(), None, &wrong).is_err());

    let shop = Warehouse {
        name: "Magazin".into(),
        activity: Some(activity.id),
        ..Warehouse::default()
    };
    let shop = ledger.save_warehouse(&admin(), None, &shop).unwrap();
    assert!(matches!(
        ledger.delete_group(&admin(), GroupCategory::Activities, activity.id),
        Err(Error::InUse(_))
    ));
    assert!(matches!(
        ledger.delete_group(&admin(), GroupCategory::Items, project.id),
        Err(Error::UnknownRecord(_))
    ));
    ledger.delete_warehouse(&admin(), shop.id).unwrap();
    ledger
        .delete_group(&admin(), GroupCategory::Activities, activity.id)
        .unwrap();
}

#[test]
fn warehouse_analytics_are_created_in_the_chart() {
    let mut ledger = books();
    let shop = Warehouse {
        name: "Magazin".into(),
        kind: WarehouseKind::QuantityValue,
        keeper: "Ion".into(),
        at_sale_price: true,
        analytic_371: Some(sym("371.2.19")),
        analytic_4428: Some(sym("4428.1")),
        ..Warehouse::default()
    };
    let saved = ledger.save_warehouse(&admin(), None, &shop).unwrap();
    assert_eq!((saved.code.as_str(), saved.vat), ("0001", None));
    assert_eq!(ledger.warehouses().unwrap(), std::slice::from_ref(&saved));
    for (symbol, function) in [
        ("371.2", Function::Asset),
        ("371.2.19", Function::Asset),
        ("4428.1", Function::Both),
    ] {
        let account = ledger.account(&sym(symbol)).unwrap();
        assert_eq!(
            (account.name.as_str(), account.function),
            ("Magazin", function)
        );
    }
    assert!(matches!(
        ledger.delete_account(&admin(), &sym("4428.1")),
        Err(Error::InUse(_))
    ));

    let wrong = Warehouse {
        analytic_607: Some(sym("371.1")),
        ..shop.clone()
    };
    assert!(matches!(
        ledger.save_warehouse(&admin(), None, &wrong),
        Err(Error::WrongAnalytic(_, "607"))
    ));
    let endless = Warehouse {
        analytic_371: Some(sym(&format!("371{}", ".1".repeat(10_000)))),
        ..shop
    };
    assert!(matches!(
        ledger.save_warehouse(&admin(), None, &endless),
        Err(Error::InvalidSymbol(_))
    ));
    ledger.delete_warehouse(&admin(), saved.id).unwrap();
    ledger.account(&sym("371.2.19")).unwrap();
}

#[test]
fn the_21_predefined_item_types_are_loaded() {
    let ledger = books();
    let types = ledger.item_types().unwrap();
    assert_eq!(types.len(), 21);
    let row = |code: &str| {
        let t = types.iter().find(|t| t.code == code).unwrap();
        let accounts = [
            &t.account,
            &t.difference_account,
            &t.vat_account,
            &t.expense_account,
            &t.income_account,
        ]
        .map(|a| a.as_ref().map_or("", Symbol::as_str))
        .join("|");
        let flags: String = [
            (t.purchasable, 'A'),
            (t.consumable, 'C'),
            (t.sellable, 'V'),
            (t.produced, 'P'),
            (t.unstocked, 'N'),
        ]
        .iter()
        .filter_map(|(set, letter)| set.then_some(*letter))
        .collect();
        format!("{}|{accounts}|{flags}", t.name)
    };
    for (code, expected) in [
        ("01", "Mărfuri|371|378|4428|607|707|AV"),
        ("02", "Materii prime|301|308||601||AC"),
        ("03", "Materiale auxiliare|3021|||6021||AC"),
        ("04", "Produse finite|345|348||711|7015|VP"),
        ("05", "Ambalaje|381|388||608|708|AV"),
        ("06", "Obiecte de inventar|303|||603||A"),
        ("07", "Produse reziduale|346|348||711|703|VP"),
        ("08", "Semifabricate|341|348||711|702|CVP"),
        ("09", "Amenajări provizorii|323|||603||A"),
        ("10", "Mat. spre prelucrare|8032|||999||A"),
        ("11", "Mat. în păstrare/consig.|8033|||999||A"),
        ("12", "Discount financiar intrări|767|||||AN"),
        ("13", "Discount financiar ieșiri|667||||667|VN"),
        ("14", "Combustibili|3022|||6022||AC"),
        ("15", "Piese de schimb|3024|||6024||AC"),
        ("16", "Alte mat. consumabile|3028|||6028||AC"),
        ("17", "Servicii vândute|704||||704|VN"),
        ("18", "Discount comercial intrări|609|||||AN"),
        ("19", "Discount comercial ieșiri|709||||709|VN"),
        ("GR", "Ambalaje SGR|461.SGR||||461.SGR|AVN"),
        ("TV", "Taxa verde|447||||447|VN"),
    ] {
        assert_eq!(row(code), expected, "{code}");
    }
    for t in &types {
        for symbol in [
            &t.account,
            &t.difference_account,
            &t.vat_account,
            &t.expense_account,
            &t.income_account,
        ]
        .into_iter()
        .flatten()
        {
            ledger.account(symbol).unwrap();
        }
    }
}

#[test]
fn item_types_get_the_next_code_and_used_ones_stay() {
    let mut ledger = books();
    let new = ItemType {
        name: "Produse nestocate".into(),
        account: Some(sym("345")),
        sellable: true,
        produced: true,
        unstocked: true,
        ..ItemType::default()
    };
    let saved = ledger.save_item_type(&admin(), None, &new).unwrap();
    assert_eq!(saved.code, "20");
    assert!(ledger.item_types().unwrap().contains(&saved));

    assert!(matches!(
        ledger.save_item_type(
            &admin(),
            None,
            &ItemType {
                account: None,
                ..new.clone()
            }
        ),
        Err(Error::MissingField("Cont articol"))
    ));
    let unknown = ItemType {
        expense_account: Some(sym("999.9")),
        ..new.clone()
    };
    assert!(matches!(
        ledger.save_item_type(&admin(), None, &unknown),
        Err(Error::UnknownAccount(_))
    ));

    let renamed = ItemType {
        name: "La comandă".into(),
        ..saved.clone()
    };
    ledger
        .save_item_type(&admin(), Some("20"), &renamed)
        .unwrap();
    assert!(ledger.item_types().unwrap().contains(&renamed));
    assert_eq!(ledger.item_types().unwrap().len(), 22);

    let used = Item {
        item_type: "20".into(),
        ..item("A")
    };
    let used = ledger.save_item(&admin(), None, &used).unwrap();
    assert!(matches!(
        ledger.delete_item_type(&admin(), "20"),
        Err(Error::InUse(_))
    ));
    ledger.delete_item(&admin(), used.id).unwrap();
    ledger.delete_item_type(&admin(), "20").unwrap();
    assert!(matches!(
        ledger.delete_item_type(&admin(), "20"),
        Err(Error::UnknownRecord(_))
    ));
}

#[test]
fn one_sale_price_gives_the_other() {
    let standard = STANDARD_VAT;
    let pair = |net: &str, gross: &str| (price(net), price(gross));
    let from_net = |net: &str| sale_prices(Some(price(net)), None, standard).unwrap();
    let from_gross = |gross: &str| sale_prices(None, Some(price(gross)), standard).unwrap();
    assert_eq!(from_net("10"), pair("10", "12.1"));
    assert_eq!(from_net("0.0050"), pair("0.0050", "0.0061"));
    assert_eq!(from_gross("100"), pair("82.6446", "100"));
    assert_eq!(from_gross("0.0001"), pair("0.0001", "0.0001"));
    // Half a unit of the last decimal goes away from zero.
    let half: Percent = "50".parse().unwrap();
    assert_eq!(
        sale_prices(Some(price("0.0001")), None, half).unwrap().1,
        price("0.0002")
    );
    for (net, gross) in [("82.6446", "100"), ("10", "12.1")] {
        let given = sale_prices(Some(price(net)), Some(price(gross)), standard);
        assert_eq!(given.unwrap(), pair(net, gross));
    }
    assert!(matches!(
        sale_prices(Some(price("10")), Some(price("13")), standard),
        Err(Error::PriceMismatch)
    ));
    assert!(sale_prices(Some(price("-1")), None, standard).is_err());
    assert!(sale_prices(Some(price("1")), None, Percent::from_units(-1)).is_err());
    assert!(matches!(
        sale_prices(Some(Price::from_units(i64::MAX)), None, standard),
        Err(Error::TooLarge)
    ));
}

#[test]
fn items_get_eight_digit_codes_and_keep_their_values() {
    let mut ledger = books();
    let full = Item {
        unit: "buc".into(),
        price_with_vat: Some(price("100")),
        in_currency: true,
        barcode: "4006381333931".into(),
        min_stock: "2.5".parse().unwrap(),
        weight: "0.125".parse().unwrap(),
        blocked: true,
        notes: "fragil".into(),
        nc_code: "4901".into(),
        cpv_code: "22100000".into(),
        ..item("Carte")
    };
    let saved = ledger.save_item(&admin(), None, &full).unwrap();
    assert_eq!(saved.code, "00000001");
    assert_eq!(saved.vat, Some(STANDARD_VAT));
    assert_eq!(saved.price, Some(price("82.6446")));
    assert_eq!(saved.min_stock, Quantity::from_units(2500));
    assert_eq!(ledger.items().unwrap(), std::slice::from_ref(&saved));

    let changed = Item {
        vat: Some("11".parse().unwrap()),
        price: Some(price("10")),
        price_with_vat: None,
        ..saved.clone()
    };
    let changed = ledger
        .save_item(&admin(), Some(saved.id), &changed)
        .unwrap();
    assert_eq!(changed.price_with_vat, Some(price("11.1")));
    assert_eq!(ledger.items().unwrap(), [changed]);

    let taken = Item {
        code: "00000001".into(),
        ..item("B")
    };
    assert!(matches!(
        ledger.save_item(&admin(), None, &taken),
        Err(Error::DuplicateCode(_))
    ));
    let wrong = Item {
        barcode: "4006381333932".into(),
        ..item("B")
    };
    // A wrong barcode is asked about when typed, and kept when the user says so.
    assert!(matches!(
        ledger.confirm_item(&asked(), None, &wrong),
        Err(Error::Confirm(question)) if question.contains("4006381333932")
    ));
    let short = Item {
        barcode: "96385074".into(),
        ..item("B")
    };
    assert_eq!(
        ledger.save_item(&admin(), None, &short).unwrap().code,
        "00000002"
    );
    let no_type = Item {
        item_type: String::new(),
        ..item("C")
    };
    assert!(matches!(
        ledger.save_item(&admin(), None, &no_type),
        Err(Error::MissingField("Tip"))
    ));
    let no_such_type = Item {
        item_type: "77".into(),
        ..item("C")
    };
    assert!(ledger.save_item(&admin(), None, &no_such_type).is_err());
    let negative = Item {
        min_stock: Quantity::from_units(-1),
        ..item("C")
    };
    assert!(matches!(
        ledger.save_item(&admin(), None, &negative),
        Err(Error::OutOfRange(_))
    ));
}

#[test]
fn barcodes_come_from_numeric_item_codes() {
    assert_eq!(barcode_from_code("400638133393").unwrap(), "4006381333931");
    assert_eq!(barcode_from_code("590123412345").unwrap(), "5901234123457");
    // Observed in the reference program.
    assert_eq!(barcode_from_code("00000002").unwrap(), "5940000000028");
    for code in ["", "A1", "1234567890123", "12 3"] {
        assert!(
            matches!(barcode_from_code(code), Err(Error::NoBarcodeFromCode)),
            "{code}"
        );
    }
}

#[test]
fn every_change_is_logged() {
    let mut ledger = books();
    let saved = add(&mut ledger, SUPPLIER, &partner("Furnizor SRL"));
    ledger
        .save_partner(&admin(), SUPPLIER, Some(saved.id), &saved)
        .unwrap();
    ledger.delete_partner(&admin(), SUPPLIER, saved.id).unwrap();
    let mut log: Vec<(String, String)> = ledger
        .operation_log(10)
        .unwrap()
        .into_iter()
        .map(|l| (l.action, l.detail))
        .collect();
    log.reverse();
    let line = |action: &str, detail: &str| (action.to_owned(), detail.to_owned());
    assert_eq!(
        log,
        [
            line("adăugare cont", "401.00001"),
            line("adăugare furnizor", "00001 Furnizor SRL"),
            line("modificare furnizor", "00001 Furnizor SRL"),
            line("ștergere furnizor", "furnizorul 00001 Furnizor SRL"),
        ]
    );
}

#[test]
fn a_new_warehouse_is_quantity_and_value_with_no_vat_rate() {
    let mut ledger = books();
    assert_eq!(Warehouse::default().kind, WarehouseKind::QuantityValue);
    let shop = Warehouse {
        name: "Magazin".into(),
        ..Warehouse::default()
    };
    ledger.save_warehouse(&admin(), None, &shop).unwrap();
    let saved = &ledger.warehouses().unwrap()[0];
    assert_eq!(
        (saved.kind, saved.vat),
        (WarehouseKind::QuantityValue, None)
    );
    let wrong = Warehouse {
        vat: Some(Percent::from_units(10_001)),
        ..shop
    };
    assert!(matches!(
        ledger.save_warehouse(&admin(), None, &wrong),
        Err(Error::OutOfRange("TVA"))
    ));
}
