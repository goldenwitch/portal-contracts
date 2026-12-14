// SPDX-License-Identifier: BUSL-1.1
//! The store's client and server, over a session in memory, on a paused clock.

use contracts_behaviors::testing::{idle, sides_as, within};
use contracts_example_store::{Client, StoreError, Values, serve, store};

/// Starts both sides over one session in memory: the client, the server's values, and the
/// server's running bindings.
async fn started() -> (
    Client<contracts_portal::memory::Memory>,
    Values,
    store::server::Running<contracts_portal::memory::Memory>,
) {
    // The client's side, the server's, and a handle on the session that `testing::lose` ends.
    let (client, server, _session) = sides_as(&store::contract(), store::client::SIDE)
        .await
        .expect("both sides");
    let values = Values::default();
    let server = serve(server, values.clone()).expect("the server's bindings");
    (
        Client::run(client).expect("the client's bindings"),
        values,
        server,
    )
}

#[tokio::test(start_paused = true)]
async fn the_client_puts_gets_and_lists() {
    let (client, _values, _server) = started().await;
    assert_eq!(within(client.get("colour")).await, Ok(None));
    within(client.put("colour", b"blue".to_vec()))
        .await
        .expect("stored");
    within(client.put("count", b"7".to_vec()))
        .await
        .expect("stored");
    within(client.put("name", b"store".to_vec()))
        .await
        .expect("stored");
    assert_eq!(
        within(client.get("colour")).await,
        Ok(Some(b"blue".to_vec()))
    );
    assert_eq!(
        within(client.list("co", 10)).await,
        Ok(vec!["colour".to_owned(), "count".to_owned()])
    );
}

#[tokio::test(start_paused = true)]
async fn the_server_refuses_an_empty_key() {
    let (client, values, _server) = started().await;
    assert_eq!(
        within(client.put("", b"x".to_vec())).await,
        Err(StoreError::NotStored("a key is not empty".to_owned()))
    );
    idle().await;
    assert!(values.lock().expect("unpoisoned").is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_client_stops_a_list_it_has_enough_of() {
    let (client, values, _server) = started().await;
    for n in 0..100 {
        values
            .lock()
            .expect("unpoisoned")
            .insert(format!("key{n:03}"), Vec::new());
    }
    let keys = within(client.list("key", 3)).await.expect("listed");
    assert_eq!(keys, ["key000", "key001", "key002"]);
}
