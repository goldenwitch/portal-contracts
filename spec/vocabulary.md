# Portal Contracts vocabulary

The words these documents and the proposals use with a meaning of their own.
Each is used in that meaning alone; the rule a word names is in the section
its entry points to. Portal's words, such as *group*, *member*, and `group_key`,
are as in
[Portal's vocabulary](https://github.com/goldenwitch/portal/blob/main/spec/vocabulary.md).

The key words "MUST", "MUST NOT", "REQUIRED", "SHALL", "SHALL NOT", "SHOULD",
"SHOULD NOT", "RECOMMENDED", "NOT RECOMMENDED", "MAY", and "OPTIONAL" in these
documents are to be interpreted as described in BCP 14 (RFC 2119, RFC 8174)
when, and only when, they appear in all capitals, as shown here.

## Contracts

- **Contract**: the machines of its kinds of conversation, what it declares
  about them, and the version its author may give it, in one encoding. Each
  part other than the version has an effect ([encoding](encoding.md)).
- **Encoding**: a contract's one byte form. A contract's identity is its
  encoding ([encoding](encoding.md#what-a-contract-gives-a-session)).
- **Effect**: what a contract makes a side do: what it is allowed to send,
  what it is required to accept, when it is allowed to write, and the reading
  instructions for a value. Two contracts with different encodings have
  different effects or different versions ([encoding](encoding.md)).
- **Version**: the SemVer version a contract's author may give it. It is part
  of the contract's identity, so members whose contracts differ in version
  never meet, and versioned traffic stays apart ([encoding](encoding.md#version)).
- **Notation**: a way of writing a contract by hand, with names for its states
  and fields, which the encoding does not carry. It is not part of a contract
  ([`contracts-check`](../contracts-check/src/notation/mod.rs)).
- **Side**: one of a contract's two parties, 0 or 1. Each member of a session
  holds one. **This side** is the member following a rule, and **the peer**
  is the other ([conversations](conversations.md#sides-and-contracts)).
- **Kind** (of conversation): a named machine of the contract, with what the
  contract declares about it.
- **Message**: what a contract declares under a label: the side that sends
  it, and its fields, in order. A message is also each one sent, with a value
  for each field.
- **Label**: a message's name, which names one message across a contract.
- **Field**: a place in a message for a value: its type and its size
  ([encoding](encoding.md#fields)).
- **Value**: the bytes a message carries for one of its fields.
- **Type**: one of `bytes`, `exact`, `text`, `u64`, and `bool`. With a size,
  it says which values a field carries, and it gives their reading
  instructions.
- **Size**: a number a field declares, of bytes: the most a value that
  matches the field takes. A kind's reasons have a size of their own, the most
  bytes of text a reason takes, which can be 0.
- **Reading instructions**: how a side reads a value's bytes as what it
  stands for, a number, a truth, text, or bytes, and so how it writes what it
  sends as bytes.
- **Matches**: a value matches its field when it is one the field's type and
  size allow.
- **State**: a position of a kind's machine, numbered by its place in it.
- **Transition**: a message a state allows, and the state it leads to.
- **Sender**: the side whose messages a state allows. A state is a **sending
  state** for its sender and a **receiving state** for the other side
  ([encoding](encoding.md#states-and-transitions)).
- **Equivalent**: two states are equivalent when the same sequences of
  messages lead each to a state with no transitions. A kind is **minimal**
  when no two of its states are equivalent
  ([encoding](encoding.md#one-machine-for-each-kind)).

## Ends

- **End**: where a conversation stops: its **kind's end**, the one state no
  message leaves, or one of the **library's ends**: cancelled, violation, and
  lost. On each side that took it, a conversation enters one end and no
  position after it ([conversations](conversations.md#journals)).
- **Cancel**: to end a conversation, where the contract lets this side, with a
  **reason**: text, at most as many bytes as the contract declares, for people
  to read. It ends as
  **cancelled** on both sides where nothing crosses it
  ([conversations](conversations.md#cancellation)).
- **Violation**: the end of a conversation in which a side finds that the
  peer, or its own application, broke the contract; the side that finds it
  resets the conversation's stream ([conversations](conversations.md#violations)).
- **Abandon**: what an application does to a conversation it cannot keep to,
  which ends it as a violation this side found
  ([conversations](conversations.md#sending)).
- **Violation of the session**: a break no one conversation answers for, which
  ends every open conversation as a violation and the session
  ([conversations](conversations.md#violations-of-the-session)).
- **Lost**: the end of each conversation still open when Portal's session
  ends ([conversations](conversations.md#lost)).
- **Close**: what a side does when its application closes it: it opens no
  more conversations, says how many it opened in a `Close`, and lets those
  open end ([conversations](conversations.md#closing)). *Closing Portal's
  session* is a different act, which a side does once nothing more is owed in
  the session, or at once on a violation of the session.
- **Settle**: a conversation settles on a side when its stream is done for
  that side and neither side reset it; the peer has then taken an end of it
  ([conversations](conversations.md#settling)).

## Sessions, streams, and frames

- **Session**: the Portal session
  ([Step 12](https://github.com/goldenwitch/portal/blob/main/spec/steps/12-session.md))
  the conversations run over, with its community's `[session]` settings:
  `stream_limit`, `stream_total`, `stream_window_bytes`,
  `session_window_bytes`, and `rejoin_budget_seconds`.
- **Runtime**: the library that holds a side to these rules, for its
  **application**, the code that uses it.
- **Stream**: a Portal stream. Each conversation has a stream of its own, and
  each side a **control stream**, its stream 1, for what belongs to the
  session ([conversations](conversations.md#streams)).
- **Frame**: a length and a body on a stream: `Message`, `Opening`, `Part`,
  `Cancel`, `Credit`, `Close`, or `Fatal`
  ([conversations](conversations.md#frames)).
- **F**: a bound on the length of any frame a contract allows, its length
  included, computed from the contract by one formula so that every
  implementation has the same number; it is not the tightest such bound
  ([bounds](bounds.md#the-numbers)).
- **Unreadable**: a stream whose bytes do not read as frames
  ([conversations](conversations.md#frames)).
- **Reset**: ending a stream at once, both ways, which drops what is unread
  and unacknowledged on both sides.
- **Half**: a side's direction of a stream. A side **ends its half** when it
  will write nothing more on it ([conversations](conversations.md#ending-a-stream)).
- **Done**: Portal reports a stream done for a side once each side has ended
  its half and acknowledged the other's end, or once a reset has gone each
  way. A side's streams **arrive** as Portal gives them to it.

## Conversations

- **Conversation**: one run of a kind's machine between two members, on a
  stream of its own. Its **id** is its stream's: who opened it, and its
  number.
- **Open**: a side opens a conversation by sending its first message in an
  **opening**, the first frame of a new stream. The other side **takes** the
  conversation when it reads that opening and its kind has room, at once or
  once an opening that waits is admitted. A conversation is open on a side
  from when it opens or takes it until it ends there
  ([conversations](conversations.md#opening)).
- **Opening that waits**: an opening this side has read while it counts its
  kind at its limit, held, unread past its first frame, until the kind has
  room ([conversations](conversations.md#limits)).
- **Position**: a conversation's state, or one of the library's ends. The two
  sides' positions can differ while messages are in flight.
- **Sent**: a message is sent when the runtime accepts it from its
  application, before its frames are written. It is **received** once its
  `Part`s have brought the sum of its lengths
  ([conversations](conversations.md#sending)).
- **In progress**: a message of the peer's whose `Message` or `Opening` has
  arrived and whose `Part`s have not all arrived.
- **Journal**: a conversation's record, on one side, of each position it
  enters, in order; each record is an **entry**. The application takes the
  entries in order, and an entry taken leaves the journal
  ([conversations](conversations.md#journals)). *Take* means one of these
  two: taking a conversation, and taking an entry.
- **Counts**: a side counts a conversation against its kind's limit as
  [*Limits*](conversations.md#limits) says: from when it opens or takes it
  until it has ended there, its journal has been taken, its half has been
  ended or the stream reset, and its stream is done; and, in a kind whose
  settling the application learns of, until it has taken the news that the
  conversation settled.

## Pacing, limits, and precedence

- **Paced**: a side whose messages in a kind need credit from the peer, with
  a **credit window**: the most messages the peer may grant beyond those it
  has consumed ([conversations](conversations.md#credit)). Portal's byte
  windows are the **stream window** and the **session window**, always so
  named; a bare *window* is the behavior layer's.
- **Credit**: the number of messages a paced side may send in a conversation
  in all, a **total**. The paced side keeps its **received total**, and its
  peer its **granted total**.
- **Consume**: the peer of a paced side consumes a message of it when the
  message's entry is taken.
- **Grant**: to raise the granted total, and send it in a `Credit`.
- **Limit**: the most conversations of a kind open at once. A contract's
  limits **fit** a community when a stream for each conversation that they let a
  side open, and its control stream, are at most `stream_limit`
  ([conversations](conversations.md#limits)).
- **Precedence**: a kind takes precedence over the kinds below it, and keeps
  a **reserve** of room in the session window for them
  ([conversations](conversations.md#precedence)). A contract's precedence
  **fits** a community when every kind's reserve leaves room for a stream
  window.
- **Slot**: what the library holds bytes the peer sent for: a counted
  conversation, an opening that waits, or a control stream
  ([bounds](bounds.md#the-rule)).
- **Weight**: a message's weight is the sum of its fields' sizes
  ([bounds](bounds.md#the-numbers)).

## The behavior layer

From [the behavior proposal](../proposals/behaviors.md#the-model).

- **Binding**: a behavior, a source, or how a context is derived, that an
  application attaches to a kind. A side's **bindings** are all of them, with
  how each kind's entries are taken.
- **Runner**: the part of the behavior layer that takes each conversation's
  entries and asks its sources, as the bindings say.
- **Action**: code of the application that opens a conversation and, where
  its kind's entries go to it, takes them in order.
- **Behavior**: code bound to a message the peer sends in a kind, or to an
  end, or to settling, started when that happens. The runner takes the next
  entry without waiting for it, except in a kind taken in order; where it
  returns its message's credit, the grant waits for it to finish.
- **Source**: code bound to sending states of this side's in a kind, asked
  for a message while the conversation is in them and its pacing allows one.
- **Context**: a conversation's own data, read by every binding of the
  conversation. The library does not change it; what it holds can be a
  handle to the world, which changes as the world does.
- **Window**: a span of a conversation's journal, chosen by a **selection**,
  such as the newest entry, the last *n*, or every entry since the previous
  run, with a behavior that runs with every entry the window holds when its
  **trigger** fires: its previous run finishing, or a number of entries
  arriving.
- **Meta-action**: open, grant, cancel, or close: an application's ways to act
  on a conversation outside its sending states.
- **Taken in order**: a kind whose behaviors take each conversation's next
  entry once what the previous entry started, its behaviors and the answer of
  the source it led to, has finished.
- **Stock source**: a source the library offers: one that answers once, and
  one that answers from a list and then with a last message.
- **Typed bindings**: bindings generated from a contract, with each message's
  fields by name and of their types' forms in the application's language.
