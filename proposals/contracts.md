# Proposal: contracts

Status: agreed intentions and outcomes, grounded in prior art: the deliverable
the protocol layer is built to. The mechanism is designed to reach them, and
is judged by them; the first decisions about it are recorded under
*Decisions*.

## Purpose

A portal is a session between two members of a group, and the session carries
streams, each ordered, reliable, and independent of the others
([Step 12](https://github.com/goldenwitch/portal/blob/main/spec/steps/12-session.md)).
Contracts let those members exchange typed messages in conversations that a
protocol defines, where the protocol is one their community and their group
agreed on when they were minted, carried as
[extensions](https://github.com/goldenwitch/portal/blob/main/spec/extensions.md).
Contracts are an
[extension layer](https://github.com/goldenwitch/portal/blob/main/spec/vocabulary.md#objects),
built on what a `PortalKey` and a session expose. The contract a member runs
over a portal is the one its community's extensions carry, which the
community hash covers, so members that hold different contracts cannot find
each other ([starting on a portal](starting-on-a-portal.md) chose the
community over the group, for now).
Which of its sides the member holds is the application's choice.

The library has two layers. The protocol layer is a way to write protocols
down, a checker that judges a protocol before it is used, and a runtime that
holds both sides to it. It does not choose how a protocol paces, orders, or
ends its conversations: each protocol says that for itself. The behavior layer
is where developers connect their application to the protocol: behaviors
execute changes in the world when a conversation receives a message or ends,
and sources supply this side's messages from the world when the protocol asks
for them. The protocol layer tracks each conversation's position, and the
messages and ends it journals are the points the application connects to. This
proposal is the protocol layer; the behavior layer is
[its own proposal](behaviors.md).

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
screen needs its latest frame. Contracts let both be written down, each as
its authors intend.

## Building on prior art

Contracts are a two-party instance of session types: a protocol both sides
hold, each side's view of it, and a check that each side keeps to its view.
Where the literature has settled a question, contracts adopt its definitions
and results, and an outcome below names the result it rests on. Where the
survey found nothing, the outcome says so, and contracts owe their own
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
  4.1, 4.3: such machines are *basic*), provided the two sides' machines are
  also compatible, which two views of one machine are by construction, an
  inference. The theorems cover runs of the machines alone: what crosses a
  cancellation or a lost end, and a sender waiting on credit the application
  withholds, are outside them (*Beyond prior art*). Messages in flight then
  travel one way at a time (Stutz and Zufferey 2022, Theorem 3). These
  theorems are stated for global types written as terms; that they hold for a
  shared machine written as a graph, through the extension in an appendix of
  Deniélou and Yoshida, is an inference. A state from which both sides may
  send is where these results stop, and implementing a protocol that is an
  implementable global type does not need one (Li, Stutz, Wies, Zufferey, CAV
  2023, Corollary 5.5).
- **Signals the other side may send from any state stay outside the
  conversation machine.** Cancellation in the calculi the survey read is a
  marker the other side's next action meets, not a message in the protocol
  (Mostrous and Vasconcelos, Affine Sessions; Lagaillardie, Neykova, Yoshida,
  ECOOP 2022); that this holds of cancellation generally is the survey's
  inference. Credit, cancellation, and failure reasons are of this kind.
  Putting them in a connection-level layer beside the conversations is the
  survey's recommendation, an inference rather than a result, with invariants
  taken from the specifications that define them: credit that each grant
  raises and that is settled on cancellation (RFC 9000 §4), and cumulative
  demand (RSocket `REQUEST_N`; Reactive Streams).
- **End reachability is CFSM liveness.** "An end can be reached from each
  state" is the liveness of Deniélou and Yoshida's Definition 2.4, and for
  processes it is equivalent to fair termination (Padovani and Zavattaro,
  ECOOP 2025, Theorem 4). That checking it on the shared machine gives it for
  the two running sides, through Deniélou and Yoshida's Theorem 4.1, is an
  inference: no paper the survey read states the check as a theorem. It is
  checked on the machine without the library's *lost* end, which is reachable
  from each state and would make the check pass for any machine.
- **Lost is declared, not observed.** A delayed message cannot be told from a
  lost one, so the end of a connection is decided by a timeout policy (Le Brun
  and Dardha, MAGπ, ESOP 2023), and a side that reaches lost cannot know
  whether its last message was acted on (Adameit, Peters, Nestmann: the sender
  on an unreliable link "may never know about the failure"). That lost
  corresponds to the crash branches of crash-stop session types (Barwell, Hou,
  Yoshida, Zhou, LMCS 2025) is an inference; their failure detector is
  perfect, where lost is declared.
- **A violation ends the conversation.** A monitor that drops a bad message
  and keeps waiting gives safety (Bocchi et al., TCS 2017) but, the survey
  infers, lets a hostile peer stall the honest side; one that turns the
  violation into a signal ends it (van den Heuvel, Pérez, Dobre 2023).
  Contracts take the second.
- **Machines are finite.** Each result above is about finite state machines.
  Letting values index a protocol's structure, such as a loop counted by a
  number a message carries, makes the equality of two protocols undecidable
  (Das and Pfenning, CONCUR 2020, Theorem 14), so a message's values do not
  shape the machine.
- **One machine for each set of conversations.** Among deterministic finite
  machines, the one with the fewest states that accepts a set of sequences is
  unique up to the names of its states (Nerode 1958), and is computed in
  O(n log n) (Hopcroft 1971). This is classical automata theory, outside the
  survey. That a kind's effect is fixed by the sequences of messages its
  conversations may carry, so that minimal machines, with states numbered by
  their structure, give one form for each effect, is an inference: two
  positions with the same future differ only in how they were reached, which
  the messages in the journal carry.
- **Message bounds are computable.** The most messages one direction can hold
  follows from the protocol in polynomial time, for peers that follow it
  (Deniélou and Yoshida, CONCUR 2010, Definitions 3.2, 3.4, 3.5); it is
  infinite for a loop that never changes direction, which the library bounds
  instead by reading a conversation only as what it was sent is taken (*Beyond
  prior art*). A bound that sizes memory has to hold for each schedule, not
  for some good one; the literature makes that distinction for
  k-synchronisability (Di Giusto, Laversa, Lozes 2020, Remark 1; Bollig et al.
  2021), and contracts apply it here.
- **Agreement is equality.** Both sides hold the same contract, since their
  community hash covers it, and two contracts are the same if and only if their
  canonical forms are. Where one protocol is checked against another,
  synchronous subtyping is decidable in O(n²) and precise for safety
  (Udomsrirungruang and Yoshida; Ghilezan et al. 2019), and fair subtyping
  keeps liveness (Ciccone and Padovani 2022); asynchronous subtyping is
  undecidable even for two parties, and contracts do not use it.
- **Safety composes; liveness is checked on the whole.** Conversations that
  are each safe are safe together, but conversations that each make progress
  can deadlock together (Coppo, Dezani-Ciancaglini, Yoshida, Padovani, MSCS
  2016), and lock-freedom does not compose even where deadlock-freedom does
  (Barbanera, Lanese, Tuosto, ICE 2022, Theorem 5.1, Example 5.4).
- **Streams outlive their paths.** Portal's session carries each of its
  streams, in order, across tunnels without loss or repetition within its
  `rejoin_budget_seconds` (Step 12). Each conversation travels on a stream of
  its own, so each sees one ordered channel in each direction, the setting the
  results above assume. A path that breaks and is found again within that
  budget is invisible to them: each side keeps what its peer has not
  acknowledged and sends it again on the next tunnel. What conversations see
  is the session ending. This rests on Portal, not on the literature, in which
  the survey found no theory of resumption.

## Two parts

This proposal is the protocol layer, and its outcomes come in two parts:

- **A. What a protocol can say.** The choices a contract can express, so that
  each protocol makes its own.
- **B. What the library holds to.** One foundation that holds for any contract
  the library accepts, and guarantees that a protocol or a community opts
  into.

The behavior layer has its own proposal, [behaviors](behaviors.md).

The library accepts a contract that is in canonical form, whose state
machines each meet the conditions in the foundation, and that passes *Fit*
where its community has a ceiling.

The design problem lies between the two parts. The more a contract can say,
the harder it is to keep B true for each thing it says. Prior art draws much
of that line: part A is shaped so that what a contract says stays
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
and the state each leads to, and its end, the state no message leaves. Each
state that is not the end has one side that may send, and the messages leaving
a state have distinct labels. A conversation is opened by sending its first
message, so the sender of its initial state is the side that opens
it. A protocol that fails a conversation says so with a message of its own,
after which the conversation ends.

*Shown by:* a one-way conversation, which ends for its sender once the
message is sent and for its receiver once it arrives; and a request whose
answer is acknowledged, so that both sides end knowing the outcome. A machine
with a state from which both sides may send is refused when the contract is
checked.

### Cancellation

A protocol can say, for each kind of conversation, which sides may cancel it.
A cancellation is a signal beside the conversation, not a message of its
machine: it ends the conversation on the other side when it arrives, whatever
that side was about to send. It carries a reason, and
a protocol can distinguish a request its peer did not act on from one its
peer may have acted on, as RSocket's `REJECTED` and `CANCELED` do.

A side can cancel while it is part-way through sending a large message: the
cancellation follows the part sent, and the other side discards that part.

*Shown by:* a conversation either side may cancel and one neither may; an
attempt to cancel the second is refused before anything is sent, and a
cancellation of the first reaches the other side with its reason, including
when the other side was about to send, and when this side was part-way
through sending a large message.

### Pacing

A protocol can say, for each kind of conversation, whether the receiver paces
the sender with credit, and the most messages the receiver may grant beyond
those it has consumed, which is at least one. Credit counts messages, is
cumulative as RSocket's `REQUEST_N` is, is granted by the receiver, rises with
each grant, and is settled when the conversation ends, as in RFC 9000 §4.

*Shown by:* a conversation whose sender may be one message ahead, and one
whose sender may be many ahead; in each, the sender stays within the credit
granted.

### Precedence

A protocol can say which kinds of conversation take precedence over which.
Each conversation travels on a stream of its own, so a message of one
conversation does not wait behind another's bytes on the way, and Portal
shares the session among its streams. What the conversations still share is
how much a side may hold unacknowledged across its streams, the community's
`session_window_bytes`: a backlog that fills it, in a conversation whose
receiver has not read what it was sent, makes every conversation's messages
wait for room. Precedence keeps room for the kinds that take precedence: the
kinds below them may fill the session window only up to what leaves each conversation
of the kinds above a stream window, `stream_window_bytes`. So a backlog in
kinds below does not make the kinds above wait for room. This needs room for
them that fits within the session window, counted from their limits; a contract whose
precedence does not fit its community is reported, naming the kinds, and is
not run in it, since the kinds below would wait for room that cannot be left.
Precedence has no cycles, and kinds at one level share what is left.
Precedence holds back only what credit allows: a message past the peer's
credit is refused, whatever its kind's precedence.

*Shown by:* a protocol whose small messages take precedence over its bulk
transfers, and one whose kinds share one level; in the first, while transfers
whose receiver reads nothing fill the session window, a small message is still sent;
in the second, the same backlog makes every conversation wait for room.

### Sizes and limits

A protocol says what each value it carries is, and so how it is read, how
large it may be, and how many conversations of each kind may be open at once.
It cannot leave a size or a limit open:
together they bound what the library holds for a member (*Foundation*). Each
side counts a conversation against its kind's limit until it has taken what
was sent in it and its stream is done
([spec](../spec/conversations.md#limits)), and an opening past that count
waits on its stream until one has been let go, so a member holds at most the
limit of them unread, including while the peer keeps opening and ending
conversations. Each conversation a side opens holds a stream of its own while
it counts, so the limits, with the control stream, fit within the community's
`stream_limit`; a contract whose limits need more is reported, with the
numbers, and is not run in it, since an opening would wait for a stream and
hold back the openings after it.

A size is the most a value may take, not what it usually takes: a value past
it is refused when sent, and a conversation whose side cannot send the value
it has can only be cancelled or abandoned. Sizes are set past what the world
gives, such as a path's at `PATH_MAX`; the bound grows with them, and is
computed and checked before the session.

*Shown by:* two protocols with different sizes and limits; each side keeps to
them, and the bound the foundation computes follows from them.

### Ceilings

A community contract can say what the group contracts in its community may
say, and which guarantees of part B they must hold: the machines, pacing,
precedence, and limits they may choose from, and how much a protocol may ask
the library to hold for a member. What a ceiling says stays within properties
the library can decide.

*Shown by:* group contracts in one community, within and past its ceiling;
see *Fit*.

For now the community carries the contract itself, and no group carries one
([starting on a portal](starting-on-a-portal.md)), so there is no group
contract for a ceiling to bound: ceilings wait until groups carry contracts.

## B. What the library holds to

The demonstrations in this part run across the protocols of part A, and
against a peer written to break the contract.

### Foundation: locally bounded to an agreed-upon state machine

Each conversation follows a state machine its protocol defines, fixed when the
community and group were minted, so both members hold the same one. A contract
has one canonical form, and two contracts with different canonical forms have
different effects: they differ in what a side is allowed to send, what it is
required to accept, or when it is allowed to write. So a contract holds only
what has an effect. Its kinds of conversation and its messages are named,
since their names cross the wire and behaviors bind to them; its states are
numbered by their place in its machines, and its fields and sides carry no
names ([*Decisions*](#contracts-are-their-machines-in-one-encoding)).

Each machine has a finite set of states, numbered in the contract, and a
conversation's position is one of them or one of the library's ends. A
peer's message moves a conversation from one state to another, and the
values a message carries do not decide which states exist.
So the states a conversation can be in are bounded, and known from the
contract alone.

What the library holds for a member is bounded by what the contract declares,
independent of what the peer sends and of how fast the application takes what
it is given, and the bound is known before the session starts. Every value
has a largest size and every kind of conversation a limit. The library holds a
peer's bytes only for a conversation it counts against its kind's limit, or
for an opening that waits for that count to fall, of which there are at most
as many as the community lets the peer hold streams open. It reads a
conversation's stream only while nothing the peer sent in it waits to be
taken, so each conversation holds at most one of the peer's messages, or one
reason for cancelling, and the frame being read. From the contract and its
community's `[session]` settings, a member computes before the session the
largest message it can receive, the most conversations the library holds,
and the most of the peer's bytes the library holds. What the application has
taken is the application's, and the library does not wait on a behavior; what
Portal holds for the session's streams is Portal's.

Each side tracks its own position in that machine from what it has itself sent
and received, and the two positions may differ while messages are in flight.
Because each state has one side that may send and distinct labels, the two
sides cannot reach a deadlock, an orphan message, or a message their position
does not expect, in runs without cancellation or lost (Deniélou and Yoshida
2013). Neither side sends or accepts a message its position does not allow,
and a side that receives one detects it from its own position, without the
peer's help, and ends the conversation with a violation that both sides learn
of where the session still carries it. A break that no one conversation
answers for, such as a frame the session's control stream cannot read, ends
the session: each open conversation ends as a violation. What the two sides
agree on is fixed by the contracts before the session; nothing more is agreed
during it.

The library accepts a machine only if an end can be reached from each of its
states, checked without *lost*. It adds lost to each machine, reachable from
each state that is not an end, for when the session ends, as Portal declares
once the peer has been gone for its community's `rejoin_budget_seconds`:
neither side can then know whether the other acted on what it last sent, and
lost says so rather than guessing. Before a conversation ends as lost, a side
takes the whole messages it holds. So on each side, each conversation ends
once, at an end its machine defines, as cancelled, as a violation, or as lost.
Reaching an end is possible from each state, and a conversation that keeps
choosing to continue may continue; a protocol that needs its conversations to
end writes machines without cycles. A member that closes starts no new
conversations and lets those open on its side end.

The runtime carries what the contract says: its cancellation, pacing, and
precedence. Within a conversation, messages arrive in the order they were
sent.

*Shown by:*

- two members holding different contracts do not exchange messages;
- a contract not in canonical form is not accepted: one with a machine that is
  not minimal, states out of their order, precedence that is not reduced, or a
  state or message that is never reached;
- each demonstration of part A measures the behavior its contract says, and
  finds it;
- for each protocol of part A, the bound is computed before the session, and
  the peer written to break the contract, sending as fast as it can while the
  application takes nothing, does not take the library past it;
- each way the peer written to break the contract breaks it is detected by
  the member it sends to, which ends the conversation, or the session for a
  break no one conversation answers for;
- a machine with a state from which no end can be reached, checked without
  lost, is not accepted, and neither is one with a transition to a state it
  does not have;
- across the demonstrations, each conversation reaches one end on each side
  that took it,
  including when a behavior or a source fails, when the peer cancels, and
  when the session ends; after both sides close and the conversations open
  then reach their ends, no conversation is open on either side. When the
  demonstration severs the path and the session finds its peer again within
  its budget, the conversations in flight continue to the ends they would
  have reached otherwise.

### Opt-in guarantees

A guarantee in this section holds where it is opted into, and the library
reports, for each contract, which of them it holds and, for each it does not,
why.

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

A contract is composed of its kinds of conversation, which share one session
and one member's memory. The foundation's safety, no deadlock within a
conversation and no message a position does not expect, holds for a contract
when each of its parts holds it. A guarantee about bounds is checked on the
contract as a whole, including how its conversations share credit and the
session window, since parts that each hold it may not hold it together. A
guarantee a contract does not hold is reported with the part, or the
interaction between parts, that keeps it from holding.

Within the protocol layer, conversations delay one another, and none waits on
another's state. Each conversation has a stream of its own, so a message that
may be sent waits for room in the session window, which *Precedence* shares,
and not behind another conversation's bytes; an opening is refused, or waits,
while its kind is at its limit, by *Sizes and limits*, before the conversation
exists. The results under *One sender per state* are stated for asynchronous
machines, in which a send can be taken late and a message can stay in flight,
so such a delay is a schedule they cover; they then hold for each
conversation, provided it sees an ordered channel of messages in each
direction and each message that may be sent is sent once there is room. That
these two are enough is an inference. The first rests on Portal's streams and
on contracts' framing of messages on them, which is an argument contracts owe
(*Beyond prior art*); the second holds while the receiving side's application
takes what it is sent. A sender waiting on credit the application withholds is
the exception that section names, and so is a backlog the receiving
application does not read.

Beyond these, conversations wait on one another through the application, in
what its sources wait for in the world, which the protocol layer does not see,
so the protocol layer promises no progress across conversations; parts that
each make progress can still deadlock together when the application waits
across them (Coppo et al.).

*Shown by:* a contract whose parts are each within a ceiling's bound on
memory, but together are past it, is reported as past it.

## What the protocol layer offers the behavior layer

The [behavior layer](behaviors.md) connects application code to
conversations, and builds on this from the protocol layer:

- **A journal for each conversation.** Each time a conversation enters a state
  of this side's machine, the protocol layer appends an entry to its journal:
  the state, and the message that led there. Entries come in the order the
  machine passes through its states, once for each state entered. The
  library's ends, cancelled, violation, and lost, are entries, as the
  protocol's states are.
  The behavior layer takes each entry as its bindings say: when it starts the
  behaviors bound to it, not waiting for them, or, in a kind taken in order,
  once the previous entry's behaviors have finished, or when the action that
  opened the conversation receives it ([behaviors](behaviors.md#fired-and-forgotten)).
- **Asking for messages.** In a sending state of this side, once the
  protocol's pacing allows a message, the protocol layer asks the behavior
  layer's source for the next one. It checks that the state allows the
  message, sends it, and journals the transition.
- **Granting credit.** Where the protocol paces a conversation this side
  receives, the behavior layer grants the peer credit. Unless the application
  grants it itself, the library grants it as entries are consumed.
- **Opening, cancelling, and closing.** The behavior layer can open a
  conversation of a kind, with what the application gives it to begin with,
  cancel an open conversation with a reason where the
  protocol lets this side cancel it, and close the session.

The protocol layer goes on reading while application code runs, so how long
that code takes does not hold back the session. A journal holds the entries
the behavior layer has yet to take, with pacing or without it. Where entries
are taken as their behaviors start, the peer is not held back by how far the
application's behaviors have got: what those behaviors cost is the
application's, and the protocol layer does not depend on them. Where the
application takes them in order, or awaits them, the peer waits in its stream
window and its credit, as the application chooses. An
application that grants credit itself, such as when a write it started
completes, makes the peer's pace follow what it has done in the world. The
protocol layer journals each message it receives; an application that wants
the newest of a run of messages, such as a viewer's frames, selects it from
the journal in the behavior layer, through a window.

## Decisions

These are the first decisions about the mechanism, each with the outcomes it
serves.

### Contracts are their machines, in one encoding

A contract is the machine of each of its kinds of conversation and what it
declares about them, in one encoding, with a version its author may give it.
Every other part has an effect: two contracts with different encodings differ
in what a side is allowed to send, what it is required to accept, when it is
allowed to write, the reading instructions for a value, or their versions. How a
contract is produced, such as from a grammar or from code, is a tool's,
outside the contract.

- **Machines.** Each kind is a deterministic finite machine: its states, and
  for each state the messages it allows, each with the state it leads to. The
  side that may send in a state is the side of the messages it allows, and
  they all belong to one side. A state allows each label at most once. So each
  state has one sender and distinct labels, and *Machines are finite* holds by
  construction.
- **One end.** A state no message leaves is the kind's end, and a kind has
  one, since every end has the same future. An end can be reached from each
  state; this is the end-reachability check, made on the machine without the
  library's ends.
- **Minimal.** No two states of a kind have the same future: the same
  sequences of messages from them to the end. The conversations of a kind then
  have exactly one machine (*One machine for each set of conversations*).
- **Numbered by structure.** States carry no names. The initial state is 0,
  and the others are numbered in the order a breadth-first walk from it meets
  them, following each state's messages in the order of their labels' bytes.
  The journal reports states by these numbers, and sources bind to them.
- **Only names that cross the wire.** A conversation's stream carries its
  kind's name and its messages' labels, and those are the contract's names.
  A label names one message in the whole contract, with the side that sends
  it and its fields, wherever it appears. Values travel by position, so a
  message's fields are their types and sizes, in order. A contract has two sides: side
  0, which sends the message whose label comes first, and side 1, which may
  send nothing. A member holds a side by its number.
- **Fields carry types.** Each field has a type, which says which values it
  carries and gives their reading instructions, so that two sides, in
  whatever languages, read a value alike; `group_key` covering the encoding
  holds both sides to the same types. A value of the peer's that does not
  match its field is a violation, and one this side's application gives is
  refused ([spec](../spec/encoding.md#fields)).
- **Declarations as their effect.** Every field has a size and every kind a
  limit, since together they bound what the library holds (*Foundation*).
  Cancellation, pacing, and limits are as declared. Precedence is held as
  its transitive reduction, since a kind takes precedence over every kind it
  reaches through a chain.
- **Nothing unreached.** Each state can be reached from the initial state, and
  each message is allowed by some state.
- **Accepted only in canonical form.** A reader checks each of these, and
  refuses an encoding that breaks one rather than correcting it, so each
  contract has one encoding and each encoding one contract.

*Serves:* *State machines*, the foundation, and the behavior layer's *Bound to
the protocol's points* and *Typed*.

### The journal is minimal

Each conversation has a journal of its own, and an entry is the state entered
and the message that led there. One conversation's entries then do not wait
behind another's, and entries of different conversations are not put in one
order. A protocol adds no entries of its own and selects none: selecting among
a conversation's entries, such as its newest, is the application's, through
the behavior layer's windows.

*Serves:* the interface the behavior layer builds on, and the behavior layer's
*Fired and forgotten* and *Isolated*.

### Each conversation is a Portal stream

A conversation travels on a stream of Portal's session, opened by the side
that opens the conversation, and its id is the stream's. Portal carries each
stream in order and resumes it after a rejoin, so what contracts add is the
framing of one conversation's messages on each stream. The rules are the
specification's ([conversations](../spec/conversations.md)); these are the
decisions they rest on:

- **A stream for each conversation,** so that no conversation's messages wait
  behind another's bytes on the way.
- **The first frame names the kind** and carries the first message, so that
  opening a conversation takes no frame of its own.
- **Messages travel in parts,** so that a cancellation, or a grant of credit,
  can follow part of a message.
- **Cancellation and credit are frames on the conversation's stream,** beside
  its messages and outside its machine (*Signals the other side may send from
  any state stay outside the conversation machine*).
- **A violation resets the conversation's stream,** which Portal carries to
  the peer without the conversation's help.
- **A side reads a stream only as its journal is taken,** so that the peer's
  bytes wait in Portal's stream window, not in the library (*Foundation*).
- **A conversation counts against its kind's limit until the library lets it
  go** and Portal reports its stream done for that side, on each side. A reset makes a
  stream done at once, so counting to done alone would let a peer that answers
  and resets keep answers held past the limit. Counting to done on both sides
  lets each learn that the conversation *settled*: its stream ended without a
  reset, so the peer took the conversation's end.
- **Precedence keeps room in the session window,** counted from the limits
  of the kinds above, because the session window is what conversations on separate
  streams still share.
- **Each side has a control stream,** its stream 1, for what belongs to the
  session: its close, and a violation of the session.
- **A close counts the conversations its side opened,** since streams are not
  ordered with one another.
- **Lost is Portal's session ending,** as Portal declares it, because a
  delayed message cannot be told from a lost one (*Lost is declared, not
  observed*).

*Serves:* the foundation, *Cancellation*, *Pacing*, *Precedence*, and *Sizes
and limits*.

## Beyond prior art

These outcomes go past what the survey found in the literature. Each needs
its own correctness argument, made with the rigor the session-type literature
had to learn: invariants stated over both sides' positions and the messages
in flight, and checks that cannot pass for every machine.

- **Message frames on a Portal stream.** Each result above assumes one
  ordered channel of messages per direction. Each conversation has a Portal
  stream of its own; that its frames, fragmented, give it an ordered channel
  of messages, and that a cancellation after part of a message leaves each
  side at a position its machine allows, is an argument of contracts' own.
- **The connection-level layer.** Credit and cancellation with reasons have
  specifications (RFC 9000, RSocket), and the survey found no session-type
  theory of them; their
  interaction with the conversations' machines needs its own invariants.
- **Precedence as reserved room.** The prior art the survey found treats
  precedence as advice (RFC 9218); *Precedence* promises that the kinds that
  take precedence do not wait for room in the session window that a backlog
  of the kinds below holds.
- **Bounds by declaration, in bytes.** The literature the survey read bounds
  messages for peers that follow the protocol, and gives no bound for a loop
  that never changes direction; the foundation bounds what the library holds
  in bytes, against a peer that does not follow the contract, from declared
  sizes and limits and from reading a conversation only as its journal is
  taken.
- **Cancellation and lost across messages in flight.** A cancellation can
  cross a message, and the two sides can then record different ends; what
  each side does with messages that arrive after its end is the library's
  own.
- **A ceiling with obligations.** The literature the survey read constrains
  the shape of a sub-protocol; a ceiling here also requires guarantees.

## How the work proceeds

- The mechanism is designed to reach these outcomes. Each design choice names
  the outcomes it serves, the prior art it builds on, and which choices of
  part A it makes expressible.
- The demonstrations are written first. They change when this document does.
- When an outcome is hard to reach, the difficulty, the options, and what each
  would cost come back for a decision, and a change to an outcome is made
  here.
- Protocols such as the two above are built in their own projects, against
  the library's published interface.
