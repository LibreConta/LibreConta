//! The connections of each company to online services: shops, payment providers and the
//! courier. One file in the data folder, readable only by its owner and never part of the
//! company books or of their backups.
//!
//! Only an Admin sets them. A service is on for a company while its connection is there.
//! What is typed leaves this file only towards the service: no answer and no message of the
//! program carries a user, a key, a password or the path of an address.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::company::Company;
use crate::fiscal::digits;
use crate::ledger::Actor;
use crate::outbound::{https_address, https_server};
use crate::{Error, Result, secret_file};

const FILE: &str = "online.json";
const VALUE: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Service {
    Woocommerce,
    Prestashop,
    Emag,
    Merchantpro,
    /// The stock as XML, to an address that the user types.
    Stockxml,
    Dpd,
    Euplatesc,
    Netopia,
}

/// What a connection of a service is made of.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Fields {
    /// Empty when the service has no such field, else its label.
    pub address: &'static str,
    pub user: &'static str,
    pub secret: &'static str,
}

impl Service {
    pub const ALL: [Service; 8] = [
        Service::Woocommerce,
        Service::Prestashop,
        Service::Emag,
        Service::Merchantpro,
        Service::Stockxml,
        Service::Dpd,
        Service::Euplatesc,
        Service::Netopia,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Service::Woocommerce => "WooCommerce",
            Service::Prestashop => "PrestaShop",
            Service::Emag => "eMAG Marketplace",
            Service::Merchantpro => "MerchantPro",
            Service::Stockxml => "Stoc XML la o adresă",
            Service::Dpd => "DPD",
            Service::Euplatesc => "euPlătesc",
            Service::Netopia => "Netopia",
        }
    }

    pub const fn fields(self) -> Fields {
        let (address, user, secret) = match self {
            Service::Woocommerce => ("Adresa magazinului", "Consumer key", "Consumer secret"),
            Service::Prestashop => ("Adresa magazinului", "", "Cheia webservice"),
            Service::Emag => ("", "Utilizator API", "Parola API"),
            Service::Merchantpro => ("Adresa magazinului", "API User", "API Secret"),
            Service::Stockxml => ("Adresa la care se încarcă XML-ul", "", ""),
            Service::Dpd => ("", "Utilizator API", "Parola API"),
            Service::Euplatesc => ("", "Merchant ID", "Cheia secretă (hex)"),
            Service::Netopia => (
                "Pagina firmei unde revine plătitorul (https)",
                "Semnătura POS",
                "Cheia API",
            ),
        };
        Fields {
            address,
            user,
            secret,
        }
    }

    /// What the program sends to the service once it is connected.
    pub const fn sends(self) -> &'static str {
        match self {
            Service::Woocommerce | Service::Prestashop | Service::Emag | Service::Merchantpro => {
                "codurile și stocurile articolelor; cere comenzile"
            }
            Service::Stockxml => {
                "codul fiscal al societății și, pentru fiecare articol, codul, denumirea, \
                 unitatea, codul de bare, stocul, prețul de vânzare și cota de TVA"
            }
            Service::Dpd => "datele de conectare și perioada; cere plățile de ramburs",
            Service::Euplatesc => {
                "nimic din program; linkul de plată poartă suma și numărul facturii"
            }
            Service::Netopia => {
                "suma, numărul facturii și numele, adresa, telefonul și e-mailul clientului"
            }
        }
    }
}

/// Not `Debug`: it holds secrets.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Connection {
    pub address: String,
    pub user: String,
    pub secret: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    companies: Vec<Connected>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Connected {
    code: String,
    tax_code: String,
    services: BTreeMap<Service, Connection>,
}

/// What may be shown about a connection.
#[derive(Debug, Clone, Serialize)]
pub struct ServiceStatus {
    pub service: Service,
    pub title: &'static str,
    pub fields: Fields,
    pub configured: bool,
    /// The host of the address, without its path and query, which can carry a key.
    pub host: String,
}

pub struct OnlineStore {
    path: PathBuf,
}

fn admin(actor: &Actor) -> Result<()> {
    if actor.admin {
        Ok(())
    } else {
        Err(Error::AdminOnly)
    }
}

fn of(company: &Company) -> impl Fn(&Connected) -> bool {
    let tax_code = digits(&company.tax_code);
    let code = company.code.clone();
    move |c| c.code == code && c.tax_code == tax_code
}

fn host_of(address: &str) -> String {
    https_address(address).map_or_else(|_| String::new(), |(_, host)| host)
}

/// A value of a field: trimmed, without control characters, not too long.
fn clean(value: &str, label: &str) -> Result<String> {
    let value = value.trim();
    if value.len() > VALUE || value.chars().any(char::is_control) {
        return Err(Error::Invalid(format!(
            "Câmpul „{label}” este prea lung sau are caractere nepermise"
        )));
    }
    Ok(value.to_owned())
}

