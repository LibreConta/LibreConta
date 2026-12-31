//! The shapes that the routes of the trade extensions share. A change takes its body as
//! JSON, so another web site cannot send it through the user's browser.

use axum::extract::{Path, Query, State};
use axum::routing::{MethodRouter, delete, get, post, put};
use libreconta_core::Result;
use libreconta_core::ledger::{Actor, Ledger};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{Input, Shared, User, ok, with_ledger};

/// Reads with the parameters of the address.
pub(super) fn read<Q, T>(work: fn(&mut Ledger, Q) -> Result<T>) -> MethodRouter<Shared>
where
    Q: DeserializeOwned + Send + 'static,
    T: Serialize + 'static,
{
    get(
        move |State(shared): State<Shared>, Path(code): Path<String>, Query(q): Query<Q>| {
            with_ledger(shared, code, move |l| ok(work(l, q)?))
        },
    )
}

/// Reads about one record.
pub(super) fn read_of<Q, T>(work: fn(&mut Ledger, i64, Q) -> Result<T>) -> MethodRouter<Shared>
where
    Q: DeserializeOwned + Send + 'static,
    T: Serialize + 'static,
{
    get(
        move |State(shared): State<Shared>,
              Path((code, id)): Path<(String, i64)>,
              Query(q): Query<Q>| {
            with_ledger(shared, code, move |l| ok(work(l, id, q)?))
        },
    )
}

pub(super) fn add<B, T>(work: fn(&mut Ledger, &Actor, B) -> Result<T>) -> MethodRouter<Shared>
where
    B: DeserializeOwned + Send + 'static,
    T: Serialize + 'static,
{
    post(
        move |State(shared): State<Shared>,
              Path(code): Path<String>,
              User(user): User,
              Input(body): Input<B>| {
            with_ledger(shared, code, move |l| ok(work(l, &user, body)?))
        },
    )
}

pub(super) fn replace<B, T>(work: fn(&mut Ledger, &Actor, B) -> Result<T>) -> MethodRouter<Shared>
where
    B: DeserializeOwned + Send + 'static,
    T: Serialize + 'static,
{
    put(
        move |State(shared): State<Shared>,
              Path(code): Path<String>,
              User(user): User,
              Input(body): Input<B>| {
            with_ledger(shared, code, move |l| ok(work(l, &user, body)?))
        },
    )
}

/// Adds under one record.
pub(super) fn add_to<B, T>(
    work: fn(&mut Ledger, &Actor, i64, B) -> Result<T>,
) -> MethodRouter<Shared>
where
    B: DeserializeOwned + Send + 'static,
    T: Serialize + 'static,
{
    post(
        move |State(shared): State<Shared>,
              Path((code, id)): Path<(String, i64)>,
              User(user): User,
              Input(body): Input<B>| {
            with_ledger(shared, code, move |l| ok(work(l, &user, id, body)?))
        },
    )
}

pub(super) fn change<B, T>(
    work: fn(&mut Ledger, &Actor, i64, B) -> Result<T>,
) -> MethodRouter<Shared>
where
    B: DeserializeOwned + Send + 'static,
    T: Serialize + 'static,
{
    put(
        move |State(shared): State<Shared>,
              Path((code, id)): Path<(String, i64)>,
              User(user): User,
              Input(body): Input<B>| {
            with_ledger(shared, code, move |l| ok(work(l, &user, id, body)?))
        },
    )
}

/// Changes the second record under the first.
pub(super) fn change_in<B, T>(
    work: fn(&mut Ledger, &Actor, i64, i64, B) -> Result<T>,
) -> MethodRouter<Shared>
where
    B: DeserializeOwned + Send + 'static,
    T: Serialize + 'static,
{
    put(
        move |State(shared): State<Shared>,
              Path((code, id, inner)): Path<(String, i64, i64)>,
              User(user): User,
              Input(body): Input<B>| {
            with_ledger(shared, code, move |l| ok(work(l, &user, id, inner, body)?))
        },
    )
}

pub(super) fn remove(work: fn(&mut Ledger, &Actor, i64) -> Result<()>) -> MethodRouter<Shared> {
    delete(
        move |State(shared): State<Shared>,
              Path((code, id)): Path<(String, i64)>,
              User(user): User| {
            with_ledger(shared, code, move |l| ok(work(l, &user, id)?))
        },
    )
}

pub(super) fn remove_in(
    work: fn(&mut Ledger, &Actor, i64, i64) -> Result<()>,
) -> MethodRouter<Shared> {
    delete(
        move |State(shared): State<Shared>,
              Path((code, id, inner)): Path<(String, i64, i64)>,
              User(user): User| {
            with_ledger(shared, code, move |l| ok(work(l, &user, id, inner)?))
        },
    )
}
