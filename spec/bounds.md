# Bounds

What the library holds for a member is bounded by what its contract
declares. The bound does not depend on what the peer sends or on how fast
the member's application takes what it is given, and it is known before the
session starts
([*Foundation*](../proposals/contracts.md#foundation-locally-bounded-to-an-agreed-upon-state-machine)).
This document gives the rule the bound rests on and the numbers it gives. What
the application has taken from a journal is the application's, and what
Portal holds for the session's streams is Portal's; neither is counted here.

## The rule

The library MUST NOT hold bytes the peer sent except for a *slot*, and MUST
NOT hold more for a slot than this:

- **A conversation** counted against its kind's limit
  ([conversations](conversations.md#limits)) holds at most one of the peer's
  messages, whole or arriving, or one reason for cancelling, since its stream
  is read no further than one frame while something the peer sent in it waits
  to be taken, and a `Credit` it reads holds nothing once given
  ([conversations](conversations.md#reading)); and at most `F` bytes read
  ahead of that.
- **An opening that waits** for its kind's count to fall holds at most `F`
  bytes: its first frame, read no further.
- **A control stream** holds at most `F` bytes read ahead of what has been
  given to the session.

Other state the library keeps for the peer, such as a conversation's position
or the credit it counts, MUST have a size bounded by a number computed from
the contract, and MUST be held for a slot and let go with it. When the library
lets go of a slot, it MUST let go of what it holds for it. What this side's
own application sends, and the entries for its own messages, are the
application's, and are outside the bound.

## The numbers

For a member holding side `x` of a contract, whose peer `p` holds the other,
with its community's `stream_limit`:

- $`F`$ is this bound on the longest frame either side may send, its length
  included, computed from the contract so that every implementation computes
  the same number:

  ```math
  10 + \max\big(16385,\ \max_m (31 + K + |m| + 10 f_m),\ \max_r (11 + r)\big)
  ```

  where $`K`$ is the length of the longest name of a kind, $`m`$ ranges over the
  messages, with $`|m|`$ the length of the label and $`f_m`$ the number of
  fields, and $`r`$ over the reasons a kind lets either side give.
- A message's *weight* is the sum of its fields' sizes. For each kind $`k`$,
  $`M_k`$ is the greatest weight of a message of `p`'s in $`k`$, or 0, and
  $`R_k`$ is the most bytes of a reason `p` may give in $`k`$, or 0.

```math
\begin{aligned}
\mathrm{largest\_message} &= \max_k \max(M_k, R_k) \\
\mathrm{slots} &= \textstyle\sum_k \mathrm{limit}(k) + \mathtt{stream\_limit} + 1 \\
\mathrm{most\_held} &= \textstyle\sum_k \mathrm{limit}(k) \cdot \big(\max(M_k, R_k) + F\big)
  + (\mathtt{stream\_limit} + 1) \cdot F
\end{aligned}
```

`most_held` is the most bytes of `p`'s the library holds for `x` at once. An
implementation adds to it a cost for each of `slots`, computed from the
contract, and SHOULD state how it computes that cost. The numbers are finite
for every contract, since every field has a size and every kind a limit
([encoding](encoding.md#declarations)). They are exact integers. A member
MUST NOT run a contract whose numbers, under its community's settings, are
past $`2^{64}-1`$, and MUST report that it does not: a bound that large bounds
nothing a member could hold.
