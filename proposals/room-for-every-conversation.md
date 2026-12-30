# Proposal: room for every conversation

A short message shouldn't wait behind a long transfer. Today a contract's author sees to that with `precede` lines.
This proposal removes `precede`. A session's window has room for everything the contract lets a side send, so no
conversation waits for another's room, and there is nothing to rank.

## Need

All the streams of a session share one allowance, `session_window_bytes`: what a side may have sent that the other
side's application hasn't read. Once long transfers fill it, nothing more is sent until some of it is read. `precede`
keeps part of it free for the kinds above others. It has three faults:

- **It can fail at what it is for.** A side opens its streams in order, so an opening that precedence holds back also
  holds back every opening after it, whatever its kind. In the measurement below, `stop` is ranked above `look` and a
  long transfer isn't being read. Once a `look` is held, `stop` is never sent, with half the window free for it
  ([test](../contracts/tests/held_opening.rs)).
- **The lines rot, and a compiler can't see it.** Whether a line does anything depends on the community's window. Portal
  Rescue's contract has 57 lines, and each can matter in a window of 32 MiB. In one of 64 MiB, none of them does anything.
  In Portal's default window, neither of the two in the [quick start](../docs/quick-start.md) does.
- **It keeps far more than is sent.** It counts a whole stream's window, 1 MiB, for each conversation above, including
  one that can only send 24 bytes. Rescue's contract needs a window of 23 MiB for that, where 4 MiB would hold what
  those conversations can send.

It also doesn't share out a slow connection, which its name suggests. It decides who may fill the window, and Portal
sends what is in the window in turns.

## The rule

A side of a contract can only get so far ahead of its peer in a conversation. Take side $`s`$ and kind $`k`$:

- $`\mathrm{turn}`$ is the most bytes $`s`$ can send before the machine gives the peer its turn. It is infinite where $`s`$
  can go on for ever.
- $`\mathrm{credit}`$ is $`s`$'s credit window times its largest message in $`k`$. It is infinite where $`s`$ isn't paced.
- $`\mathrm{extra}`$ is the longest `Cancel` that $`s`$ may send, and 12 bytes for each message in its peer's credit window,
  since $`s`$ sends a `Credit` for each.

```math
\begin{aligned}
\mathrm{ahead}(k, s) &= \min(\mathrm{turn}, \mathrm{credit}) + \mathrm{extra} \\
\mathrm{room}(s) &= 14 + \textstyle\sum_k \mathrm{limit}(k) \cdot
  \min(\mathrm{ahead}(k, s),\ \mathtt{stream\_window\_bytes})
\end{aligned}
```

The 14 bytes are the control stream's. Each size counts the frame around it. A contract **fits** a community when
$`\mathrm{room}(s) \le \mathtt{session\_window\_bytes}`$ for each side, and its streams are within `stream_limit`, as now.
A side doesn't run a contract that doesn't fit.

This is the rule that `stream_limit` already has, applied to bytes.

### Why nothing waits

A side counts a conversation against its kind's limit until the stream is done, and a stream is done only once all its
bytes are acknowledged. So the bytes a side holds belong to conversations it counts. If none holds more than the rule
gives it, the sum is within the window, and a write always has room.

None does, because an answer proves that what came before it was read:

- The peer takes its turn only after it has received this side's whole turn.
- The peer grants credit for a message only after its application has taken it.
- Portal acknowledges what was read ahead of anything it sends after that on the same stream.

