# Capped

*Capped* is the guarantee a protocol opts into so that a member can compute,
before a session starts, the largest message it can receive and the most
memory its peer can make it hold
([*Capped*](../proposals/contracts.md#capped)). This document gives the
conditions and the numbers. The library reports, for each contract and side,
either the numbers or every reason the contract is not capped.

Throughout, `x` is the side that computes, and `p` is its peer: the other
side the contract names, or, in a contract that names one side other than
`x`, that side. A contract that names only `x` lets its peer send nothing,
and its numbers are all 0. A side the contract does not name, in a contract
that names two, is reported as such.

## Conditions

A contract is capped for `x` unless one of these holds, each of which is
reported, naming what it names:

- **Unsized.** A field of a message `p` sends has no size. Every message of
  `p`'s in the contract counts, whichever kinds it appears in.
- **No limit.** `p` sends in, or may cancel, conversations of a kind that
  has no `limit`.
- **Unpaced.** In a kind with a limit, a message of `p`'s lies on a cycle of
  the kind's machine, and `x` does not pace `p` there.

## The numbers

A message's *weight* is the sum of its fields' sizes. For each kind `k` in
which `p` sends or may cancel:

- $\mathrm{largest}(k)$ is the greatest weight of `p`'s messages in `k`'s
  machine, or 0.
- $\mathrm{path}(k)$, where no message of `p`'s lies on a cycle of `k`, is
  the greatest sum of the weights of `p`'s messages along any path of moves
  from `k`'s initial state.
- $\mathrm{paced}(k) = w \cdot \mathrm{largest}(k)$, where `pace k p w`.
- $\mathrm{conversation}(k)$ is the lesser of $\mathrm{paced}(k)$ and
  $\mathrm{path}(k)$, whichever of them exist, plus $r$ where `cancel k p r`.

Then:

```math
\begin{aligned}
\mathrm{largest\_message} &= \max\big(\{\text{weight of each of } p\text{'s messages}\} \cup
  \{r : \texttt{cancel}\ k\ p\ r\}\big) \\
\mathrm{most\_conversations} &= \textstyle\sum_k \mathrm{limit}(k) \\
\mathrm{most\_held} &= \textstyle\sum_k \mathrm{limit}(k) \cdot \mathrm{conversation}(k)
\end{aligned}
```

with the empty maximum 0. `most_held` bounds the bytes of `p`'s values and
cancellation reasons that `x` holds in its journals and in messages in
progress, over every schedule, against a peer that does not follow the
contract: a paced peer has at most `w` messages unconsumed in a
conversation ([conversations](conversations.md#credit)), and `x` reads a
conversation's stream only as its journal is taken
([conversations](conversations.md#reading)). What `x` itself sends, and
what its application has taken from the journals, are outside the bound.

## With the session

With its community's `[session]` settings, a capped contract also gives what
Portal holds for the session:

- at most `session_window_bytes` of the peer's bytes received and not yet
  read: the most the peer may hold unacknowledged across its streams;
- at most $`2 \cdot \mathtt{stream\_total}`$ streams over the session's life,
  of both sides, a record of each of which Portal keeps once it is finished.

Behaviors that are still running belong to the application, and their memory
is outside these bounds.
