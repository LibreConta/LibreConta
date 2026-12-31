//! Routes of the SAF-T declaration. The file goes to the client while it is written.

use std::io::{self, Write};
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, put};
use futures_core::Stream;
use libreconta_core::account::Symbol;
use libreconta_core::company::Company;
use libreconta_core::decimal::Percent;
use libreconta_core::money::Money;
use libreconta_core::saft::{SaftCompany, SaftRequest, tax_codes};
use serde::Deserialize;
use tokio::sync::{mpsc, oneshot};

use super::{Failure, Input, Shared, User, ok, with_company, with_ledger};

const CHUNK: usize = 64 * 1024;
/// A client that takes nothing for this long loses the download, so that the books do
/// not stay held for it.
const STALLED: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
struct EntryCode {
    entry: i64,
    code: String,
}

#[derive(Deserialize)]
struct DocumentCode {
    document: i64,
    rate: Percent,
    code: String,
}

#[derive(Deserialize)]
struct AccountCode {
    account: Symbol,
    code: String,
}

#[derive(Deserialize)]
struct PaymentTax {
    entry: i64,
    code: String,
    #[serde(default)]
    base: Money,
    #[serde(default)]
    percent: Percent,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
struct PaymentTaken {
    entry: i64,
    taken: bool,
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/saft", get(preview))
        .route("/saft/file", get(file))
        .route("/saft/codes", get(codes))
        .route("/saft/codes-chosen", delete(clear_codes))
        .route("/saft/entry-code", put(save_entry_code))
        .route("/saft/document-code", put(save_document_code))
        .route("/saft/account-code", put(save_account_code))
        .route("/saft/payment", put(save_payment))
        .route("/saft/payment-taken", put(take_payment))
}

/// What the header of the file takes from the configuration of the company.
fn saft_company(c: &Company) -> SaftCompany {
    SaftCompany {
        name: c.name.clone(),
        tax_code: c.tax_code.clone(),
        county: c.county.clone(),
        city: c.city.clone(),
        address: c.address.clone(),
        iban: c.iban_1.clone(),
    }
}

async fn preview(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(request): Query<SaftRequest>,
) -> Response {
    with_company(shared, code, move |company, ledger| {
        let company = saft_company(company);
        ok(ledger.saft_preview(&company, &request)?)
    })
    .await
}

struct Chunks(mpsc::Receiver<io::Result<Bytes>>);

impl Stream for Chunks {
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(context)
    }
}

/// Gathers the writes of the XML into chunks and waits while the client is behind.
struct Sender {
    channel: mpsc::Sender<io::Result<Bytes>>,
    buffer: Vec<u8>,
}

impl Sender {
    fn send(&mut self) -> io::Result<()> {
        let mut chunk = Ok(Bytes::from(std::mem::take(&mut self.buffer)));
        let since = Instant::now();
        loop {
            match self.channel.try_send(chunk) {
                Ok(()) => return Ok(()),
                Err(mpsc::error::TrySendError::Full(back)) if since.elapsed() < STALLED => {
                    chunk = back;
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => return Err(io::ErrorKind::BrokenPipe.into()),
            }
        }
    }
}

impl Write for Sender {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(data);
        if self.buffer.len() >= CHUNK {
            self.send()?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.buffer.is_empty() {
            Ok(())
        } else {
            self.send()
        }
    }
}

/// The checks run first, so that a refusal is a normal answer and not a broken file.
async fn file(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    Query(request): Query<SaftRequest>,
) -> Response {
    let (started, start) = oneshot::channel::<Result<String, Failure>>();
    let (channel, chunks) = mpsc::channel(4);
    tokio::task::spawn_blocking(move || {
        let opened = {
            let companies = shared
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            companies
                .get(&code)
                .and_then(|c| Ok((companies.ledger(&code)?, saft_company(&c))))
        };
        let (ledger, company) = match opened {
            Ok(opened) => opened,
            Err(error) => return drop(started.send(Err(error.into()))),
        };
        let file = match ledger.saft_file(&company, &request) {
            Ok(file) => file,
            Err(error) => return drop(started.send(Err(error.into()))),
        };
        if started.send(Ok(file.file_name())).is_err() {
            return;
        }
        let mut output = Sender {
            channel,
            buffer: Vec::with_capacity(CHUNK),
        };
        if let Err(error) = file.write(&mut output) {
            eprintln!("SAF-T: {error}");
            // An error in the stream aborts the response, so the file is not taken as whole.
            let _ = output
                .channel
                .try_send(Err(io::Error::other("fișier incomplet")));
        }
    });
    match start.await {
        Ok(Ok(name)) => (
            [
                (header::CONTENT_TYPE, "application/xml".to_owned()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{name}\""),
                ),
            ],
            Body::from_stream(Chunks(chunks)),
        )
            .into_response(),
        Ok(Err(failure)) => failure.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn codes() -> Response {
    super::blocking(|| ok(tax_codes())).await
}

async fn clear_codes(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
) -> Response {
    with_ledger(shared, code, move |l| ok(l.clear_saft_codes(&user)?)).await
}

async fn save_entry_code(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(body): Input<EntryCode>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_saft_entry_code(&user, body.entry, &body.code)?)
    })
    .await
}

async fn save_document_code(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(body): Input<DocumentCode>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_saft_document_code(&user, body.document, body.rate, &body.code)?)
    })
    .await
}

async fn save_account_code(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(body): Input<AccountCode>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_saft_account_code(&user, &body.account, &body.code)?)
    })
    .await
}

async fn save_payment(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(body): Input<PaymentTax>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.save_saft_payment(
            &user,
            body.entry,
            &body.code,
            body.base,
            body.percent,
            &body.note,
        )?)
    })
    .await
}

async fn take_payment(
    State(shared): State<Shared>,
    Path(code): Path<String>,
    User(user): User,
    Input(body): Input<PaymentTaken>,
) -> Response {
    with_ledger(shared, code, move |l| {
        ok(l.take_saft_payment(&user, body.entry, body.taken)?)
    })
    .await
}
