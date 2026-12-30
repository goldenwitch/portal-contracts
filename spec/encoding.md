# Contracts and their encoding

A contract is the machine of each of its kinds of conversation and what it
declares about them, in one encoding
([*Contracts are their machines, in one encoding*](../proposals/contracts.md#contracts-are-their-machines-in-one-encoding)).
A reader MUST NOT accept a contract in another encoding, and each rule below
is a check it makes, except those that say what a side does, which are marked
as such. Each rule has one of two reasons, given with it: it keeps
the machines within the protocol layer's
[*Foundation*](../proposals/contracts.md#foundation-locally-bounded-to-an-agreed-upon-state-machine),
or it leaves each contract one encoding, so that two contracts with different
encodings have different effects: they differ in what a side is allowed to
send, what it is required to accept, when it is allowed to write, the
reading instructions for a value it sends or receives, or the version their
author gave them.

## Encoding

`U8`, `U32`, and `Text` are as in Portal's
[encoding](https://github.com/goldenwitch/portal/blob/main/spec/encoding.md).
A contract is:

```text
contract = U32(m) message{m} U32(k) kind{k} [Text(version)]

message  = Text(label) U8(side) U32(f) field{f}
field    = U8(type) U32(size)

kind     = Text(name) U32(n) state{n}
           Opt(U32(reason)) Opt(U32(reason))   ; side 0 and side 1 may cancel
           Opt(U32(credit)) Opt(U32(credit))   ; side 0 and side 1 are paced
           U32(most)                           ; the kind's limit
           U32(b) U32(below){b}                ; kinds directly below this one

state      = U32(c) transition{c}
transition = U32(message) U32(to)

Opt(x)   = U8(0) / U8(1) x
```

`x{n}` is `n` encodings of `x`, one after another, and `[x]` is `x` or no
bytes at all. A `message` in a
`transition` is an index into the contract's messages, `to` is an index into
its kind's states, and `below` is an index into the contract's kinds, each
counted from 0.

- A reader MUST consume the whole input, and MUST refuse an input that ends
  early, has bytes after the contract, or has an index out of range, a `U8`
  flag other than 0 or 1, a side other than 0 or 1, a type other than those
  of [*Fields*](#fields), or a size its type does not allow.
- A reader MUST refuse an input that breaks a rule below.

## Version

A contract's author MAY give it a version, a version as
[SemVer 2.0.0](https://semver.org/spec/v2.0.0.html) writes one. Since a
contract's identity is its encoding
([*What a contract gives a session*](#what-a-contract-gives-a-session)),
two contracts whose machines are the same and whose versions differ are
different contracts, and members holding them never meet. An author marks
with a version a change their machines do not show, such as a new meaning for
a value, or one in the frames that carry them.

- The version is the last part of the encoding, and a contract without one
  ends after its kinds. Absence is no bytes, so each contract has one
  encoding, and a contract without a version has the bytes its messages and
  kinds give it.
- A reader reads a version wherever bytes follow the kinds, and MUST refuse
  one that is not `MAJOR.MINOR.PATCH`, optionally followed by `-` and a
  pre-release, then optionally by `+` and build metadata, as SemVer 2.0.0
  defines them. A numeric part of the core or of the pre-release has no
  leading zero. SemVer gives each version one spelling under these rules, so
  each contract has one encoding.
- Build metadata is part of the encoding, so an author can separate members
  by build: two contracts whose versions differ only in their build metadata
  are different contracts, and their members never meet.

## Names

A label and a kind's name are one or more parts, joined by single dots, each
one or more bytes, each an ASCII letter, digit, or `_`. The parts before the
last are the names of the contracts, each included in the one before, that a
kind or a message came with
([notation](../docs/notation.md#including-a-contract)). Names travel on a conversation's stream
([conversations](conversations.md#frames)), which is why a contract keeps
them; it has no other names. Kinds and messages are named separately: a
kind and a message may share a name.

## Messages and sides

- Messages are in strictly ascending order of their labels, compared byte by
  byte, where a label comes before a longer label it begins. So no two
  messages share a label, and a label names one message in the contract, with
  one side and one list of fields.
- There is at least one message.
- A message's `side` is the side that sends it. Message 0, the message whose
  label comes first, is sent by side 0. A contract has two sides, 0 and 1,
  even where side 1 sends no message. Without this rule, exchanging the two
  sides would give a second encoding of one contract.
- A field is its type and its size ([*Fields*](#fields)). Values travel by
  position, so fields have no names. Every field has a size, so that every message has a largest size
  ([bounds](bounds.md)).
- Each message is the message of at least one transition. A message no
  transition uses
  would have no effect.

## Fields

A value is the bytes a message carries for one of its fields
([vocabulary](vocabulary.md)). A field's type and size say which values it
carries, and its type gives the reading instructions for them: how a side reads a value's bytes as what the value
stands for, a number, a truth, text, or bytes, and so how it writes what it
sends as bytes. Two sides, in whatever language each is written, follow the
same instructions, and so read a value alike. A value matches its field when
it is one the field's type and size allow:

| Type | Encoded as | Sizes allowed | A value that matches | Reading instructions |
| --- | --- | --- | --- | --- |
| `bytes` | 0 | 1 and up | at most `size` bytes | read the bytes as they are |
| `exact` | 1 | 1 and up | exactly `size` bytes | read the bytes as they are |
| `text` | 2 | 1 and up | at most `size` bytes of well-formed UTF-8 ([RFC 3629](https://www.rfc-editor.org/rfc/rfc3629)) | read the bytes as UTF-8, each code point as it is |
| `u64` | 3 | 8 | exactly 8 bytes | read an unsigned integer, the first byte least significant |
| `bool` | 4 | 1 | exactly 1 byte, 0 or 1 | read 0 as false and 1 as true |

- A field's size is the most bytes a value that matches it takes. A size
  of 0 is not allowed: every type would then carry only the empty value, and
  the types would differ in encoding and not in effect.
- A side reads and writes `text` byte for byte: it does not add, remove, or
  change a code point, such as a byte order mark, and does not normalize.
  Any Unicode scalar value is allowed, U+0000 among them. Whether a
  value is well-formed is decided on the whole value, not on each `Part`.
- `u64` and `exact 8` carry the same bytes and differ in their reading
  instructions, so they are two types: a number is written as `u64`, and 8
  bytes that are not a number as `exact 8`.
- A side sends only values that match their fields, and treats a value of
  the peer's that does not as a violation
  ([conversations](conversations.md#receiving)).

## Kinds

- Kinds are in strictly ascending order of their names, compared as labels
  are, and there is at least one.
- A kind has at least one state.
- A kind's states are numbered by their place in its list. A conversation of
  the kind starts in state 0.

### States and transitions

- A state's transitions are in strictly ascending order of their messages'
  indices, so a state allows a label at most once.
- A state's transitions are messages of one side, the state's sender, for
  which it is a sending state, and a receiving state for the other side
  ([*One sender per state*](../proposals/contracts.md#building-on-prior-art)).
- A state with no transitions is the kind's *end*. From every state, a
  sequence of transitions MUST lead to a state with no transitions
  ([*End reachability*](../proposals/contracts.md#building-on-prior-art)).
  State 0 MUST NOT be an end: a conversation is opened by sending its first
  message.

The library's ends (cancelled, violation, and lost) are not states, and take
no part in these rules or the ones below.

### One machine for each kind

Two states are *equivalent* when the same sequences of messages lead each of
them to a state with no transitions. Under the rules below, a kind's
conversations have one machine, and that machine one numbering
([*One machine for each set of conversations*](../proposals/contracts.md#building-on-prior-art)):

- **Minimal.** No two states of a kind are equivalent. So a kind has one end,
  since two ends are equivalent to each other. A reader can check this by
  refining a partition: start from the end and the other states as two
  classes, and split each class by the pairs (message, class of the state it
  leads to) of each of its states' transitions, which also separates states
  that allow different labels, until no class splits; the kind is minimal if
  and only if each class holds one state.
- **Numbered by structure.** A breadth-first walk from state 0, which takes a
  state's transitions in their order and numbers each state the first time it
  meets it, numbers each state with its own index. So each state can be
  reached from state 0, and a kind's states have one order.

### Declarations

- `reason`: the side may cancel conversations of the kind, with a reason of at
  most `reason` bytes of well-formed UTF-8, read and written as `text` is
  ([*Fields*](#fields)). A `reason` of 0 lets the side cancel with no reason.
  A side without one may not cancel them
  ([conversations](conversations.md#cancellation)).
- `credit`: the side's messages in conversations of the kind are paced, with
  this credit window ([conversations](conversations.md#credit)). A credit
  window is at least
  1, and a side that is paced sends, in some state of the kind, a message
  whose transition leads to a state other than the kind's end. A side's first message does not wait for credit, and
  the peer cannot raise its grant before it has taken one of the side's
  messages, so pacing a side each of whose messages ends the conversation
  would have no effect.
- `most`: at most this many conversations of the kind are open at once
  ([conversations](conversations.md#limits)). It is at least 1. Every kind
  has a limit, so that the conversations the library holds are bounded
  ([bounds](bounds.md)).
- `below`: the kinds this kind takes precedence over directly
  ([conversations](conversations.md#precedence)). A kind takes precedence over
  the kinds it reaches through `below`, so:
  - each kind's `below` is in strictly ascending order, and does not hold the
    kind itself;
  - a kind does not reach itself through `below`;
  - `below` is the transitive reduction: a kind does not list a kind it also
    reaches through another kind it lists, which would have no effect.

## What a contract gives a session

- A contract's identity is its encoding: two contracts are the same if and
  only if their encodings are equal. The encoding is what a community's
  [extensions](https://github.com/goldenwitch/portal/blob/main/spec/extensions.md)
  carry ([conversations](conversations.md#sides-and-contracts)), so the
  community hash covers it. Its version, where it has one, is part of the
  encoding, so the community hash covers that too.
- A member holds side 0 or side 1. A conversation's position is the number of
  a state of its kind, or one of the library's ends, cancelled, violation, and
  lost, which each kind has beside its machine
  ([conversations](conversations.md#journals)).

## Producing a contract

This section is not normative. A contract can be produced from a
description of deterministic machines in which each state has one sender and
an end can be reached from each state, such as a grammar, by:

1. dropping the states state 0 cannot reach;
2. merging equivalent states, by the refinement above;
3. numbering the states by the breadth-first walk;
4. dropping the messages no transition uses;
5. naming side 0 the sender of the message, among those left, whose label
   comes first;
6. reducing precedence to its transitive reduction;
7. giving it the version its author chose, if any.

What remains is the contract's one encoding. A description whose machines are
not deterministic, have a state with two senders, or have a state from which
no end can be reached does not describe a contract.

## Test vector

A request that the other side answers in parts and then finishes, or refuses.
Either side may cancel with a text reason of at most 32 bytes, at most 4 such
conversations are open at once, and the answering side is paced with a credit
window
of 2. `Done` comes first among the labels, so the answering side is side 0.

| Message | Label | Side | Fields |
| --- | --- | --- | --- |
| 0 | `Done` | 0 | none |
| 1 | `Part` | 0 | one `bytes`, of at most 1024 bytes |
| 2 | `Refuse` | 0 | none |
| 3 | `Request` | 1 | one `text`, of at most 64 bytes |

| Kind `ask` | Sender | Transitions |
| --- | --- | --- |
| state 0 | side 1 | `Request` → 1 |
| state 1 | side 0 | `Done` → 2, `Part` → 1, `Refuse` → 2 |
| state 2 | end | |

Its encoding, in hexadecimal, one part of the grammar to a line:

```text
00000004
00000004 446f6e65 00 00000000
00000004 50617274 00 00000001 00 00000400
00000006 526566757365 00 00000000
00000007 52657175657374 01 00000001 02 00000040
00000001
00000003 61736b 00000003
00000001 00000003 00000001
00000003 00000000 00000002 00000001 00000001 00000002 00000002
00000000
01 00000020 01 00000020 01 00000002 00 00000004
00000000
```

The [encoding tests](../contracts-check/tests/encoding.rs) check that the
contract reads from these bytes, and that producing it gives them.
