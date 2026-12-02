# Proposal: behaviors

Status: draft of intentions and outcomes. It names no mechanism yet: the
mechanism comes once these are agreed, and is judged by them.

## Purpose

The behavior layer is where developers attach what their application does to
the conversations a protocol defines. It sits on the protocol layer, which
[its own proposal](contracts.md) describes: the protocol layer manages the
complexity of each conversation and holds both sides to the protocol, and the
behavior layer runs application code at the points the protocol reaches. A
condition for running code is entering a state of a conversation's local
machine, so each state is a reliable point to attach behavior to.

The protocols of [the protocol layer's proposal](contracts.md#what-it-is-for),
remote control and remote screen, are written as behaviors on this layer.

## What it builds on

The behavior layer uses only what
[the protocol layer offers it](contracts.md#what-the-protocol-layer-offers-the-behavior-layer):
a journal of the transitions its conversations make, submitting a message
where this side moves, and opening, cancelling, and closing. It reads the
journal at its own pace, and runs the behavior bound to each state an entry
reports. It knows nothing of how the protocol layer reads, frames, paces, or
checks. A conversation's states are the named rules of its grammar
([*Decisions*](contracts.md#decisions)).

## The model

A behavior is code bound to a state of a kind of conversation, which runs when
this side's machine enters that state. Because each state has one side that
may send, each state is one of two kinds for a side:

- **This side's move.** The behavior decides: it returns the next message,
  which is one the state allows. This is where an application's choices become
  the protocol's.
- **The peer's move.** The behavior reacts to the message that led there, and
  the machine then waits for the peer.

The ends of a conversation are states too: the protocol's own, finishing or
failing with a reason the protocol names, and the library's, cancelled,
violation, and lost.

Around the behaviors, three meta-actions bound the whole flow, and are the only
ways application code acts other than from a state it has entered:

- **open** a conversation of a kind, which enters its initial state;
- **cancel** an open conversation, with a reason, where the protocol lets this
  side cancel it;
- **close** the session: open no more conversations, and let those open end.

## Outcomes

Each outcome states what holds and under which conditions, and comes with the
demonstration that shows it. An outcome is met when its demonstration passes.

### Bound by state

Behaviors attach to states of a kind of conversation, and run when the
conversation enters them. The behaviors of one conversation share a context
of their own, which lasts as long as the conversation.

*Shown by:* a protocol whose application is written entirely as behaviors
bound to its states and the three meta-actions, and runs end to end.

### Complete before running

Before a session starts, the library checks that each state where this side
moves has a deciding behavior, and reports each that does not, naming the
state: without one, the conversation would stop there. A deciding behavior
returns only messages its state allows: for typed behaviors this is checked
before the session, from their types; for untyped behaviors the protocol layer
checks each message when it is submitted, and a message the state does not
allow ends the behavior's conversation.

*Shown by:* a set of behaviors missing a deciding behavior is refused, naming
the state; a typed deciding behavior whose type allows a message its state
does not is refused, naming the message; an untyped deciding behavior that
submits a message its state does not allow ends its conversation.

### Isolated

A behavior that is slow delays only its own conversation, and the library goes
on reading while it runs. A behavior that fails ends its conversation, and
other conversations continue; what the peer then sees is an open decision. A
deciding behavior returns its message, and the library sends it when the
protocol's pacing allows.

*Shown by:* a behavior that never returns holds back only its own
conversation, while others proceed and the member keeps reading; a behavior
that fails ends only its own conversation.

### Every end has a place

Each way a conversation ends, the library's ends included, is a state a
behavior can be bound to, so an application handles a cancellation, a
violation, or a lost connection where it handles a finish.

*Shown by:* behaviors bound to each end run when their conversations end that
way, in each of the demonstrations of
[the protocol layer's foundation](contracts.md#foundation-locally-bounded-to-an-agreed-upon-state-machine).

### Typed

Opted into by an application, for the behaviors it binds. Behaviors receive
and return values of the application language's own types, and a mismatch
between those types and the contract is reported when the behaviors are
bound, before the session carries a message for them. What application code
holds for a conversation, when dropped before the conversation ends, cancels
it, and the peer sees the cancellation. An application that does not opt in
works with the contract's values directly.

*Shown by:* typed behaviors whose types match the contract are accepted and
run; ones whose types do not match are refused when they are bound; a
conversation whose application-side handle is dropped mid-conversation,
including by a task cancelled while it awaits, reaches the peer as a
cancellation; untyped behaviors receive the same messages as values.

## Building on prior art

This layer's prior art is a different body of work from the protocol layer's
session types. Of the work below, only what the
[protocol layer's survey](../research/reports/multiparty-session-types-survey-2.md)
covers has been read for this proposal; the rest is not yet surveyed.

- **Event-driven state machines,** whose handlers run on entering a state,
  such as the P language. Not yet surveyed.
- **Endpoint APIs generated from a protocol,** such as Hu and Yoshida's
  endpoint API generation (FASE 2016), which offers a callback for each branch
  state and which the survey covers.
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

- **A behavior's signature.** What a behavior receives on entering a state,
  such as the message that led there and the conversation's context, and how a
  deciding behavior returns its message.
- **The conversation's context.** How behaviors of one conversation share
  state, and how that context begins and ends with the conversation.
- **Meta-actions in code.** How application code holds and uses open, cancel,
  and close, from a behavior or from outside one.
- **When a behavior fails or its conversation is dropped.** What the peer sees
  when a behavior fails, or when application code drops a conversation the
  protocol does not let it cancel.

## How the work proceeds

As for the protocol layer: the mechanism is designed to reach these outcomes,
each design choice names the outcomes it serves and the prior art it builds
on, the demonstrations are written first, and a change to an outcome is made
here.
