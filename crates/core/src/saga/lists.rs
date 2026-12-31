//! Groups, agents, partners, warehouses, articles and the accounts the program uses on its own.

use rusqlite::{Transaction, params};

use super::read::Record;
use super::{LotFacts, Taking};
use crate::Result;
use crate::account::Symbol;
use crate::fiscal::county;
use crate::ledger::put_setting;

/// The accounts of the old settings and the names they have here.
const AUTO: [(&str, &str); 37] = [
    ("FUR", "suppliers"),
    ("FURIMOB", "asset_suppliers"),
    ("FUR_CRED", "other_creditors"),
    ("C403", "notes_payable"),
    ("CLI", "customers"),
    ("CLI_DEB", "other_debtors"),
    ("C413", "notes_receivable"),
    ("MARFURI", "goods"),
    ("CHELTNED50", "taxes"),
    ("CHELTIMPP", "profit_tax"),
    ("CHELTIMPV", "income_tax"),
    ("IMPP", "profit_tax_payable"),
    ("IMPV", "income_tax_payable"),
    ("CHELTPROT", "protocol"),
    ("CHELTSPON", "donations"),
    ("CASA", "cash"),
    ("CASAV", "cash_currency"),
    ("BANCA", "bank_1"),
    ("BANCA2", "bank_2"),
    ("BANCA3", "bank_3"),
    ("BANCAV", "bank_currency"),
    ("BANCAV2", "bank_currency_2"),
    ("BANCAV3", "bank_currency_3"),
    ("dec", "advances_1"),
    ("DEC2", "advances_2"),
    ("DEC3", "advances_3"),
    ("DECV", "advances_currency_1"),
    ("DECV2", "advances_currency_2"),
    ("DECV3", "advances_currency_3"),
    ("CHELTDC", "exchange_loss"),
    ("VENDC", "exchange_gain"),
    ("TVAPL", "vat_payable"),
    ("TVARE", "vat_recoverable"),
    ("TVADE", "vat_deductible"),
    ("TVACO", "vat_collected"),
    ("TVANEP", "vat_deferred_paid"),
    ("TVANEI", "vat_deferred_collected"),
];

/// The accounts of the payroll in the order in which the setting holds them. A field that
/// the old program does not have keeps the usual account.
const PAYROLL: [(&str, &str); 26] = [
    ("CHELT_SAL", "641"),
    ("FOND_SALAR", "421"),
    ("IMPOZ_SAL", "444"),
    ("CAS_2018", "4315"),
    ("SAN_2018", "4316"),
    ("CH_CAM", "6461"),
    ("CAM", "436"),
    ("AVANSURI", "425"),
    ("RETINERI", "427"),
    ("CH_DIFCAS", "6458"),
    ("CH_DIFCASS", "6458"),
    ("CCI_DEBIT", "4382"),
    ("AJUTOR_ASS", "423"),
    ("CH_TICHETE", "6422"),
    ("TICHETE", "5328"),
    ("CH_TICHET1", "6421"),
    ("TICHET1", "5328"),
    ("", "446"),
    ("CHELT_COL", "621"),
    ("COLABORAT", "401"),
    ("IMPOZ_COL", "444"),
    ("", "425"),
    ("CH_CAMCA", "6462"),
    ("CAMCA", "436"),
    ("CHELT_DMPS", "635"),
    ("COM_DMPS", "447"),
];

const GROUPS: [(&str, &str); 5] = [
    ("BUG_CATEGORII", "activities"),
    ("BUG_PLANURI", "projects"),
    ("FUR_GR", "suppliers"),
    ("CLI_GR", "customers"),
    ("ART_GR", "items"),
];

/// Two letters; the old program leaves it empty for Romania.
fn country(typed: &str) -> &str {
    match typed {
        code if code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase()) => code,
        _ => "RO",
    }
}

