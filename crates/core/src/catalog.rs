//! Warehouses, item types, items and the groups that classify them.

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{OptionalExtension, Row, named_params, params};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::decimal::{Percent, Price, Quantity};
use crate::ledger::{Actor, Ledger, VatMode, log};
use crate::master::{List, delete_record, required, taken};
use crate::rules::check_classification;
use crate::{Error, Result};

/// The VAT rate of a new item or document line.
pub const STANDARD_VAT: Percent = Percent::from_units(2_100);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupCategory {
    Activities,
    Projects,
    Suppliers,
    Customers,
    Items,
}

impl GroupCategory {
    pub const ALL: [GroupCategory; 5] = [
        GroupCategory::Activities,
        GroupCategory::Projects,
        GroupCategory::Suppliers,
        GroupCategory::Customers,
        GroupCategory::Items,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            GroupCategory::Activities => "activities",
            GroupCategory::Projects => "projects",
            GroupCategory::Suppliers => "suppliers",
            GroupCategory::Customers => "customers",
            GroupCategory::Items => "items",
        }
    }
}

/// A dot in the code makes a group the child of the code before it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Group {
    pub id: i64,
    /// Typed by the user. It stays fixed once the group exists.
    pub code: String,
    pub name: String,
    /// Only for activities.
    pub caen: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WarehouseKind {
    #[serde(rename = "value")]
    GlobalValue,
    #[default]
    #[serde(rename = "quantity")]
    QuantityValue,
}

impl WarehouseKind {
    const fn code(self) -> &'static str {
        match self {
            WarehouseKind::GlobalValue => "value",
            WarehouseKind::QuantityValue => "quantity",
        }
    }
}

impl FromSql for WarehouseKind {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "value" => Ok(WarehouseKind::GlobalValue),
            "quantity" => Ok(WarehouseKind::QuantityValue),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Warehouse {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub kind: WarehouseKind,
    pub keeper: String,
    pub at_sale_price: bool,
    /// The analytics are created in the chart when missing.
    pub analytic_371: Option<Symbol>,
    pub analytic_378: Option<Symbol>,
    pub analytic_4428: Option<Symbol>,
    pub analytic_607: Option<Symbol>,
    pub analytic_707: Option<Symbol>,
    pub vat: Option<Percent>,
    pub activity: Option<i64>,
}

impl Warehouse {
    /// The analytic of the warehouse that stands for a synthetic account, if it has one.
    pub(crate) fn analytic(&self, account: &Symbol) -> Symbol {
        let own = match account.as_str() {
            "371" => &self.analytic_371,
            "378" => &self.analytic_378,
            "4428" => &self.analytic_4428,
            "607" => &self.analytic_607,
            "707" => &self.analytic_707,
            _ => &None,
        };
        own.clone().unwrap_or_else(|| account.clone())
    }
}

/// The accounts and the behaviour that an item takes from its type.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemType {
    pub code: String,
    pub name: String,
    /// Required.
    pub account: Option<Symbol>,
    pub difference_account: Option<Symbol>,
    pub vat_account: Option<Symbol>,
    pub expense_account: Option<Symbol>,
    pub income_account: Option<Symbol>,
    pub purchasable: bool,
    pub consumable: bool,
    pub sellable: bool,
    pub produced: bool,
    pub unstocked: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub id: i64,
    /// The next free one when empty. It stays fixed once the item exists.
    pub code: String,
    pub name: String,
    pub unit: String,
    /// The standard rate when empty.
    pub vat: Option<Percent>,
    pub item_type: String,
    /// Sale price without VAT. Give one of the two prices and the other follows.
    pub price: Option<Price>,
    pub price_with_vat: Option<Price>,
    /// The sale price is in foreign currency.
    pub in_currency: bool,
    pub barcode: String,
    pub group: Option<i64>,
    pub activity: Option<i64>,
    pub min_stock: Quantity,
    /// Net weight of one unit of measure.
    pub weight: Quantity,
    /// With the packaging.
    pub gross_weight: Quantity,
    pub blocked: bool,
    pub notes: String,
    pub nc_code: String,
    pub cpv_code: String,
    /// The number of the article on scales and cash registers; 0 for none.
    pub plu: u32,
}

