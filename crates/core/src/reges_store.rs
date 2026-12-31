//! The connection data of REGES-ONLINE for each company, in `reges.json` of the data
//! folder. It is not in the company books, so a copy or an archive of a company never
//! carries a password, and a copied company starts without a connection.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::company::Company;
use crate::fiscal::digits;
use crate::ledger::{Actor, Ledger};
use crate::reges_online::{RegesConnection, RegesSetup};
use crate::{Error, Result, secret_file};

const FILE: &str = "reges.json";

/// Not `Debug`: it holds secrets.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    companies: Vec<Entry>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Entry {
    code: String,
    tax_code: String,
    connection: RegesConnection,
}

pub struct RegesStore {
    path: PathBuf,
    /// One change of the file at a time.
    lock: Mutex<()>,
}

impl RegesStore {
    pub fn new(folder: &Path) -> Self {
        RegesStore {
            path: folder.join(FILE),
            lock: Mutex::new(()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The connection of this company, by its code and tax code together.
    fn stored(&self, company: &Company) -> Result<RegesConnection> {
        let tax_code = digits(&company.tax_code);
        Ok(secret_file::read::<Data>(&self.path)?
            .companies
            .into_iter()
            .find(|e| e.code == company.code && e.tax_code == tax_code)
            .map(|e| e.connection)
            .unwrap_or_default())
    }

    /// Puts the connection of the code in place of the old one, or removes it.
    fn replace(&self, code: &str, entry: Option<Entry>) -> Result<()> {
        let mut data: Data = secret_file::read(&self.path)?;
        data.companies.retain(|e| e.code != code);
        data.companies.extend(entry);
        secret_file::write(&self.path, &data)
    }

    pub fn setup(&self, company: &Company) -> Result<RegesSetup> {
        let c = self.stored(company)?;
        Ok(RegesSetup {
            employer_id: c.employer_id,
            user: c.user,
            has_password: !c.password.is_empty(),
            has_secret: !c.client_secret.is_empty(),
            since: c.since,
            enabled: c.enabled,
        })
    }

    /// Only an administrator turns sending on, or changes the data while it is on.
    pub fn save(
        &self,
        ledger: &mut Ledger,
        actor: &Actor,
        company: &Company,
        new: &RegesConnection,
    ) -> Result<()> {
        let _one = self.lock();
        let old = self.stored(company)?;
        let keep = |new: &str, old: &str| if new.is_empty() { old } else { new }.to_owned();
        let saved = RegesConnection {
            employer_id: new.employer_id.trim().to_owned(),
            user: new.user.trim().to_owned(),
            password: keep(&new.password, &old.password),
            client_secret: keep(&new.client_secret, &old.client_secret),
            since: new.since,
            enabled: new.enabled,
        };
        if (saved.enabled || old.enabled) && !actor.admin {
            return Err(Error::Refused(
                "Numai administratorul pornește, oprește sau schimbă conexiunea REGES",
            ));
        }
        for value in [
            &saved.employer_id,
            &saved.user,
            &saved.password,
            &saved.client_secret,
        ] {
            if value.len() > 200 {
                return Err(Error::TooLarge);
            }
        }
        if saved.enabled
            && (saved.user.is_empty()
                || saved.password.is_empty()
                || saved.client_secret.is_empty())
        {
            return Err(Error::Refused(
                "Completați utilizatorul, parola API și secretul clientului",
            ));
        }
        let state = if saved.enabled { "pornită" } else { "oprită" };
        self.replace(
            &company.code,
            Some(Entry {
                code: company.code.clone(),
                tax_code: digits(&company.tax_code),
                connection: saved,
            }),
        )?;
        ledger.note(actor, "conexiune REGES", state)
    }

    /// Forgets the data of the company, the password and the secret with it.
    pub fn delete(&self, ledger: &mut Ledger, actor: &Actor, company: &Company) -> Result<()> {
        let _one = self.lock();
        if self.stored(company)?.enabled && !actor.admin {
            return Err(Error::Refused(
                "Numai administratorul șterge o conexiune REGES pornită",
            ));
        }
        self.replace(&company.code, None)?;
        ledger.note(actor, "conexiune REGES", "ștearsă")
    }

    /// The same for a company that is deleted.
    pub fn forget(&self, code: &str) -> Result<()> {
        let _one = self.lock();
        self.replace(code, None)
    }

    /// The data to connect with, only while an administrator has sending on.
    pub fn in_use(&self, company: &Company) -> Result<RegesConnection> {
        let c = self.stored(company)?;
        if !c.enabled {
            return Err(Error::Refused(
                "Trimiterea în REGES nu este conectată: un administrator o pornește din Date de \
                 conectare. Puteți genera fișierul de mesaje",
            ));
        }
        Ok(c)
    }
}
