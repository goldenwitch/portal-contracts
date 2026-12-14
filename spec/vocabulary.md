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

- **Contract**: the machines of its kinds of conversation and what it declares
  about them, in one encoding, holding nothing that has no effect
  ([encoding](encoding.md)).
- **Encoding**: a contract's one byte form. A contract's identity is its
  encoding ([encoding](encoding.md#what-a-contract-gives-a-session)).
- **Effect**: what a contract makes a side do: what it is allowed to send,
  what it is required to accept, when it is allowed to write, and the reading
  instructions for a value. Two contracts with different encodings have
  different effects ([encoding](encoding.md)).
- **Notation**: a way of writing a contract by hand, with names for its states
  and fields, which the encoding does not carry. It is not part of a contract
  ([`contracts-check`](../contracts-check/src/notation/mod.rs)).
- **Side**: one of a contract's two parties, 0 or 1. Each member of a session
  holds one. **This side** is the member following a rule, and **the peer**
  is the other ([conversations](conversations.md#sides-and-contracts)).
- **Kind** (of conversation): a named machine of the contract, with what the
  contract declares about it.
- **Message**: a label, the side that sends it, and its fields, in order.
- **Label**: a message's name, which names one message across a contract.
- **Field**: a place for a value in a message: its type and its size
  ([encoding](encoding.md#fields)).
- **Type**: which values a field carries, and their reading instructions:
  `bytes`, `exact`, `text`, `u64`, or `bool`.
- **Size**: the most bytes a value that matches its field takes.
- **Reading instructions**: how a side turns a value's bytes into what the
  value is, and so how it turns a value into bytes when it sends one.
- **Matches**: a value matches its field when its bytes are one of the values
  the field's type allows.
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
  **reason** of at most the size the contract declares. It ends as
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
  more conversations, says how many it opened, and lets those open end
  ([conversations](conversations.md#closing)).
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
- **F**: the longest frame a contract allows, its length included
  ([bounds](bounds.md#the-numbers)).
- **Unreadable**: a stream whose bytes do not read as frames
  ([conversations](conversations.md#frames)).
- **Reset**: ending a stream at once, both ways, which drops what is unread
  and unacknowledged on both sides.
- **Done**: Portal reports a stream done for a side once each side has ended
  its half and acknowledged the other's end, or once a reset has gone each
  way. A side's streams **arrive** as Portal gives them to it.

## Conversations

- **Conversation**: one run of a kind's machine between two members, on a
  stream of its own. Its **id** is its stream's: who opened it, and its
  number.
- **Open**: a side opens a conversation by sending its first message in an
  **opening**, the first frame of a new stream. A conversation is open on a
  side from when it opens or takes it until it ends there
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
  enters, in order; each record is an **entry**. The application **takes**
  the entries in order, and an entry taken leaves the journal
  ([conversations](conversations.md#journals)).
- **Counts**: a side counts a conversation against its kind's limit from when
  it opens or takes it until it has ended there, its journal has been taken,
  its half has been ended or the stream reset, and its stream is done
  ([conversations](conversations.md#limits)).

## Pacing, limits, and precedence

- **Paced**: a side whose messages in a kind need credit from the peer, with
  a **window** of messages ([conversations](conversations.md#credit)).
- **Credit**: the number of messages a paced side may send in a conversation
  in all, a **total**. The paced side keeps its **received total**, and its
  peer its **granted total**.
- **Consume**: the peer of a paced side consumes a message of it when the
  message's entry is taken.
- **Grant**: to raise the granted total, and send it in a `Credit`.
- **Limit**: the most conversations of a kind open at once.
- **Precedence**: a kind takes precedence over the kinds below it, and keeps
  a **reserve** of room in the session's window for them
  ([conversations](conversations.md#precedence)). A contract's precedence
  **fits** a community when every kind's reserve leaves room for a stream's
  window.
- **Slot**: what the library holds bytes the peer sent for: a counted
  conversation, an opening that waits, or a control stream
  ([bounds](bounds.md#the-rule)).
- **Weight**: a message's weight is the sum of its fields' sizes
  ([bounds](bounds.md#the-numbers)).

## The behavior layer

From [the behavior proposal](../proposals/behaviors.md#the-model).

- **Binding**: what an application attaches to a kind: behaviors, sources, a
  context, and how the kind's entries are taken.
- **Behavior**: code bound to a message the peer sends in a kind, or to an
  end, or to settling, started when that happens and not waited for.
- **Source**: code bound to sending states of this side's in a kind, asked
  for a message while the conversation is in them and its pacing allows one.
- **Context**: a conversation's own data, which does not change, read by every
  binding of the conversation.
- **Window**: a behavior bound to a selection over a conversation's journal,
  with a trigger that says when it fires next.
- **Meta-action**: open, grant, cancel, or close: an application's ways to act
  on a conversation outside its sending states.
- **Taken in order**: a kind whose next entry is taken once what the previous
  entry started has finished.
- **Stock source**: a source the library offers: one that answers once, and
  one that answers from a list and then with a last message.
- **Typed bindings**: bindings generated from a contract, with each message's
  fields by name and of their types' forms in the application's language.