/// The connection as it is kept, or why it is refused.
fn checked(service: Service, typed: &Connection) -> Result<Connection> {
    let fields = service.fields();
    let mut new = Connection::default();
    for (value, label, kept) in [
        (&typed.address, fields.address, &mut new.address),
        (&typed.user, fields.user, &mut new.user),
        (&typed.secret, fields.secret, &mut new.secret),
    ] {
        if label.is_empty() {
            continue;
        }
        *kept = clean(value, label)?;
        if kept.is_empty() {
            return Err(Error::Invalid(format!("Câmpul „{label}” este obligatoriu")));
        }
    }
    if !new.address.is_empty() {
        let (address, _) = https_address(&new.address)?;
        // A path is added to the address of a shop, so it has no query of its own.
        if service != Service::Stockxml && service != Service::Netopia && address.contains('?') {
            return Err(Error::Refused("Adresa magazinului nu conține „?”"));
        }
        new.address = address;
    }
    let graphic = |text: &str| text.bytes().all(|b| b.is_ascii_graphic());
    if service == Service::Netopia && !(graphic(&new.secret) && graphic(&new.user)) {
        return Err(Error::Refused(
            "Cheia API și semnătura POS nu au spații și diacritice",
        ));
    }
    if service == Service::Euplatesc {
        let hex = new.secret.len().is_multiple_of(2)
            && new.secret.len() <= 128
            && new.secret.bytes().all(|b| b.is_ascii_hexdigit());
        if !hex {
            return Err(Error::Refused(
                "Cheia secretă euPlătesc este un șir hexazecimal",
            ));
        }
    }
    Ok(new)
}

impl OnlineStore {
    pub fn new(folder: &Path) -> Self {
        OnlineStore {
            path: folder.join(FILE),
        }
    }

    fn read(&self) -> Result<Data> {
        secret_file::read(&self.path)
    }

    pub fn status(&self, company: &Company) -> Result<Vec<ServiceStatus>> {
        let data = self.read()?;
        let connected = data.companies.iter().find(|c| of(company)(c));
        Ok(Service::ALL
            .iter()
            .map(|&service| {
                let connection = connected.and_then(|c| c.services.get(&service));
                ServiceStatus {
                    service,
                    title: service.title(),
                    fields: service.fields(),
                    configured: connection.is_some(),
                    host: connection.map_or_else(String::new, |c| host_of(&c.address)),
                }
            })
            .collect())
    }

    /// The connection for a call. The secret stays with the caller of the service.
    pub fn connection(&self, company: &Company, service: Service) -> Result<Connection> {
        let data = self.read()?;
        data.companies
            .iter()
            .find(|c| of(company)(c))
            .and_then(|c| c.services.get(&service))
            .cloned()
            .ok_or_else(|| {
                Error::Invalid(format!(
                    "Conexiunea cu {} nu este configurată pentru această societate. Un \
                     utilizator Admin o poate configura",
                    service.title()
                ))
            })
    }

    /// Stores a connection. An empty secret keeps the stored one, but only for the same
    /// host and port: a stored secret is never sent to another server.
    pub fn set(
        &self,
        actor: &Actor,
        company: &Company,
        service: Service,
        typed: &Connection,
    ) -> Result<()> {
        admin(actor)?;
        let mut data = self.read()?;
        let old = data
            .companies
            .iter()
            .find(|c| of(company)(c))
            .and_then(|c| c.services.get(&service));
        let server = |address: &str| https_server(address).ok();
        let same_server = old.is_some_and(|o| server(&o.address) == server(typed.address.trim()));
        let mut typed = typed.clone();
        if typed.secret.trim().is_empty()
            && same_server
            && let Some(old) = old
        {
            typed.secret.clone_from(&old.secret);
        }
        let new = checked(service, &typed)?;
        if !same_server {
            let at = match server(&new.address) {
                None => String::new(),
                Some((host, 443)) => format!(" ({host})"),
                Some((host, port)) => format!(" ({host}:{port})"),
            };
            actor.confirm(format!(
                "Porniți conexiunea cu {}{at} pentru {}? Din acel moment programul poate \
                 trimite acolo: {}.",
                service.title(),
                company.name,
                service.sends()
            ))?;
        }
        data.companies
            .retain(|c| c.code != company.code || of(company)(c));
        if !data.companies.iter().any(|c| of(company)(c)) {
            data.companies.push(Connected {
                code: company.code.clone(),
                tax_code: digits(&company.tax_code),
                services: BTreeMap::new(),
            });
        }
        if let Some(connected) = data.companies.iter_mut().find(|c| of(company)(c)) {
            connected.services.insert(service, new);
        }
        secret_file::write(&self.path, &data)
    }

    pub fn remove(&self, actor: &Actor, company: &Company, service: Service) -> Result<()> {
        admin(actor)?;
        let mut data = self.read()?;
        for connected in data.companies.iter_mut().filter(|c| of(company)(c)) {
            connected.services.remove(&service);
        }
        data.companies.retain(|c| !c.services.is_empty());
        secret_file::write(&self.path, &data)
    }

    /// The same for all services of a company that is deleted.
    pub fn forget(&self, code: &str) -> Result<()> {
        let mut data = self.read()?;
        let before = data.companies.len();
        data.companies.retain(|c| c.code != code);
        if data.companies.len() == before {
            return Ok(());
        }
        secret_file::write(&self.path, &data)
    }
}