pub(crate) fn check_vat(rate: Percent) -> Result<()> {
    if (0..=10_000).contains(&rate.units()) {
        Ok(())
    } else {
        Err(Error::OutOfRange("TVA"))
    }
}

/// Nine digits.
const MAX_PLU: u32 = 999_999_999;

/// The highest sale price of one piece. Stock times price must stay an amount that the
/// reports can add up.
const MAX_SALE_PRICE: Price = Price::from_units(10_000_000 * 10_000);

pub(crate) fn check_sale_price(price: Price) -> Result<()> {
    if price > MAX_SALE_PRICE {
        return Err(Error::OutOfRange("Preț vânzare (cel mult 10.000.000)"));
    }
    Ok(())
}

/// Both sale prices, without and with VAT, from whichever is given, rounded half
/// away from zero. A given pair must agree in one of the two directions.
pub fn sale_prices(
    price: Option<Price>,
    with_vat: Option<Price>,
    rate: Percent,
) -> Result<(Price, Price)> {
    check_vat(rate)?;
    if price.is_some_and(Price::is_negative) || with_vat.is_some_and(Price::is_negative) {
        return Err(Error::OutOfRange("Preț vânzare"));
    }
    let gross_rate = 10_000 + rate.units();
    let add = |net: Price| net.scaled(gross_rate, 10_000);
    let remove = |gross: Price| gross.scaled(10_000, gross_rate);
    let (net, gross) = match (price, with_vat) {
        (Some(net), Some(gross)) if add(net)? == gross || remove(gross)? == net => (net, gross),
        (Some(_), Some(_)) => return Err(Error::PriceMismatch),
        (Some(net), None) => (net, add(net)?),
        (None, Some(gross)) => (remove(gross)?, gross),
        (None, None) => (Price::ZERO, Price::ZERO),
    };
    check_sale_price(net)?;
    Ok((net, gross))
}

/// An item with validated stock movements, unless its type is the second parameter.
const MOVED: &str = "SELECT 1 FROM item i WHERE i.id = ?1 AND i.item_type <> ?2 AND EXISTS (
    SELECT 1 FROM document_line l JOIN document d ON d.id = l.document
    WHERE l.item = i.id AND l.warehouse IS NOT NULL AND d.account IS NOT NULL
    UNION ALL SELECT 1 FROM stock_line l JOIN stock_doc d ON d.id = l.doc
    WHERE d.validated AND i.id IN (l.item, l.target)
    UNION ALL SELECT 1 FROM stock_doc WHERE validated AND item = i.id)";

