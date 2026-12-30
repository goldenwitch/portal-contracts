# Quick start

This walks through [`examples/store`](../examples/store), a key-value store
whose client and server talk over a contract. Each step names the file it
comes from; the example's tests run steps 1 to 5, and step 6 shows the same
sides over a real Portal session.

You need Rust 1.88 or later, and a Tokio runtime: the bindings run as Tokio
tasks. The crates
are not on crates.io; depend on them from this repository:

```toml
[dependencies]
contracts = { git = "https://github.com/goldenwitch/portal-contracts" }
contracts-behaviors = { git = "https://github.com/goldenwitch/portal-contracts" }
contracts-portal = { git = "https://github.com/goldenwitch/portal-contracts" }

[build-dependencies]
contracts-build = { git = "https://github.com/goldenwitch/portal-contracts" }

[dev-dependencies]
contracts-behaviors = { git = "https://github.com/goldenwitch/portal-contracts", features = ["testing"] }
tokio = { version = "1", features = ["macros", "rt", "time", "test-util"] }
```

Name no `rev`: these crates follow the main branch of this repository and of
Portal, and your `Cargo.lock` pins the commits. Commit it, and move them with
`cargo update`. A `rev` in your manifest would be a source of its own, so Cargo
would build a second copy of a crate rather than share the one the libraries
use.

## 1. Write the contract

A contract says, for each kind of conversation, who sends what and when, with
each field's type and size, and how many may be open at once. Both sides hold
the same contract; each is held to it as it runs. From
[`store.contract`](../examples/store/store.contract):

```text
kind get = client:Get(key text 256) answering
answering = server:Value(value bytes 65536) / server:Missing
limit get 8

kind put = client:Put(key text 256, value bytes 65536) storing
storing = server:Stored / server:Refused(reason text 256)
limit put 1

kind list = client:List(prefix text 256) listing
listing = server:Key(key text 256) listing / server:Listed
limit list 2
pace list server 16
cancel list client 64
```

- `get` is a request and an answer: the client sends `Get`, and the server
  answers `Value` or `Missing`, which ends the conversation.
- `list` loops: the server sends `Key` as often as it likes, then `Listed`.
  `pace list server 16` lets the server run at most 16 keys ahead of what the
  client has taken, and `cancel list client 64` lets the client stop a list,
  with a reason of at most 64 bytes.

[Writing contracts](notation.md) covers the notation in full.

## 2. Generate its types

A build script turns the contract into Rust, and the crate includes it as a
module named by the file's stem: `store.contract` becomes `store`. Name it
something other than your crate, or doc tests find two `store`s. From
[`build.rs`](../examples/store/build.rs) and
[`src/lib.rs`](../examples/store/src/lib.rs):

```rust
// build.rs
fn main() {
    if let Err(error) = contracts_build::compile("store.contract") {
        panic!("{error}");
    }
}

// src/lib.rs
contracts_behaviors::include_contract!(store);
```

The module `store` now holds:

- a struct for each message: `store::Get { key: String }`,
  `store::Put { key: String, value: Vec<u8> }`, a unit struct `store::Missing`;
- for each kind, a module with an enum for each state's messages, such as
  `store::get::Answering { Value(Value), Missing }`, and `Received`, the
  messages the side that opens the kind receives;
- for each side, a module, `store::client` and `store::server`, with its
  `Bindings` and `Running`;
- `store::contract()`, the contract these types were generated from.

A contract the checker refuses, or a state the code could not name, fails the
build with the reason.

The rest of the example imports:

```rust
use contracts_behaviors::typed::{End, Given, Next, stock};
use contracts_behaviors::{Contracted, Refusal, Session, Unbound};
use store::{Get, Put, List, Key, Value, Refused, get, put, list};
```

## 3. Bind the server

The server takes each kind: the client opens them. For each state where the
server sends, it gives a *source*, which is asked for the message to send. A
source for a state is a field of the kind's sources struct, named by the
state, so leaving one out does not compile. From
[`src/lib.rs`](../examples/store/src/lib.rs):

```rust
store::server::Bindings {
    get: get::Server::new(get::ServerSources {
        // Each conversation's context, derived from its opening message.
        context: |get| get.key.clone(),
        // Asked once, in `answering`, with the context and the message that led there.
        answering: move |key, _| {
            let values = got.clone();
            stock::once(async move {
                match values.lock().expect("unpoisoned").get(key.as_str()) {
                    Some(value) => Value { value: value.clone() }.into(),
                    None => get::Answering::Missing,
                }
            })
        },
    }),
    put: /* as get */,
    list: list::Server::new(list::ServerSources {
        context: |_| (),
        // Answers with each key, then `Listed`, as the client's credit allows.
        listing: move |_, list| {
            let keys = /* the keys under list.prefix, as list::Listing::Key */;
            stock::list(keys, list::Listing::Listed)
        },
    }),
}
.run(side)
```

