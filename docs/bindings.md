# Binding a side

A side's application connects to its conversations through **bindings**,
which `contracts-build` generates from the contract. This page describes them;
[the behavior proposal](../proposals/behaviors.md) holds what they are for, and
[the quick start](quick-start.md) puts them to work. The examples use
[`store.contract`](../examples/store/store.contract).

Everything here runs on a Tokio runtime. The names used below come from:

```rust
use contracts_behaviors::typed::{End, Given, Next, Source, stock};
use contracts_behaviors::{Contracted, Refusal, Selection, Session, Trigger, Unbound, Window};
use contracts_behaviors::testing::{idle, lose, sides_as, within}; // the `testing` feature
```

## The pieces

- A **source** is asked for the message to send in a state where this side
  sends. It brings the world into the protocol.
- A **behavior** is started when a conversation receives a message, or ends,
  or settles. It carries the protocol into the world, and is not waited for.
- An **action** opens a conversation, and may await its answers itself instead
  of binding behaviors to them.
- A **context** is a conversation's own data, which every binding of the
  conversation reads as an `Arc<C>`.

A conversation's **journal** is what this side has recorded of it, in order:
each message, either side's, and then its end. The runner takes each
**entry** of the journal, and starting behaviors, giving entries to an action,
and asking sources follow from what it takes. A conversation **settles** once
the peer has taken its end. [The vocabulary](../spec/vocabulary.md) defines
these and the spec's other terms.

## A side's bindings

Each side has a module, `store::server` and `store::client`, whose `Bindings`
has a field for each kind. Leaving a kind out does not compile:

```rust
let running = store::server::Bindings { get: .., put: .., list: .. }.run(side)?;
```

`run` refuses a side started with another contract, or as the other side.

`Bindings`' type parameters are each kind's context type, in the contract's
order of kinds, which is by name: `store::server::Bindings<C0, C1, C2>` is
`get`, `list`, `put`. `Running`'s, after the session, are the contexts of
just the kinds this side opens, in the same order, and each defaults to `()`:
a side that keeps no context writes `store::client::Running<S>`. The
generated docs list which is which. Adding a kind renumbers them, so a type
alias for your side's `Running` keeps the change in one place.

Each kind's field is made by a constructor on the side's struct for the kind,
`store::get::Server` or `store::get::Client`, and its form depends on what the
side does in the kind:

| The side | Sends after opening | Constructor |
| --- | --- | --- |
| takes the kind | yes | `new(<Side>Sources { context: \|opening\| .., <state>: .. })` |
| takes the kind | no | `new()`, or `with_context(\|opening\| ..)` |
| opens the kind | yes | `new(<Side>Sources { context: Given::<C>::new(), <state>: .. })` |
| opens the kind | no | `new()` |

`<Side>Sources` is named by the side, `ServerSources` for `server`, and has a
field for each `<state>` where the side sends.

Behaviors are added after the constructor: `get::Server::new(..).on_end(..)`.

## Sources

A sources struct has a field for each state where this side sends, named by
the state, so leaving one out does not compile, and the error names it. The
field makes the state's source from the conversation's context and the message
that led into the state:

```rust
put::Server::new(put::ServerSources {
    context: |_| (),
    storing: |_, put| stock::once(async move { /* store put.value */ put::Storing::Stored }),
})
```

- The source is made when the conversation enters the state from another, and
  is kept while this side's own messages loop on it. Where several messages
  lead into a state, the message is an enum of them, `<State>From`.
- It is asked for the next message while the conversation is in the state and
  the peer's credit allows one, and not before. It answers with the state's
  enum, so it cannot send a message the state does not allow.
- A source that fails, panics, or answers with a value its field cannot carry
  ends its conversation, and no other: as a cancellation, with its reason,
  where the contract lets this side cancel, and otherwise as a violation.

`typed::stock` has the two sources that recur: `once` (and `try_once`, which
can fail), which answers once with what its future works out, and `list`,
which answers with each item and then a last message. Anything that implements
`typed::Source<State>` is a source, such as one that keeps state across the
messages it sends:

```rust
// For a state `items = feeder:Item(n u64) items / feeder:Done`.
struct Counting { left: u64 }

impl Source<feed::Items> for Counting {
    fn next(&mut self) -> contracts_behaviors::typed::Answer<'_, feed::Items> {
        let next = match self.left {
            0 => feed::Items::Done,
            n => { self.left = n - 1; Item { n }.into() }
        };
        Box::pin(async move { Ok(next) })
    }
}
```

A source that cannot answer returns `Err(contracts_behaviors::Failed::new(reason))`:
the conversation is cancelled with that reason, where this side may cancel it.
This is also how the side that takes a conversation cancels it: behaviors and
sources do not see a conversation's id, and a source decides what this side
sends next, including that it sends nothing more.

On the side that takes a kind, `context` derives the context from the opening
message. On the side that opens it, the context is given when a conversation
opens, and `context: Given::<C>::new()` names its type, so that the sources
need no types written.

