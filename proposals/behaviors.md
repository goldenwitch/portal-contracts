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

- **Behaviors** carry the protocol into the world. A behavior is code the
  developer writes, which executes a change in the world, such as printing
  output, writing part of a file, or showing a frame, because a conversation
  received a message or ended. It is started and forgotten: the protocol never
  waits for it, and never learns how it went.
- **Sources** carry the world into the protocol. A source supplies this side's
  next message from the world, such as a program's output, a frame of the
  screen, or a keypress, when the protocol asks it for one.

Both are disjoint from the state machine. The protocol layer decides each
transition and checks each message a source supplies; behaviors and sources
cannot change the machine or make it move other than through those checks.

Where the effects of behaviors must happen in an order, or must be put
together, that order lives with the developer and the protocol, such as in a
message that carries its offset in a file. The library starts behaviors in the
order of the journal, and promises nothing about the order they finish in.

The protocols of [the protocol layer's proposal](contracts.md#what-it-is-for),
remote control and remote screen, are written as behaviors and sources on this
layer.

## What it builds on

The behavior layer uses only what
[the protocol layer offers it](contracts.md#what-the-protocol-layer-offers-the-behavior-layer):
a journal for each conversation of the transitions it makes, asking a source
for a message where this side moves, granting credit, and opening, cancelling,
and closing. It knows nothing of how the protocol layer reads, frames, paces,
or checks. A conversation's states are the named rules of its grammar
([*Decisions*](contracts.md#decisions)).

## The model

Because each state has one side that may send, each state is one of two kinds
for a side: this side's move, or the peer's. The bindings follow that split.

- **A behavior** is bound to a message a kind of conversation receives, or to
  one of its ends, and is started when the conversation receives that message
  or ends that way, with the message. It binds to the message rather than to
  the state the message leads to, because a state a loop returns to is entered
  again for each message on the loop: in remote control, `Run` and each
  `Stdout` that follows it lead to `running`. A behavior holds nothing shared
  with other behaviors: what it needs comes in its message, or is in the
  world.
- **A source** is bound to states of a kind of conversation where this side
  moves. It is created when the conversation enters the first of them, from
  the message that led there, or, where that is the conversation's initial
  state, from what the application gave when it opened the conversation, such
  as the command a user typed. It is asked for the next message while the
  conversation is in them and its pacing allows one; it answers with a message
  the state allows. It is dropped when the conversation leaves those states or
  ends. A source is where state that lasts across messages lives, such as the
  program whose output it reads.
- **A window** is a behavior bound to a selection over a conversation's
  journal, such as the newest `Frame`, rather than to each message, together
  with a trigger that says when the selection fires next: when its previous
  run finishes, on a timer, or after a number of entries. Entries the window
  passes over are consumed, and their credit returns, without starting
  anything. A window is local to this side: it changes which entries start
  behaviors, never what the protocol does, so it is written in the
  application and not in the contract. A window whose trigger is its previous
  run finishing is the one binding whose behavior the behavior layer watches
  finish; the protocol still waits for nothing.

The ends of a conversation are the protocol's own, finishing or failing with a
reason the protocol names, and the library's, cancelled, violation, and lost.
An end starts the behaviors bound to it and drops the conversation's source;
behaviors already started run on, since nothing recalls a behavior.

Four meta-actions carry the world into the protocol beside the messages that
sources supply, and are the application's ways to act on a conversation
outside the states it moves in:

- **open** a conversation of a kind, with what the application gives it to
  begin with, which enters its initial state;
- **grant** credit to the peer, in a conversation the protocol paces;
- **cancel** an open conversation, with a reason, where the protocol lets this
  side cancel it;
- **close** the session: open no more conversations, and let those open end.

## Examples

These are illustrations of the model, not the library's interface.

### Running a command

```text
run_command = desk:Run(argv) running
running     = output running / outcome
output      = rescue:Stdout(bytes) / rescue:Stderr(bytes)
outcome     = rescue:Exited(code) / rescue:Failed(reason)
```

| Side   | Binding  | Bound to           | What it does                                  |
| ------ | -------- | ------------------ | --------------------------------------------- |
| desk   | source   | `run_command`      | supplies `Run` with the command the user gave |
| rescue | source   | `running`          | created from `Run`: runs it, supplies output  |
| desk   | behavior | `Stdout`, `Stderr` | prints the bytes                              |
| desk   | behavior | `Exited`, `Failed` | shows how the program ended                   |

The rescue side's source starts the program when it is created, and supplies
`Stdout` and `Stderr` from its pipes and `Exited` when it exits. A program
that cannot start becomes `Failed` from the same source. When the desk
cancels, the rescue side's source is dropped, and dropping it stops the
program. The two `Stdout` messages of a run are printed by two behaviors,
which may finish in either order. A desk that needs its output in order puts
that order in the protocol, as the shell below does for keystrokes: it paces
`running` with one message of credit, which it grants when a print finishes,
and the rescue side's source supplies all the output since it was last
asked.

### Working in a shell

```text
shell    = desk:Open(name, rows, cols) attached
attached = rescue:Output(bytes) attached / rescue:Exited(code)
typing   = desk:Keys(name, bytes) typing / desk:Resize(name, rows, cols) typing
         / desk:Done
```

Output and input are two conversations, since in `attached` only the rescue
side may send, and neither depends on the other's state: they meet in the
world, at a terminal both name. The rescue side's source for `attached` is
created from `Open`: it starts a shell on a terminal registered under the
name, and supplies its output. The rescue side's behaviors for `Keys` and
`Resize` write to the terminal of that name, as any program on the machine
could. Keystrokes have to reach the terminal in order, and that order lives in
the protocol: `typing` is paced with one message of credit, which the rescue
side grants when a write completes. The desk's source is asked for keys only
then, and supplies everything typed since it was last asked, so keys that
arrive quickly travel together rather than waiting on each other.

### Sharing a screen

```text
screen  = viewer:Watch(width, height) showing
showing = sharer:Frame(image) showing / sharer:Stopped
input   = viewer:Key(code) input / viewer:Click(x, y) input / viewer:Done
```

The viewer can keep its screen current in two ways. In the first, `Frame` is
paced with one message of credit. The sharer's source for `showing` captures
the screen when it is asked, and the viewer's behavior for `Frame` paints it
and, when it finishes, grants one more credit. So the sharer is asked for a
frame when the viewer is ready for one, and each frame it sends is the screen
at that moment. In the second, `Frame` is paced with several messages of
credit, so that frames are in flight while the viewer paints, and the viewer
paints through a window: the newest `Frame`, each time its previous paint
finishes. Frames that arrive during a paint are passed over, their credit
returns, and the painter never learns how many there were. Input is its own
conversation, since in `showing` only the sharer may send: the viewer's
source supplies `Key` and `Click` from local input, and the sharer's
behaviors inject them, in order where `input` is paced as the shell's
`typing` is.

### Uploading a file

```text
upload    = desk:Offer(name, size) answer
answer    = rescue:Accept receiving / rescue:Refuse(reason)
receiving = desk:Chunk(offset, bytes) receiving / desk:Finish(hash) verdict
verdict   = rescue:Ok / rescue:Corrupt
```

Each `Chunk` carries its offset, so the rescue side's behaviors each write
their chunk where it belongs, in any order. The rescue side grants credit as
writes complete, so the desk's source, which reads the file, is asked as fast
as the rescue side's disk writes. A write that fails changes nothing in the
protocol; at `verdict`, the rescue side's source checks the file against the
hash and supplies `Corrupt`.

## Outcomes

Each outcome states what holds and under which conditions, and comes with the
demonstration that shows it. An outcome is met when its demonstration passes.

### Bound to the protocol's points

Behaviors attach to the messages a kind of conversation receives and to its
ends, and are started when the conversation receives or reaches them. Sources
attach to the states where this side moves, and are asked for a message
there.

*Shown by:* the examples above, written as behaviors, sources, and the
meta-actions, and run end to end; in the first, the behavior bound to
`Stdout` is started once for each `Stdout` received, and the rescue side's
source starts the program once.

### Fired and forgotten

The behavior layer starts the behaviors bound to an entry in the order of the
journal, and does not wait for them, except where a window's trigger is its
previous run finishing. A behavior that is slow, never returns, or fails,
changes nothing in the protocol: the library goes on reading, its
conversation goes on, and so do the others. What a behavior's failure means
for the protocol is for the developer to express, through a source or a
meta-action, as for any other change in the world.

*Shown by:* a behavior that never returns, and one that fails, leave their
conversations to reach the ends they would have reached otherwise; in the
upload, a write that fails leads the rescue side's source to supply
`Corrupt`.

### Asked, not pushed

The protocol layer asks a source for a message when its conversation is in a
state where this side moves and its pacing allows a message, and not before.
So a source never runs ahead of its peer, and on this side, at most one
message per conversation waits to be sent.

*Shown by:* a source for a paced conversation, whose peer grants credit
slowly, is asked once for each message the credit allows; in the screen
example, the sharer's source is asked for a frame each time the viewer grants
credit, and frames it never supplied are never queued.

### Paced by the world

Where the protocol paces a conversation, the application can grant credit
itself, so that the peer's pace follows what the application has done in the
world. Unless it does, the library grants credit as it starts behaviors.

*Shown by:* in the upload, a receiver whose writes are slow paces its sender
to the speed of the writes; the same receiver, leaving credit to the library,
is sent chunks as fast as it starts behaviors.

### Windows

A behavior can be bound to a window over its conversation's journal: a
selection, such as the newest entry for a message, and a trigger, such as its
previous run finishing. The window starts its behavior with what the selection
holds when the trigger fires, and consumes the entries it passes over, which
returns their credit. The protocol layer journals each message either way, so
both sides' positions are the same with a window as without one.

*Shown by:* the screen example with several messages of credit, whose viewer
paints slower than its sharer sends: the viewer paints the newest frame each
time a paint finishes, paints never overlap, and the sharer, its credit
returned for the frames passed over, is not held back by them; the same
viewer bound to each `Frame` instead starts a paint for each.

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

A source that is slow delays its own conversation, and the library goes on
reading, and other conversations go on, while it waits. A source that fails,
that cannot supply a message, or that is dropped while its conversation is in
its states, such as by a task cancelled while it awaits, ends its
conversation, and no other; where the protocol lets this side cancel, the
peer sees a cancellation.

*Shown by:* a source that never answers holds back its own conversation, while
others proceed and the member keeps reading; a source that fails ends its
conversation and no other; a source dropped mid-conversation, including by a
task cancelled while it awaits, reaches the peer as a cancellation.

### Every end has a place

Each way a conversation ends, the library's ends included, is a point a
behavior can be bound to, so an application acts on a cancellation, a
violation, or a lost peer where it acts on a finish.

*Shown by:* behaviors bound to each end are started when their conversations
end that way, in each of the demonstrations of
[the protocol layer's foundation](contracts.md#foundation-locally-bounded-to-an-agreed-upon-state-machine).

### Typed

Opted into by an application, for the bindings it makes. Behaviors receive
values of the application language's own types, sources supply them, and a
mismatch between those types and the contract is reported when they are bound,
before the session carries a message for them. An application that does not
opt in works with the contract's values directly.

*Shown by:* typed behaviors and sources whose types match the contract are
accepted and run; ones whose types do not match are refused when they are
bound; untyped behaviors receive the same messages as values.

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
  `REQUEST_N`, which *Asked, not pushed* and *Paced by the world* follow.
- **Newest-value delivery,** such as DDS `KEEP_LAST` and RSocket's `LEASE`,
  which a later one overrides. Not yet surveyed. The protocol layer's survey
  found no session-type model of it, and that a superseded message in the
  protocol is an orphan message (Deniélou and Yoshida 2013, Definition 2.4);
  a window keeps each message in the protocol, and selects among them on one
  side, so the protocol layer's results are untouched.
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
awaits, and *Isolated* makes that a cancellation the peer sees.

## Open questions

- **Signatures.** What a behavior receives, and how a source is created, asked,
  and answers.
- **Meta-actions in code.** How application code holds and uses open, grant,
  cancel, and close, from a behavior, a source, or outside both.
- **Ending without cancellation.** What the peer sees when a source fails or
  is dropped, in a conversation the protocol does not let this side cancel.
- **Other windows.** Selections that hold several entries, such as the last
  few, and windows across conversations, which would need the entries of a
  session's journals put in one order, such as by a sequence number shared
  across them ([*The journal is minimal*](contracts.md#the-journal-is-minimal)).
- **Moves with no choice.** A state where this side sends one message, such as
  the second message of a sequence, has no name of its own in the grammar,
  yet a source supplies its value there and a typed source needs to name it.

## How the work proceeds

As for the protocol layer: the mechanism is designed to reach these outcomes,
each design choice names the outcomes it serves and the prior art it builds
on, the demonstrations are written first, and a change to an outcome is made
here.
