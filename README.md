# Portal Contracts

Typed conversations between two peers over a
[Portal](https://github.com/goldenwitch/portal) session, held to a protocol
both peers agree on. Portal connects the members of a group and gives each
pair a session that carries ordered, reliable streams; this library runs a
protocol over that session.

You write the protocol down as a **contract**: the kinds of conversation two
sides have, who sends which message when, each field's type and size, how
many conversations of a kind may be open at once, which are paced, and which
may be cancelled. The library checks the contract
before it is used, runs each conversation on a stream of its own, and holds
both sides to the contract while they talk: a side cannot send what the
contract does not allow, and what the peer sends that it does not allow ends
that conversation, and no other.

```text
kind get = client:Get(key text 256) answering
answering = server:Value(value bytes 65536) / server:Missing
limit get 8
```

From that file, a build script generates Rust: a struct for each message, an
enum for each point in a conversation, and each side's bindings. Code that
sends a message a point does not allow, or a field of the wrong type, does not
compile; a value past its field's size is refused when sent.

```rust
// `running` is the client's side, running: one way to open each kind it opens.
let mut answers = running.get.open_awaited(Get { key: "colour".into() }, ())?;
match answers.next().await {
    Next::Received(get::Received::Value(value)) => println!("{:?}", value.value),
    Next::Received(get::Received::Missing) => println!("no colour"),
    Next::End(end) => println!("ended: {end}"),
}
```

## What it offers

- **A protocol that is checked before it runs.** The checker refuses a
  contract where a conversation could reach a point it cannot end from, or
  where both sides could send at once. What a side holds has a bound the
  contract fixes, whatever the peer does, and a side refuses to start where
  that bound does not fit the session's settings.
- **Types in the contract.** A field is `bytes`, `exact`, `text`, `u64`, or
  `bool`, with a size, and the spec gives each type's reading instructions, so
  both sides read a value alike; a value that does not match is refused when
  sent and a violation when received.
- **Generated bindings.** Each side gives a *source*, code asked for the next
  message, for each point where it sends, by name (leaving one out does not
  compile), and binds *behaviors*, code started as messages arrive, to what it
  receives; or the code that opens a conversation awaits its answers in order.
- **Conversations that share a session.** Each conversation has a stream of
  its own. *Credit* paces a fast sender to a slow receiver, or to the work its
  behaviors do, and a conversation can be cancelled. The session has room for
  all that the contract lets a side send, so no conversation waits behind
  another that nobody reads. A slow or failing piece of the
  application holds back its own conversation, and the peer's side of it, and
  no other.
- **Testable without a clock.** Both sides run over a session in memory, on a
  clock that moves only when every task waits, so a deadlock fails a test at
  once and nothing compares a time.

## What it does not do

- It runs over Portal, or over the session in memory it has for tests; another
  transport needs an adapter like `contracts-portal`.
- It connects two sides. A protocol among more parties is pairs of them.
- The generated bindings are Rust. Another language can implement the
  [specification](spec/index.md), which is written for that.
- It has no timeouts or retries of its own: a conversation waits on its peer
  until the peer answers, cancels, or the session ends, and what to do about a
  slow peer is the application's.
- It does not reconcile two contracts. Both members of a group hold the same
  one, which their community's manifest carries and its community hash covers.
  A program built from another contract than its community carries is refused
  before it runs a side: its bindings report `OtherContract`.

## Documentation

- [Quick start](docs/quick-start.md): a key-value store's client and server,
  from the contract to a test, in [`examples/store`](examples/store).
- [Writing contracts](docs/notation.md): the notation, field types, and
  declarations.
- [Binding a side](docs/bindings.md): sources, behaviors, contexts, credit,
  windows, ends, and opening conversations.
- [The specification](spec/index.md): the normative rules: the
  [encoding](spec/encoding.md), [conversations](spec/conversations.md) on the
  wire, the [bound](spec/bounds.md) on what a side holds, and the
  [vocabulary](spec/vocabulary.md).
- The proposals: the intentions and outcomes the layers are built to, with
  their prior art. [Contracts](proposals/contracts.md) is the protocol layer;
  [behaviors](proposals/behaviors.md) is the layer an application binds to,
  and lists where each of its outcomes is shown.
- [What is done next](design/what-is-done-next.md): how the library finds what each
  of many conversations needs, for whoever changes it.
- [Research](research/): the surveys of session types behind the proposals.
- The crates' API docs: `cargo doc --open` in a checkout.

[portal-rescue](https://github.com/goldenwitch/portal-rescue) is an
application written on the library: a desk that inspects, images, and reboots
a machine booted into rescue.

## Status

The protocol layer and the behavior layer are built to their proposals, and
the behavior layer is locked for v1: its outcomes, and the tests that show
each, are listed at the end of [its proposal](proposals/behaviors.md). The
crates need Rust 1.88 or later and are not yet published to crates.io; depend
on them from this repository, as [the quick start](docs/quick-start.md) says.

## Crates

| Crate | What it is |
| --- | --- |
| [`contracts-check`](contracts-check/src/lib.rs) | The checker: reads a contract in its one encoding, refuses what is not one, and compiles the notation. `no_std`, no I/O. |
| [`contracts`](contracts/src/lib.rs) | The runtime: the engine that holds one side to a contract, with no I/O, and the wire format. |
| [`contracts-portal`](contracts-portal/src/lib.rs) | The Portal adapter: runs a side over a Portal session, a stream for each conversation, and a session in memory for tests. |
| [`contracts-behaviors`](contracts-behaviors/src/lib.rs) | The behavior layer: the runner, typed bindings, stock sources, windows, and the `testing` feature. |
| [`contracts-build`](contracts-build/src/lib.rs) | The generator, for a build script: a contract file in, Rust bindings out. |
| [`examples/store`](examples/store) | The quick start's example. |
| [`contracts-typed-tests`](contracts-typed-tests) | Generated bindings run against contracts that exercise the generator. |

## How it is checked

- Each crate's tests, and the protocol layer's explorer, which walks every
  interleaving of two honest sides of small contracts, over a model of
  Portal's streams, against the protocol layer's invariants
  and against the list of moves that a conversation can make.
- [`model/Runner.tla`](model/Runner.tla), a TLA+ model of the behavior layer's
  runner, which TLC checks on every combination of its settings
  ([`model/check.sh`](model/check.sh), which needs Java), and
  [`model/mutants.py`](model/mutants.py), which shows the model fails where a
  mistake is put in. `contracts-behaviors/tests/interleavings.rs`
  holds the runner itself to the model's properties.

## Development

The acceptance gate, which CI runs:

```sh
bash ci/spdx.sh
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets
cargo test --workspace --doc
CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true \
  cargo test --release -p contracts --test explore -- --ignored
cargo build -p contracts-check --target thumbv7em-none-eabi
bash ci/math.sh
model/check.sh
python3 model/mutants.py
```

Changes come in through pull requests.

## Licensing

**Dual-license (BUSL-1.1 + Commercial):**

- **Community**: Business Source License 1.1 (BUSL-1.1) with an Additional Use
	Grant permitting Production Use if you and your affiliates made **less than
	100 million US dollars** in combined gross revenue in the prior fiscal year.
	See [`LICENSE`](LICENSE).
- **Commercial/Enterprise**: available under a separate agreement. See
	[`COMMERCIAL-TERMS.md`](COMMERCIAL-TERMS.md).

*Change Date/License*: [`LICENSE`](LICENSE) specifies a Change License of
**MIT** on **2030-11-28**.

Every source file opens with `SPDX-License-Identifier: BUSL-1.1`, which
[`ci/spdx.sh`](ci/spdx.sh) checks; `ci/spdx.sh --fix` adds it to new files.