/// The check digit of an EAN or UPC code, of the digits before it.
pub(crate) fn check_digit(digits: &str) -> u32 {
    let weighted = digits
        .chars()
        .rev()
        .filter_map(|c| c.to_digit(10))
        .zip([3, 1].into_iter().cycle());
    let sum: u32 = weighted.map(|(digit, weight)| digit * weight).sum();
    (10 - sum % 10) % 10
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// An EAN-13 barcode made from a numeric item code of at most twelve digits.
pub fn barcode_from_code(code: &str) -> Result<String> {
    if !is_digits(code) || code.len() > 12 {
        return Err(Error::NoBarcodeFromCode);
    }
    // 594 is the prefix of Romania; the reference program puts it before the code of an article.
    let body = if code.len() <= 9 {
        format!("594{code:0>9}")
    } else {
        format!("{code:0>12}")
    };
    let check = check_digit(&body);
    Ok(format!("{body}{check}"))
}

/// A GS1 location number: thirteen digits with a correct check digit.
pub(crate) fn is_gln(code: &str) -> bool {
    code.len() == 13 && is_barcode(code)
}

/// An EAN-8, UPC-A or EAN-13 code with its check digit.
fn is_barcode(code: &str) -> bool {
    matches!(code.len(), 8 | 12 | 13) && is_digits(code) && {
        let (body, last) = code.split_at(code.len() - 1);
        last == check_digit(body).to_string()
    }
}

impl Ledger {
    /// The rate of a new line or item. A company outside VAT works with gross prices.
    pub fn default_vat(&self) -> Result<Percent> {
        Ok(match self.settings()?.vat {
            VatMode::None => Percent::ZERO,
            _ => STANDARD_VAT,
        })
    }

    pub fn groups(&self, category: GroupCategory) -> Result<Vec<Group>> {
        let mut statement = self
            .conn
            .prepare("SELECT id, code, name, caen FROM grp WHERE category = ?1 ORDER BY code")?;
        let rows = statement.query_map([category.code()], |r| {
            Ok(Group {
                id: r.get(0)?,
                code: r.get(1)?,
                name: r.get(2)?,
                caen: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_group(
        &mut self,
        actor: &Actor,
        category: GroupCategory,
        id: Option<i64>,
        group: &Group,
    ) -> Result<Group> {
        let tx = self.write()?;
        let code = match id {
            Some(id) => self.group_name(category, id)?.0,
            None => self.new_group_code(category, &group.code)?,
        };
        let mut saved = Group {
            code,
            name: required(&group.name, "Denumire")?,
            ..group.clone()
        };
        if category != GroupCategory::Activities {
            saved.caen.clear();
        }
        tx.execute(
            "INSERT INTO grp VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE SET name = ?4, caen = ?5",
            params![id, category.code(), saved.code, saved.name, saved.caen],
        )
        .map_err(taken(&saved.code))?;
        saved.id = id.unwrap_or_else(|| tx.last_insert_rowid());
        let action = if id.is_none() {
            "adăugare grupă"
        } else {
            "modificare grupă"
        };
        let detail = format!("{} {} {}", category.code(), saved.code, saved.name);
        log(&tx, actor, action, &detail)?;
        tx.commit()?;
        Ok(saved)
    }

    pub fn delete_group(&mut self, actor: &Actor, category: GroupCategory, id: i64) -> Result<()> {
        let tx = self.write()?;
        let (code, name) = self.group_name(category, id)?;
        let children = "SELECT 1 FROM grp WHERE category = ?1 AND code GLOB ?2 || '.*'";
        if tx.prepare(children)?.exists([category.code(), &code])? {
            return Err(Error::HasSubgroups(code));
        }
        delete_record(
            &tx,
            actor,
            "DELETE FROM grp WHERE id = ?1",
            id,
            "ștergere grupă",
            format!("grupa {code} {name}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    fn group_name(&self, category: GroupCategory, id: i64) -> Result<(String, String)> {
        let sql = "SELECT code, name FROM grp WHERE id = ?1 AND category = ?2";
        self.find(sql, params![id, category.code()], "Grupa")
    }

    fn new_group_code(&self, category: GroupCategory, typed: &str) -> Result<String> {
        let code = required(typed, "Cod")?;
        let part = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric());
        if code.len() > 18 || !code.split('.').all(part) {
            return Err(Error::InvalidCode(code));
        }
        if let Some((parent, _)) = code.rsplit_once('.') {
            let sql = "SELECT code, name FROM grp WHERE category = ?1 AND code = ?2";
            self.find(sql, [category.code(), parent], "Grupa părinte")?;
        }
        Ok(code)
    }

    /// A group that a record refers to must exist in the right list.
    pub(crate) fn require_group(&self, category: GroupCategory, id: Option<i64>) -> Result<()> {
        if let Some(id) = id {
            self.group_name(category, id)?;
        }
        Ok(())
    }

    pub fn warehouses(&self) -> Result<Vec<Warehouse>> {
        let mut statement = self.conn.prepare("SELECT * FROM warehouse ORDER BY code")?;
        let rows = statement.query_map([], warehouse_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_warehouse(
        &mut self,
        actor: &Actor,
        id: Option<i64>,
        warehouse: &Warehouse,
    ) -> Result<Warehouse> {
        let tx = self.write()?;
        let code = match id {
            Some(id) => {
                let code = self.warehouse_name(id)?.0;
                // The stock of its documents depends on both.
                let changed = self.warehouses()?.iter().any(|w| {
                    w.id == id
                        && (w.kind, w.at_sale_price) != (warehouse.kind, warehouse.at_sale_price)
                });
                let used = "SELECT 1 FROM document_line WHERE warehouse = ?1
                            UNION ALL SELECT 1 FROM stock_line WHERE warehouse = ?1
                            UNION ALL SELECT 1 FROM stock_doc WHERE ?1 IN (warehouse, target)";
                if changed && tx.prepare(used)?.exists([id])? {
                    return Err(Error::Refused(
                        "Gestiunea are documente. Tipul și evidența la preț de vânzare nu se \
                         mai schimbă",
                    ));
                }
                code
            }
            None => self.new_code(List::Warehouses, &warehouse.code)?,
        };
        if let Some(vat) = warehouse.vat {
            check_vat(vat)?;
        }
        let already = id.is_some() && self.catalog()?.at_sale_price(id.unwrap_or_default());
        if warehouse.at_sale_price && !already {
            actor.confirm(
                "Gestiunea la preț de vânzare cere un proces verbal de schimbare de preț pentru \
                 fiecare preț nou și nu ajută la calculul stocurilor. Sigur o folosiți?"
                    .to_owned(),
            )?;
        }
        let mut saved = Warehouse {
            code,
            name: required(&warehouse.name, "Denumire")?,
            ..warehouse.clone()
        };
        self.require_group(GroupCategory::Activities, saved.activity)?;
        for (analytic, synthetic) in [
            (&saved.analytic_371, "371"),
            (&saved.analytic_378, "378"),
            (&saved.analytic_4428, "4428"),
            (&saved.analytic_607, "607"),
            (&saved.analytic_707, "707"),
        ] {
            let Some(symbol) = analytic else { continue };
            if !symbol.belongs_to(synthetic) {
                return Err(Error::WrongAnalytic(symbol.to_string(), synthetic));
            }
            self.ensure_account(&tx, actor, symbol, &saved.name)?;
        }
        tx.execute(
            "INSERT INTO warehouse VALUES (:id, :code, :name, :kind, :keeper, :at_sale_price,
                 :analytic_371, :analytic_378, :analytic_4428, :analytic_607, :analytic_707,
                 :vat, :activity)
             ON CONFLICT (id) DO UPDATE SET (name, kind, keeper, at_sale_price, analytic_371,
                 analytic_378, analytic_4428, analytic_607, analytic_707, vat, activity)
             = (:name, :kind, :keeper, :at_sale_price, :analytic_371,
                 :analytic_378, :analytic_4428, :analytic_607, :analytic_707, :vat, :activity)",
            named_params! {
                ":id": id,
                ":code": saved.code,
                ":name": saved.name,
                ":kind": saved.kind.code(),
                ":keeper": saved.keeper,
                ":at_sale_price": saved.at_sale_price,
                ":analytic_371": saved.analytic_371,
                ":analytic_378": saved.analytic_378,
                ":analytic_4428": saved.analytic_4428,
                ":analytic_607": saved.analytic_607,
                ":analytic_707": saved.analytic_707,
                ":vat": saved.vat,
                ":activity": saved.activity,
            },
        )
        .map_err(taken(&saved.code))?;
        saved.id = id.unwrap_or_else(|| tx.last_insert_rowid());
        let action = if id.is_none() {
            "adăugare gestiune"
        } else {
            "modificare gestiune"
        };
        log(
            &tx,
            actor,
            action,
            &format!("{} {}", saved.code, saved.name),
        )?;
        tx.commit()?;
        Ok(saved)
    }

    /// The analytic accounts stay in the chart.
    pub fn delete_warehouse(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let (code, name) = self.warehouse_name(id)?;
        delete_record(
            &tx,
            actor,
            "DELETE FROM warehouse WHERE id = ?1",
            id,
            "ștergere gestiune",
            format!("gestiunea {code} {name}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    fn warehouse_name(&self, id: i64) -> Result<(String, String)> {
        let sql = "SELECT code, name FROM warehouse WHERE id = ?1";
        self.find(sql, [id], "Gestiunea")
    }

    pub fn item_types(&self) -> Result<Vec<ItemType>> {
        let mut statement = self.conn.prepare("SELECT * FROM item_type ORDER BY code")?;
        let rows = statement.query_map([], item_type_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Adds a type with the next code when `code` is empty, or else changes that one.
    pub fn save_item_type(
        &mut self,
        actor: &Actor,
        code: Option<&str>,
        item_type: &ItemType,
    ) -> Result<ItemType> {
        let tx = self.write()?;
        let saved = ItemType {
            code: match code {
                Some(code) => self.item_type_name(code)?.0,
                None => self.next_code(List::ItemTypes)?,
            },
            name: required(&item_type.name, "Denumire")?,
            ..item_type.clone()
        };
        if saved.account.is_none() {
            return Err(Error::MissingField("Cont articol"));
        }
        let accounts = [
            &saved.account,
            &saved.difference_account,
            &saved.vat_account,
            &saved.expense_account,
            &saved.income_account,
        ];
        for symbol in accounts.into_iter().flatten() {
            self.account(symbol)?;
        }
        tx.execute(
            "INSERT INTO item_type VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT (code) DO UPDATE SET (name, account, difference_account, vat_account,
                 expense_account, income_account, purchasable, consumable, sellable, produced,
                 unstocked)
             = (?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                saved.code,
                saved.name,
                saved.account,
                saved.difference_account,
                saved.vat_account,
                saved.expense_account,
                saved.income_account,
                saved.purchasable,
                saved.consumable,
                saved.sellable,
                saved.produced,
                saved.unstocked
            ],
        )?;
        let action = match code {
            None => "adăugare tip de articol",
            Some(_) => "modificare tip de articol",
        };
        log(
            &tx,
            actor,
            action,
            &format!("{} {}", saved.code, saved.name),
        )?;
        tx.commit()?;
        Ok(saved)
    }

    pub fn delete_item_type(&mut self, actor: &Actor, code: &str) -> Result<()> {
        let tx = self.write()?;
        let (code, name) = self.item_type_name(code)?;
        delete_record(
            &tx,
            actor,
            "DELETE FROM item_type WHERE code = ?1",
            &code,
            "ștergere tip de articol",
            format!("tipul de articol {code} {name}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    fn item_type_name(&self, code: &str) -> Result<(String, String)> {
        let sql = "SELECT code, name FROM item_type WHERE code = ?1";
        self.find(sql, [code], "Tipul de articol")
    }

    /// One item, for what runs once for each line of a file.
    pub(crate) fn item(&self, id: i64) -> Result<Item> {
        self.conn
            .prepare_cached("SELECT * FROM item WHERE id = ?1")?
            .query_row([id], item_from_row)
            .optional()?
            .ok_or(Error::UnknownRecord("Articolul"))
    }

    pub fn items(&self) -> Result<Vec<Item>> {
        let mut statement = self.conn.prepare("SELECT * FROM item ORDER BY code")?;
        let rows = statement.query_map([], item_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Asks before a wrong barcode, and before two articles get one barcode or one PLU number.
    /// Imported ones are not asked about.
    pub fn confirm_item(&self, actor: &Actor, id: Option<i64>, item: &Item) -> Result<()> {
        let barcode = item.barcode.trim();
        if !barcode.is_empty() && !is_barcode(barcode) {
            actor.confirm(format!(
                "Codul de bare {barcode} nu este un cod EAN sau UPC corect. Continuați?"
            ))?;
        }
        let items = self.items()?;
        let mut others = items.iter().filter(|i| Some(i.id) != id);
        if !barcode.is_empty()
            && let Some(other) = others.clone().find(|i| i.barcode == barcode)
        {
            actor.confirm(format!(
                "Există un articol cu același cod de bare, la codul {}. Continuați?",
                other.code
            ))?;
        }
        if item.plu != 0
            && let Some(other) = others.find(|i| i.plu == item.plu)
        {
            actor.confirm(format!(
                "Codul PLU {} este deja al articolului {} {}. Continuați?",
                item.plu, other.code, other.name
            ))?;
        }
        Ok(())
    }

    /// Whether the item has validated stock movements, so its type stays what it is.
    pub fn item_moved(&self, id: i64) -> Result<bool> {
        // No item has an empty type.
        Ok(self.conn.prepare(MOVED)?.exists(params![id, ""])?)
    }

    pub fn save_item(&mut self, actor: &Actor, id: Option<i64>, item: &Item) -> Result<Item> {
        let tx = self.write()?;
        let code = match id {
            Some(id) => self.item_name(id)?.0,
            None => self.new_code(List::Items, &item.code)?,
        };
        // The deposit of a packaging is no price of a supply: it bears no VAT.
        let vat = if item.item_type.trim() == crate::sgr::PACKAGING_TYPE {
            Percent::ZERO
        } else {
            item.vat.map_or_else(|| self.default_vat(), Ok)?
        };
        let (price, price_with_vat) = sale_prices(item.price, item.price_with_vat, vat)?;
        let mut saved = Item {
            code,
            name: required(&item.name, "Denumire")?,
            vat: Some(vat),
            price: Some(price),
            price_with_vat: Some(price_with_vat),
            barcode: item.barcode.trim().to_owned(),
            ..item.clone()
        };
        if saved.min_stock.is_negative() {
            return Err(Error::OutOfRange("Stoc minim"));
        }
        if saved.plu > MAX_PLU {
            return Err(Error::OutOfRange("Cod PLU"));
        }
        if saved.weight.is_negative() {
            return Err(Error::OutOfRange("Greutate netă"));
        }
        if saved.gross_weight.is_negative() {
            return Err(Error::OutOfRange("Greutate brută"));
        }
        check_classification(&saved.nc_code, &saved.cpv_code)?;
        self.item_type_name(&required(&saved.item_type, "Tip")?)?;
        // The type says how the stock of the item is followed and booked.
        if id.is_some() && tx.prepare(MOVED)?.exists(params![id, saved.item_type])? {
            return Err(Error::Refused(
                "Articolul are mișcări de stoc validate. Tipul nu se mai schimbă",
            ));
        }
        self.require_group(GroupCategory::Items, saved.group)?;
        self.require_group(GroupCategory::Activities, saved.activity)?;
        tx.execute(
            "INSERT INTO item VALUES (:id, :code, :name, :unit, :vat, :item_type, :price,
                 :price_with_vat, :in_currency, :barcode, :grp, :activity, :min_stock, :weight,
                 :blocked, :notes, :nc_code, :cpv_code, :plu, :gross_weight)
             ON CONFLICT (id) DO UPDATE SET (name, unit, vat, item_type, price, price_with_vat,
                 in_currency, barcode, grp, activity, min_stock, weight, blocked, notes, nc_code,
                 cpv_code, plu, gross_weight)
             = (:name, :unit, :vat, :item_type, :price, :price_with_vat,
                 :in_currency, :barcode, :grp, :activity, :min_stock, :weight, :blocked, :notes,
                 :nc_code, :cpv_code, :plu, :gross_weight)",
            named_params! {
                ":id": id,
                ":code": saved.code,
                ":name": saved.name,
                ":unit": saved.unit,
                ":vat": vat,
                ":item_type": saved.item_type,
                ":price": price,
                ":price_with_vat": price_with_vat,
                ":in_currency": saved.in_currency,
                ":barcode": saved.barcode,
                ":grp": saved.group,
                ":activity": saved.activity,
                ":min_stock": saved.min_stock,
                ":weight": saved.weight,
                ":blocked": saved.blocked,
                ":notes": saved.notes,
                ":nc_code": saved.nc_code,
                ":cpv_code": saved.cpv_code,
                ":plu": saved.plu,
                ":gross_weight": saved.gross_weight,
            },
        )
        .map_err(taken(&saved.code))?;
        saved.id = id.unwrap_or_else(|| tx.last_insert_rowid());
        let action = if id.is_none() {
            "adăugare în articole"
        } else {
            "modificare în articole"
        };
        log(
            &tx,
            actor,
            action,
            &format!("{} {}", saved.code, saved.name),
        )?;
        tx.commit()?;
        Ok(saved)
    }

    pub fn delete_item(&mut self, actor: &Actor, id: i64) -> Result<()> {
        let tx = self.write()?;
        let (code, name) = self.item_name(id)?;
        delete_record(
            &tx,
            actor,
            "DELETE FROM item WHERE id = ?1",
            id,
            "ștergere din articole",
            format!("articolul {code} {name}"),
        )?;
        tx.commit()?;
        Ok(())
    }

    fn item_name(&self, id: i64) -> Result<(String, String)> {
        let sql = "SELECT code, name FROM item WHERE id = ?1";
        self.find(sql, [id], "Articolul")
    }
}

fn warehouse_from_row(row: &Row<'_>) -> rusqlite::Result<Warehouse> {
    Ok(Warehouse {
        id: row.get("id")?,
        code: row.get("code")?,
        name: row.get("name")?,
        kind: row.get("kind")?,
        keeper: row.get("keeper")?,
        at_sale_price: row.get("at_sale_price")?,
        analytic_371: row.get("analytic_371")?,
        analytic_378: row.get("analytic_378")?,
        analytic_4428: row.get("analytic_4428")?,
        analytic_607: row.get("analytic_607")?,
        analytic_707: row.get("analytic_707")?,
        vat: row.get("vat")?,
        activity: row.get("activity")?,
    })
}

fn item_type_from_row(row: &Row<'_>) -> rusqlite::Result<ItemType> {
    Ok(ItemType {
        code: row.get("code")?,
        name: row.get("name")?,
        account: row.get("account")?,
        difference_account: row.get("difference_account")?,
        vat_account: row.get("vat_account")?,
        expense_account: row.get("expense_account")?,
        income_account: row.get("income_account")?,
        purchasable: row.get("purchasable")?,
        consumable: row.get("consumable")?,
        sellable: row.get("sellable")?,
        produced: row.get("produced")?,
        unstocked: row.get("unstocked")?,
    })
}

fn item_from_row(row: &Row<'_>) -> rusqlite::Result<Item> {
    Ok(Item {
        id: row.get("id")?,
        code: row.get("code")?,
        name: row.get("name")?,
        unit: row.get("unit")?,
        vat: row.get("vat")?,
        item_type: row.get("item_type")?,
        price: row.get("price")?,
        price_with_vat: row.get("price_with_vat")?,
        in_currency: row.get("in_currency")?,
        barcode: row.get("barcode")?,
        group: row.get("grp")?,
        activity: row.get("activity")?,
        min_stock: row.get("min_stock")?,
        weight: row.get("weight")?,
        gross_weight: row.get("gross_weight")?,
        blocked: row.get("blocked")?,
        notes: row.get("notes")?,
        nc_code: row.get("nc_code")?,
        cpv_code: row.get("cpv_code")?,
        plu: row.get("plu")?,
    })
}
