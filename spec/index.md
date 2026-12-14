# Portal Contracts specifications

The normative documents of contracts: a contract's canonical encoding and the
rules it is checked against, how conversations run on Portal streams, and the
bound on what the library holds. They follow from the proposals, for
[the protocol layer](../proposals/contracts.md) and
[the behavior layer](../proposals/behaviors.md), and make their outcomes
normative. The proposals hold the intentions, the outcomes, and the decisions
behind the mechanism; these documents hold its rules, and a proposal points
here rather than restating them. Where a rule here differs from a proposal's
outcome or decision, the rule is corrected.

The key words "MUST", "MUST NOT", "REQUIRED", "SHALL", "SHALL NOT", "SHOULD",
"SHOULD NOT", "RECOMMENDED", "NOT RECOMMENDED", "MAY", and "OPTIONAL" in these
documents are to be interpreted as described in BCP 14 (RFC 2119, RFC 8174)
when, and only when, they appear in all capitals, as shown here.

## Documents

1. [Encoding](encoding.md): a contract's one encoding, and the rules a reader
   checks: names, messages and sides, minimal machines numbered by structure,
   and declarations.
2. [Conversations](conversations.md): frames on Portal's streams, and how
   each side opens, sends, paces, cancels, reads, journals, limits, closes,
   and ends conversations.
3. [Bounds](bounds.md): the rule that bounds what the library holds for a
   member, and the numbers it gives.

## Terms

- **Contract**: the machines of its kinds of conversation and what it
  declares about them, in one canonical encoding, with nothing that has no
  effect ([*Decisions*](../proposals/contracts.md#contracts-are-their-machines-in-one-encoding)).
- **Side**: one of a contract's two parties, 0 or 1. Each member of a session
  holds one.
- **Kind of conversation**: a named machine of the contract, with what the
  contract declares about it.
- **Field**: a place for a value in a message, with a type and a size, which
  say which values it carries and give the reading instructions for them
  ([encoding](encoding.md#fields)).
- **Conversation**: one run of a kind's machine between two members, on a
  stream of its own.
- **State**: a position of a machine, numbered by its place in it. Each state
  that is not its kind's end has one side that may send in it.
- **End**: a kind's end, the one state no message leaves, or one of the
  library's ends, cancelled, violation, and lost.
- **Journal**: a conversation's record, on one side, of each position it
  enters, which the application takes in order; an entry taken leaves it.
- **Done**: Portal reports a stream *done* for a side once each side has ended
  its half and acknowledged the other's end, or once a reset has gone each
  way. A side's streams *arrive* as Portal gives them to it.
- **Session**: the Portal session
  ([Step 12](https://github.com/goldenwitch/portal/blob/main/spec/steps/12-session.md))
  the conversations run over, with its community's `[session]` settings:
  `stream_limit`, `stream_total`, `stream_window_bytes`,
  `session_window_bytes`, and `rejoin_budget_seconds`.

## Not yet specified

- **Ceilings and Fit**: what a community contract may say of its group
  contracts, and the check against it
  ([*Ceilings*](../proposals/contracts.md#ceilings),
  [*Fit*](../proposals/contracts.md#fit)). The notation for a ceiling is not
  yet designed.
- **The behavior layer**: behaviors, sources, and windows
  ([behaviors](../proposals/behaviors.md)).
- **The correctness arguments** that
  [*Beyond prior art*](../proposals/contracts.md#beyond-prior-art) calls for.
  These documents state the rules those arguments are about.

## Code

- [`contracts-check`](../contracts-check/src/lib.rs): the reader of the
  [encoding](encoding.md), the canonicalizer that produces it, the bounds, and
  a notation for writing contracts by hand, which is not part of a contract.
- [`contracts`](../contracts/src/lib.rs): the engine, which holds a side to
  the rules of [conversations](conversations.md), and its frames.
- [`contracts-portal`](../contracts-portal/src/lib.rs): streams on Portal's
  session.