/// The code of a county that is written as a code or a name; another text stays as it is.
pub(super) fn county_code(typed: &str) -> String {
    county(typed).map_or_else(|| typed.to_owned(), |c| c.code.to_owned())
}

/// Several fields that stand in one here, without the empty ones.
fn joined(record: &Record, columns: &[&str]) -> String {
    let texts: Vec<String> = columns
        .iter()
        .map(|c| record.text(c))
        .filter(|t| !t.is_empty())
        .collect();
    texts.join("\n")
}

/// The record that already has this code gives its number, or else the row that is written.
fn put_group(
    tx: &Transaction<'_>,
    category: &str,
    code: &str,
    name: &str,
    caen: &str,
) -> Result<i64> {
    let name = if name.is_empty() { code } else { name };
    Ok(tx
        .prepare_cached(
            "INSERT INTO grp (category, code, name, caen) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (category, code) DO UPDATE SET name = excluded.name RETURNING id",
        )?
        .query_row(params![category, code, name, caen], |r| r.get(0))?)
}

impl Taking<'_> {
    pub(super) fn lists(&mut self) -> Result<()> {
        self.own_accounts()?;
        self.groups()?;
        self.agents()?;
        self.partners("S", "FURNIZORI")?;
        self.partners("C", "CLIENTI")?;
        self.addresses()?;
        self.warehouses("GESTIUNI", "quantity")?;
        self.warehouses("GESTIUNI_GV", "value")?;
        self.item_types()?;
        self.items()?;
        self.recipes()?;
        self.item_terms()
    }

    /// An account that a field may name.
    pub(super) fn account_of(&mut self, symbol: &str) -> Result<Option<Symbol>> {
        if symbol.is_empty() {
            return Ok(None);
        }
        self.account(symbol).map(Some)
    }

    fn own_accounts(&mut self) -> Result<()> {
        let tx = self.tx;
        let source = self.source;
        let mut treasury = Vec::new();
        let mut used = Vec::new();
        source.read("C_CONF", |r| {
            for (column, key) in AUTO {
                let symbol = r.text(column);
                if symbol.parse::<Symbol>().is_err() && !symbol.is_empty() {
                    continue;
                }
                // VAT outside its accounts would be missing from the journals and returns.
                if key.starts_with("vat_") && !symbol.starts_with("442") {
                    continue;
                }
                put_setting(tx, &format!("auto.{key}"), &symbol)?;
                let money = key.starts_with("cash")
                    || key.starts_with("bank")
                    || key.starts_with("advances");
                if money && !symbol.is_empty() && !treasury.contains(&symbol) {
                    treasury.push(symbol.clone());
                }
                used.push(symbol);
            }
            let result = r.text("C121");
            if result.parse::<Symbol>().is_ok() {
                put_setting(tx, "result_account", &result)?;
                used.push(result);
            }
            Ok(())
        })?;
        if !treasury.is_empty() {
            put_setting(tx, "treasury", &treasury.join(" "))?;
        }
        source.read("CONT_SAL", |r| {
            let accounts: Vec<String> = PAYROLL
                .iter()
                .map(|(column, usual)| match r.text(column) {
                    symbol if symbol.parse::<Symbol>().is_ok() => symbol,
                    _ => (*usual).to_owned(),
                })
                .collect();
            put_setting(tx, "payroll.accounts", &accounts.join(" "))?;
            used.extend(accounts);
            Ok(())
        })?;
        for symbol in used {
            self.account_of(&symbol)?;
        }
        Ok(())
    }

    fn groups(&mut self) -> Result<()> {
        let tx = self.tx;
        let source = self.source;
        source.read("LOTURI", |r| {
            let facts = LotFacts {
                expiry: r.date("GARANTIE"),
                made: r.date("FABRICATIE"),
                notes: r.text("EXPLICATIE"),
                alert_days: r.int("ZILE").max(0),
            };
            self.lots.insert(r.text("COD"), facts);
            Ok(())
        })?;
        let mut count = 0;
        for (table, category) in GROUPS {
            count += source.read(table, |r| {
                let code = r.text("COD");
                if code.is_empty() {
                    return Ok(());
                }
                let id = put_group(tx, category, &code, &r.text("DENUMIRE"), &r.text("CAEN"))?;
                if category == "projects" {
                    self.projects.insert(r.int("PK"), id);
                }
                self.groups.insert((category, code), id);
                Ok(())
            })?;
        }
        self.count("grupe", count);
        Ok(())
    }

    /// The group that a record names, made when its list lacks it.
    pub(super) fn group(&mut self, category: &'static str, code: &str) -> Result<Option<i64>> {
        if code.is_empty() {
            return Ok(None);
        }
        let key = (category, code.to_owned());
        if let Some(id) = self.groups.get(&key) {
            return Ok(Some(*id));
        }
        let id = put_group(self.tx, category, code, code, "")?;
        self.groups.insert(key, id);
        Ok(Some(id))
    }

    fn agents(&mut self) -> Result<()> {
        let source = self.source;
        let count = source.read("VANZATOR", |r| {
            let code = r.text("COD");
            self.tx
                .prepare_cached(
                    "INSERT INTO agent (code, name, phone, id_series, id_number, id_issuer, vehicle)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT (code) DO NOTHING",
                )?
                .execute(params![
                    code,
                    r.text("DENUMIRE"),
                    r.text("TEL"),
                    r.text("BI_SERIE"),
                    r.text("BI_NUMAR"),
                    r.text("BI_POL"),
                    r.text("MASINA"),
                ])?;
            self.agents.insert(code, self.tx.last_insert_rowid());
            Ok(())
        })?;
        self.count("agenți", count);
        Ok(())
    }

    pub(super) fn agent(&mut self, code: &str, name: &str) -> Result<Option<i64>> {
        if code.is_empty() {
            return Ok(None);
        }
        if let Some(id) = self.agents.get(code) {
            return Ok(Some(*id));
        }
        let name = if name.is_empty() { code } else { name };
        self.tx.execute(
            "INSERT INTO agent (code, name, phone, id_series, id_number, id_issuer, vehicle)
             VALUES (?1, ?2, '', '', '', '', '')",
            [code, name],
        )?;
        let id = self.tx.last_insert_rowid();
        self.agents.insert(code.to_owned(), id);
        Ok(Some(id))
    }

    fn partners(&mut self, kind: &'static str, table: &str) -> Result<()> {
        let source = self.source;
        let (category, synthetic, what) = match kind {
            "S" => ("suppliers", "401", "furnizori"),
            _ => ("customers", "4111", "clienți"),
        };
        let count = source.read(table, |r| {
            let code = r.text("COD");
            if code.is_empty() {
                return Ok(());
            }
            let account = match r.text("ANALITIC") {
                empty if empty.is_empty() => self.account(&format!("{synthetic}.{code}"))?,
                symbol => self.account(&symbol)?,
            };
            let agent = self.agent(&r.text("AGENT"), &r.text("DEN_AGENT"))?;
            let group = self.group(category, &r.text("GRUPA"))?;
            let status = match r.text("BLOCAT").as_str() {
                "" | "0" if r.flag("A_UNIC") => "affiliate",
                "" | "0" => "active",
                "2" => "warning",
                _ => "blocked",
            };
            let name = match r.text("DENUMIRE") {
                empty if empty.is_empty() => code.clone(),
                name => name,
            };
            self.tx
                .prepare_cached(
                    "INSERT INTO partner (kind, code, name, tax_code, account, country, county,
                         city, address, iban, bank, phone, email, trade_register, agent, grp,
                         delegate, id_series, id_number, id_issuer, vehicle, discount, due_days,
                         status, balance_limit, tax_kind, notes)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                         ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27)",
                )?
                .execute(params![
                    kind,
                    code,
                    name,
                    r.text("COD_FISCAL"),
                    account,
                    country(&r.text("TARA")),
                    county_code(&r.text("JUDET")),
                    r.text("LOCALITATE"),
                    r.text("ADRESA"),
                    r.text("CONT_BANCA"),
                    r.text("BANCA"),
                    r.text("TEL"),
                    r.text("EMAIL"),
                    r.text("REG_COM"),
                    agent,
                    group,
                    r.text("DELEGAT"),
                    r.text("BI_SERIE"),
                    r.text("BI_NUMAR"),
                    r.text("BI_POL"),
                    r.text("MASINA"),
                    r.scaled("DISCOUNT", 2)?.clamp(0, 10_000),
                    r.int("ZS").clamp(0, 3650),
                    status,
                    r.money("C_LIMIT")?.bani().max(0),
                    r.text("TIP_IMP"),
                    r.text("INF_SUPL"),
                ])?;
            let id = self.tx.last_insert_rowid();
            if r.flag("D_TVAI_SF") || r.date("DATA_TVAI").is_some() {
                self.tx
                    .execute("INSERT INTO cash_vat_partner VALUES (?1)", [id])?;
            }
            self.partners.insert((kind, code), id);
            Ok(())
        })?;
        self.count(what, count);
        Ok(())
    }

    /// The partner of a document. One that its list lacks is made from what the document says.
    pub(super) fn partner(
        &mut self,
        kind: &'static str,
        code: &str,
        name: &str,
        account: &str,
    ) -> Result<i64> {
        if let Some(id) = self.partners.get(&(kind, code.to_owned())) {
            return Ok(*id);
        }
        let shown = if code.is_empty() { "fără cod" } else { code };
        let name = if name.is_empty() { shown } else { name };
        let usual = if kind == "S" { "401" } else { "4111" };
        let account = if account.is_empty() { usual } else { account };
        let account = self.account(account)?;
        self.tx.execute(
            "INSERT INTO partner (kind, code, name, tax_code, account, country, county, city,
                 address, iban, bank, phone, email, trade_register, delegate, id_series, id_number,
                 id_issuer, vehicle, discount, due_days, status, balance_limit, tax_kind, notes)
             VALUES (?1, ?2, ?3, '', ?4, 'RO', '', '', '', '', '', '', '', '', '', '', '', '', '',
                 0, 0, 'active', 0, '', '')",
            params![kind, shown, name, account],
        )?;
        let id = self.tx.last_insert_rowid();
        self.partners.insert((kind, code.to_owned()), id);
        self.note(format!(
            "Terțul {shown} {name} apare în documente, dar lipsea din listă. A fost adăugat"
        ));
        Ok(id)
    }

    fn addresses(&mut self) -> Result<()> {
        let source = self.source;
        let count = source.read("CL_ADR", |r| {
            // `F` marks the address of a supplier.
            let kind = if r.text("CL_FU").starts_with('F') {
                "S"
            } else {
                "C"
            };
            let Some(partner) = self.partners.get(&(kind, r.text("COD_TERT"))) else {
                return Ok(());
            };
            self.tx
                .prepare_cached(
                    "INSERT INTO delivery_place (partner, code, name, street, city, county,
                         postal_code, phone, email)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                )?
                .execute(params![
                    partner,
                    r.text("COD"),
                    r.text("LOCATIE"),
                    r.text("ADRESA"),
                    r.text("LOCALITATE"),
                    county_code(&r.text("JUDET")),
                    r.text("COD_POST"),
                    r.text("TEL"),
                    r.text("EMAIL"),
                ])?;
            Ok(())
        })?;
        self.count("adrese de livrare", count);
        Ok(())
    }

    fn warehouses(&mut self, table: &str, kind: &str) -> Result<()> {
        let source = self.source;
        let count = source.read(table, |r| {
            let code = r.text("COD");
            if code.is_empty() {
                return Ok(());
            }
            let mut own = Vec::new();
            for column in ["GLOB_371", "GLOB_378", "GLOB_4428", "GLOB_607", "GLOB_707"] {
                own.push(self.account_of(&r.text(column))?);
            }
            let activity = self.group("activities", &r.text("CATEGORIE"))?;
            let rate = r.scaled("PROCTVA", 2)?;
            // Both kinds count their codes apart, so a code can stand in both lists.
            let taken = self.warehouses.contains_key(&code);
            let shown = if taken {
                format!("{code}V")
            } else {
                code.clone()
            };
            self.tx.execute(
                "INSERT INTO warehouse (code, name, kind, keeper, at_sale_price, analytic_371,
                     analytic_378, analytic_4428, analytic_607, analytic_707, vat, activity)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    shown,
                    r.text("DENUMIRE"),
                    kind,
                    r.text("GESTIONAR"),
                    kind == "quantity" && r.int("TIP_EVAL") == 1,
                    own[0],
                    own[1],
                    own[2],
                    own[3],
                    own[4],
                    (rate > 0).then_some(rate),
                    activity,
                ],
            )?;
            let id = self.tx.last_insert_rowid();
            if kind == "value" {
                self.value_warehouses.insert(code.clone(), id);
            }
            self.warehouses.entry(code).or_insert(id);
            Ok(())
        })?;
        self.count("gestiuni", count);
        Ok(())
    }

    /// The warehouse of a line. The document says its name too, which tells two of the same
    /// code apart.
    pub(super) fn warehouse(&self, code: &str, name: &str) -> Result<Option<i64>> {
        if code.is_empty() {
            return Ok(None);
        }
        if let Some(id) = self.value_warehouses.get(code) {
            let same = self
                .tx
                .prepare_cached("SELECT 1 FROM warehouse WHERE id = ?1 AND name = ?2")?
                .exists(params![id, name])?;
            if same {
                return Ok(Some(*id));
            }
        }
        Ok(self.warehouses.get(code).copied())
    }

    /// The warehouse of a stock document. One that is not in the list any more gets a place
    /// there, because a stock document cannot stand without.
    pub(super) fn place(&mut self, code: &str, name: &str) -> Result<Option<i64>> {
        if let Some(id) = self.warehouse(code, name)? {
            return Ok(Some(id));
        }
        let called = match (name, code) {
            ("", "") => "fără gestiune",
            ("", code) => code,
            (name, _) => name,
        };
        let known: Vec<String> = self
            .tx
            .prepare("SELECT code FROM warehouse")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut shown = if code.is_empty() { "X" } else { code }.to_owned();
        while known.contains(&shown) {
            shown.push('X');
        }
        self.tx.execute(
            "INSERT INTO warehouse (code, name, kind, keeper, at_sale_price)
             VALUES (?1, ?2, 'quantity', '', 0)",
            params![shown, called],
        )?;
        let id = self.tx.last_insert_rowid();
        self.warehouses.insert(code.to_owned(), id);
        self.note(format!(
            "Documente de stoc cu gestiunea „{called}”, care nu este în lista de gestiuni: a fost \
             adăugată cu codul {shown}"
        ));
        Ok(Some(id))
    }

    fn item_types(&mut self) -> Result<()> {
        let source = self.source;
        let mut unusable = Vec::new();
        source.read("ART_TIP", |r| {
            let code = r.text("COD");
            let name = r.text("DENUMIRE");
            // `Nedefinit` is an empty type here.
            if code.is_empty() || r.text("CONT").is_empty() {
                return Ok(());
            }
            let mut accounts = Vec::new();
            for column in ["CONT", "DIFERENTE", "CONT_4428", "CONT_CHE", "CONT_VEN"] {
                let symbol = r.text(column);
                if symbol.parse::<Symbol>().is_err() && !symbol.is_empty() {
                    unusable.push(name.clone());
                    return Ok(());
                }
                accounts.push(self.account_of(&symbol)?);
            }
            self.tx.execute(
                "INSERT INTO item_type VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT (code) DO UPDATE SET (name, account, difference_account, vat_account,
                     expense_account, income_account, purchasable, consumable, sellable, produced,
                     unstocked)
                 = (?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    code,
                    name,
                    accounts[0],
                    accounts[1],
                    accounts[2],
                    accounts[3],
                    accounts[4],
                    r.flag("APROV"),
                    r.flag("CONS"),
                    r.flag("VANDABIL"),
                    r.flag("PRODUS"),
                    r.flag("NESTOCAT"),
                ],
            )?;
            self.types.insert(name, code);
            Ok(())
        })?;
        for name in unusable {
            self.note(format!(
                "Tipul de articol {name} are un cont greșit și nu a fost preluat"
            ));
        }
        Ok(())
    }

    /// The type of a line, which the old program writes by name.
    pub(super) fn item_type(&self, name: &str) -> Option<String> {
        self.types.get(name).cloned()
    }

    fn items(&mut self) -> Result<()> {
        let source = self.source;
        let mut untyped = Vec::new();
        let count = source.read("ARTICOLE", |r| {
            let code = r.text("COD");
            if code.is_empty() {
                return Ok(());
            }
            let mut kind = r.text("TIP");
            if !self.types.values().any(|t| *t == kind) {
                kind = self
                    .item_type(&r.text("DEN_TIP"))
                    .unwrap_or_else(|| "17".to_owned());
                untyped.push(code.clone());
            }
            let group = self.group("items", &r.text("GRUPA"))?;
            let activity = self.group("activities", &r.text("CATEGORIE"))?;
            let name = match r.text("DENUMIRE") {
                empty if empty.is_empty() => code.clone(),
                name => name,
            };
            self.tx
                .prepare_cached(
                    "INSERT INTO item (code, name, unit, vat, item_type, price, price_with_vat,
                         in_currency, barcode, grp, activity, min_stock, weight, blocked, notes,
                         nc_code, cpv_code, plu, gross_weight)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                         ?16, ?17, ?18, ?19)",
                )?
                .execute(params![
                    code,
                    name,
                    r.text("UM"),
                    r.scaled("TVA", 2)?.clamp(0, 10_000),
                    kind,
                    r.scaled("PRET_VANZ", 4)?.max(0),
                    r.scaled("PRET_V_TVA", 4)?.max(0),
                    r.flag("IS_VALUTA"),
                    r.text("COD_BARE"),
                    group,
                    activity,
                    r.scaled("CANT_MIN", 3)?.max(0),
                    r.scaled("GREUTATE", 3)?.max(0),
                    r.flag("BLOCAT"),
                    joined(r, &["TEXT_SUPL"]),
                    r.text("COD_FE"),
                    r.text("COD_CPV"),
                    r.int("PLU").max(0),
                    r.scaled("GREUTATE_B", 3)?.max(0),
                ])?;
            let id = self.tx.last_insert_rowid();
            if r.flag("IS_LOT") || !r.text("COD_CER").is_empty() {
                self.tx.execute(
                    "INSERT INTO item_flag VALUES (?1, ?2, ?3)",
                    params![id, r.flag("IS_LOT"), r.text("COD_CER")],
                )?;
            }
            self.items.insert(code, id);
            Ok(())
        })?;
        if !untyped.is_empty() {
            self.note(format!(
                "Articole cu un tip care nu mai există, trecute la alt tip: {}",
                untyped.join(", ")
            ));
        }
        self.count("articole", count);
        Ok(())
    }

    pub(super) fn item(&self, code: &str) -> Option<i64> {
        self.items.get(code).copied()
    }

    /// What a product is made of, and what can stand in for a component.
    fn recipes(&mut self) -> Result<()> {
        let source = self.source;
        let count = source.read("ART_ANTE", |r| {
            let (item, component) = (
                self.item(&r.text("COD_ART")),
                self.item(&r.text("OPERATIE")),
            );
            let quantity = r.scaled("CANTITATE", 3)?;
            let (Some(item), Some(component)) = (item, component) else {
                return Ok(());
            };
            if quantity <= 0 || item == component {
                return Ok(());
            }
            self.tx.execute(
                "INSERT INTO recipe VALUES (?1, ?2, ?3)
                 ON CONFLICT DO UPDATE SET quantity = quantity + excluded.quantity",
                [item, component, quantity],
            )?;
            if let Some(place) = self.warehouse(&r.text("GESTIUNE"), &r.text("DEN_GEST"))? {
                self.tx.execute(
                    "INSERT OR REPLACE INTO recipe_place VALUES (?1, ?2, ?3)",
                    [item, component, place],
                )?;
            }
            Ok(())
        })?;
        source.read("ART_A_DET", |r| {
            let codes = ["COD_ART", "COD_R", "COD"].map(|c| self.item(&r.text(c)));
            let quantity = r.scaled("CANTITATE", 3)?;
            if let [Some(item), Some(component), Some(other)] = codes
                && quantity > 0
            {
                let place = self.warehouse(&r.text("GESTIUNE"), &r.text("DEN_GEST"))?;
                self.tx.execute(
                    "INSERT OR IGNORE INTO recipe_alternative VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![item, component, other, quantity, place],
                )?;
            }
            Ok(())
        })?;
        self.count("componente de rețetă", count);
        Ok(())
    }

    /// Codes and prices of an article for one customer or for a group of them.
    fn item_terms(&mut self) -> Result<()> {
        let source = self.source;
        let mut count = source.read("ART_CL", |r| {
            let partner = self.partners.get(&("C", r.text("COD_CL")));
            if let (Some(item), Some(partner)) = (self.item(&r.text("COD_ART")), partner) {
                self.tx.execute(
                    "INSERT OR IGNORE INTO item_code VALUES (?1, ?2, ?3)",
                    params![item, partner, r.text("COD_ART_CL")],
                )?;
            }
            Ok(())
        })?;
        count += source.read("ART_CLG", |r| {
            let price = r.scaled("PRET", 4)?;
            let Some(item) = self.item(&r.text("COD_ART")).filter(|_| price > 0) else {
                return Ok(());
            };
            let code = r.text("COD");
            let partner = self.partners.get(&("C", code.clone())).copied();
            let group = self.groups.get(&("customers", code)).copied();
            let (partner, group) = match (partner, group) {
                (Some(_), Some(group)) if r.text("TIP").starts_with('G') => (None, Some(group)),
                (Some(partner), _) => (Some(partner), None),
                (None, group) => (None, group),
            };
            if partner.is_some() || group.is_some() {
                self.tx.execute(
                    "INSERT INTO item_price VALUES (?1, ?2, ?3, ?4)",
                    params![item, partner, group, price],
                )?;
            }
            Ok(())
        })?;
        self.count("coduri și prețuri pe clienți", count);
        Ok(())
    }

    /// A lot of an article by the code that its movements carry.
    pub(super) fn lot(&mut self, item: i64, code: &str) -> Result<Option<i64>> {
        if code.is_empty() {
            return Ok(None);
        }
        let facts = self.lots.get(code).cloned().unwrap_or_default();
        let id = self
            .tx
            .prepare_cached(
                "INSERT INTO lot (item, code, expiry, made, notes, alert_days)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (item, code) DO UPDATE SET code = code RETURNING id",
            )?
            .query_row(
                params![
                    item,
                    code,
                    facts.expiry,
                    facts.made,
                    facts.notes,
                    facts.alert_days
                ],
                |r| r.get(0),
            )?;
        Ok(Some(id))
    }
}
