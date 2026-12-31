# What is done next

A side of a contract can have very many conversations open. When something happens in one, the library does what
follows from it in that one, and doesn't go through the others. So the same work takes about as long in many small
conversations as in a few large ones, and an application can try many things at once and keep the first that answers.

[The specification](../spec/conversations.md) has the rules for a conversation, and any implementation follows them. This
page is about how this one finds what they ask for next.

## Who does what

| | | It learns what to do from |
| --- | --- | --- |
| The **engine** ([`engine.rs`](../contracts/src/engine.rs)) | holds every conversation, and does no I/O | calls, and lists of what is due |
| The **driver**, in the adapter ([`contracts-portal`](../contracts-portal/src/lib.rs)) | hands what the engine gives to the writers | any change |
| A **writer**, one for each stream | writes, ends or resets its stream | the driver |
| A **reader**, one for each stream | gives the engine the stream's frames | its stream, and changes in its own conversation |
| The **runner** ([`running.rs`](../contracts-behaviors/src/running.rs)) | takes the journals, and runs the application's sources and behaviors | the conversations that changed, and those it did something for |

After each change, the adapter takes the engine's list of the conversations that changed. It tells the reader of each,
adds them to the runner's list, and tells the openings that wait for room in a kind that has some now.

## A conversation in the engine

```mermaid
stateDiagram-v2
    direction LR
    state "Open" as open
    state "Ended" as ended
    state "Let go" as released
    state "Settled" as settled
    [*] --> open : opened here, or taken
    open --> ended : its kind's end, cancelled,<br/>a violation, or lost
    ended --> released : its journal is taken<br/>and its frames are written
    released --> settled : its stream is done, and<br/>the application asks to learn
    released --> [*] : its stream is done
    settled --> [*] : the application has learned
```

It counts against its kind's limit until it leaves. On the way, it can be on these lists, which `transmit` goes by in
this order:

| List | A conversation is on it when |
| --- | --- |
| `resets` | this side found a violation, and has yet to reset the stream |
| `unopened` | it is this side's, and its stream has yet to be opened |
| `credit` | it is open, and the peer has yet to be told of credit |
| `release` | it has ended, and is ready to be let go |
| `frames` | it has frames to write |

One that has a frame being written is on neither `credit` nor `frames` until the writer says that it was written. What
waits is still in the engine then, where a cancellation can drop it.

`Due::file` has the condition for each list. The engine calls it for a conversation each time that one changes, and it
puts the conversation on the lists where it belongs and takes it off the others.

## Changing it

- **A change to a conversation is followed by `file`.** Otherwise it stays on the lists that it was on, and no one is
  told.
- **Something new to do** is a list in `Due` with its condition, and a place in `transmit`.
- **A new reason for the runner to look at a conversation** puts it in the runner's `due`.
- **Room in a kind is told to all that wait for it,** since the first may have no use for it.

These find a step that was forgotten:

- `Engine::is_filed` works out the lists anew from every conversation, and [the
  explorer](../contracts/tests/explore.rs) compares them after each event, in every order that events can come in.
- [The runner's model](../model/Runner.tla) goes through a conversation only when it is due, and checks that each still
  comes to its end.
- Tests count how many streams are read, and how many conversations a step goes through, for a change in one of many.
