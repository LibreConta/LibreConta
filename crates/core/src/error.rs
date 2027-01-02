use chrono::NaiveDate;

use crate::money::Money;

pub type Result<T> = std::result::Result<T, Error>;

/// Messages are shown to the accountant as they are, so they are in Romanian.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Suma „{0}” nu este validă")]
    InvalidAmount(String),
    #[error("Simbolul de cont „{0}” nu este valid. Exemplu corect: 5121 sau 5121.1")]
    InvalidSymbol(String),
    #[error("Contul {0} nu există în planul de conturi")]
    UnknownAccount(String),
    #[error("Contul {0} există deja")]
    DuplicateAccount(String),
    #[error("Contul {0} are conturi analitice și nu poate fi șters")]
    HasAnalytics(String),
    #[error("Contul {0} are înregistrări și nu poate fi șters")]
    AccountInUse(String),
    #[error("Ștergerea este refuzată, pentru că {0} apare în alte date")]
    InUse(String),
    #[error("{0} nu există")]
    UnknownRecord(&'static str),
    #[error("Codul {0} există deja")]
    DuplicateCode(String),
    #[error("Codul „{0}” nu este valid")]
    InvalidCode(String),
    #[error("Grupa {0} are subgrupe și nu poate fi ștearsă")]
    HasSubgroups(String),
    #[error("Contul {0} nu este un analitic al contului {1}")]
    WrongAnalytic(String, &'static str),
    #[error("Numărul „{0}” nu este valid")]
    InvalidNumber(String),
    #[error("Valoarea din câmpul „{0}” nu este permisă")]
    OutOfRange(&'static str),
    #[error("Valoarea este prea mare")]
    TooLarge,
    #[error("Prețul cu TVA nu corespunde prețului fără TVA")]
    PriceMismatch,
    #[error("Codul de bare se generează doar dintr-un cod numeric de cel mult 12 cifre")]
    NoBarcodeFromCode,
    #[error("Contul debitor și cel creditor sunt identice ({0})")]
    SameAccount(String),
    #[error(
        "Articolul compus nu poate folosi contul {0}, definit ca un cont de casă, bancă sau deconturi"
    )]
    TreasuryInCompound(String),
    #[error("Articolul compus are nevoie de cel puțin o linie")]
    EmptyCompound,
    #[error("Totalul articolului compus este {header}, iar suma liniilor este {lines}")]
    CompoundTotal { header: Money, lines: Money },
    #[error("Totalurile nu sunt egale: debit {debit}, credit {credit}")]
    Unbalanced { debit: Money, credit: Money },
    #[error(
        "La începerea din ianuarie, sumele precedente sunt egale cu soldurile inițiale. Verificați contul {0}"
    )]
    PriorInJanuary(String),
    #[error("Preluarea datelor contabile nu a fost validată")]
    NotStarted,
    #[error("Preluarea datelor contabile a fost deja validată")]
    AlreadyStarted,
    #[error("Data {0} este anterioară lunii de începere")]
    BeforeStart(NaiveDate),
    #[error("Luna {0} este închisă")]
    MonthClosed(String),
    #[error("Doar utilizatorul de tip Admin poate face această operație")]
    AdminOnly,
    /// An editable form that cannot be had; the official XML still can.
    #[error("{0}")]
    NoForm(String),
    #[error("ANAF nu a răspuns: {0}")]
    Unanswered(String),
    #[error("Operația este deja validată pentru luna {0}")]
    AlreadyValidated(String),
    #[error("Operația poate fi validată doar în ultima lună din trimestru")]
    QuarterEndOnly,
    #[error("Societatea nu este plătitoare de TVA")]
    NotVatPayer,
    #[error("Înainte de închiderea lunii, validați operația: {0}")]
    StepMissing(&'static str),
    #[error("Devalidați mai întâi operațiile de închidere din luna {0}")]
    LaterSteps(String),
    #[error(
        "Operațiile contabile aferente stocurilor sunt validate pentru luna {0}. Devalidați-le mai întâi"
    )]
    StockBooked(String),
    #[error(
        "Luna {0} este închisă și costul stocurilor nu s-ar mai înregistra. Devalidați mai întâi închiderea lunii"
    )]
    StockMonthClosed(String),
    #[error("Devalidați mai întâi operația: {0}")]
    UndoFirst(&'static str),
    #[error("Articolul contabil este generat de o operație de închidere. Devalidați operația: {0}")]
    ClosingEntry(&'static str),
    #[error(
        "Soldul contului {0} este sau ar deveni negativ. Verificați intrările și ieșirile gestiunii"
    )]
    NegativeStockAccount(String),
    #[error("Nu există nicio operație de închidere de devalidat")]
    NothingToUndo,
    #[error("Înregistrarea {0} nu există")]
    UnknownEntry(i64),
    #[error("Societatea {0} nu există")]
    UnknownCompany(String),
    #[error(
        "Înregistrarea aparține documentului {0}. Modificați-o din Intrări, Ieșiri sau din registrul de casă, bancă ori deconturi"
    )]
    DocumentEntry(String),
    #[error("Înregistrarea aparține statului de salarii nr. {0}. Devalidați statul")]
    PayrollEntry(u32),
    #[error("Documentul {0} este validat. Devalidați-l mai întâi")]
    Validated(String),
    #[error("Documentul {0} nu este validat")]
    NotValidated(String),
    #[error("Documentul {0} nu are linii")]
    NoLines(String),
    #[error("Nu ați completat cantitatea")]
    ZeroQuantity,
    #[error("Valoarea, TVA-ul și totalul liniei nu se potrivesc")]
    LineAmounts,
    #[error("Documentul {0} are plăți sau încasări. Ștergeți-le mai întâi")]
    HasPayments(String),
    #[error("Suma trebuie să fie diferită de zero și cel mult egală cu restul de {0}")]
    PaymentAmount(Money),
    #[error("Contul {0} nu este un cont de casă, bancă sau deconturi")]
    NotTreasury(String),
    /// A rule of documents or treasury that only one place raises.
    #[error("{0}")]
    Refused(&'static str),
    /// A rule whose message names what broke it.
    #[error("{0}")]
    Rule(String),
    /// Everything that stops a validation.
    #[error("{}\nValidarea nu s-a efectuat.", .0.join("\n"))]
    Report(Vec<String>),
    #[error("Câmpul „{0}” este obligatoriu")]
    MissingField(&'static str),
    #[error("Perioada nu este validă")]
    InvalidPeriod,
    /// Input that the program cannot accept, or a file it cannot make, with the reason.
    #[error("{0}")]
    Invalid(String),
    /// What stops this work and every one like it: the token, the certificate, the network.
    #[error("{0}")]
    Halts(String),
    /// Everything that keeps a file from being written.
    #[error("{}\nFișierul nu s-a generat.", .0.join("\n"))]
    Checks(Vec<String>),
    #[error("{}", other_version(*.0))]
    OtherVersion(i64),
    /// A question. The operation goes on when the user repeats it with a yes.
    #[error("{0}")]
    Confirm(String),
    #[error("Nu aveți dreptul de {0}")]
    Forbidden(&'static str),
    #[error("Codul de pornire nu este corect. Îl găsiți în fereastra în care a pornit programul")]
    SetupCode,
    #[error("Utilizator sau parolă greșită")]
    Login,
    #[error("Prea multe încercări. Așteptați {0} secunde")]
    Throttled(u64),
    #[error("Eroare la baza de date: {0}")]
    Database(rusqlite::Error),
    #[error("Eroare la fișier: {0}")]
    Io(#[from] std::io::Error),
}

impl Error {
    #[must_use]
    pub fn halting(self) -> Error {
        Error::Halts(self.to_string())
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        // A restriction of the user that a trigger of the connection refused.
        if let rusqlite::Error::SqliteFailure(_, Some(message)) = &error
            && let Some(refused) = crate::guard::refusal(message)
        {
            return refused;
        }
        Error::Database(error)
    }
}

fn other_version(version: i64) -> String {
    if version > crate::ledger::SCHEMA_VERSION {
        format!(
            "Datele au fost lucrate cu o versiune mai nouă a programului ({version}). Instalați \
             versiunea nouă și pe acest calculator"
        )
    } else {
        format!("Datele sunt ale unei versiuni de probă ({version}) care nu se mai deschide")
    }
}
