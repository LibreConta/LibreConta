//! Partners, items, sales invoices and orders as XML files in the layout that the import
//! reads, under the file names that it looks for.

use chrono::NaiveDate;

use crate::company::Company;
use crate::document::{Direction, DocumentFilter};
use crate::import::ImportKind;
use crate::ledger::Ledger;
use crate::order::OrderFilter;
use crate::partner::PartnerKind;
use crate::{Error, Result};

/// One element with its text. Characters that XML cannot carry are left out.
fn tag(out: &mut String, name: &str, text: &str) {
    out.push('<');
    out.push_str(name);
    out.push('>');
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if c < ' ' || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
            c => out.push(c),
        }
    }
    out.push_str("</");
    out.push_str(name);
    out.push('>');
}

fn element(out: &mut String, name: &str, fields: &[(&str, &str)]) {
    out.push_str(&format!("<{name}>"));
    for (tag_name, text) in fields {
        if !text.is_empty() {
            tag(out, tag_name, text);
        }
    }
    out.push_str(&format!("</{name}>\n"));
}

/// A number as a part of a file name, as the reference program writes it: `AB/12 3` is `AB12_3`. What
/// else a file system may not take becomes a dash.
fn name_part(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '/' | '\\'))
        .map(|c| match c {
            c if c.is_ascii_alphanumeric() => c,
            ' ' => '_',
            _ => '-',
        })
        .take(40)
        .collect()
}

impl Ledger {
    /// The XML with its file name: `FUR_`, `CLI_` and `ART_` with the date, `F_` and `C_`
    /// with the company code, the number and the date of the one document asked for.
    pub fn export_file(
        &self,
        kind: ImportKind,
        company: &Company,
        from: Option<NaiveDate>,
        to: Option<NaiveDate>,
        only: Option<i64>,
        today: NaiveDate,
    ) -> Result<(String, String)> {
        let day = |d: NaiveDate| d.format("%d-%m-%Y").to_string();
        let code = name_part(&company.tax_code);
        let name = match (kind, only) {
            (ImportKind::Invoices, Some(id)) => {
                let header = self.document(id)?.header;
                if header.direction != Direction::Out {
                    return Err(Error::Refused("Se exportă facturile de ieșire"));
                }
                if self.restriction.borrow().no_draft_print && !self.document(id)?.validated {
                    return Err(Error::Forbidden("a tipări facturi nevalidate"));
                }
                format!(
                    "F_{code}_{}_{}",
                    name_part(&header.number),
                    day(header.date)
                )
            }
            (ImportKind::Invoices, None) => format!("F_{code}_toate_{}", day(today)),
            (ImportKind::Orders, Some(id)) => {
                let order = self.order(id, today)?.order.header;
                format!("C_{code}_{}_{}", name_part(&order.number), day(order.date))
            }
            (ImportKind::Orders, None) => format!("C_{code}_toate_{}", day(today)),
            (ImportKind::Suppliers, _) => format!("FUR_{}", day(today)),
            (ImportKind::Customers, _) => format!("CLI_{}", day(today)),
            (ImportKind::Items, _) => format!("ART_{}", day(today)),
            (ImportKind::Receipts | ImportKind::Payments | ImportKind::Entries, _) => {
                return Err(Error::Refused("Exportul acestora nu este disponibil"));
            }
        };
        let xml = self.xml_of(kind, company, from, to, only, today)?;
        Ok((format!("{name}.xml"), xml))
    }

    /// The XML of one list, or of the sales invoices dated between `from` and `to`.
    pub fn export_xml(
        &self,
        kind: ImportKind,
        company: &Company,
        from: Option<NaiveDate>,
        to: Option<NaiveDate>,
    ) -> Result<String> {
        let today = chrono::Local::now().date_naive();
        self.xml_of(kind, company, from, to, None, today)
    }

