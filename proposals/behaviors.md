# Proposal: behaviors

Status: draft of intentions and outcomes. It names no mechanism yet: the
mechanism comes once these are agreed, and is judged by them.

## Purpose

The behavior layer is where developers connect their application to the
conversations a protocol defines. It sits on the protocol layer, which
[its own proposal](contracts.md) describes: the protocol layer manages the
complexity of each conversation and holds both sides to the protocol, and the
behavior layer connects what the protocol does to what the application does.

It does so through two bindings, one for each direction:

- **Behaviors** carry the protocol into the world. A behavior executes a
  change in the world, such as starting a program, writing a file, or showing
  a frame, because a conversation received a message or ended.
- **Sources** carry the world into the protocol. A source supplies this side's
  next message from the world, such as a program's output, a frame of the
  screen, or a keypress, when the protocol asks it for one.

Both are disjoint from the state machine. The protocol layer decides each
transition and checks each message a source supplies; behaviors and sources
cannot change the machine or make it move other than through those checks.

The protocols of [the protocol layer's proposal](contracts.md#what-it-is-for),
remote control and remote screen, are written as behaviors and sources on this
layer.

## What it builds on

The behavior layer uses only what
[the protocol layer offers it](contracts.md#what-the-protocol-layer-offers-the-behavior-layer):
a journal for each conversation of the transitions it makes, asking a source
for a message where this side moves, and opening, cancelling, and closing. It
knows nothing of how the protocol layer reads, frames, paces, or checks. A
conversation's states are the named rules of its grammar
([*Decisions*](contracts.md#decisions)).

## The model

Because each state has one side that may send, each state is one of two kinds
for a side: this side's move, or the peer's. The bindings follow that split.

- **A behavior** is bound to a message a kind of conversation receives, or to
  one of its ends, and runs when the conversation receives that message or
  ends that way. It binds to the message rather than to the state the message
  leads to, because a state a loop returns to is entered again for each
  message on the loop: in remote control, `Run` starts a program and each
  `Stdout` that follows it is printed, though both lead to `running`. A
  behavior acts on the world and does not act on the protocol.
- **A source** is bound to the states of a kind of conversation where this
  side moves. When a conversation is in one of them, and its pacing allows a
  message, the protocol layer asks the source for the next one, and the source
  answers with a message the state allows.
- **The context** of a conversation is the application's own state for it,
  which its behaviors and its source share, such as the program a behavior
  started and whose output the source reads. It belongs to the world: it lasts
  as long as the conversation, and holds nothing of the protocol's.

The ends of a conversation are the protocol's own, finishing or failing with a
reason the protocol names, and the library's, cancelled, violation, and lost.

Three meta-actions carry the world into the protocol beside the messages that
sources supply, and are the application's ways to act on a conversation
outside the states it moves in:

- **open** a conversation of a kind, which enters its initial state;
- **cancel** an open conversation, with a reason, where the protocol lets this
  side cancel it;
- **close** the session: open no more conversations, and let those open end.

## Outcomes

Each outcome states what holds and under which conditions, and comes with the
demonstration that shows it. An outcome is met when its demonstration passes.

### Bound to the protocol's points

Behaviors attach to the messages a kind of conversation receives and to its
ends, and run when the conversation receives or reaches them. Sources attach
to the states where this side moves, and are asked for a message there.

*Shown by:* a protocol whose application is written as behaviors, sources, and
the three meta-actions, and runs end to end; in it, a behavior bound to a
message on a loop runs once for each such message received, and a behavior
bound to the message that enters the loop runs once.

### In order, at the application's pace

A conversation's behaviors run one at a time, in the order of its journal. An
entry is consumed when its behavior finishes, and credit returns to the peer
then, so a conversation's pacing follows what the application has done in the
world rather than what the library has read. Entries for a superseding message
that wait behind a running behavior are compacted to the newest, and the
credit for each one discarded returns when it is discarded.

*Shown by:* a file transfer whose receiver writes slowly paces its sender to
the speed of the writes, and the file is written in order; a screen viewer
slower than its sender shows the newest frame each time it finishes one, and
its sender is not held back by the frames discarded.

### Asked, not pushed

The protocol layer asks a source for a message when its conversation is in a
state where this side moves and its pacing allows a message, and not before.
So a source never runs ahead of its peer, and on this side, at most one
message per conversation waits to be sent.

*Shown by:* a source for a paced conversation, whose peer grants credit
slowly, is asked once for each message the credit allows; a screen source
asked each time it may send supplies the newest frame, and frames it never
supplied are never queued.

### Complete before running

Before a session starts, the library checks that each state where this side
moves has a source bound to it, and reports each that does not, naming the
state: without one, the conversation would stop there. A source supplies only
messages its state allows: for typed sources this is checked before the
session, from their types; for untyped sources the protocol layer checks each
message when the source supplies it, and a message the state does not allow
ends the conversation.

*Shown by:* a set of bindings missing a source is refused, naming the state; a
typed source whose type allows a message its state does not is refused, naming
the message; an untyped source that supplies a message its state does not
allow ends its conversation.

### Isolated

A behavior or a source that is slow delays its own conversation, and the
library goes on reading, and other conversations go on, while it runs. A
behavior that fails leaves the protocol as it is: its failure is recorded in
the conversation's context, where the application can act on it, through the
conversation's source or a meta-action, as it acts on any other change in the
world; a failure the application does not handle cancels the conversation. A
source that fails, or that cannot supply a message, ends its conversation.

*Shown by:* a behavior that never returns holds back its own conversation,
while others proceed and the member keeps reading; a behavior that fails to
start a program leads its conversation's source to supply the protocol's
failure message; a behavior failure the application does not handle cancels
its conversation and no other; a source that fails ends its conversation and
no other.

### Every end has a place

Each way a conversation ends, the library's ends included, is a point a
behavior can be bound to, so an application acts on a cancellation, a
violation, or a lost connection where it acts on a finish.

*Shown by:* behaviors bound to each end run when their conversations end that
way, in each of the demonstrations of
[the protocol layer's foundation](contracts.md#foundation-locally-bounded-to-an-agreed-upon-state-machine).

### Typed

Opted into by an application, for the bindings it makes. Behaviors receive
values of the application language's own types, sources supply them, and a
mismatch between those types and the contract is reported when they are bound,
before the session carries a message for them. A source dropped before its
conversation ends cancels the conversation, and the peer sees the
cancellation. An application that does not opt in works with the contract's
values directly.

*Shown by:* typed behaviors and sources whose types match the contract are
accepted and run; ones whose types do not match are refused when they are
bound; a source dropped mid-conversation, including by a task cancelled while
it awaits, reaches the peer as a cancellation; untyped behaviors receive the
same messages as values.

## Building on prior art

This layer's prior art is a different body of work from the protocol layer's
session types. Of the work below, only what the
[protocol layer's survey](../research/reports/multiparty-session-types-survey-2.md)
covers has been read for this proposal; the rest is not yet surveyed.

- **Event-driven state machines,** whose handlers run on entering a state or
  receiving an event, such as the P language. Not yet surveyed.
- **Endpoint APIs generated from a protocol,** such as Hu and Yoshida's
  endpoint API generation (FASE 2016), which offers a callback for each branch
  state and which the survey covers.
- **Demand-driven streams,** where a consumer's demand decides when a producer
  is asked for its next element, such as Reactive Streams and RSocket's
  `REQUEST_N`, which *Asked, not pushed* follows.
- **Actors and supervision,** where a failing piece of work ends without
  taking down the rest, such as Erlang/OTP. Not yet surveyed.
- **Drop as a protocol event.** Typestate can forbid a wrong move but cannot
  make a conversation finish, because Rust's types are affine. Each Rust
  session-type library had to decide what a dropped endpoint means. `sesh` and
  MultiCrusty make it a cancellation the peer observes (Kokke 2019;
  Lagaillardie et al. 2022); `session_types` and `par` panic, and `dialectic`
  records it at run time. Rumpsteak instead requires an end token on the
  success path at compile time, and Ferrite enforces linearity through its
  embedding, up to a panic.

As in the protocol layer, each outcome will name the result it rests on, or
state that it goes beyond prior art and owes its own argument. One already
goes beyond it: no library or paper analyses an async task cancelled while it
awaits, and *Typed* makes that a cancellation the peer sees.

## Open questions

- **Signatures.** What a behavior receives, such as the message and the
  conversation's context, and how a source is asked and answers.
- **The conversation's context.** How behaviors and a source share it, and how
  it begins and ends with the conversation.
- **Meta-actions in code.** How application code holds and uses open, cancel,
  and close, from a source or from outside one.
- **Ending without cancellation.** What the peer sees when a source fails, a
  behavior failure goes unhandled, or a source is dropped, in a conversation
  the protocol does not let this side cancel.
- **Moves with no choice.** A state where this side sends one message, such as
  the second message of a sequence, has no name of its own in the grammar,
  yet a source supplies its value there and a typed source needs to name it.

## How the work proceeds

As for the protocol layer: the mechanism is designed to reach these outcomes,
each design choice names the outcomes it serves and the prior art it builds
on, the demonstrations are written first, and a change to an outcome is made
here.
