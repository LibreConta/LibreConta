//! The papers that go with the yearly financial statements: the declarations of the
//! administrator, the report, the resolution of the general meeting and the proposal for the
//! result, filled from the books. They are drafts that the accountant changes before
//! printing. The explanatory notes are in `statements/notes.rs`.

use std::fmt::Write as _;

use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::account::Symbol;
use crate::company::{CAEN_CODES, Company};
use crate::ledger::Ledger;
use crate::money::Money;
use crate::period::Month;
use crate::statements::{EntityType, FormCode, Statement};
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Paper {
    /// Art. 30 of Legea contabilității 82/1991.
    Responsibility,
    /// Art. 36 alin. (2): a company without activity.
    Inactivity,
    Administrator,
    Meeting,
    Distribution,
    /// Art. 56 of Legea 129/2019: who owns or controls the company in the end.
    Owners,
}

#[derive(Debug, Clone, Serialize)]
pub struct Draft {
    pub title: &'static str,
    pub body: String,
}

/// What every paper says about the company and its year.
struct Facts<'a> {
    company: &'a Company,
    year: i32,
    end: NaiveDate,
    administrator: String,
    /// The code of the ownership form.
    ownership: String,
    /// The credit balance of 121: the profit, or the loss when negative.
    result: Money,
    statement: Statement,
}

fn ro_date(date: NaiveDate) -> String {
    date.format("%d.%m.%Y").to_string()
}

impl Facts<'_> {
    fn head(&self) -> String {
        let c = self.company;
        format!(
            "{}\nCod fiscal {}, nr. registrul comerțului {}\nSediul: {}, {}, județul {}\n\n",
            c.name, c.tax_code, c.trade_register, c.address, c.city, c.county
        )
    }

    fn outcome(&self) -> String {
        if self.result.is_negative() {
            format!("pierdere de {} lei", -self.result)
        } else {
            format!("profit de {} lei", self.result)
        }
    }

    fn signature(&self) -> String {
        format!(
            "\n\nData: ........................\n\nAdministrator,\n{}\n",
            self.administrator
        )
    }

    /// The amount of a row of a form in the column of the current year.
    fn row(&self, form: FormCode, code: &str) -> i64 {
        self.statement.form(form).value(code, 1)
    }

    fn turnover(&self) -> i64 {
        self.row(FormCode::F20, "001")
    }
}

impl Ledger {
    /// The credit balance, or else zero, of the accounts that start with one of the
    /// prefixes, summed account by account.
    fn side(&self, on: NaiveDate, prefixes: &[&str], debit: bool) -> Result<Money> {
        let balances =
            self.leaf_balances(on, |s| prefixes.iter().any(|p| s.as_str().starts_with(p)))?;
        Ok(balances
            .into_iter()
            .map(|(_, net)| if debit { net } else { -net })
            .filter(|net| *net > Money::ZERO)
            .sum())
    }

    fn net_balance(&self, on: NaiveDate, prefix: &str) -> Result<Money> {
        Ok(self
            .leaf_balances(on, |s: &Symbol| s.as_str().starts_with(prefix))?
            .into_iter()
            .map(|(_, net)| net)
            .sum())
    }

    /// A draft of one of the papers for the year that ends at `end`.
    pub fn statement_paper(
        &self,
        company: &Company,
        paper: Paper,
        end: NaiveDate,
        entity: Option<EntityType>,
    ) -> Result<Draft> {
        let statement = self.statement(end, entity)?;
        let general = self.general_data()?;
        let facts = Facts {
            company,
            year: end.year(),
            end,
            administrator: general.administrator.clone(),
            ownership: general.ownership.clone(),
            result: -self.net_balance(end, "121")?,
            statement,
        };
        let (title, text) = match paper {
            Paper::Responsibility => ("Declarație de răspundere", responsibility(&facts)),
            Paper::Inactivity => ("Declarație de inactivitate", inactivity(&facts)),
            Paper::Administrator => ("Raportul administratorului", self.report(&facts)?),
            Paper::Meeting => ("Hotărârea adunării generale", self.meeting(&facts)?),
            Paper::Distribution => ("Propunere de repartizare", self.distribution(&facts)?),
            Paper::Owners => (
                "Declarație privind beneficiarii reali",
                self.owners(&facts)?,
            ),
        };
        Ok(Draft {
            title,
            body: facts.head() + &text,
        })
    }

