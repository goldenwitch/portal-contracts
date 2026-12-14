// SPDX-License-Identifier: BUSL-1.1
//! The quick start's example (`docs/quick-start.md`): a key-value store's two sides, written on
//! the typed bindings generated from `store.contract`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use contracts_behaviors::Unbound;
use contracts_behaviors::typed::{End, Next, stock};
use contracts_portal::{Contracted, Session};

contracts_behaviors::include_contract!(store);

use store::{Get, Key, List, Put, Refused, Value, get, list, put};

/// The server's values, by key.
pub type Values = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

/// Runs the server's side over `side`, keeping `values`.
///
/// # Errors
///
/// The side holds another contract, or is the client's.
pub fn serve<S: Session>(
    side: Contracted<S>,
    values: Values,
) -> Result<store::server::Running<S>, Vec<Unbound>> {
    let (got, stored, listed) = (values.clone(), values.clone(), values);
    store::server::Bindings {
        // A get's context is its key; its answer is worked out when the server is asked.
        get: get::Server::new(get::ServerSources {
            context: |get| get.key.clone(),
            answering: move |key, _| {
                let values = got.clone();
                stock::once(async move {
                    match values.lock().expect("unpoisoned").get(key.as_str()) {
                        Some(value) => Value {
                            value: value.clone(),
                        }
                        .into(),
                        None => get::Answering::Missing,
                    }
                })
            },
        }),
        put: put::Server::new(put::ServerSources {
            context: |_| (),
            storing: move |_, put| {
                let values = stored.clone();
                stock::once(async move {
                    if put.key.is_empty() {
                        return Refused {
                            reason: "a key is not empty".to_owned(),
                        }
                        .into();
                    }
                    values
                        .lock()
                        .expect("unpoisoned")
                        .insert(put.key, put.value);
                    put::Storing::Stored
                })
            },
        }),
        // A list answers with each key under the prefix, then `Listed`.
        list: list::Server::new(list::ServerSources {
            context: |_| (),
            listing: move |_, list| {
                let keys: Vec<list::Listing> = listed
                    .lock()
                    .expect("unpoisoned")
                    .keys()
                    .filter(|key| key.starts_with(&list.prefix))
                    .map(|key| Key { key: key.clone() }.into())
                    .collect();
                stock::list(keys, list::Listing::Listed)
            },
        }),
    }
    .run(side)
}

/// The client's side, running.
pub struct Client<S: Session> {
    running: store::client::Running<S, (), (), ()>,
}

/// Why an action of the client's did not finish as asked.
#[derive(Debug, PartialEq, Eq)]
pub enum StoreError {
    /// The conversation could not be opened.
    Refused(String),
    /// It ended another way than the kind's end.
    Ended(End),
    /// The server refused to store the value.
    NotStored(String),
}

impl<S: Session> Client<S> {
    /// Runs the client's side over `side`. The client opens every kind and awaits each
    /// conversation it opens, so it binds no behavior, and no source: its only message in each
    /// kind is the one it opens with.
    ///
    /// # Errors
    ///
    /// The side holds another contract, or is the server's.
    pub fn run(side: Contracted<S>) -> Result<Self, Vec<Unbound>> {
        let running = store::client::Bindings {
            get: get::Client::new(),
            list: list::Client::new(),
            put: put::Client::new(),
        }
        .run(side)?;
        Ok(Self { running })
    }

    /// The value under `key`, if the server has one.
    ///
    /// # Errors
    ///
    /// The conversation did not reach its end.
    pub async fn get(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let opened = self
            .running
            .get
            .open_awaited_when_room(
                Get {
                    key: key.to_owned(),
                },
                (),
            )
            .await;
        let mut answers = opened.map_err(|refusal| StoreError::Refused(refusal.to_string()))?;
        match answers.next().await {
            Next::Received(get::Received::Value(value)) => Ok(Some(value.value)),
            Next::Received(get::Received::Missing) => Ok(None),
            Next::End(end) => Err(StoreError::Ended(end)),
        }
    }

    /// Stores `value` under `key`.
    ///
    /// # Errors
    ///
    /// The server refused it, or the conversation did not reach its end.
    pub async fn put(&self, key: &str, value: Vec<u8>) -> Result<(), StoreError> {
        let put = Put {
            key: key.to_owned(),
            value,
        };
        let opened = self.running.put.open_awaited_when_room(put, ()).await;
        let mut answers = opened.map_err(|refusal| StoreError::Refused(refusal.to_string()))?;
        match answers.next().await {
            Next::Received(put::Received::Stored) => Ok(()),
            Next::Received(put::Received::Refused(refused)) => {
                Err(StoreError::NotStored(refused.reason))
            }
            Next::End(end) => Err(StoreError::Ended(end)),
        }
    }

    /// The keys under `prefix`, at most `most` of them: past that, the client cancels the list.
    ///
    /// # Errors
    ///
    /// The conversation did not reach its end, or was cancelled before it did.
    pub async fn list(&self, prefix: &str, most: usize) -> Result<Vec<String>, StoreError> {
        let list = List {
            prefix: prefix.to_owned(),
        };
        let opened = self.running.list.open_awaited_when_room(list, ()).await;
        let mut answers = opened.map_err(|refusal| StoreError::Refused(refusal.to_string()))?;
        let mut keys = Vec::new();
        loop {
            match answers.next().await {
                Next::Received(list::Received::Key(_)) if keys.len() == most => {
                    // Enough: tell the server to stop, and read on to the end that brings.
                    let _ = self.running.cancel(answers.id(), "enough");
                }
                Next::Received(list::Received::Key(key)) => keys.push(key.key),
                Next::Received(list::Received::Listed) => return Ok(keys),
                Next::End(End::Cancelled { .. }) => return Ok(keys),
                Next::End(end) => return Err(StoreError::Ended(end)),
            }
        }
    }

    /// Closes the client's side: it opens no more conversations.
    pub fn close(&self) {
        self.running.close();
    }
}
