# Proposal: behaviors

Status: locked for v1. These are the agreed intentions and outcomes the
behavior layer is built to, the decisions that reach them are recorded under
*Decisions*, and each outcome's demonstration runs, as *Where each outcome is
shown* lists. Converting an application's own types in `bytes` fields is left
out of v1 (*Left open*). A change to an outcome here is a change to the
behavior layer's v1.

## Purpose

The behavior layer is where developers connect their application to the
conversations a protocol defines. It sits on the protocol layer, which [its
own proposal](contracts.md) describes: the protocol layer carries each
conversation, its framing, pacing, cancellation, and precedence, and holds
both sides to the protocol, and the behavior layer connects what the protocol
does to what the application does.

It does so through two bindings, one for each direction:

- **Behaviors** carry the protocol into the world. A behavior is code the
  developer writes, which executes a change in the world, such as printing
  output, writing part of a file, or showing a frame, because a conversation
  received a message or ended. It is started and forgotten: the protocol does
  not wait for it or learn how it went.
- **Sources** carry the world into the protocol. A source supplies this side's
  next message from the world, such as a program's output, a frame of the
  screen, or a keypress, when the protocol asks it for one.

Both are disjoint from the state machine. The protocol layer decides each
transition. Behaviors do not act on the protocol, and sources act on it by
supplying messages, which the protocol layer checks before the conversation
changes state.

Where the effects of behaviors must happen in an order, or must be put
together, that order lives with the developer and the protocol, such as in a
message that carries its offset in a file. The library starts behaviors in the
order of the journal, and promises nothing about the order they finish in,
except in a kind the application takes in order (*Fired and forgotten*).