    fn report(&self, f: &Facts<'_>) -> Result<String> {
        let employees = self
            .general_data()?
            .average_employees
            .map_or_else(|| "....".to_owned(), |n| n.to_string());
        Ok(format!(
            "RAPORTUL ADMINISTRATORULUI\npentru exercițiul financiar {year}\n\n\
             1. Societatea are codul CAEN principal {caen} și un număr mediu de {employees} \
             salariați.\n\
             2. Cifra de afaceri netă a anului este de {turnover} lei.\n\
             3. Exercițiul s-a încheiat cu {outcome}.\n\
             4. Creanțele la {end} sunt de {claims} lei, iar datoriile de {debts} lei.\n\
             5. Evoluția previzibilă a societății: ........................\n\
             6. Activități de cercetare și dezvoltare: nu au fost.\n\
             7. Achiziții de acțiuni proprii: nu au fost.\n\
             8. Sucursale: ........................\n\
             9. Riscuri și incertitudini principale: ........................{signature}",
            year = f.year,
            caen = f.company.caen,
            turnover = f.turnover(),
            outcome = f.outcome(),
            end = ro_date(f.end),
            claims = self.side(f.end, &["4"], true)?,
            debts = self.side(f.end, &["16", "4", "519"], false)?,
            signature = f.signature(),
        ))
    }

    fn meeting(&self, f: &Facts<'_>) -> Result<String> {
        let mut text = format!(
            "HOTĂRÂREA ADUNĂRII GENERALE A ASOCIAȚILOR\nnr. ...... din ........................\n\n\
             {capital}Adunarea generală a asociaților hotărăște:\n\
             1. Aprobă situațiile financiare ale exercițiului {year}, cu {outcome} și o cifră de \
             afaceri netă de {turnover} lei.\n\
             2. Aprobă raportul administratorului.\n\
             3. Descarcă administratorul de gestiune pentru exercițiul {year}.\n",
            year = f.year,
            outcome = f.outcome(),
            turnover = f.turnover(),
            capital = match f.company.share_capital.trim() {
                "" => String::new(),
                capital => format!("Capital social: {capital} lei\n\n"),
            },
        );
        if f.result > Money::ZERO {
            text.push_str(
                "4. Profitul net se repartizează conform propunerii anexate: ........................\n",
            );
        } else if f.result.is_negative() {
            text.push_str("4. Pierderea se acoperă din: ........................\n");
        }
        let owners = self.shareholders()?;
        if !owners.is_empty() {
            // Every shareholder signs the resolution.
            text.push_str("\nAsociați:\n");
            for owner in &owners {
                let name = format!("{} {}", owner.name, owner.first_name);
                let (name, share) = (name.trim(), owner.share);
                let _ = writeln!(
                    text,
                    "- {name}, {share}%, semnătura ........................"
                );
            }
        }
        // The beneficial owners are declared with the resolution of the year end.
        let (owners, _) = self.declared_owners()?;
        if (f.end.month(), f.end.day()) == (12, 31) && !owners.is_empty() {
            text.push_str("\nBeneficiarii reali ai societății (Legea 129/2019):\n");
            for owner in owners {
                let _ = writeln!(
                    text,
                    "- {} {}, CNP {}, {}, deținere {}%",
                    owner.name, owner.first_name, owner.tax_code, owner.city, owner.share
                );
            }
        }
        text.push_str(&f.signature());
        Ok(text)
    }

    fn owners(&self, f: &Facts<'_>) -> Result<String> {
        let mut text = format!(
            "DECLARAȚIE\nprivind beneficiarii reali, art. 56 din Legea nr. 129/2019\n\n\
             Subsemnatul(a) {}, în calitate de administrator al {}, declar că beneficiarii \
             reali ai societății sunt:\n",
            f.administrator, f.company.name
        );
        let (owners, by_position) = self.declared_owners()?;
        let over: Vec<i64> = self.owners_by_share()?.iter().map(|o| o.id).collect();
        if owners.is_empty() {
            return Err(Error::Refused(
                "Niciun asociat persoană fizică nu deține peste 25% și niciunul nu este administrator. \
                 Completați Acționari",
            ));
        }
        for owner in owners {
            let address = [
                &owner.street,
                &owner.street_number,
                &owner.city,
                &owner.county,
                &owner.country,
            ];
            let address: Vec<&str> = address
                .iter()
                .map(|p| p.trim())
                .filter(|p| !p.is_empty())
                .collect();
            let _ = writeln!(
                text,
                "\nNume și prenume: {} {}\nCNP: {}\nAct de identitate: {} eliberat de {}\n\
                 Cetățenia: {}\nDomiciliu: {}\nModalitatea de exercitare a controlului: {}\
                 deținere de {}% din capital",
                owner.name,
                owner.first_name,
                owner.tax_code,
                owner.id_series,
                owner.id_issuer,
                owner.citizenship,
                address.join(", "),
                match (by_position, over.contains(&owner.id)) {
                    (true, _) =>
                        "funcție de conducere de rang superior (art. 4 alin. (2) lit. a) pct. 2), ",
                    (_, true) => "",
                    _ => "control prin alte mijloace, ",
                },
                owner.share
            );
        }
        text.push_str(&f.signature());
        Ok(text)
    }

