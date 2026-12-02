# Proposal: contracts

Status: draft of intentions and outcomes, grounded in prior art. The mechanism
comes once these are agreed, and is judged by them; the first decisions about
it are recorded under *Decisions*.

## Purpose

A portal carries a byte stream between two members of a group. Contracts let
those members exchange typed messages in conversations that a protocol
defines, where the protocol is one their community and their group agreed on
when they were minted, carried as
[extensions](https://github.com/goldenwitch/portal/blob/main/spec/extensions.md).
Contracts are an
[extension layer](https://github.com/goldenwitch/portal/blob/main/spec/vocabulary.md#objects),
built on what a `PortalKey` and a session expose. A portal uses contracts when
its key carries a group contract.

The library has two layers. The protocol layer is a way to write protocols
down, a checker that judges a protocol before it is used, and a runtime that
holds both sides to it. It does not choose how a protocol paces, orders, or
ends its conversations: each protocol says that for itself. The behavior layer
is where developers connect their application to the protocol: behaviors
execute changes in the world when a conversation receives a message or ends,
and sources supply this side's messages from the world when the protocol asks
for them. The protocol manages the complexity of the conversation, and the
points it reaches are reliable places to connect the application to. This
proposal is the protocol layer; the behavior layer
is [its own proposal](behaviors.md).

## What it is for

Two protocols show the range contracts are meant to cover. Each belongs to the
project that needs it.

- **Remote control.** A member at a desk runs programs on a machine booted
  into a minimal system, watches their output while they run, works in an
  interactive session, stops a program that hangs, and moves files in both
  directions, with several of these going on at once.
- **Remote screen.** A member shows its screen to another, which sends input
  back. Frames are large, and the viewer wants the most recent one rather than
  older ones it has not yet shown. Input is small, and is expected to arrive
  while frames are in flight.

The two differ in structure, many short conversations against two long
streams, and in what they keep: a file transfer needs all of its bytes, a
screen needs its latest frame. A library meant to be general has to let both
be written down, each as its authors intend.

## Building on prior art

Contracts are a two-party instance of session types: a protocol both sides
hold, each side's view of it, and a check that each side keeps to its view.
Where the literature has settled a question, contracts adopt its definitions
and results, and an outcome below names the result it rests on. Where the
literature has nothing, the outcome says so, and contracts owe their own
argument for it. The survey behind these choices, with definitions and
theorems cited by number, is
[the full-text survey](../research/reports/multiparty-session-types-survey-2.md).

What prior art settles for contracts, and what contracts infer from it. Where
a point rests on the survey researchers' reasoning or ours rather than on a
stated result, it says so.

- **One sender per state.** Two peers that each follow their view of one
  shared state machine, where each state has one side that may send and the
  messages leaving a state have distinct labels, have no deadlocks, no orphan
  messages, and no unexpected receptions, even while messages are in flight
  and their positions differ (Deniélou and Yoshida, ICALP 2013, Theorems 3.1,
  4.1, 4.3: such machines are *basic*). Messages in flight then travel one way
  at a time (Stutz and Zufferey 2022, Theorem 3). These theorems are stated
  for global types written as terms; that they hold for a shared machine
  written as a graph, through the extension in an appendix of Deniélou and
  Yoshida the survey did not read, is an inference. A state from which both
  sides may send is where these results stop, and implementing a protocol
  that is an implementable global type never needs one (Li, Stutz, Wies,
  Zufferey, CAV 2023, Corollary 5.5).
- **Signals the other side may send from any state stay outside the
  conversation machine.** Cancellation in the calculi that model it is a
  marker the other side's next action meets, not a message in the protocol
  (Mostrous and Vasconcelos, Affine Sessions; Lagaillardie, Neykova, Yoshida,
  ECOOP 2022).
  Credit, cancellation, and failure reasons are of this kind. Putting them in
  a connection-level layer beside the conversations is the survey's
  recommendation, an inference rather than a result, with invariants taken
  from the specifications that define them: credit that only grows and is
  settled on cancellation (RFC 9000 §4), and cumulative demand (RSocket
  `REQUEST_N`; Reactive Streams).
- **End reachability is CFSM liveness.** "An end can be reached from each
  state" is the liveness of Deniélou and Yoshida's Definition 2.4, and for
  processes it is equivalent to fair termination (Padovani and Zavattaro,
  ECOOP 2025, Theorem 4). That checking it on the shared machine gives it for
  the two running sides, through Deniélou and Yoshida's Theorem 4.1, is an
  inference: no paper states the check as a theorem. It is checked on the
  machine without the library's *lost* end, which is reachable from each state
  and would make the check pass for any machine.
- **Lost is declared, not observed.** A delayed message cannot be told from a
  lost one, so the end of a connection is decided by a timeout policy (Le Brun
  and Dardha, MAGπ, ESOP 2023), and a side that reaches lost cannot know
  whether its last message was acted on (Adameit, Peters, Nestmann: the
  sender on an unreliable link "may never know about the failure"). Lost
  corresponds to the crash branches of crash-stop session types (Barwell, Hou,
  Yoshida, Zhou, LMCS 2025).
- **A violation ends the conversation.** A monitor that drops a bad message
  and keeps waiting gives safety but lets a hostile peer stall the honest side
  (Bocchi et al., TCS 2017); one that turns the violation into a signal ends
  it (van den Heuvel, Pérez, Dobre 2023). Contracts take the second.
- **Machines are finite.** Each result above is about finite state machines.
  Letting values index a protocol's structure, such as a loop counted by a
  number a message carries, makes even the equality of two protocols
  undecidable (Das and Pfenning, CONCUR 2020, Theorem 14), so a message's
  values never shape the machine.
- **Message bounds are computable.** The most messages one direction can hold
  follows from the protocol in polynomial time, for peers that follow it
  (Deniélou and Yoshida, CONCUR 2010, Corollary 3.9). A bound that sizes memory
  has to hold for each schedule, not for some good one; the literature makes
  that distinction for k-synchronisability (Di Giusto, Laversa, Lozes 2020,
  Remark 1; Bollig et al. 2021), and contracts apply it here.
- **Agreement is equality.** Both sides hold the same contract, so checking it
  is an equality of canonical forms. Where one protocol is checked against
  another, synchronous subtyping is decidable in O(n²) and precise for safety
  (Udomsrirungruang and Yoshida; Ghilezan et al. 2019), and fair subtyping
  keeps liveness (Ciccone and Padovani 2022); asynchronous subtyping is
  undecidable even for two parties, and contracts do not use it.
- **Safety composes; liveness is checked on the whole.** Conversations that
  are each safe are safe together, but conversations that each make progress
  can deadlock together (Coppo, Dezani-Ciancaglini, Yoshida, Padovani, MSCS
  2016; Barbanera, Lanese, Tuosto, ICE 2022, Example 5.4).
- **The stream outlives its paths.** Portal's session carries one ordered
  stream across tunnels without loss or repetition within its
  `rejoin_budget_seconds` (Step 12), so the conversations see one ordered
  channel, the setting the results above assume.

## Two parts

This proposal is the protocol layer, and its outcomes come in two parts:

- **A. What a protocol can say.** The choices a contract can express, so that
  each protocol makes its own.
- **B. What the library holds to.** One foundation that holds for any contract
  the library accepts, and guarantees that a protocol or a community opts
  into.

The behavior layer has its own proposal, [behaviors](behaviors.md).

The library accepts a contract that is in canonical form, whose state
machines each meet the conditions in the foundation, and that passes *Fit*.

The design problem lies between the two parts. The more a contract can say,
the harder it is to keep B true for each thing it says. Prior art draws much
of that line already: part A is shaped so that what a contract says stays
within the results above, and what goes past them is listed under *Beyond
prior art*.

Each outcome states what holds and under which conditions, and comes with the
demonstration that shows it. An outcome is met when its demonstration passes.
The demonstrations use protocols written for them, unlike either use case, so
that what they test is the library.

## A. What a protocol can say

The demonstrations in this part show contrasting choices, each running on the
same runtime, unchanged between them.

### State machines

A protocol writes each kind of conversation it has as a state machine: its
states, which side may send in each state, which messages it may send there
and the state each leads to, and which states are ends. Each state that is not
an end has one side that may send, and the messages leaving a state have
distinct labels. A protocol in which either side may begin writes a message
that decides whose turn it is. An end can be finishing, or failing with one of
the reasons the protocol names.

*Shown by:* a fire-and-forget conversation, which ends for its sender once the
message is sent and for its receiver once it arrives; and a request whose
answer is acknowledged, so that both sides end knowing the outcome. A machine
with a state from which both sides may send is refused when the contract is
checked.

### Cancellation

A protocol can say, for each kind of conversation, which sides may cancel it.
A cancellation is a signal beside the conversation, not a message of its
machine: the other side meets it at its next action. It carries a reason, and
a protocol can distinguish a request its peer did not act on from one its
peer may have acted on, as RSocket's `REJECTED` and `CANCELED` do.

*Shown by:* a conversation either side may cancel and one neither may; an
attempt to cancel the second is refused before anything is sent, and a
cancellation of the first reaches the other side with its reason, including
when the other side was about to send.

### Pacing

A protocol can say, for each kind of conversation, whether the receiver paces
the sender with credit, and the most messages the sender may be ahead of what
the receiver has taken, which is at least one. Credit counts messages, is
cumulative as RSocket's `REQUEST_N` is, is granted by the receiver, only
grows, and is settled when the conversation ends, as in RFC 9000 §4.

*Shown by:* a conversation whose sender may be one message ahead, and one
whose sender may be many ahead; in each, the sender stays within the credit
granted.

### Precedence

A protocol can say how its conversations share the stream: which may overtake
which, and how many bytes of other conversations' data a message may wait
behind once it may be sent. Large messages travel in fragments so that others
can pass between them, as RSocket fragments its payloads. Overtaking has no
cycles, and a conversation that is overtaken still gets its share of the
stream, as RFC 9218 asks of schedulers. Precedence orders what may be sent: a
message waiting for credit waits for credit first.

*Shown by:* a protocol whose small messages may overtake its bulk transfers,
and one whose conversations take turns; in the first, a small message sent
while a transfer keeps the stream full waits behind no more than the amount
the contract says, however large the transfer is.

### Supersession

A protocol can say that a message supersedes the one before it. A superseding
message leads from a state back to that same state, so consecutive messages of
its label take the receiver round the same loop. When several of them are
waiting for the receiver, it enters the state they lead to once, with the
newest, and the older ones are discarded unseen: its behavior cannot know how
many there were. Skipping identical trips round a loop leaves
the receiver at the position it would have reached, so its position stays
consistent with the sender's. A message of another label between them is kept
in order, and ends the run that is superseded.

*Shown by:* a conversation that sends a superseding message in a loop, beside
one that sends the same loop without supersession; a receiver slower than its
sender enters the state of the first with the newest message each time, and
the state of the second once per message, in order; a message of another label
sent between superseding ones arrives in its place; and a protocol that
declares supersession on a message that does not lead back to its own state is
refused when the contract is checked.

### Sizes and limits

A protocol can say how large each value it carries may be, and how many
conversations of each kind may be open at once.

*Shown by:* two protocols with different sizes and limits; each side keeps to
them, and what *Capped* computes follows from them.

### Ceilings

A community contract can say what the group contracts in its community may
say, and which guarantees of part B they must hold: the machines, pacing,
precedence, and limits they may choose from, how much a protocol may ask a
member to hold, and, for instance, that each protocol in the community is
*Capped*. What a ceiling says stays within properties the library can decide.

*Shown by:* group contracts in one community, within and past its ceiling;
see *Fit*.

## B. What the library holds to

The demonstrations in this part run across the protocols of part A, and
against a peer written to break the contract.

### Foundation: locally bounded to an agreed-upon state machine

Each conversation follows a state machine its protocol defines, fixed when
the community and group were minted, so both members hold the same one. A
contract has one canonical form, so two contracts that differ only in how they
are written are the same contract.

Each machine has a finite set of states, all named in the contract, and a
conversation's position is always one of them or one of the library's ends.
What a peer sends moves a conversation between named states and never makes a
new one, and the values a message carries never decide which states exist.
So the states a conversation can be in are bounded, and known from the
contract alone. A member's whole state, its open conversations, their queued
messages, and its outstanding credit, is finite at each moment of a session;
a bound on it known before the session starts is what *Capped* adds.

Each side tracks its own position in that machine from what it has itself
sent and received, and the two positions may differ while messages are in
flight. Because each state has one side that may send and distinct labels,
the two sides cannot reach a deadlock, an orphan message, or a message their
position does not expect (Deniélou and Yoshida 2013). Neither side sends or
accepts a message its position does not allow, and a side that receives one
detects it from its own position, without the peer's help, and ends the
conversation with a violation that both sides learn of where the stream still
carries it. What the two sides agree on is fixed by the contracts before the
session; nothing more is agreed during it.

The library accepts a machine only if an end can be reached from each of its
states, checked without *lost*. It adds lost to each machine, reachable from
each state that is not an end, for when the portal breaks or the library's
timeout declares the peer gone: neither side can then know whether the other
acted on what it last sent, and lost says so rather than guessing. So on each
side, each conversation ends once, at an end its machine defines, as
cancelled, as a violation, or as lost. Reaching an end is possible from each
state, and a conversation that keeps choosing to continue may continue; a
protocol that needs its conversations to end writes machines without cycles.
A member that closes starts no new conversations and lets those already open
on its side end.

The runtime carries what the contract says: its cancellation, pacing,
precedence, and supersession. Within a conversation, messages arrive in the
order they were sent.

*Shown by:*

- two members holding different group contracts do not exchange messages,
  and two writings of one contract have the same canonical form;
- each demonstration of part A measures the behavior its contract says, and
  finds it;
- each way the peer written to break the contract breaks it is detected by
  the member it sends to, which ends the conversation;
- a machine with a state from which no end can be reached, checked without
  lost, is not accepted, and neither is one with a transition to a state it
  does not name;
- across the demonstrations, each conversation reaches one end on each side,
  including when a behavior or a source fails, when the peer cancels, and when the portal
  breaks; after both sides close and the conversations open then reach their
  ends, no conversation is open on either side. A conversation whose machine
  lets it continue indefinitely stays open after a close until it ends; how it
  can be made to end is an open decision.

### Opt-in guarantees

A guarantee in this section holds where it is opted into, and the library
reports, for each contract, which of them it holds and, for each it does not,
why.

#### Capped

Opted into by a protocol. From a capped contract, a member can compute two
numbers before a session starts: the largest message it can receive, and the
most memory a peer can make it hold for the session, over each schedule the
contract allows. The message counts follow Deniélou and Yoshida (CONCUR
2010); the byte count weights them by the largest size of each message, which
needs each value to have a largest size. A member keeps reading its peer's
messages while its application code runs, and what the library holds, its
journals, queued messages, and credit, counts toward that memory. Behaviors
that are still running belong to the application, and their memory is outside
this bound: the application keeps it within bounds by how it grants credit.

*Shown by:* for each capped protocol of part A, the numbers are computed
before the session; the peer written to break the contract, sending as fast as
it can, does not take the member past them; a member whose behaviors are all
still running goes on reading messages. A protocol with a conversation that has no
pacing, or a value with no largest size, is reported as not capped, naming it.

#### Resilient

Opted into by a protocol, for each kind of conversation. When the portal
loses its path and finds its peer again within its `rejoin_budget_seconds`,
the resilient conversations in flight continue, without loss or repetition of
their messages, carried by Portal's session (Step 12). A conversation that is
not resilient ends as lost when the path is lost.

*Shown by:* when the demonstration severs the path, resilient conversations
continue to their ends with the same messages they would have had otherwise,
and the others end as lost.

#### Fit

Opted into by a community, through its ceiling. A group contract is checked
against its community's ceiling when the group is minted, and again when a
member loads its key, and one that says more than the ceiling allows, or does
not hold a guarantee the ceiling requires, fails that check.

*Shown by:* a group contract within its ceiling passes the check and runs; one
past it fails the check, which names the part of the ceiling it exceeds; one
missing a required guarantee fails it, naming the guarantee and why the
contract does not hold it.

### Composition

A contract is composed of its kinds of conversation, which share one stream
and one member's memory. The foundation's safety, no deadlock within a
conversation and no message a position does not expect, holds for a contract
when each of its parts holds it. A guarantee about bounds is checked on the
contract as a whole, including how its conversations share credit and the
stream, since parts that each hold it may not hold it together. A guarantee a
contract does not hold is reported with the part, or the interaction between
parts, that keeps it from holding.

Conversations wait on one another only through the application, in what its
sources wait for in the world, which the protocol layer does not see, so the
protocol layer promises no progress across conversations; parts that each make
progress can still deadlock together when the application waits across them
(Coppo et al.; Barbanera, Lanese, Tuosto).

*Shown by:* a contract composed of a capped part and a part without pacing is
reported as not capped, naming the second part; a contract whose parts are
each within a ceiling's bound on memory, but together are past it, is
reported as past it.

## What the protocol layer offers the behavior layer

The [behavior layer](behaviors.md) connects application code to
conversations, and needs only this from the protocol layer:

- **A journal for each conversation.** Each time a conversation enters a state
  of this side's machine, the protocol layer appends an entry to its journal:
  the state, and the message that led there. Entries come in the order the
  machine passes through its states, once for each state entered. The
  library's ends, cancelled, violation, and lost, are entries like any other.
  The behavior layer consumes each entry when it starts the behaviors bound to
  it, and does not wait for them.
- **Asking for moves.** In a state where this side moves, once the protocol's
  pacing allows a message, the protocol layer asks the behavior layer's source
  for the next one. It checks that the state allows the message, sends it, and
  journals the transition like any other.
- **Granting credit.** Where the protocol paces a conversation this side
  receives, the behavior layer grants the peer credit. Unless the application
  grants it itself, the library grants it as entries are consumed.
- **Opening, cancelling, and closing.** The behavior layer can open a
  conversation of a kind, cancel an open conversation with a reason where the
  protocol lets this side cancel it, and close the session.

The protocol layer goes on reading while application code runs, so how long
that code takes never holds back the stream. Entries are consumed as their
behaviors start, so a journal holds only what the behavior layer has yet to
start, and a conversation without pacing costs the library no more than one
with it; what such a conversation's behaviors cost is the application's, and
is why *Capped* reports it. An application that grants credit itself,
such as when a write it started completes, makes the peer's pace follow what
it has done in the world. Entries for a superseding message that wait to be
consumed are compacted to the newest, and the credit for each one discarded
returns then; this is how *Supersession* reaches the behavior layer.

## Decisions

These are the first decisions about the mechanism, each with the outcomes it
serves.

### Conversations are written as grammars

A protocol writes each kind of conversation as a grammar whose terminals are
messages, each with the side that sends it, and a conversation is valid when
its messages, in order, are a sentence of the grammar. The notation is that of
parsing expression grammars, with rules, sequence, alternatives, and
repetition, but its meaning is a deterministic regular grammar, not a PEG:

- **Regular.** A rule may refer to itself, or to a rule that leads back to
  it, only as the last thing it does. So the grammar describes a finite
  machine, and *Machines are finite* holds.
- **One sender per choice.** At each choice, whether between alternatives or
  between repeating and going on, the first message of each way forward is
  sent by the same side, and their labels are distinct. So the alternatives
  never overlap, their order does not matter, and each state has one side that
  may send.
- **No lookahead.** A side cannot act on messages it has not received, so the
  notation has no lookahead predicates.
- **Each choice begins a rule.** A choice is always the start of a named rule,
  so each point where a side decides has a name, and rule names are the states
  the journal reports and sources bind to.
- **Every rule can finish.** Each rule can derive a finite sentence; this is
  the end-reachability check, made on the grammar without the library's ends.

*Serves:* *State machines*, the foundation, *Supersession* (a superseding
message is a repeated message, which leads back to its own state), and the
behavior layer's *Bound to the protocol's points*.

For instance:

```text
run_command = desk:Run(argv) running
running     = output running / outcome
output      = rescue:Stdout(bytes) / rescue:Stderr(bytes)
outcome     = rescue:Exited(code) / rescue:Failed(reason)
```

### The journal is minimal

Each conversation has a journal of its own, and an entry is the state entered
and the message that led there, and nothing more. One conversation's entries
then never wait behind another's. Protocols that add their own journal
entries, or that act on windows of entries, are a later extension point,
outside this proposal. Should entries of different conversations ever need to
be put in one order, a sequence number shared across a session's journals,
increasing with each entry, would let them be interlaced; it is not added
until something needs it.

*Serves:* the interface the behavior layer builds on, and the behavior layer's
*Fired and forgotten* and *Isolated*.

## Beyond prior art

These outcomes go past what the survey found in the literature. Each needs
its own correctness argument, made with the rigor the session-type literature
had to learn: invariants stated over both sides' positions and the messages
in flight, and checks that cannot pass for every machine.

- **A framed byte stream as message channels.** Each result above assumes one
  ordered channel of messages per direction. Contracts frame several
  conversations, fragmented, on one byte stream; that each conversation still
  sees an ordered channel of messages is an argument of contracts' own.
- **The connection-level layer.** Credit and cancellation with reasons have
  specifications (RFC 9000, RSocket) but no session-type theory, and their
  interaction with the conversations' machines needs its own invariants.
- **Precedence as a bound.** Prior art treats precedence as advice (RFC 9218);
  *Precedence* promises a bound, in bytes, on how much of other conversations'
  data a message waits behind on the stream.
- **Supersession as intended.** The literature treats discarded messages as
  failures to survive; contracts discard superseded messages by design, on a
  loop, with an argument of their own that the two positions stay consistent.
- **Byte-level bounds.** The literature bounds messages; *Capped* bounds
  bytes.
- **A ceiling with obligations.** The literature constrains the shape of a
  sub-protocol; a ceiling here also requires guarantees.

## How the work proceeds

- The mechanism is designed to reach these outcomes. Each design choice names
  the outcomes it serves, the prior art it builds on, and which choices of
  part A it makes expressible.
- The demonstrations are written first. They change when this document does.
- When an outcome is hard to reach, the difficulty, the options, and what each
  would cost come back for a decision, and a change to an outcome is made
  here.
- Protocols such as the two above are built in their own projects, against
  the library's published interface. What one needs to say that part A does
  not yet let it say is added here, as an outcome of part A.