## Behaviors

For each message the peer sends in a kind, the side's struct has methods:

- `on_<message>(|cx, message| async { .. })`: started each time a
  conversation receives it.
- `on_<message>_returning_credit(..)`, where this side paces the peer: as
  `on_<message>`, and the message's credit returns when the behavior finishes,
  so the peer's pace follows the work. Otherwise credit returns as each message
  is taken.
- `window_<message>(window, |cx, messages| async { .. })`: a window, below.

And for the kind:

- `on_end(|cx, end| ..)`: started when a conversation ends, however it ends:
  `End::Finished`, `End::Cancelled { by, reason }`, `End::Violation { found_by }`,
  or `End::Lost`.
- `on_settled(|cx| ..)`: started when the peer has taken a conversation's end
  (its stream ended without a reset), after the end's behaviors have finished.
  It says the peer has the end, not which; where a side must know the peer had a
  particular message, the contract says so with an acknowledgement.
- `in_order()`: below.

Behaviors are started in the order of their conversation's journal and not
waited for: one that is slow, never returns, or panics does not hold back the
protocol, and the side goes on reading.

### Taken in order

`in_order()` takes each conversation's next entry once the behaviors the
previous one started, and the source it led to, have finished, so each binding
sees what the ones before it did. The peer's messages wait in Portal's stream
window meanwhile, and their credit with them. The end's behaviors start once
the behaviors of the message that led to the end have finished.

A cancellation, a violation, or a lost session is taken at once, with whatever
entries are still before it, since nothing more is owed in the conversation.
Work that must not run on after a conversation ends says so in the world, as
portal-rescue's machine holds a disk open until the last write through it has
finished.

### Windows

A window binds a behavior to a span of a conversation's messages rather than to
each one:

```rust
list::Client::new().window_key(Window::all_since_previous(), |cx, keys| async move { .. })
```

A `Window` is a selection (`Newest`, `Last(n)`, or `All` since the previous
run) and a trigger (`PreviousRunFinished`, or `Entries(n)`):
`Window::newest()` runs with the newest message each time the previous run
finishes, and `Window::all_since_previous()` with every one since; other
combinations are written out:

```rust
let batches = Window { selection: Selection::All, trigger: Trigger::Entries(100) };
```

Each message is taken as it arrives, so the peer is not held back by those a
window passes over, and once the conversation ends, what a window holds goes to
one more run.

## Opening conversations

`Running` has a field for each kind the side opens:

- `open(first, context)` opens a conversation whose entries go to the kind's
  behaviors; `open_when_room` waits while the kind is at its limit.
- `open_awaited(first, context)` and `open_awaited_when_room` open one whose
  entries the action awaits in order: `next()` gives `Next::Received(message)`
  for each of the peer's messages, as the kind's `Received` enum, and then
  `Next::End(end)`, which each later call gives again. No behavior starts for
  it. Dropping it leaves the rest of the conversation to the runner.

`first` is any of the kind's opening messages, such as `Get { key }`. Opening
is refused with a `contracts_behaviors::Refusal`: `AtLimit` where the kind is at its limit (which
`open_when_room` waits out), `OpeningDoesNotMatch` where a value does not
match its field, such as a `String` past its `text` size, and others the
`Refusal` docs list. Taking an awaited message returns its credit, so an
action that stops asking holds its peer to the credit already granted.

`Running` also has `cancel(id, reason)`, where the contract lets this side
cancel; `close()`, after which it opens no more conversations; `finished()`,
which resolves once the session has finished and every entry has been taken;
and `side()`, a read-only view of the side's state.

## A side's life

A side runs from `run` until its session ends: its bindings run in tasks of
their own, so dropping `Running` does not stop them. `close()` opens no more
conversations, and lets those open end; the session ends once both sides have
closed and every conversation has, or when Portal loses it, which ends every
conversation still open as lost. `finished()` resolves then, once every entry
has been taken.

## Testing

With the `testing` feature, `testing::sides_as(&contract, side)` starts both
sides over a session in memory: the side numbered `side` (such as
`store::client::SIDE`), the other, and a handle on the session, which
`testing::lose` ends as lost. Run tests with
`#[tokio::test(start_paused = true)]`: nothing in the library reads the clock,
so it moves only when every task waits. `within(future)` fails once every task
waits and the future has not finished, which is a deadlock, and `idle()`
returns once no task can go on. What must happen in an order is ordered with
gates the test opens, such as a `tokio::sync::Semaphore`, and not with time.

## Without generated types

The generated bindings run on an untyped layer, `contracts_behaviors::Bindings`,
which names kinds and labels as strings and carries values as bytes. Tools that
handle any contract can use it directly: `Bindings::new(&contract, side)`, then
`on`, `source`, `window`, `on_end`, `context`, and `run`, which reports each
binding the contract does not allow and each sending state left without a
source.