    fn xml_of(
        &self,
        kind: ImportKind,
        company: &Company,
        from: Option<NaiveDate>,
        to: Option<NaiveDate>,
        only: Option<i64>,
        today: NaiveDate,
    ) -> Result<String> {
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        match kind {
            ImportKind::Suppliers | ImportKind::Customers => {
                let (root, partner_kind) = if kind == ImportKind::Suppliers {
                    ("Furnizori", PartnerKind::Supplier)
                } else {
                    ("Clienti", PartnerKind::Customer)
                };
                out.push_str(&format!("<{root}>\n"));
                for p in self.partners(partner_kind)? {
                    let discount = if partner_kind == PartnerKind::Customer {
                        p.discount.to_string()
                    } else {
                        String::new()
                    };
                    element(
                        &mut out,
                        "Linie",
                        &[
                            ("Cod", &p.code),
                            ("Denumire", &p.name),
                            ("Cod_fiscal", &p.tax_code),
                            ("Reg_com", &p.trade_register),
                            ("Tara", &p.country),
                            ("Judet", &p.county),
                            ("Localitate", &p.city),
                            ("Adresa", &p.address),
                            ("Cont_banca", &p.iban),
                            ("Banca", &p.bank),
                            ("Tel", &p.phone),
                            ("Email", &p.email),
                            ("Discount", &discount),
                            ("Informatii", &p.notes),
                        ],
                    );
                }
                out.push_str(&format!("</{root}>\n"));
            }
            ImportKind::Items => {
                out.push_str("<Articole>\n");
                for i in self.items()? {
                    let plu = match i.plu {
                        0 => String::new(),
                        plu => plu.to_string(),
                    };
                    element(
                        &mut out,
                        "Linie",
                        &[
                            ("Cod", &i.code),
                            ("Denumire", &i.name),
                            ("Cod_NC", &i.nc_code),
                            ("Cod_CPV", &i.cpv_code),
                            ("PLU", &plu),
                            ("UM", &i.unit),
                            ("Tip", &i.item_type),
                            ("TVA", &i.vat.map(|v| v.to_string()).unwrap_or_default()),
                            ("Pret", &i.price.map(|v| v.to_string()).unwrap_or_default()),
                            ("Cod_bare", &i.barcode),
                            ("Informatii", &i.notes),
                        ],
                    );
                }
                out.push_str("</Articole>\n");
            }
            ImportKind::Invoices => {
                out.push_str("<Facturi>\n");
                let filter = DocumentFilter {
                    from,
                    to,
                    ..DocumentFilter::default()
                };
                let customers = self.partners(PartnerKind::Customer)?;
                let day = |d: NaiveDate| d.format("%d.%m.%Y").to_string();
                // A file of drafts is as good as their print.
                let no_drafts = self.restriction.borrow().no_draft_print;
                for document in self
                    .documents(Direction::Out, &filter)?
                    .into_iter()
                    .filter(|d| only.is_none_or(|id| d.id == id))
                    .filter(|d| d.validated || !no_drafts)
                {
                    // Documents in currency keep their amounts apart.
                    let currency = self.currency_of(document.id)?;
                    let header = &document.header;
                    let Some(client) = customers.iter().find(|c| c.id == header.partner) else {
                        continue;
                    };
                    out.push_str("<Factura>\n");
                    let yes = |on: bool| if on { "Da" } else { "Nu" };
                    element(
                        &mut out,
                        "Antet",
                        &[
                            ("FurnizorNume", &company.name),
                            ("FurnizorCIF", &company.tax_code),
                            ("FurnizorNrRegCom", &company.trade_register),
                            ("FurnizorCapital", &company.share_capital),
                            ("FurnizorLocalitate", &company.city),
                            ("FurnizorJudet", &company.county),
                            ("FurnizorAdresa", &company.address),
                            ("FurnizorBanca", &company.bank_1),
                            ("FurnizorIBAN", &company.iban_1),
                            ("ClientNume", &client.name),
                            ("ClientCIF", &client.tax_code),
                            ("ClientNrRegCom", &client.trade_register),
                            ("ClientTara", &client.country),
                            ("ClientJudet", &client.county),
                            ("ClientLocalitate", &client.city),
                            ("ClientAdresa", &client.address),
                            ("ClientBanca", &client.bank),
                            ("ClientIBAN", &client.iban),
                            ("ClientTelefon", &client.phone),
                            ("ClientMail", &client.email),
                            ("FacturaNumar", &header.number),
                            ("FacturaData", &day(header.date)),
                            ("FacturaScadenta", &header.due.map(day).unwrap_or_default()),
                            ("FacturaTaxareInversa", yes(header.kind == "T")),
                            ("FacturaTVAIncasare", yes(header.cash_vat)),
                            ("FacturaTip", &header.kind),
                            ("FacturaInformatiiSuplimentare", &header.notes),
                            ("FacturaMoneda", currency.as_deref().unwrap_or_default()),
                            ("Cod", &client.code),
                        ],
                    );
                    out.push_str("<Detalii><Continut>\n");
                    for (at, line) in self.lines(document.id)?.iter().enumerate() {
                        // The customer's own code of the item, when it has one.
                        let extras = line.item.map(|id| self.item_extras(id)).transpose()?;
                        let code = extras
                            .and_then(|e| e.codes.into_iter().find(|c| c.partner == client.id))
                            .map_or_else(|| line.code.clone(), |c| c.code);
                        let fx = match &currency {
                            Some(_) => self.line_fx(line.id)?,
                            None => None,
                        };
                        let (price, value, vat) = fx
                            .map_or((line.price, line.value, line.vat), |fx| {
                                (fx.price, fx.value, fx.vat)
                            });
                        element(
                            &mut out,
                            "Linie",
                            &[
                                ("LinieNrCrt", &(at + 1).to_string()),
                                ("Descriere", &line.name),
                                ("CodArticolClient", &code),
                                ("InformatiiSuplimentare", &line.notes),
                                ("UM", &line.unit),
                                ("Cantitate", &line.quantity.to_string()),
                                ("Pret", &price.to_string()),
                                ("Valoare", &value.to_string()),
                                ("ProcTVA", &line.rate.to_string()),
                                ("TVA", &vat.to_string()),
                                ("Cont", line.account.as_str()),
                            ],
                        );
                    }
                    out.push_str("</Continut></Detalii>\n</Factura>\n");
                }
                out.push_str("</Facturi>\n");
            }
            ImportKind::Orders => {
                out.push_str(
                    "<Comenzi>
",
                );
                let day = |d: NaiveDate| d.format("%d.%m.%Y").to_string();
                let filter = OrderFilter {
                    direction: only.is_none().then_some(Direction::Out),
                    from,
                    to,
                    ..OrderFilter::default()
                };
                for order in self.orders(&filter, today)? {
                    if only.is_some_and(|id| order.id != id) {
                        continue;
                    }
                    let header = &order.header;
                    let partner = self
                        .partners(header.direction.partner_kind())?
                        .into_iter()
                        .find(|p| p.id == header.partner)
                        .ok_or(Error::UnknownRecord("Partenerul"))?;
                    let ours = header.direction == Direction::Out;
                    // The company stands as supplier of an order it receives, else as client.
                    let (supplier_name, supplier_code, client_name, client_code) = if ours {
                        (
                            &company.name,
                            &company.tax_code,
                            &partner.name,
                            &partner.tax_code,
                        )
                    } else {
                        (
                            &partner.name,
                            &partner.tax_code,
                            &company.name,
                            &company.tax_code,
                        )
                    };
                    let delivery = header.delivery.map(day).unwrap_or_default();
                    out.push_str("<Comanda>\n");
                    element(
                        &mut out,
                        "Antet",
                        &[
                            ("FurnizorNume", supplier_name),
                            ("FurnizorCIF", supplier_code),
                            ("ClientNume", client_name),
                            ("ClientCIF", client_code),
                            ("ComandaNumar", &header.number),
                            ("ComandaData", &day(header.date)),
                            ("ComandaLivrare", &delivery),
                            ("ComandaInformatiiSuplimentare", &header.notes),
                            ("ComandaMoneda", &header.currency),
                            ("Cod", &partner.code),
                        ],
                    );
                    out.push_str("<Detalii><Continut>\n");
                    for (at, line) in self.order(order.id, today)?.lines.iter().enumerate() {
                        let code_tag = if ours {
                            "CodArticolClient"
                        } else {
                            "CodArticolFurnizor"
                        };
                        let item = self
                            .items()?
                            .into_iter()
                            .find(|i| Some(i.id) == line.input.item);
                        element(
                            &mut out,
                            "Linie",
                            &[
                                ("LinieNrCrt", &(at + 1).to_string()),
                                ("Descriere", &line.input.name),
                                (code_tag, item.as_ref().map_or("", |i| i.code.as_str())),
                                ("CodBare", item.as_ref().map_or("", |i| i.barcode.as_str())),
                                ("UM", &line.input.unit),
                                ("Cantitate", &line.input.quantity.to_string()),
                                ("Pret", &line.input.price.to_string()),
                                ("Valoare", &line.value.to_string()),
                                (
                                    "ProcTVA",
                                    &line.input.rate.map(|r| r.to_string()).unwrap_or_default(),
                                ),
                                ("TVA", &line.vat.to_string()),
                            ],
                        );
                    }
                    out.push_str("</Continut></Detalii>\n</Comanda>\n");
                }
                out.push_str("</Comenzi>\n");
            }
            ImportKind::Receipts | ImportKind::Payments | ImportKind::Entries => {
                return Err(Error::Refused("Exportul acestora nu este disponibil"));
            }
        }
        Ok(out)
    }
}
