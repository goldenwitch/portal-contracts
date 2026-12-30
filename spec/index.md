# Portal Contracts specifications

The normative documents of contracts: a contract's canonical encoding and the
rules it is checked against, how conversations run on Portal streams, and the
bound on what the library holds. They follow from the proposals, for
[the protocol layer](../proposals/contracts.md) and
[the behavior layer](../proposals/behaviors.md), and make their outcomes
normative. The proposals hold the intentions, the outcomes, and the decisions
behind the mechanism; these documents hold its rules, and a proposal points
here rather than restating them. Where a rule here differs from a proposal's
outcome or decision, one of the two is in error and is to be corrected; until
it is, an implementation follows the rule here.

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

## Not yet specified

- **Ceilings and Fit**: what a community contract may say of its group
  contracts, and the check against it
  ([*Ceilings*](../proposals/contracts.md#ceilings),
  [*Fit*](../proposals/contracts.md#fit)). The notation for a ceiling is not
  yet designed. For now the community carries the contract itself
  ([conversations](conversations.md#sides-and-contracts)), and no group
  carries one for a ceiling to bound.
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
