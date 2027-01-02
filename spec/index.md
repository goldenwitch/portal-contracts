# Portal Contracts specifications

The normative documents of contracts: a contract's canonical encoding and the
rules it is checked against, how conversations run on Portal streams, and the
bound on what the library holds. They make the outcomes of
[the protocol layer's design](../design/contracts.md) normative. The design
holds the intentions, the outcomes, and the decisions behind the mechanism;
these documents hold its rules, and the design points here rather than
restating them. Where a rule here differs from an outcome or a decision there,
one of the two is in error and is to be corrected; until it is, an
implementation follows the rule here.

Words with a meaning of their own, and the BCP 14 key words, are in the
[vocabulary](vocabulary.md).

## Documents

1. [Encoding](encoding.md): a contract's one encoding, and the rules a reader
   checks: names, messages and sides, minimal machines numbered by structure,
   and declarations.
2. [Conversations](conversations.md): frames on Portal's streams, and how
   each side opens, sends, paces, cancels, reads, journals, limits, closes,
   and ends conversations.
3. [Bounds](bounds.md): the rule that bounds what the library holds for a
   member, and the numbers it gives.
4. [Vocabulary](vocabulary.md): the words these documents use with a meaning
   of their own.

## What these leave out

- **The behavior layer**: behaviors, sources, and windows. They are
  [this library's own](../design/behaviors.md), and the other side does not see
  them.
- **Correctness arguments** for what goes
  [*beyond prior art*](../design/contracts.md#beyond-prior-art). None is written.
  The tests check these rules, and the explorer checks them in every order of
  events of small contracts.

## Code

- [`contracts-check`](../contracts-check/src/lib.rs): the reader of the
  [encoding](encoding.md), the canonicalizer that produces it, the bounds, and
  a notation for writing contracts by hand, which is not part of a contract.
- [`contracts`](../contracts/src/lib.rs): the engine, which holds a side to
  the rules of [conversations](conversations.md), and its frames.
- [`contracts-portal`](../contracts-portal/src/lib.rs): streams on Portal's
  session.