    fn distribution(&self, f: &Facts<'_>) -> Result<String> {
        if f.result.is_negative() {
            let reserves = -self.net_balance(f.end, "106")?;
            let retained = -self.net_balance(f.end, "117")?;
            return Ok(format!(
                "PROPUNERE DE ACOPERIRE A PIERDERII\n\nPierderea exercițiului {}: {} lei.\n\
                 Rezerve disponibile (cont 106): {reserves} lei.\n\
                 Rezultat reportat (cont 117): {retained} lei.\n\
                 Propunere: pierderea se reportează în contul 117 și se acoperă din profiturile \
                 viitoare.{}",
                f.year,
                -f.result,
                f.signature()
            ));
        }
        // Art. 183 of Legea 31/1990: 5% of the gross profit until the legal reserve
        // reaches a fifth of the capital.
        let capital = -self.net_balance(f.end, "1012")?;
        let reserve = -self.net_balance(f.end, "1061")?;
        let tax = self.turnover_of(f, &self.auto_accounts()?.profit_tax)?;
        let gross = f.result + tax;
        let missing = (capital.scaled(1, 5)? - reserve).max(Money::ZERO);
        let legal = gross.scaled(1, 20)?.min(missing);
        Ok(format!(
            "PROPUNERE DE REPARTIZARE A PROFITULUI\n\n\
             Profitul net al exercițiului {year}: {result} lei.\n\
             Rezerva legală, 5% din profitul brut în limita a 20% din capital: {legal} lei.\n\
             Acoperirea pierderilor din anii precedenți: ........ lei.\n\
             Dividende: ........ lei.\n\
             Profit nerepartizat: {left} lei minus sumele de mai sus.{signature}",
            year = f.year,
            result = f.result,
            left = f.result - legal,
            signature = f.signature(),
        ))
    }

    /// What was booked on the debit of an account in the year, without closing entries.
    fn turnover_of(&self, f: &Facts<'_>, account: &str) -> Result<Money> {
        let from = Month::new(f.year, 1)?.first_day();
        Ok(self
            .result_turnover(from.max(self.require_start()?.first_day()), f.end)?
            .into_iter()
            .filter(|(symbol, _)| symbol.starts_with(account))
            .map(|(_, amount)| amount)
            .sum())
    }
}

/// The code of CAEN with its name.
pub(crate) fn activity(code: &str) -> String {
    let name = CAEN_CODES
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .find(|(known, _)| *known == code.trim());
    name.map_or_else(|| code.to_owned(), |(code, name)| format!("{code} {name}"))
}

fn responsibility(f: &Facts<'_>) -> String {
    format!(
        "DECLARAȚIE\nîn conformitate cu prevederile art. 30 din Legea contabilității nr. 82/1991\n\n\
         S-au întocmit situațiile financiare anuale la {end} pentru {name}.\n\
         Județul: {county}. Adresa: {address}.\nNumărul din registrul comerțului: {register}.\n\
         Forma de proprietate (cod): {ownership}.\nActivitatea preponderentă (CAEN): {activity}.\n\
         Cod de identificare fiscală: {tax_code}.\n\n\
         Subsemnatul(a) {administrator}, în calitate de administrator, îmi asum răspunderea \
         pentru întocmirea situațiilor financiare anuale și confirm că:\n\
         a) politicile contabile folosite sunt în conformitate cu reglementările contabile \
         aplicabile;\n\
         b) situațiile financiare oferă o imagine fidelă a poziției financiare, a performanței \
         financiare și a celorlalte informații despre activitatea desfășurată;\n\
         c) persoana juridică își desfășoară activitatea în condiții de continuitate.{signature}",
        end = ro_date(f.end),
        name = f.company.name,
        county = f.company.county,
        address = f.company.address,
        register = f.company.trade_register,
        ownership = f.ownership,
        activity = activity(&f.company.caen),
        tax_code = f.company.tax_code,
        administrator = f.administrator,
        signature = f.signature(),
    )
}

fn inactivity(f: &Facts<'_>) -> String {
    format!(
        "DECLARAȚIE\nîn conformitate cu prevederile art. 36 alin. (2) din Legea contabilității \
         nr. 82/1991\n\nSubsemnatul(a) {administrator}, în calitate de administrator al {name}, \
         declar pe propria răspundere că societatea nu a desfășurat activitate de la \
         înființare până la {end}.{signature}",
        administrator = f.administrator,
        name = f.company.name,
        end = ro_date(f.end),
        signature = f.signature(),
    )
}