A source answers with its state's enum, so it cannot send a message its state
does not allow. `stock::once` answers once, with what its future works out;
`stock::list` answers from a list and then with a last message. Any type that
implements `typed::Source` can be a source.

## 4. Bind the client

The client opens every kind, and awaits the answers itself, so it binds no
source (opening supplies its only message in each kind) and no behavior:

```rust
let running: store::client::Running<S> = store::client::Bindings {
    get: get::Client::new(),
    list: list::Client::new(),
    put: put::Client::new(),
}
.run(side)?;
```

`Running`'s type parameters after the session are the contexts of the kinds
this side opens, here `get`, `list`, and `put` (kinds are in order of their
names). Each defaults to `()`, so a side that keeps no context, as the client
here, writes `store::client::Running<S>`; the server opens no kind, so its
`Running` is `store::server::Running<S>` too.

Then an action opens a conversation and awaits its answers in order, and then
its end:

```rust
let mut answers = running.get.open_awaited_when_room(Get { key: key.to_owned() }, ()).await?;
match answers.next().await {
    Next::Received(get::Received::Value(value)) => Ok(Some(value.value)),
    Next::Received(get::Received::Missing) => Ok(None),
    Next::End(end) => Err(StoreError::Ended(end)),
}
```

`open_awaited_when_room` waits while the kind is at its limit. `Client::list`
in the example shows cancelling a conversation part-way.

A side can instead bind *behaviors* to the messages it receives, which start
as each arrives, and to a conversation's end. [Binding a side](bindings.md)
covers behaviors, sources, contexts, credit, windows, and ends.

## 5. Test both sides without a clock

The `testing` feature runs both sides over a session in memory. Tests run on
Tokio's paused clock, which moves only when every task waits: `within` fails a
test whose sides deadlock, as soon as they do, and `idle` returns once no task
can go on. From [`tests/store.rs`](../examples/store/tests/store.rs):

```rust
use contracts_behaviors::testing::{idle, sides_as, within};

#[tokio::test(start_paused = true)]
async fn the_client_puts_gets_and_lists() {
    // The client's side, the server's, and a handle on the session that `testing::lose` ends.
    let (client, server, _session) = sides_as(&store::contract(), store::client::SIDE)
        .await
        .expect("both sides");
    let _server = serve(server, Values::default()).expect("the server's bindings");
    let client = Client::run(client).expect("the client's bindings");

    within(client.put("colour", b"blue".to_vec())).await.expect("stored");
    assert_eq!(within(client.get("colour")).await, Ok(Some(b"blue".to_vec())));
}
```

## 6. Run over Portal

Over a real session, the community carries the contract: its manifest is
minted with the contract among the community's extensions, which its
community hash covers and every member's `portal.key` holds. This needs Portal
itself as a dependency, for the manifest, the key, and the portal. Minting the
community, then a group in it:

```rust
let settings = ManifestSettings {
    extensions: contracts_portal::extensions(&store::contract()),
    session: contracts_portal::session(&store::contract(), settings.session),
    ..settings // the community's name, Dropspots, and settings
};
let manifest = Manifest::new(settings)?;
let key = PortalKey::from_secret(manifest, "store".to_owned(), &mut secret)?;
std::fs::write("portal.key", &*key.to_file())?;
```

`session` gives the community the streams and the room in its window that the
contract needs. A side doesn't start in a community that gives it less.

Portal's CLI mints one too. `portal-cli mint` takes a community source, whose
`[extensions]` table holds the contract's encoding, `store::contract().bytes()`,
in lowercase hexadecimal, and whose `[session]` table has the settings. Then
`portal-cli mint-key` is for the group:

```toml
[extensions]
contracts = { hex = "…" }
```

Then each member opens its portal and starts its side from it:

```rust
let portal = Portal::open(portal::turn("portal.key")?, Surface::listen(&[address]))?;
let state = portal.state(); // to watch the session while the side waits for it
let side = Contracted::start(portal, store::server::SIDE).await?;
let running = serve(side, values)?;
```

`Contracted::start` reads the contract and the session settings from the
community's manifest, and refuses a community that carries no contract, a contract that does
not fit the community, or whose bound on what a side holds does not fit. It returns once the session has
started: once a link with the peer carries it, so what the side sends reaches
the peer. A portal looks for its first peer until it is closed; to wait less,
drop the future when your own deadline passes. Bindings generated from another
contract than the community carries are refused with `Unbound::OtherContract`.
Each conversation then runs on a stream of its own.
[portal-rescue](https://github.com/goldenwitch/portal-rescue), an example
application, has a test that does this end to end over real portals.

`Contracted::start_with` starts a side over any other `Session`, such as the
one in memory that the `testing` feature uses, with a contract and settings
you give.