The protocols of [the protocol layer's proposal](contracts.md#what-it-is-for),
remote control and remote screen, are written as behaviors and sources on this
layer.

## What it builds on

The behavior layer builds on what [the protocol layer offers
it](contracts.md#what-the-protocol-layer-offers-the-behavior-layer): a journal
for each conversation of the transitions it makes, asking a source for a
message in this side's sending states, granting credit, and opening,
cancelling, and closing. It does not depend on how the protocol layer reads,
frames, paces, or checks. A conversation's states are those of its kind's
machine, numbered by their place in it
([*Decisions*](contracts.md#contracts-are-their-machines-in-one-encoding)).

## The model

Because each state has one side that may send, each state is one of two kinds
for a side: a sending state, where this side sends, or a receiving state,
where the peer does. The bindings follow that split.

- **A behavior** is bound to a message a kind of conversation receives, or to
  one of its ends, and is started when the conversation receives that message
  or ends that way, with the message. It binds to the message rather than to
  the state the message leads to, because a state a loop returns to is entered
  again for each message on the loop, whichever message it was. The library
  gives behaviors no state to share that changes: what a behavior needs comes
  in its message, in its conversation's context, or is in the world.
- **A source** is bound to sending states of a kind of conversation: states
  where this side sends. It is created when the conversation enters the first
  of them, from the message that led there. The initial state needs none
  unless the conversation returns to it, since opening supplies its first
  message. It is asked for the next
  message while the conversation is in them and its pacing allows one; it
  answers with a message the state allows. It is dropped when the conversation
  enters a state of the peer's, or ends, and a source is created again, from
  the message that led back, when the conversation returns to this side's
  sending states. A source is where state that lasts across this side's
  messages lives, such as the program whose output it reads.
- **A context** is a conversation's own data, which does not change: what the
  application gave when it opened the conversation, on the side that opens it,
  or what the application derived from the opening message, on the side that
  takes it, such as the disk a write names. Every binding of the conversation
  can read it. It is what lasts across the peer's states, and since it does
  not change, it adds no order between behaviors. It is let go once the
  conversation has ended on this side and no behavior of it still runs, so
  what it holds can stand for the conversation's work still under way in the
  world, which another conversation can wait for.
- **A window** is a span of a conversation's journal with a behavior bound to
  it, rather than to each message. Its selection chooses the span, such as
  the newest entry for a message, the last *n*, or every entry since the
  previous run, and its trigger says when the behavior runs next: when its
  previous run finishes, or after a number of entries. A trigger on a timer
  is the application's to build, since the library reads no clock. The
  behavior runs with every entry the window holds, and once the conversation
  ends, a window that still holds entries runs once more with them. Entries the window passes
  over without giving them to a run are consumed, and their credit is granted,
  without starting anything. A window is local to this side: it changes which
  entries start behaviors, not what the protocol does, so it is written in the
  application and not in the contract. A window whose trigger is its previous
  run finishing is the one binding whose behavior the behavior layer watches
  finish; the protocol layer does not wait for it.

The ends of a conversation are the protocol's own and the library's,
cancelled, violation, and lost.
An end starts the behaviors bound to it and drops the conversation's source;
behaviors started before it run on, since the library does not stop a
behavior it has started.

Four meta-actions carry the world into the protocol beside the messages that
sources supply, and are the application's ways to act on a conversation
outside its sending states:

- **open** a conversation of a kind, with what the application gives it to
  begin with, which enters its initial state; at once, refused while the kind
  is at its limit, or once the kind has room. A conversation counts against
  its limit a little past its end
  ([spec](../spec/conversations.md#limits)), so a side that opens one after
  another waits for room;
- **grant** credit to the peer, in a conversation the protocol paces;
- **cancel** an open conversation, with a reason, where the protocol lets this
  side cancel it;
- **close** the session: open no more conversations, and let those open end.

## Outcomes

Each outcome states what holds and under which conditions, and comes with the
demonstration that shows it. An outcome is met when its demonstration passes.

### Bound to the protocol's points

Behaviors attach to the messages a kind of conversation receives and to its
ends, and are started when the conversation receives or reaches them. Sources
attach to this side's sending states, and are asked for a message
there.

*Shown by:* a protocol whose application is written as behaviors, sources,
and the meta-actions runs end to end; in a conversation where one message
enters a loop and another goes round it, a behavior bound to the second is
started once for each such message, one bound to the first is started once,
and a source bound to a state this side's own messages loop on is created
once.

### Fired and forgotten

The behavior layer starts the behaviors bound to an entry in the order of the
journal, and does not wait for them, except where a window's trigger is its
previous run finishing, and in a kind taken in order, below. A behavior that is slow, does not return, or fails,
does not change the protocol's state: the library goes on reading, its
conversation goes on, and so do the others. What a behavior's failure means
for the protocol is for the developer to express, through a source or a
meta-action, as for other changes in the world.

A kind can instead be taken *in order*, chosen in the application's bindings
and not in the contract, since it changes when this side takes its entries
and not what the protocol does. A conversation of such a kind has its next
journal entry taken once the behaviors its previous entry started, and the
source it led to, have finished, so each binding sees what the ones before it
did. Until then the peer's messages wait in Portal's stream window, as for any
entry not yet taken, and the credit they would return waits with them. A
behavior that does not finish then holds back its own conversation, and no
other. An end the library records (cancelled, violation, or lost) is taken at
once, with whatever entries are still before it: nothing more is owed in the
conversation. So is everything left in the journal once the session is
over. Those entries' behaviors are started, as any behavior that has
what it needs to start is, and are not waited for; an application whose work
must not run on after a conversation ends says so in the world, as a rescue
machine holds a disk open until the last write through it has finished.

In a kind taken in order, the behaviors bound to the kind's own end start once
the behaviors of the message that led there have finished, so a binding of the
end sees what the message's bindings did.

*Shown by:* in conversations whose credit the library grants, a behavior that
does not return, and one that fails, leave their conversations to reach the
ends they would have reached otherwise. In a kind taken in order, slow
behaviors finish in the order of their messages; a behavior that does not
finish holds its peer to the credit already returned; the conversation can
still be cancelled; and a behavior bound to the end sees the effect of a slow
behavior bound to the last message.

### Asked, not pushed

The protocol layer asks a source for a message when its conversation is in a
sending state of this side and its pacing allows a message, and not before.
So a source is asked for no more than its peer's credit allows, and on this
side, at most one message per conversation waits to be sent.

*Shown by:* a source for a paced conversation, whose peer grants credit
slowly, is asked once for each message the credit allows, and its side
queues no message it was not asked for.

### Paced by the world

Where the protocol paces a conversation, a behavior bound to a message of the
kind can return that message's credit when the behavior finishes, so that the
peer's pace follows what the application has done in the world. The binding
of each message chooses this for it; the kind's other messages return their
credit as their behaviors start, as every message does where no binding
chooses it. A behavior that returns credit when it finishes is, with a
window whose trigger is its previous run, one whose finish the behavior layer
watches; the protocol layer does not wait for it.

*Shown by:* a receiver whose behaviors return credit as the slow work they do
finishes paces its sender to that work; the same receiver, leaving credit to
the library, is sent messages as fast as it starts behaviors.

### Windows

A behavior can be bound to a window over its conversation's journal: a
selection, such as the newest entry for a message, the last *n*, or every
entry since the previous run, and a trigger, such as its previous run
finishing. When the trigger fires, the window starts its behavior with every
entry it holds, and consumes the entries it passes over, which returns their
credit. The protocol layer journals each message either way, so
both sides' positions are the same with a window as without one.

*Shown by:* a receiver slower than its sender, in a conversation paced with
several messages of credit, bound through a window to the newest entry each
time its previous run finishes: each run has the newest entry, no two runs
overlap, and the sender, its credit returned for the entries passed over, is
not held back by them; the same receiver, bound through a window to every
entry since its previous run, runs with all of them at once, none twice and
none left out; and the same receiver bound to each message instead starts a
run for each.

### Complete before running

Before a session starts, the library checks that each of this side's sending
states has a source bound to it, the initial state excepted where the
conversation does not return to it, and reports each that does not, naming the
state: without one, the conversation would stop there. Each message a source
supplies is checked against its state: for typed sources this is checked
before the session, from their types; for untyped sources the protocol layer
checks each message when the source supplies it, and a message the state does
not allow ends the conversation.

*Shown by:* a set of untyped bindings missing a source is refused, naming the
state; a set of typed bindings missing one does not compile, and the error
names the state; a typed source has no way to supply a message its state does
not allow; an untyped source that supplies one ends its conversation.

### Isolated

A source that is slow delays its own conversation, and the library goes on
reading, and other conversations go on, while it waits. A source that fails,
that cannot supply a message, or that panics while it is made or asked, ends
its conversation, and no other; where the protocol lets this side cancel, the
peer sees a cancellation, and otherwise a violation, since this side cannot
keep to the protocol. The runner holds each source, and drops it only when its
conversation leaves its states, so no task of the application's can drop a
source while its conversation waits on it.

*Shown by:* a source that does not answer holds back its own conversation,
while others proceed and the member keeps reading; a source that fails, one
that panics while made, and one that panics while asked end their
conversation and no other, reaching the peer as a cancellation in a
conversation this side may cancel, and as a violation in one it may not; and
an untyped source that answers with a message its state does not allow ends
its conversation as a violation.

### Ends can be bound

Each way a conversation ends, the library's ends included, is a point a
behavior can be bound to, so an application acts on a cancellation, a
violation, or a lost peer where it acts on a finish. A conversation that
*settles*, whose stream ended without a reset so that the peer took an end
of it ([spec](../spec/conversations.md#settling)), is a further point, after
its end, for what must wait until the peer is done with the conversation,
such as letting go of what it used. Settling does not say which end the peer
took; where a side must know the peer had a particular message, the protocol
says so with an acknowledgement.

*Shown by:* behaviors bound to the kind's end, to a cancellation, to a
violation, and to a lost session are started when their conversations end
that way; a behavior bound to settling is started after the peer has taken
the end and the end's behaviors have finished, and not for a conversation
that ended as a violation, whose stream is reset, or that was lost.

### Typed

A contract gives each field a type ([spec](../spec/encoding.md#fields)), and
the runtime holds both sides to it: a value that does not match its field, such
as 3 bytes for a `u64`, is refused when this side's application sends it, and
is a violation this side found when the peer sends it. Behaviors receive, and
sources supply, values of the application language's own types, generated
from the contract, so that code and contract cannot disagree. Typed bindings
give:

- fields read by name, with values of the language's own types;
- a context type for each kind, `()` for a kind that keeps none;
- states and messages named in code, generated from the contract.

A message a typed source supplies, one of whose fields the runtime cannot
write as a value that matches it, such as a `String` longer than its `text`
field allows, is one the source cannot supply (*Isolated*).

An application can still work with the contract's values as bytes.

*Shown by:* typed behaviors and sources, generated from a contract, run
against it; a value of the peer's that does not match its field ends its
conversation as a violation this side found, and so starts no behavior for
the message, since the entry of a violation carries none (shown at the
protocol layer, whose runtime on the peer's side refuses to send such a
value); untyped behaviors receive the same messages as bytes; and rescue's
two sides, written typed, read no value by position, write no value check by
hand, and find no state by name at run time.

### Reading one's own conversation

The side that opens a conversation can take its journal's entries in order,
awaiting each, rather than binding a behavior to each message that forwards
it.
This suits a request whose answers come back to the action that asked, where
nothing paces the answers. It runs on the one runner, as a way of taking a
conversation's entries, and not beside it.

*Shown by:* an action that opens a conversation and awaits its answers in
order, ending with the conversation's end, needs no channel of its own; its
answers arrive in order on a runtime of several threads.

### Stock sources

Two sources recur: one that answers once, with a message worked out when it
is asked, and one that answers from a list and then with a last message. The
library offers both.

*Shown by:* rescue's sources for answering a reboot and for listing disks,
written with them.

### Testable without time

An application tests its sides over a session in memory, on a clock that
moves only when every task waits, with what it needs to wait until nothing can
go on and to fail when what it awaits can no longer happen. The library
offers these, rather than each application writing them.

*Shown by:* rescue's tests, written with the library's helpers: a test whose
sides deadlock fails at the helper that awaits, as soon as every task waits;
a test that checks nothing more happens returns from the helper that waits
for idleness once no task can go on; and neither compares a time.

## Decisions

The typed layer's decisions, each with the outcomes it serves. Their example
is rescue (goldenwitch/portal-rescue), whose two sides were written untyped and
showed what typed bindings must give; the code is pseudocode.

### Bindings are generated from the contract

A build script reads the contract file, in the notation, and generates a
module the crate includes, as `prost-build` does for protobuf: errors in the
contract are build errors, and the generated code is ordinary Rust. It reads
the notation rather than the encoding, since the notation names the sides,
the states, and the fields, and the encoding names none of them; names do not
cross the wire, so two sides that name them differently still hold one
contract. The module holds the contract's encoding, which the application
passes to the runtime, so the contract it runs is the one its types were
generated from.

The module has, for the contract:

- a struct for each message with fields, and a unit for each message without;
  a label names one message across the contract, so each is generated once;
- for each kind, and each of its states, an enum of the messages the state
  allows, named by the state;
- for each kind, an enum of the messages the side that opens it receives in
  it, `Received`;
- for each side, named by the notation, its bindings.

```text
// build.rs
contracts_build::compile("rescue.contract")   // writes rescue.rs to OUT_DIR

// src/lib.rs
contracts_behaviors::include_contract!(rescue) // a module `rescue`

rescue::Write  { path: String, serial: String, length: u64 }
rescue::Chunk  { offset: u64, data: Vec<u8> }
rescue::Finish { length: u64, sha256: [u8; 32] }
rescue::write_image::Deciding  { Refused(Refused), Ready }       // the machine's, there
rescue::write_image::Sending   { Chunk(Chunk), Finish(Finish) }  // the desk's, there
rescue::write_image::Verifying { Written, Failed(Failed) }
```

A state's name is the notation's. Where producing the contract merges two
states the notation names apart, or drops one it names, or leaves a state
other than the end with no name, the build fails, so each generated name
stands for one state of the contract.

Each language would have a generator of its own, reading the same contract
file; the reading instructions, not a language, say how a value's bytes are
read.

| Type | Rust | TypeScript |
| --- | --- | --- |
| `bytes N` | `Vec<u8>` | `Uint8Array` |
| `exact N` | `[u8; N]` up to 64 bytes, `Box<[u8; N]>` past them | `Uint8Array` |
| `text N` | `String` | `string` |
| `u64` | `u64` | `bigint` |
| `bool` | `bool` | `boolean` |

The architecture is the session-type toolchains': Scribble and νScr generate
Java, OCaml, Go, and Rust from a protocol, and Hu and Yoshida's endpoint APIs
(FASE 2016, §3) and STScript (CC 2021) generate callbacks for a protocol's
states, as behaviors and sources are. The tools are not reused: Scribble and
νScr describe multiparty global types without pacing, cancellation, limits,
precedence, or sizes; νScr says it "is not ready for production", and
Rumpsteak that it is not for "production applications"
([survey notes](../research/notes/multiparty-session-types-survey-2/implementations.md)).

*Serves:* *Typed*, *Bound to the protocol's points*.

### A source for each sending state, given by name

A typed source is bound to one sending state, and is asked for that state's
enum. It is made, from the conversation's context and the message that led
into the state, when the conversation enters the state from another, and is
kept while this side's own messages loop on it. The message that led in is
one of an enum of those that can, generated for the state where there is more
than one.

For each kind, a side's bindings are made by a generated constructor taking a
generated struct with one field for each of the side's sending states,
named by the state, and its context: Rust has no named arguments, and a
struct literal missing a field does not compile, and names the field. A
kind's initial state needs no source where it is not returned to, since
opening supplies its first message. Behaviors, which are optional, are added
after the constructor. `Bindings` has a field for each kind, so a kind left
out is a compile error too; a kind this side neither opens nor sends in, and
binds nothing to, is given with no arguments, and its entries are taken and
start nothing.

```text
// The machine.
let running = rescue::machine::Bindings {
    write_image: write_image::Machine::new(write_image::MachineSources {
        context: |write: &Write| WriteContext::new(write),
        deciding: |cx, _write: Write| stock::once(async move {
            match world.open(&cx.target, cx.length).await {
                Ok(disk) => { cx.opened.set(disk); Deciding::Ready }
                Err(why) => Deciding::Refused(Refused { reason: why }),
            }
        }),
        verifying: |cx, finish: Finish| stock::once(async move {
            Verifying::Written or Verifying::Failed(Failed { reason })
        }),
    })
    .in_order()
    .on_chunk_returning_credit(|cx, chunk: Chunk| async move {
        write chunk.data at chunk.offset
    }),
    reboot: reboot::Machine::new(reboot::MachineSources {
        context: |_| (),
        answering: |_, _| stock::once(async { writes.none_open().await; Answering::Rebooting }),
    })
    .on_ack(|_, _| async { writes.none_open().await; world.reboot() }),
    inventory: inventory::Machine::new(inventory::MachineSources {
        context: |_| (),
        disks: |_, _| stock::list(world.disks().map(Disks::Disk), Disks::Listed),
    }),
    evidence: .., hello: hello::Machine::new(),
}
.run(machine_side)?;   // refused if the side holds another contract, or the desk
```

The sources struct names the context's type, so the sources in it need no
types written. On the side that takes a kind, `context` derives the context,
and names its type. On the side that opens it, the context is given when a
conversation opens, and `context` is a marker that names its type,
`Given::<Image>::new()`: Rust does not let a struct take a type parameter that
none of its fields uses.

A context is not changed by the library. What it holds can be a handle to the
world, such as the `OnceLock` the deciding source sets with the disk it
opened, which changes as the world does; the order between the source and the
behaviors that read it is the kind's, here taken in order.

*Serves:* *Complete before running*, *Typed*, *Stock sources*.

### A kind's entries go to its behaviors, or to the action that opened it

In a kind this side opens, a conversation's journal is taken by its kind's
behaviors, or in order by the action that opened the conversation, which
awaits each entry; the action chooses when it opens the conversation, with
`open` or `open_awaited`, so one kind can serve both. In a kind the peer opens, it is
taken by behaviors. Both are ways the runner takes entries: an entry the
action awaits is taken when the action asks for it, which is when, in a kind
where this side paces the peer, its credit is granted. Entries of this side's
own messages are taken as they come, so that its sources go on. Once the
session is over, or the journal ends with one of the library's ends, the
peer's entries are taken as they come too, and the runner keeps what they
give the action, in order, until it asks. Awaiting is in order of
itself, so *taken in order* is for conversations whose entries go to
behaviors.

The action receives each message of the peer's, as `Received`, and then the
conversation's end, as `End`, which each later call receives again; the
kind's end is `End::Finished`, whichever side's message led to it, and the
entries of this side's own messages are taken without being given to the
action. An action that stops awaiting, or is dropped, leaves the rest of the
conversation's entries to the runner, which takes them and starts nothing, so
the conversation is let go as any other.

```text
// The desk.
let running = rescue::desk::Bindings { write_image: .., reboot: .., .. }.run(desk_side)?;

let mut write = running.write_image.open_awaited_when_room(Write { path, serial, length }, image).await?;
loop {
    match write.next().await {
        Next::Received(Received::Ready) => continue,
        Next::Received(Received::Written) => break Ok(Written::Written),
        Next::Received(Received::Refused(r)) => break Ok(Written::Refused(r.reason)),
        Next::Received(Received::Failed(f)) => break Ok(Written::Failed(f.reason)),
        Next::End(end) => break Err(Interrupted::Ended(end)),
    }
}
```

*Serves:* *Reading one's own conversation*.

### Tests run on a clock the library pauses

The library's `testing` feature offers both sides of a contract over a session
in memory, and two helpers: `idle`, which returns once no task can go on, and
`within`, which fails only when every task waits and what it awaits cannot
happen. Tests run on one thread with the clock paused, as Tokio's
`#[tokio::test(start_paused = true)]` runs them. Nothing in the library reads
the clock, so the paused clock moves only when every task waits.

*Serves:* *Testable without time*.

### A window is bound to one message, and is generated as a method

A window is bound to the entries of one message of the peer's in a kind,
with a `Window` of a selection (`Newest`, `Last(n)`, `All`) and a trigger
(`PreviousRunFinished`, `Entries(n)`), as `bindings.window(kind, label,
window, behavior)`, or, typed, `.window_chunk(window, |cx, chunks: Vec<Chunk>|
...)`. A window that would never give a run an entry, `Last(0)` or
`Entries(0)`, is refused before the session. The runner takes each entry as
it arrives and gives it to the window, which holds what its selection keeps
in a task of its own, so a window neither holds back its conversation, in a
kind taken in order or not, nor the peer's credit.

*Serves:* *Windows*.

### Left open

- **Converting an application's own types** in `bytes` fields: a hook in the
  generated code, such as serde with postcard, or conversion in the
  application's bindings. It waits until an application needs it.

## What rescue showed

Rescue's two sides (goldenwitch/portal-rescue) were written against the
untyped layer, reviewed, and tested with mutation testing. Its findings, and
where each lands:

| Finding | Where it lands |
| --- | --- |
| Chunk behaviors ran out of order with the check that the image is whole | Kinds taken in order (*Fired and forgotten*) |
| The second of two actions found its kind at its limit | Opening once the kind has room (*The model*) |
| Settling says the peer took an end, not which | An acknowledgement in the contract ([spec](../spec/conversations.md#settling)) |
| A reboot had to wait for writes still under way | A context lives until its behaviors finish (*The model*) |
| Chunks taken with a cancellation are written after it | Their behaviors start, and the world holds what must not overlap (*Fired and forgotten*) |
| Each action forwarded its answers through a channel | *Reading one's own conversation* |
| The end was reported before the last answer on several threads | An end after the message before it, in kinds taken in order (*Fired and forgotten*), and the end given last to an action that awaits its conversation (*Decisions*) |
| Values by position, a hand-written check, one context type, states by name | *Typed* |
| Two sources written again in each side | *Stock sources* |
| Each test file defined its own idle and deadlock helpers | *Testable without time* |
| Sizes set below what a machine gives ended conversations | A size is a maximum ([contracts](contracts.md#sizes-and-limits)) |

## Building on prior art

This layer's prior art is a different body of work from the protocol layer's
session types. Where the work below is cited in detail, it is from the
[protocol layer's survey](../research/reports/multiparty-session-types-survey-2.md).

- **Event-driven state machines,** whose handlers run on entering a state or
  receiving an event, such as the P language.
- **Endpoint APIs generated from a protocol,** such as Hu and Yoshida's
  endpoint API generation (FASE 2016), which offers a callback for each branch
  state and which the survey covers.
- **Demand-driven streams,** where a consumer's demand decides when a producer
  is asked for its next element, such as Reactive Streams and RSocket's
  `REQUEST_N`, which *Asked, not pushed* and *Paced by the world* follow.
- **Newest-value delivery,** such as DDS `KEEP_LAST`. The
  protocol layer's survey found no session-type model of it, and infers that
  a superseded message in the protocol is an orphan message (Deniélou and
  Yoshida 2013, Definition 2.4);
  a window keeps each message in the protocol, and selects among them on one
  side, so the protocol layer's results are untouched.
- **Actors and supervision,** where a failing piece of work ends without
  taking down the rest, such as Erlang/OTP.
- **Drop as a protocol event.** Typestate can forbid a wrong move but cannot
  make a conversation finish, because Rust's types are affine. The Rust
  session-type libraries the survey covers each had to decide what a dropped
  endpoint means. `sesh` and MultiCrusty make it a cancellation the peer
  observes (Kokke 2019; Lagaillardie et al. 2022); `session_types` and `par`
  panic, and `dialectic` records it at run time. Rumpsteak instead requires an
  end token on the success path at compile time, and Ferrite enforces
  linearity through its embedding, up to a panic.

The outcomes build on this work. The survey found no library or paper that
analyses an async task cancelled while it awaits; *Isolated* does not need
one, since the runner holds each source, and a source ends only by answering,
failing, or panicking, each of which ends its conversation as the protocol
allows.

## Where each outcome is shown

Tests are in `contracts-behaviors/tests` (behaviors.rs unless named) and
`contracts-typed-tests/tests`; rescue's are in goldenwitch/portal-rescue. The
runner's model, `model/Runner.tla`, states the outcomes that concern order and
progress, and TLC checks it on every combination of its settings
(`model/check.sh`); `model/mutants.py` shows it fails where a bug the reviews
found is put back, and `interleavings.rs` holds the runner itself to the
model's properties on seeded interleavings.

| Outcome | Shown by | In the model |
| --- | --- | --- |
| *Bound to the protocol's points* | `behaviors_start_for_each_message_and_a_source_is_made_once_for_its_states`; rescue end to end | |
| *Fired and forgotten* | `a_behavior_that_does_not_return_or_fails_leaves_its_conversation_to_its_end`; the `a_kind_taken_in_order_*` tests; `in_a_kind_taken_in_order_the_end_follows_the_message_before_it` | `OneAtATime`, `EndAfterItsMessage` |
| *Asked, not pushed* | `a_source_is_asked_as_credit_returns_when_the_peers_work_finishes` | `CreditOnce` |
| *Paced by the world* | `a_source_is_asked_as_credit_returns_when_the_peers_work_finishes`; `an_awaited_conversation_returns_credit_where_the_kinds_behaviors_would` | `PeerGoesOn` |
| *Windows* | the `a_window_*` tests; `bound_to_each_message_the_same_receiver_starts_a_run_for_each`; `a_typed_window_runs_with_the_messages_it_selects` | `WindowInOrder`, `WindowLeavesNoneOut`, `WindowGivesTheNewest` |
| *Complete before running* | `bindings_missing_a_source_are_refused_naming_the_state`; the `compile_fail` doc tests of `contracts-typed-tests`; `an_untyped_source_that_answers_with_a_message_its_state_does_not_allow_ends_it` | |
| *Isolated* | `a_source_that_does_not_answer_holds_back_its_own_conversation_only`; `a_source_that_fails_*`, `a_source_that_panics_*`; `a_reason_past_its_size_is_cut_at_a_character_and_the_source_is_not_asked_again` | |
| *Ends can be bound* | `ends_and_settling_start_what_is_bound_to_them`; `settling_waits_for_the_ends_behaviors_to_finish`; `a_conversation_that_ends_as_a_violation_does_not_settle`; `a_context_waiting_to_settle_is_let_go_once_the_session_is_lost` | `SettledAfterEnd`, `EndActedOn`, `LetGoOnceOver` |
| *Typed* | typed.rs and edge.rs; `contracts/tests/types.rs` for the peer's values; rescue | |
| *Reading one's own conversation* | the `an_awaited_conversation_*` and `an_action_awaits_*` tests, on one thread and several | `ActionInOrder`, `FinishesOnceOver` |
| *Stock sources* | rescue's machine: `stock::once` for a reboot, `stock::list` for disks | |
| *Testable without time* | rescue's tests; `a_test_whose_sides_deadlock_fails_at_the_helper_that_awaits`; `the_helper_that_waits_for_idleness_returns_once_no_task_can_go_on` | |

## How the work proceeds

As for the protocol layer: the mechanism is designed to reach these outcomes,
each design choice names the outcomes it serves and the prior art it builds
on, the demonstrations are written first, and a change to an outcome is made
here.
