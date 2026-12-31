//! An order as an XML file that the other side imports: what one company orders from a
//! supplier becomes an order from a customer in the supplier's books, and the other way
//! round. The format is LibreConta's own. An imported file is untrusted.

use chrono::NaiveDate;

use crate::company::Company;
use crate::document::Direction;
use crate::ledger::{Actor, Ledger};
use crate::order::{OrderHeader, OrderLineInput};
use crate::partner::{Partner, PartnerKind};
use crate::xml::{self, Node, Writer};
use crate::{Error, Result};

const ROOT: &str = "ComandaLibreconta";
/// The name in the files of the versions before 0.2.
const OLD_ROOT: &str = "ComandaTheosaga";
const MAX_LINES: usize = 1_000;

fn bad(text: &str) -> Error {
    Error::Invalid(format!("Fișierul de comandă: {text}"))
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

impl Ledger {
    pub fn order_xml(&self, company: &Company, id: i64, today: NaiveDate) -> Result<String> {
        let view = self.order(id, today)?;
        let header = &view.order.header;
        let kind = match header.direction {
            Direction::In => PartnerKind::Supplier,
            Direction::Out => PartnerKind::Customer,
        };
        let partner = self
            .partners(kind)?
            .into_iter()
            .find(|p| p.id == header.partner)
            .ok_or(Error::UnknownRecord("Terțul"))?;
        let items = self.items()?;
        let mut w = Writer::new();
        let side = match header.direction {
            Direction::In => "intrare",
            Direction::Out => "iesire",
        };
        w.open(ROOT, &[("versiune", "1"), ("sens", side)]);
        w.leaf("Numar", &header.number);
        w.leaf("Data", &header.date.to_string());
        w.optional(
            "Livrare",
            &header.delivery.map_or_else(String::new, |d| d.to_string()),
        );
        w.optional("Moneda", &header.currency);
        w.optional("Informatii", &header.notes);
        for (tag, name, code) in [
            ("Emitent", &company.name, &company.tax_code),
            ("Destinatar", &partner.name, &partner.tax_code),
        ] {
            w.start(tag);
            w.leaf("Denumire", name);
            w.optional("CodFiscal", code);
            w.close();
        }
        for line in &view.lines {
            let input = &line.input;
            let item = items.iter().find(|i| Some(i.id) == input.item);
            w.start("Linie");
            if let Some(item) = item {
                w.leaf("Cod", &item.code);
                w.optional("CodBare", &item.barcode);
            }
            w.leaf("Denumire", &input.name);
            w.optional("UM", &input.unit);
            w.leaf("Cantitate", &input.quantity.to_string());
            w.leaf("Pret", &input.price.to_string());
            if let Some(rate) = input.rate {
                w.leaf("TVA", &rate.to_string());
            }
            w.optional(
                "Livrare",
                &input.delivery.map_or_else(String::new, |d| d.to_string()),
            );
            w.close();
        }
        Ok(w.finish())
    }

    /// Records the order of a file as the opposite side of the one that wrote it. The
    /// partner is found by tax code or name, else added. Gives the number of the order.
    pub fn import_order_xml(
        &mut self,
        actor: &Actor,
        company: &Company,
        bytes: &[u8],
    ) -> Result<i64> {
        let root = xml::parse(bytes)?;
        if root.name != ROOT && root.name != OLD_ROOT {
            return Err(bad("nu este o comandă exportată de LibreConta"));
        }
        let direction = match root.attribute("sens") {
            // Ordered by them from a supplier: a customer's order for us.
            "intrare" => Direction::Out,
            "iesire" => Direction::In,
            _ => return Err(bad("sensul comenzii lipsește")),
        };
        let addressed = digits(root.value("Destinatar/CodFiscal"));
        if !addressed.is_empty() && addressed != company.tax_code {
            actor.confirm(format!(
                "Comanda este adresată firmei cu codul fiscal {addressed}. Importați?"
            ))?;
        }
        let day = |text: &str| -> Result<Option<NaiveDate>> {
            if text.is_empty() {
                return Ok(None);
            }
            text.parse()
                .map(Some)
                .map_err(|_| bad("o dată este greșită"))
        };
        let date = day(root.value("Data"))?.ok_or_else(|| bad("lipsește data"))?;
        let lines: Vec<&Node> = root.all("Linie").collect();
        if lines.is_empty() || lines.len() > MAX_LINES {
            return Err(bad("numărul de linii nu este permis"));
        }
        let items = self.items()?;
        let mut parsed = Vec::new();
        for line in &lines {
            let barcode = line.value("CodBare");
            let name = line.value("Denumire");
            let item = items
                .iter()
                .find(|i| !barcode.is_empty() && i.barcode == barcode)
                .or_else(|| {
                    items
                        .iter()
                        .find(|i| i.name.eq_ignore_ascii_case(name.trim()))
                });
            parsed.push(OrderLineInput {
                item_type: item.map(|i| i.item_type.clone()),
                item: item.map(|i| i.id),
                name: name.to_owned(),
                unit: line.value("UM").to_owned(),
                rate: match line.value("TVA") {
                    "" => None,
                    text => Some(text.parse().map_err(|_| bad("cotă de TVA greșită"))?),
                },
                quantity: line
                    .value("Cantitate")
                    .parse()
                    .map_err(|_| bad("cantitate greșită"))?,
                price: line.value("Pret").parse().map_err(|_| bad("preț greșit"))?,
                delivery: day(line.value("Livrare"))?,
                closed: None,
            });
        }
        let tx = self.write()?;
        let kind = match direction {
            Direction::In => PartnerKind::Supplier,
            Direction::Out => PartnerKind::Customer,
        };
        let name = root.value("Emitent/Denumire");
        let code = digits(root.value("Emitent/CodFiscal"));
        let known = self.partners(kind)?.into_iter().find(|p| {
            !code.is_empty() && digits(&p.tax_code) == code || p.name.eq_ignore_ascii_case(name)
        });
        let partner = match known {
            Some(partner) => partner.id,
            None => {
                actor.confirm(format!("Partenerul {name} nu există. Îl adăugați?"))?;
                let new = Partner {
                    name: name.to_owned(),
                    tax_code: root.value("Emitent/CodFiscal").to_owned(),
                    ..Partner::default()
                };
                self.put_partner(&tx, actor, kind, None, &new)?.id
            }
        };
        let header = OrderHeader {
            direction,
            number: String::new(),
            date,
            delivery: day(root.value("Livrare"))?,
            closed: None,
            partner,
            currency: root.value("Moneda").to_owned(),
            notes: format!(
                "Comanda {} primită în fișier. {}",
                root.value("Numar"),
                root.value("Informatii")
            )
            .chars()
            .take(500)
            .collect(),
        };
        let id = self.put_order(&tx, actor, None, &header)?;
        for line in parsed {
            self.put_order_line(&tx, actor, id, None, &line)?;
        }
        tx.commit()?;
        Ok(id)
    }
}