The last point is how Portal is built. Its [Step 12](https://github.com/goldenwitch/portal/blob/main/spec/steps/12-session.md)
doesn't promise it, and should. Without it a write could wait, but only for an acknowledgement on its way, since those
bytes have been read. It would never wait for an application.

A [test](../contracts/tests/room.rs) runs two real engines through every interleaving of small contracts, with each
acknowledgement as late as Portal allows. The most that a side holds is exactly what the rule gives, for turns, credit
and cancelling. With acknowledgements allowed after an answer, the test fails, as it should.

The checker computes `turn` by visiting each state of a finite machine once, so it ends for every contract.

## What an author does

Nothing, in the usual case. `Contract::session` gives the least `stream_limit` and `session_window_bytes` that the
contract fits. An application that mints its community with those has no number to keep up to date.

Where a community's settings are fixed and the contract doesn't fit, starting it says what takes the room. For Portal
Remote's contract in Portal's default window, that is:

```text
the contract does not fit the community: `shown` can hold 17926094 bytes unacknowledged, past the
session_window_bytes of 16777216. The most of it:
  picture  16 conversations x 1048576, a stream's whole window, since nothing paces it
  control   1 conversation  x 1048576, a stream's whole window, since nothing paces it
```

The author then paces the kind, lowers its limit, or raises the window.

### What the compiler can say about lines that do nothing

- **`precede`:** there are none left to go stale, and none to be missing.
- **`pace`:** the checker already refuses one with no message to pace.
- **`limit`:** no compiler can say that a limit is too high, since only the application knows how many conversations it
  wants at once. The checker says what each limit costs, in streams and in bytes.

### An included contract

A library's kinds need no line from the application. Their room is added to the rest. When a library changes, the sum
changes with it, and there is nothing to delete. A library that paces its long kinds costs an application less: pacing
two of the kinds that Rescue's libraries leave unpaced, by 8 messages each, takes its machine's side from 62 MiB to 38.

## What was compared

| | The author writes | An included library's kinds | Window for Rescue | Can `stop` wait for ever? |
| --- | --- | --- | --- | --- |
| `precede` today | a line for each pair: 57 | the application ranks each | 23 MiB | yes, behind a held opening |
| `precede`, reserving what is sent | the same lines | the same | 4.0 MiB | yes, the same way |
| Short kinds first by themselves | lines between long kinds only | short ones fall in place | 1.3 MiB, and more with lines | yes, the same way; and a long kind behind another long one |
| Ranks or groups | a line for each rank | the application places each, since two libraries' ranks don't compare | as the reserve | yes, the same way |
| Transport priorities alone | a rank for each kind | as for ranks | any | yes, once the window is full |
| `await` in the application's code | code in each long transfer that waits for short ones | the application would have to change the library | any | yes, where one is forgotten |
| **Room for everything** | nothing | fall in place | **62 MiB** | **no** |

The held opening could be cured by itself, by numbering a stream when it is written and not when the application opens
the conversation. The other differences would stay.

- **Transport priorities.** [RFC 9218](https://www.rfc-editor.org/rfc/rfc9218.html) orders what is waiting to be sent, and
  says nothing of flow control. A full window has nothing to order.
- **Async and await** says that one thing comes after another, which a contract's turns already say. Conversations that
  share a window don't depend on each other. Languages that add priorities to it need a
  [type system](https://arxiv.org/abs/1807.03703) or a
  [runtime that raises a task's priority](https://github.com/swiftlang/swift-evolution/blob/main/proposals/0304-structured-concurrency.md),
  and neither of those covers a shared buffer.
- **Room for everything** is known elsewhere. HTTP/2 has the same stall, and a maintainer of Go's server
  [suggests](https://github.com/golang/go/issues/54330) making the connection's window the stream's window times the number
  of streams. Networks that guarantee delay [admit a flow](https://www.rfc-editor.org/rfc/rfc9320.html#section-6.4.2)
  only if the sum of what all of them may send at once stays within a bound. A contract makes that sum smaller, since it
  says how far ahead each conversation can get.

## Measured

Two sides run over real portals on a simulated network. The desk sends 16 copies and draws a picture of 320 KiB again
and again, and now and then sends `stop`. The table gives the longest time to `stop`'s answer, in milliseconds. "Never"
is over 10 seconds. The [prototype](../prototypes/window/README.md) has every table and says how to run it.

| | 20 Mbit/s: copies read | 20 Mbit/s: not read, with a `look` | 2% lost: copies read | 2% lost: not read, with a `look` |
| --- | --- | --- | --- | --- |
| `precede` today | 278 | never | never | never |
| `precede`, smaller reserve | 284 | never | 2644 | never |
| Transport priorities | 1473 | never | 4257 | never |
| Room for everything | 1241 | 192 | 3351 | 1633 |
| `precede` today, and QUIC's send window raised | 305 | never | 1141 | never |
| Room, and QUIC's send window raised | **194** | **178** | **840** | **977** |

Each figure is from three runs, and the longest varies between them. A round trip takes 140 ms on the first link when its queue is full, and 80 ms on the second.

**Portal needs one setting changed too.** Under Portal's window is another that all streams share: QUIC's own send
buffer, `send_window`, which Portal leaves at 10 MB. Bytes that Portal has accepted wait there with no order between
streams. Portal should set it to at least `session_window_bytes`. The session's window then bounds it, and the last row is the
result.

### Pictures over files

Neither `precede` nor room makes a picture arrive sooner during a copy, because Portal gives each stream an equal turn.
On the first link a picture takes 2.5 seconds beside 16 copies under both, 0.8 beside 4, and 0.4 beside 1.

Sending the copies only when nothing else waits brings it to 0.26 beside any number. It isn't proposed:

- On the lossy link the copies all but stop: 0.01 MB/s, from 0.15.
- Portal's HTTP/3 library has no way to set a stream's priority, so Portal would have to carry a changed copy of it.
- An application gets most of the effect by running fewer copies at once.

## What it costs

- **A larger window.** Rescue would go from 32 MiB to 64. This is the most that can be held, and nothing is set aside
  for it. The most is reached only when an application stops reading in every conversation at once. The computer that
  receives then holds up to the other side's room: 62 MiB on the desk, and 42 on the machine. On the side that sends, the
  adapter already keeps what the window has no room for.
- **Some contracts stop fitting Portal's default window** of 16 MiB. Portal Remote's needs 17.1 MiB, for its 16 pictures
  that can each fill a stream's window. A community minted from the contract isn't affected.
- **A new encoding.** A kind no longer lists the kinds below it, so every community is minted again.

## What changes

- **The notation and the encoding** lose `precede` and `below`.
- **The [conversation rules](../spec/conversations.md#precedence)** have the rule above in place of *Precedence*. A side
  never holds a frame back for room.
- **The checker** loses `reserve`, `takes_precedence` and the checks for cycles and repeats, and gains `ahead`, `room` and
  `session`, which are written and tested ([`room.rs`](../contracts-check/src/room.rs)).
- **The engine and the adapter** no longer count unacknowledged bytes. That removes the need to
  [wake held writes](https://github.com/goldenwitch/portal-contracts/issues/9), and pull request 16 with it.
- **Portal** promises that it acknowledges what was read ahead of what it sends after that on the same stream, and sets
  `send_window`.

## Shown by

- In a community with exactly the room its contract needs, a side whose peer reads nothing sends every message that the
  contract allows, and no write waits for the session's window.
- With one byte less, the contract is refused, and the message names the side, the numbers and the kinds.
- A contract that includes a library needs more room, by what the library's kinds can hold under their longer names.
