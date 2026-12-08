# Machines

> **Superseded.** The protocol layer's proposal now writes a contract as its
> machines, in one encoding
> ([*Contracts are their machines, in one encoding*](../proposals/contracts.md#contracts-are-their-machines-in-one-encoding)).
> This document describes the grammar the current checker reads, until an
> encoding document replaces it.

The checker reads a contract in the [notation](notation.md), builds the state
machine of each kind of conversation it defines, and accepts the contract
only if it meets every rule below. A contract the checker refuses is not
used. A checker SHOULD report every problem it finds, each with the line it
was found on where it has one. Two checkers MUST accept the same contracts:
both members check the contract they hold, and a contract one of them
refuses cannot run between them.

The rules serve the protocol layer's
[*Foundation*](../proposals/contracts.md#foundation-locally-bounded-to-an-agreed-upon-state-machine)
and [*State machines*](../proposals/contracts.md#state-machines), and rest
on the results under
[*Building on prior art*](../proposals/contracts.md#building-on-prior-art).

## Rules, messages, and sides

A checker MUST refuse a contract in which:

- two rules have one name;
- an expression refers to a name no rule defines;
- no rule is marked as a kind of conversation;
- a rule that is not a kind is not reachable from a kind through the rules'
  references;
- two messages with one label differ in their side or their fields
  ([notation](notation.md#meaning-of-the-notation));
- more than two sides are named. The sides are the senders of its messages
  and the sides of its `cancel` lines.

A contract names one or two sides. A contract that names one names only the
side that sends; its other side is whichever member holds the contract
without being that side.

## Finite machines

So that each grammar describes a finite machine
([*Machines are finite*](../proposals/contracts.md#building-on-prior-art)):

- **Guarded.** A rule is *nullable* when it can match no messages at all, as
  the least fixed point of: a message is not nullable; a reference is
  nullable when its rule is; a sequence when each item is; alternatives when
  one of them is; `e*` and `e?` always; `e+` when `e` is. A checker MUST
  refuse a contract in which a rule can refer to itself, directly or through
  other rules, before any message: following, from the rule, each reference
  that can come before the expression's first message, where a sequence's
  items count up to and including its first item that is not nullable.
- **Regular.** A reference is *last* in a rule's expression when nothing in
  the rule follows it: the expression is last; a sequence's last item is
  last when the sequence is; each alternative is last when the
  alternatives are; what `?` applies to is last when the option is; and what
  `*` or `+` applies to is never last, since the repetition follows it. A
  checker MUST refuse a contract in which a rule refers, other than last, to
  a rule from which it is reachable, itself included.

## States

A state is what remains of a conversation: a sequence of expressions still
to be matched. A conversation of kind `k` starts in the state that is the
reference `k` alone.

- **First messages.** The messages that can come first from a sequence are
  those of each item up to and including its first item that is not
  nullable. Those of a message are itself; of a reference, its rule's; of
  alternatives, each alternative's; of `e*`, `e+`, and `e?`, those of `e`.
- **Moves.** A state allows each label among its first messages, and a
  message of that label leads to the state that remains once it has
  matched. What remains of a sequence is what remains of its first item that
  can begin with the label, followed by the items after that one; items
  before it are passed over, which only nullable items can be. What remains
  of a message is nothing; of a reference, what remains of its rule; of
  alternatives, of the one that begins with the label; of `e?`, of `e`; and
  of `e*` or `e+`, what remains of `e` followed by `e*`.
- **One state, one form.** A sequence inside a remainder is spliced into it,
  so equal remainders are written alike, and two remainders that are equal
  item for item, with rules still as references, are one state. A loop
  through a rule therefore returns to the state that rule names.
- **Names.** A state is named by its remainder: `end` when nothing remains;
  the rule's name when the remainder is a reference alone; and otherwise the
  remainder written as an expression in [canonical form](notation.md#canonical-form),
  as a sequence when it has more than one item. These are the names journals
  report and that the behavior layer binds to.
- **Sender.** The side that may send in a state is the side of its first
  messages. A state with no first messages is an end.

A checker MUST refuse a contract in which, in some state of some kind:

- first messages come from both sides
  ([*One sender per state*](../proposals/contracts.md#building-on-prior-art));
- two ways forward begin with one label, so that a message would not lead to
  one state;
- the remainder is nullable and yet has first messages: a side in it could
  not tell whether the conversation has ended. So each end is a state no
  message leaves, and the protocol's end is `end`;
- no end can be reached
  ([*End reachability*](../proposals/contracts.md#building-on-prior-art)),
  checked on the machine alone, without the library's ends below.

A checker MUST build at most 65536 states for one kind, and MUST refuse a
kind that needs more.

## Declarations

A checker MUST refuse a contract in which:

- a declaration names a kind of conversation the contract does not have;
- a `cancel` or `pace` line is made twice for one kind and side, a `limit`
  line twice for one kind, or a `precede` line twice for one pair of kinds;
- a `pace` line paces a side that is the sender of no state of the kind:
  credit paces messages, and that side sends none;
- a kind takes precedence over itself through any chain of `precede` lines;
- a kind that takes precedence over another has no `limit`: the room it
  needs is counted from its limit ([conversations](conversations.md#precedence)).

What each declaration means:

- `cancel k s r`: side `s` may cancel conversations of `k`, with a reason of
  at most `r` bytes. A side with no `cancel` line for `k` may not cancel it.
- `limit k n`: at most `n` conversations of `k` are open at once, counted as
  [conversations](conversations.md#limits) says.
- `pace k s w`: side `s`'s messages in conversations of `k` are paced by
  credit its peer grants, with window `w`
  ([conversations](conversations.md#credit)).
- `precede a b`: `a` takes precedence over `b`, and so over every kind `b`
  takes precedence over, through any chain of `precede` lines.

## The library's ends

Beside the states of its machine, a conversation can end at three positions
the library adds to every machine, reachable from each state that is not an
end: **cancelled**, by a side with a reason; **violation**, found by a side;
and **lost**, when the session ends with the conversation open. They are not
states of the machine, take no part in the checks above, and are never named
by a contract. [Conversations](conversations.md) says when each is reached.
