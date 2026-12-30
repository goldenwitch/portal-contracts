# Conversations

Two members run a contract over a Portal session
([Step 12](https://github.com/goldenwitch/portal/blob/main/spec/steps/12-session.md)),
each holding one of its sides. Each conversation travels on a stream of the
session's own, and each side's session-wide frames travel on a control stream
of its own
([*Each conversation is a Portal stream*](../proposals/contracts.md#each-conversation-is-a-portal-stream)).
This document says what a side sends, what it accepts, and what a
conversation's journal records.

## Sides and contracts

- The contract a member runs is the one its community's
  [extensions](https://github.com/goldenwitch/portal/blob/main/spec/extensions.md)
  carry, in its [encoding](encoding.md), as the value of the extension named
  `contracts`, which is not secret. The community hash covers them, so both
  members of a session hold the same contract, and no frame carries it. A
  member MUST NOT run a side of a contract other than the one its community
  carries.
- A contract has two sides, 0 and 1. Each member holds one, as its
  application chooses, and the two members MUST hold different sides. Two
  members that hold the same side are found out when one of them opens a
  conversation ([*Violations of the session*](#violations-of-the-session)).
  Where neither can open one, they are not found out, and the session idles.
- "This side" is the member following these rules, and "the peer" is the
  other. Sending and receiving states are as the
  [vocabulary](vocabulary.md) defines them.

## Streams

- A side MUST open its control stream before its other streams, so it is
  that side's stream 1. A side MUST NOT send a frame other than `Close` or
  `Fatal` on its control stream.
- A conversation travels on a stream opened by the side that opens the
  conversation. The conversation's id is its stream's: who opened it, and its
  number. A side's conversations are on its streams 2 and up. A side MUST
  open the streams of its conversations in the order of the conversations'
  numbers, so that both sides know a conversation by one id.
- A stream's bytes in each direction are a sequence of frames, below, with no
  bytes between or after them.

## Frames

A frame is its body's length, then its body:

```math
\begin{aligned}
\mathrm{Frame} &= \mathrm{Num}(|\mathtt{body}|) \parallel \mathtt{body} \\
\mathtt{body} &= \mathrm{U8}(\mathtt{tag}) \parallel \mathtt{parts} \\
\mathrm{Str}(\mathtt{bytes}) &= \mathrm{Num}(|\mathtt{bytes}|) \parallel \mathtt{bytes} \\
\mathrm{Lengths}(\ell_1, \ldots, \ell_n) &= \mathrm{Num}(n) \parallel
  \mathrm{Num}(\ell_1) \parallel \cdots \parallel \mathrm{Num}(\ell_n)
\end{aligned}
```

`Num` is an unsigned integer below $2^{64}$ in unsigned LEB128, in its
shortest form. `U8` is as in Portal's
[encoding](https://github.com/goldenwitch/portal/blob/main/spec/encoding.md).

| Tag | Frame | On | Parts |
| --- | --- | --- | --- |
| 0 | `Message` | conversation | `Str(label) ‖ Lengths(lengths)` |
| 1 | `Opening` | conversation | `Str(kind) ‖ Str(label) ‖ Lengths(lengths)` |
| 2 | `Part` | conversation | 1 to 16384 bytes, to the end of the body |
| 3 | `Cancel` | conversation | `Str(reason)` |
| 4 | `Credit` | conversation | `Num(total)` |
| 5 | `Close` | control | `Num(opened)` |
| 6 | `Fatal` | control | none |

- `kind` and `label` are the names the contract gives them, in UTF-8.
- A stream's bytes are *unreadable* where they do not read as these frames:
  an empty body, an unknown tag, a number past 64 bits or not in its
  shortest form, a string or a list of lengths that runs past the body, bytes
  after a frame's last part, a `Part` of no bytes or of more than 16384, a
  `kind` or `label` that is not UTF-8, or a stream that ends part-way through
  a frame. A side MUST NOT read a stream further
  once it becomes unreadable.
- $`F`$ is the bound [bounds](bounds.md#the-numbers) computes on the frames
  the contract allows, its length included. A side MUST read each frame of at most
  $`F`$ bytes. It MUST treat a stream as unreadable once a frame's length says
  the frame is longer than $`F`$, before it holds the body; on a stream's
  first frame this is a violation of the session
  ([*Violations of the session*](#violations-of-the-session)).

## Messages

A message is a `Message` frame, or an `Opening` for the first message of a
conversation, followed by its values in `Part`s. Its lengths are those of its
values, one for each of its fields, in order. Its values, concatenated, are
split into `Part`s of at most 16384 bytes each, in order. A message whose
values total 0 bytes has no `Part`s.

### Sending

A side MUST NOT send a message in a conversation unless the conversation is
open, its state is a sending state of this side, the state allows the
message's label, and the message has a value for each of its fields, each of
which matches its field ([encoding](encoding.md#fields)). A message is sent when the runtime accepts it from
its application, before its frames are written. A conversation's position
changes then: the conversation enters the state the message leads to, and
the side's journal records it ([*Journals*](#journals)). The two sides'
positions can differ while messages are in flight.

Between a message's first frame and its last `Part`, a side MUST NOT write
on that conversation's stream a frame other than that message's `Part`s, a
`Credit`, or a `Cancel`.

A runtime MUST end the conversation as a violation this side found when its
application asks for a message in a state that is not a sending state of this
side, or with a label the state does not allow, including a label the contract
does not have, or when it abandons the conversation as one it cannot keep to
([*Violations*](#violations)). A runtime MUST refuse, with nothing sent, a message in a
conversation that is not open, or once the session is over. Otherwise, a
runtime MUST refuse, with nothing
sent, a message whose values do not match its fields, in their number or with
a value its field does not allow, or that the peer's credit does not allow
([*Credit*](#credit)); whether to keep such a message and try again is the
application's. What its application gives for a field that the runtime cannot
write as a value of the field's type, such as text that is not well-formed,
does not match.

### Receiving

In a conversation open on this side:

- A `Message` that arrives while no message of the peer's is in progress
  begins one. It is a violation unless the state is a sending state of the
  peer's, the state allows its label, it has one length for each of the
  message's fields, each length is one a value that matches its field can have
  ([encoding](encoding.md#fields)), the lengths' sum is below $2^{64}$, and,
  where this side paces the peer, credit allows it. A length is checked as
  the `Message` arrives, before its `Part`s.
- A `Part` adds to the message in progress. It is a violation when no message
  is in progress, or when the bytes it brings would pass the sum of the
  message's lengths. A message is received once its `Part`s have brought the
  sum of its lengths. It is a violation unless each value matches its field;
  otherwise the conversation then enters the state it leads to, and the
  journal records it.
- A `Cancel` and a `Credit` are as [*Cancellation*](#cancellation) and
  [*Credit*](#credit) say, and either can arrive while a message is in
  progress.
- An `Opening` after a stream's first frame, a `Message` while a message is
  in progress, and a `Close` or `Fatal` on a conversation's stream are
  violations.
- A conversation's stream that becomes unreadable is a violation.

A side MUST discard what arrives on a conversation's stream once the
conversation has ended on this side: it can have crossed this side's end on
its way.

## Opening

A side opens a conversation of a kind by sending its first message in an
`Opening` that names the kind, as the first frame of a new stream of its own.

- A side MUST NOT open a conversation of a kind unless it is the sender of the
  kind's initial state, the message is one that state allows, it has not
  closed ([*Closing*](#closing)), each of the message's values matches its
  field ([encoding](encoding.md#fields)), it counts fewer than the kind's limit
  ([*Limits*](#limits)), and it has opened fewer than `stream_total` streams,
  its control stream among them. A runtime MUST refuse, with nothing sent, an
  opening these conditions do not allow: a conversation counted in this side's
  `Close` is one the peer waits for ([*Closing*](#closing)).
- The first frame of each stream of the peer's other than its stream 1 MUST
  be an `Opening`, of a kind the contract has, whose initial state the peer
  is the sender of, on a stream numbered no higher than its `Close` allows
  ([*Closing*](#closing)). A first frame that breaks this is a violation of
  the session.
- When the side takes the conversation, at once or once its kind has room
  ([*Limits*](#limits)), the `Opening`'s message is received as a `Message`
  is in [*Receiving*](#receiving): its label and its lengths are checked
  then, and one the state does not allow, or whose lengths no matching value
  can have, is a violation of the conversation.

## Credit

Where a contract paces side `s` in conversations of kind `k`, with credit
window `w`, credit paces `s`'s messages
([*Pacing*](../proposals/contracts.md#pacing)). In each such conversation:

Credit is a *total*: the number of messages `s` may send in the conversation
in all. Two totals are kept. `s` keeps its *received total*, the highest total
a `Credit` has brought it. Its peer keeps its *granted total*, the highest it
has decided to grant. Both start at `w`.

- `s`'s messages are numbered from 1 in the order it sends them, the
  conversation's first message included. `s` MUST NOT send a message numbered
  past its received total. Since `w` is at least 1, a first message does not
  wait for credit.
- The peer of `s` *consumes* a message of `s` when the message's journal
  entry is taken ([*Journals*](#journals)). The peer MAY raise its granted
  total at any time, and MUST NOT raise it past the messages it has consumed
  plus `w`. After raising it, the peer MUST send `Credit(total)` with its
  granted total on the conversation's stream, ahead of the conversation's
  frames not yet written; one `Credit` MAY announce several raises.
- Unless its application grants credit for the kind, a side MUST raise its
  granted total to the messages it has consumed plus `w` each time it
  consumes one while the conversation is open on this side.
- `s` sets its received total to a `Credit`'s total. A `Credit` that does not raise
  the received total, that raises it past the messages `s` has sent plus `w`,
  or that arrives in a conversation where `s` is not paced, is a violation.
- A message of `s` numbered past the peer's granted total is a violation. The
  granted total is at least the received total, since a `Credit` announces a
  total the peer has granted.
- Credit is settled when the conversation ends on a side: that side MUST NOT
  raise its granted total further or send a `Credit`.

Credit counts messages. Portal's per-stream window, which counts bytes the
receiver has not read, is beside it.

## Cancellation

A contract can let side `s` cancel conversations of kind `k`, with a reason:
at most `r` bytes of well-formed UTF-8, read and written as `text` is
([encoding](encoding.md#declarations)), for people to read
([*Cancellation*](../proposals/contracts.md#cancellation)).

- A side MUST NOT cancel a conversation unless it is open, the contract lets
  the side cancel it, and the reason is at most `r` bytes of well-formed UTF-8. A runtime MUST
  refuse, with nothing sent, a cancellation these conditions do not allow.
- A side that cancels MUST end the conversation as cancelled by this side,
  and MUST drop what it has not yet written of the conversation's frames,
  except: a message part-way written is cut after its last whole `Part`
  written, and an `Opening` not yet written is written, without its `Part`s,
  so that the stream names its kind. It MUST then write `Cancel(reason)`.
- A `Cancel` from a peer the contract lets cancel the conversation, with a
  reason of at most `r` bytes of well-formed UTF-8, ends the conversation as
  cancelled by the peer,
  with its reason, and the part of a message in progress is discarded. The
  side MUST drop what it has not yet written of the conversation's frames. A
  `Cancel` that does not meet these conditions is a violation.

A cancellation can cross messages in flight, and the two sides can then
record different ends.

## Violations

A conversation ends as a *violation* when a side finds that the peer, or its
own application, broke the contract in it
([*A violation ends the conversation*](../proposals/contracts.md#building-on-prior-art)).

- A side that finds a violation in a conversation MUST end it as a violation
  this side found, MUST drop the conversation's frames it has not yet written
  and the part of a message in progress, and MUST reset the conversation's
  stream with code 1 at once. A reset needs nothing of the peer, so a peer in
  violation cannot hold the stream, its slot, or room in the session window.
  Where the conversation is this side's and its stream is not open yet, the
  side MUST open the stream and reset it, in its order among its streams
  ([*Streams*](#streams)), so that the peer's count of this side's streams
  stays right.
- A conversation whose stream the peer resets, with code 1 or another code,
  ends on this side at once, if it is open there, as a violation the peer
  found, and the side MUST drop what of the stream it has read and not yet
  given to the conversation. This specification gives one code, 1.
- A stream of the peer's that is reset, or ended, before any byte of its
  first frame has arrived, takes no entry, and is not a violation: no
  conversation was taken from it on this side.
- A conversation open on this side whose stream the peer ends, once its
  frames have been read, can go no further: it ends as a violation this side
  found.

## Reading

A side MUST NOT give a conversation the next frame of its stream unless the
conversation has ended on this side, a message of the peer's is in progress,
its journal holds no entry for a message of the peer's that the application
has yet to take, or the frame is a `Credit`. While such an entry waits, a side
MUST read the stream as far as one whole frame further, and MUST give the
conversation that frame if it is a `Credit`: otherwise a paced side could wait
for credit that waits behind a message its application has yet to take. It MUST read the
peer's control stream as its frames arrive. A side MUST NOT hold more of
a stream's bytes, read and not yet given to its conversation or session, than
$`F`$ ([bounds](bounds.md#the-numbers)). So
the peer's bytes wait in Portal's stream window, and not in the side's memory,
while the side's application has yet to take what it was sent
([bounds](bounds.md)).

## Journals

A conversation has a journal of its own, which records each position it
enters, in order, once for each
([*The journal is minimal*](../proposals/contracts.md#the-journal-is-minimal)).
An entry is:

- a state of the machine, by its number, and the message that led there: who
  sent it, its label, and its values; or
- one of the library's ends, with no message: **cancelled**, with who
  cancelled and the reason; **violation**, with who found it; or **lost**.

On each side that took it, a conversation enters one end and no position
after it: its kind's end, or one of the library's three. The application takes
the entries in order, and an entry it takes leaves the journal.

## Ending a stream

A side MUST NOT end its half of a conversation's stream until the
conversation has ended on this side, its journal has been taken, and its
frames have all been written, and MUST end it then. It then discards what of
the peer's half still arrives. A
stream that either side has reset has ended both ways
([*Violations*](#violations)), and the side ends nothing more on it.

## Settling

A conversation *settles* on a side when Portal reports its stream done for
that side, and neither side reset it. Each side ends its half once the
conversation has ended there and its journal has been taken
([*Ending a stream*](#ending-a-stream)), so when a conversation settles, the
peer has taken an end of the conversation from its journal. It need not be
the end this side recorded: a cancellation that crosses this side's last
message ends the conversation as cancelled on the peer, which has not seen
that message. A protocol in which a side must know that the peer had a
particular message says so in the contract, with a message of the peer's that
acknowledges it.

A side MUST let its application learn which conversations have settled, for
each kind its application asks to learn of. A conversation that ends as lost,
or whose stream is reset, does not settle.

## Limits

A kind `k` has a limit `n`: at most `n` conversations of `k` are open at once
([*Sizes and limits*](../proposals/contracts.md#sizes-and-limits)).

- A side counts a conversation, from when it opens or takes it, until the
  conversation has ended there, its journal has been taken, its half of the
  stream has been ended or the stream reset, and Portal reports the stream
  done for that side; and, where the conversation settles and the application
  learns of its kind's settling, until the application has taken the news that
  it settled ([*Settling*](#settling)). A reset makes a stream done at once, so
  counting to done and no further would let a peer that answers and resets
  keep its answers held past the limit. A peer that does not end its half
  keeps the conversation counted, and holds back its own openings of the
  kind.
- A side MUST NOT open a conversation of `k` while it counts `n` of them.
- A side that reads an `Opening` while it counts `n` conversations of its
  kind MUST hold it, reading its stream no further than that first frame, and
  takes it, and counts it, once the kind has room. Of the openings that wait
  for one kind, a side MUST take each in the order their first frames were
  read; an opening of another kind does not wait behind them. An opening that
  ends while it waits, because the peer resets its stream or the session ends,
  was not taken: the side MUST drop it, and it leaves no entry on this side.

Portal answers a reset on its own, so a stream can be done for its opener
while the other side still counts the conversation. The wait keeps the other
side within the limit then too.

The limits of a contract *fit* a community when the streams of its own that each
side may hold open under them, one for each conversation it opens and its
control stream, are at most the community's `stream_limit`:

```math
\textstyle\sum_{k \text{ that } s \text{ opens}} \mathrm{limit}(k) + 1 \le \mathtt{stream\_limit}
\quad \text{for each side } s
```

A side MUST NOT run a contract whose limits do not fit its community, and MUST
report the streams the limits need and the `stream_limit`. Portal counts a
stream against its opener's `stream_limit` until the stream is done for the
opener, and a side counts a conversation at least that long, so a side whose
limits fit never waits for Portal to open a stream. Where they do not fit, an
opening could wait for a stream, and the openings after it would wait behind
it ([*Streams*](#streams)).

## Room

A side can get only so far in a conversation before it needs something of its
peer: a message, or credit. The most bytes it can then hold unacknowledged,
across the conversations it counts, is its *room*
([*Room for every conversation*](../proposals/contracts.md#room-for-every-conversation)).
For side $`s`$ and kind $`k`$:

- A *turn* of $`s`$ is a sequence of messages that $`s`$ can send, from any state
  of $`k`$, up to a state whose sender is the peer, or the end. A message *comes
  back* where, before that, $`s`$ can return to the state it was sent in.
- $`\mathrm{once}(k, s)`$ is the most bytes of a turn in the messages that do not
  come back, and $`\mathrm{again}(k, s)`$ the bytes of the largest that does, or 0.
- $`\mathrm{largest}(k, s)`$ is the bytes of the largest message of $`s`$ in $`k`$, and
  $`w`$ its credit window there, infinite where $`k`$ does not pace $`s`$. Here
  $`\infty \cdot 0 = 0`$.
- $`\mathrm{extra}(k, s)`$ is the bytes of the longest `Cancel` the contract lets
  $`s`$ send, or 0, and 12 for each message in the peer's credit window, which
  is as many `Credit` frames as can be on their way.

```math
\begin{aligned}
\mathrm{ahead}(k, s) &= \min\big(w \cdot \mathrm{largest}(k, s),\
  \mathrm{once}(k, s) + w \cdot \mathrm{again}(k, s)\big) + \mathrm{extra}(k, s) \\
\mathrm{room}(s) &= 14 + \textstyle\sum_k \mathrm{limit}(k) \cdot
  \min(\mathrm{ahead}(k, s),\ \mathtt{stream\_window\_bytes})
\end{aligned}
```

The bytes of a message are those of its [frames](#frames), lengths included, with
each value as long as its field allows, and as an `Opening` where its state is
state 0. The 14 bytes are the control stream's `Close` and `Fatal`.

- A contract's room *fits* a community when
  $`\mathrm{room}(s) \le \mathtt{session\_window\_bytes}`$ for each side. A side
  MUST NOT run a contract whose room does not fit its community, and MUST report
  each side whose room does not fit, with its room and `session_window_bytes`.
- A side MUST NOT hold a frame back for room in the session window.

So a side whose peer keeps to the contract never waits for room in the session
window. A message or a `Credit` of the peer's shows that the peer has read what
this side sent before what it answers. Portal's implementation acknowledges what
was read before it sends what was written on that stream after, so those bytes are
no longer held. Over a Portal that did not, a side could wait for an
acknowledgement on its way, and not for the peer's application. A conversation is counted until its last byte is acknowledged
([*Limits*](#limits)). A peer that grants credit for messages it has not read can
bring a side past $`\mathrm{ahead}`$, and hold back the side's other
conversations with it, as it can by not answering them. What the side holds is
then still at most the session window.

## Closing

A side closes when its application closes it. It then MUST NOT open a
conversation, and the conversations open on its side go on to their ends.

- A side that closes MUST send `Close(opened)` on its control stream, once,
  where `opened` is the number of conversations it opened, each on a stream of
  its own. The streams of conversations it opened before closing MAY be opened
  after the `Close` is sent; streams are not ordered with one another.
- A `Close` from the peer allows its streams numbered up to `opened` plus 1.
  A stream of the peer's numbered past that, arriving before or after the
  `Close`, is a violation of the session, and so is a second `Close`.
- Except where the session ends as a violation of the session, which closes it
  at once ([*Violations of the session*](#violations-of-the-session)), a side
  MUST NOT close Portal's session until it has sent its `Close`, holds
  the peer's, each stream that the peer's `Close` allows has arrived, no
  opening waits, and it counts no conversation ([*Limits*](#limits)). It MUST
  close the session then. It MUST end its half of its
  own control stream and let the peer's go. A conversation the peer opened
  before it learned of this side's close still runs to its end.

## Violations of the session

A break that is not within one conversation ends the session. A side MUST
treat each of these as a violation of the session:

- the first frame of a stream of the peer's, other than its stream 1, is not
  an `Opening`, or the stream is unreadable before it;
- an `Opening` names a kind the contract does not have, or a kind whose
  initial state the peer is not the sender of;
- a stream of the peer's is numbered past what its `Close` allows, or the
  peer sends a second `Close`;
- the peer's control stream carries a frame other than `Close` or `Fatal`,
  is unreadable, or ends before its `Close`.

A side that finds a violation of the session MUST end each open conversation
as a violation this side found, send `Fatal` on its control stream, reset
each conversation's stream it has not yet ended or reset, and each stream of
a waiting opening, with code 1, and close Portal's session. A side that
receives `Fatal` MUST end each open conversation as a violation the peer
found, reset each stream as a side that finds one does, and close Portal's
session: Portal's close lets open streams carry on, and a stream neither side
ends or resets keeps the session from ending. After either, it MUST NOT send
or take anything more.

## Lost

When Portal's session ends, as Portal declares once the peer has been gone
for `rejoin_budget_seconds`, a side gives each conversation the frames it
has read of its stream, past what [*Reading*](#reading) would give it, and
reads no more from Portal. Each conversation takes the whole messages among
them, as it would have otherwise: one the contract does not allow ends it as
a violation this side found. Each conversation still open then ends as lost. A
message whose `Part`s have not all arrived is discarded. The frames read ahead
are at most $`F`$ bytes of each stream ([*Reading*](#reading)), so the
bound holds to the end of the session ([bounds](bounds.md)). Nothing more is
sent.

A path that breaks and is found again within that budget is not seen here:
Portal carries each stream across it in order, without loss or repetition
([*Streams outlive their paths*](../proposals/contracts.md#building-on-prior-art)).
