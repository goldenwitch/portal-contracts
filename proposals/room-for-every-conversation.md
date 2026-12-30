# Proposal: room for every conversation

A short message shouldn't wait behind a long transfer. Today a contract's author sees to that with `precede` lines. This
proposal removes them. A session's window is made large enough for everything the contract lets a side send, so no
conversation waits for room that another has taken.

## Need

The streams of a session share one window, `session_window_bytes`: the most that a side may have sent and the other
side's application not yet read. When long transfers have filled it, nothing else can be sent until some of it is read.
`precede stop copy` keeps part of the window free for `stop` while a `copy` is sent.

- **The lines go stale, and the build can't tell.** A line is needed only if the window can fill, which depends on the
  community. Portal Rescue's contract has 57 lines, and any of them can be needed in a window of 32 MiB. In one of 64
  MiB none is. In Portal's default window, neither of the two that the quick
  start had is.
- **The kind above can still be stopped.** A side opens its streams in order. When precedence holds back the opening of a
  kind below, every opening after it waits too, and that can be the kind above
  ([test](https://github.com/goldenwitch/portal-contracts/blob/13b532f/contracts/tests/held_opening.rs)).
- **It keeps 1 MiB free for a message of 24 bytes.** Each conversation above counts as a whole stream's window. Rescue's
  contract needs 23 MiB of window for that. What those conversations can really send would need 4.
- **It counts late.** Portal publishes how much is unacknowledged a little after the adapter has written it, so the kinds
  below can write into the room that is kept. Keeping so much hides this today.

`precede` doesn't share out a slow connection either. It decides who may fill the window, and Portal then sends from
each stream in turn.

## The rule

In any conversation, a side can get only so far before it needs something of its peer: its turn, or credit. Add up what
a side can have unacknowledged by then, over as many conversations as the limits allow, and that is the room it needs in
the session's window. A side doesn't run a contract that needs more than its community gives. The
[spec](../spec/conversations.md#room) has the formula.

### Why nothing waits for room

A side counts a conversation against its kind's limit until its stream is done, which is after its last byte is
acknowledged. So everything a side has unacknowledged belongs to a conversation it counts, and it is enough that none of
them passes what the rule gives. None does, because what lets a side go on also shows that what came before was read:

- The peer sends its message only once it has received this side's whole turn.
- The peer grants credit for a message only once its application has taken it.
- Portal acknowledges what was read ahead of anything it sends later on that stream.

The last is how Portal is built, and its [Step
12](https://github.com/goldenwitch/portal/blob/main/spec/steps/12-session.md) doesn't promise it. If it changed, a write
could wait for an acknowledgement on its way, and never for an application.

This holds for a peer that keeps to the contract. One that grants credit for messages it hasn't read can bring a side
past what the rule gives, and make its other conversations wait. It gains nothing by it, since it can stop them all by
not answering. What the side holds is still at most the window.

A [test](../contracts/tests/room.rs) runs two real engines through every interleaving of five small contracts, over a
model of Portal's streams that acknowledges as late as Portal can. No side passes the rule, and the side that sends the
data reaches it exactly. When the model may acknowledge after an answer, the test fails.

The checker visits each state of a finite machine once to find how far a side can get, so it ends for every contract.

## What an author does

**An application that mints its community from the contract does nothing.** `contracts_portal::session` gives the least
settings that the contract fits, so there is no number to keep up to date.

**Where the settings are given, and the contract doesn't fit them,** starting it says what takes the room. Portal
Remote's contract doesn't fit Portal's default window:

```text
side 1 may hold 17926094 bytes unacknowledged at once, past the session_window_bytes of 16777216,
the most of it in picture (16 of 1048576), control (1 of 1048576), displays (1 of 99520)
```

That is 16 pictures that can each fill a stream's whole window, since nothing paces them.

The author paces the kind, lowers its limit, or raises the window.

**An included library** needs no line from the application. Its kinds add to the sum, and leave it when they go. A
library that paces its long kinds takes less: pacing two kinds in Rescue's libraries, by 8 messages each, would bring
what Rescue needs from 60 MiB to 36.

### Lines that do nothing

With no `precede`, none can go stale or be missing. The checker already refuses a `pace` that has no effect. It can't
say that a `limit` is too high, since only the application knows how many conversations it wants at once, so it says
what each costs.

## What was compared

Rescue's contract is here as it was when these were compared.

| | The author writes | For an included library | Window for Rescue | A short message can wait for ever for room |
| --- | --- | --- | --- | --- |
| `precede` today | a line for each pair: 57 | a line for each of its kinds | 23 MiB | behind a held opening |
| `precede`, repaired | the same | the same | 4 MiB | where a line is missing |
| Short kinds first by themselves, repaired | lines between long kinds | lines for its long kinds | 1.3 MiB | no, but a long kind can, behind another |
| Ranks of kinds, repaired | a line for each rank | a place in the ranks for each kind | 4 MiB | where a kind is in the wrong rank |
| Transport priorities alone | a rank for each kind | a place in the ranks for each kind | any | once the window is full |
| `await` in the application | code in each long transfer | a change to the library | any | where the code forgets one |
| **Room for everything** | nothing | nothing | **62 MiB** | **no** |

**`precede`, repaired, is the closest.** It takes four changes: never hold back an opening, wake the adapter on
acknowledgements, have Portal give its count as it is at that moment, and keep only what can be sent. It then measures
the same as room for everything, in a much smaller window, and Rescue could rank pictures and the output of commands
above files in about 24 MiB. The lines remain, with what makes them stale, and so does the machinery. It is the better
choice if a computer can't hold 64 MiB.

- **Transport priorities** ([RFC 9218](https://www.rfc-editor.org/rfc/rfc9218.html)) put in order what is waiting to be
  sent. When the window is full, nothing more may be sent in any order.
- **Async and await** say that one thing comes after another, as a contract's turns do. The conversations here don't
  depend on each other, so each long transfer would have to name what it gives way to. Where one does wait for another,
  that is for the second version ([below](#pictures-over-files)). Languages that rank tasks, with a
  [type system](https://arxiv.org/abs/1807.03703) or by
  [raising a task's priority](https://github.com/swiftlang/swift-evolution/blob/main/proposals/0304-structured-concurrency.md),
  rank the use of a processor, and don't cover a shared buffer.
- **Room for everything** is used elsewhere. HTTP/2 has the same stall, and a maintainer of Go's server
  [suggests](https://github.com/golang/go/issues/54330) a connection window of the stream's window times the number of
  streams. Networks that promise a delay [admit a flow](https://www.rfc-editor.org/rfc/rfc9320.html#section-6.4.2) only if
  the sum of what all may send at once stays within a bound. A contract makes the sum smaller, since it says how far
  ahead each conversation can get.

## Measured

Two sides run over real portals, on a simulated network. The desk sends 16 copies, draws a picture of 320 KiB again and
again, and now and then sends `stop`, or opens a `look` and then sends `stop`. The table has the milliseconds to
`stop`'s answer: the median, what 95% were within, and the longest, of up to 400 in ten runs. "Never" is over 10
seconds. `stop` ranks above `copy` and `look` in `precede` today. The
[prototype](https://github.com/goldenwitch/portal-contracts/tree/13b532f/prototypes/window) says how it was run and has
every result.

| `send_window` | | 20 Mbit/s, copies read | 20 Mbit/s, copies not read, `look` first | 2% lost, copies read | 2% lost, copies not read, `look` first |
| --- | --- | --- | --- | --- | --- |
| 10 MB, as now | nothing | 192 / 319 / 3959 | never / never / never | 839 / 1906 / never | 2037 / never / never |
| 10 MB, as now | transport priorities | 191 / 740 / 5559 | never / never / never | 826 / 2152 / never | never / never / never |
| 10 MB, as now | `precede` today | 252 / 309 / 3094 | 187 / never / never | 813 / 1972 / 5350 | 403 / never / never |
| 10 MB, as now | `precede` today, with no line for `look` | 190 / 305 / 668 | 145 / 187 / 227 | 813 / 1972 / never | 322 / 511 / 1141 |
| 10 MB, as now | `precede`, repaired | 206 / 302 / 4081 | 91 / 91 / 91 | 758 / 1795 / 2973 | 485 / 988 / 1879 |
| 10 MB, as now | **room for everything** | 189 / 301 / never | 143 / 185 / 192 | 731 / 1824 / never | 486 / 977 / 1905 |
| 64 MiB | nothing | 177 / 280 / 1472 | never / never / never | 486 / 1409 / 2043 | 1803 / never / never |
| 64 MiB | transport priorities | 188 / 527 / never | never / never / never | 1633 / 3217 / 4693 | never / never / never |
| 64 MiB | `precede` today | 174 / 264 / 305 | 189 / never / never | 372 / 648 / 977 | 485 / never / never |
| 64 MiB | `precede` today, with no line for `look` | 174 / 264 / 305 | 140 / 183 / 191 | 403 / 731 / 1141 | 402 / 710 / 977 |
| 64 MiB | `precede`, repaired | 174 / 264 / 305 | 91 / 91 / 91 | 403 / 649 / 977 | 379 / 649 / 977 |
| 64 MiB | **room for everything** | 179 / 292 / 305 | 143 / 185 / 192 | 346 / 496 / 814 | 403 / 649 / 977 |

**With `send_window` raised, the last three are equally quick,** and they differ in what can stall and in what is
written. Without a line for `look`, today's rules don't stall here either. The stall needs a line that ranks `stop`
above another kind the desk opens, and Rescue has such lines.

**Portal's part matters whichever is chosen.** Under the session's window is another that all streams share: QUIC's
`send_window`, which Portal has left at 10 MB. What Portal has accepted waits there, whatever the contract says, so a
`stop` can wait for seconds while copies are read.

### Pictures over files

Neither `precede` nor room brings a picture sooner during a copy, since Portal gives each stream an equal turn. At 20
Mbit/s a picture takes 2.5 seconds beside 16 copies, 0.8 beside 4, and 0.4 beside 1.

Sending copies only when nothing else waits brings it to 0.3 beside any number of them. Quinn can't yet do that without
starving the copies, or say which conversation another one waits for. So the order in which conversations use a slow
connection is left for a second version, with [what it needs of
Portal](https://github.com/goldenwitch/portal/issues/44). Until then, running fewer copies at once has much of the
effect.

## What it costs

- **More memory at the most.** Rescue's window goes from 32 MiB to 60. While neither application reads, its desk holds up
  to 60 MiB of what the machine sent, and keeps 39 of its own until the machine has read them. The machine holds the same
  the other way round, so each can hold 99 MiB, besides what QUIC and the library hold. None of it is allocated ahead.
- **Some contracts don't fit Portal's default window.** It is short by 1.1 MiB for Portal Remote's. An application gives
  its community the settings its whole contract needs.
- **A new encoding.** A kind no longer lists the kinds below it, so each community is minted again.

## What changes

- **Portal** lifts `send_window` for its tunnels, since it already keeps what it gives QUIC within the session's window. A
  test holds it to acknowledging what was read before it sends what was written after.
- **The notation and the encoding** lose `precede` and `below`.
- **The spec** has the rule above in place of *Precedence*.
- **The checker** loses `reserve`, `takes_precedence`, and the checks for cycles and repeats. It gains `ahead`, `room` and
  `session` ([`room.rs`](../contracts-check/src/room.rs)).
- **The engine and the adapter** no longer count unacknowledged bytes, so there are no held writes to
  [wake](https://github.com/goldenwitch/portal-contracts/issues/9).

## Shown by

- In a community with the settings that `contracts_portal::session` gives, a side whose peer reads nothing sends every message
  that the contract allows, and no write waits for the session's window.
- In a window smaller than its room, a contract is refused, and the message names the side, the numbers and the kinds.
- A contract that includes a library is refused, or given a larger window, for what the library's kinds can hold.
