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

After each change, the adapter takes the engine's list of the conversations that changed. It tells the reader of each
that waits, adds them to the runner's list, and tells the openings that wait for room in a kind that has some now.

## Where a conversation is

In the engine, where a conversation is on this side is one value, in
[`conversations.rs`](../contracts/src/conversations.rs) (`Place`, and `Now` while it is held). Each value has the parts that there are at that point and no
others: one that was let go has no messages to write, since it has no place for them.

| | |
| --- | --- |
| **New** | It hasn't begun. |
| **Waiting** | The peer opened it, and this side counts its kind at the limit. |
| **Open, without a stream** | This side opened it, and its first frame has yet to be written, which makes its stream. |
| **Open** | It goes on. |
| **Ended, without a stream** | It has ended, and its first frame has yet to be written. |
| **Ended** | It has ended. The application may have entries to take, and there may be frames to write. |
| **Violated** | This side found a violation, and has yet to reset the stream. |
| **Reset** | Its stream was reset. The application may have entries to take. |
| **Let go** | All was taken and handed over to be written, and this side ended its half of the stream. |
| **Let go, reset** | All was taken, and Portal has yet to say that the reset stream is done. |
| **Settled** | Its stream is done, and the application has yet to learn that it settled. |
| **Over** | The session is over. The application may have entries to take. |
| **Gone** | Nothing is left of it. |

These are the moves that it can make:

| From | To | As |
| --- | --- | --- |
| New | Open, without a stream | this side opens it |
| New | Open | the peer's opening arrives |
| New | Waiting | the peer's opening arrives, and there is no room |
| Waiting | Open | another of its kind is gone |
| Waiting | Gone | the peer resets its stream, or the session is over |
| Open, without a stream | Open | its first frame is given to be written |
| Open, without a stream | Ended, without a stream | this side cancels it, or its first message is its last |
| Open, without a stream | Violated | this side can't keep to it |
| Open, without a stream | Over | the session is over |
| Open | Ended | its last message, or a cancellation |
| Open | Violated | this side finds a violation, or can't keep to it |
| Open | Reset | the peer resets its stream |
| Open | Over | the session is over |
| Ended, without a stream | Ended | its first frame is given to be written |
| Ended, without a stream | Over | the session is over |
| Ended | Let go | all is taken and handed over |
| Ended | Reset | the peer resets its stream |
| Ended | Over | the session is over |
| Violated | Reset | this side resets its stream, or the peer does |
| Violated | Over | the session is over |
| Reset | Let go, reset | all is taken |
| Reset | Gone | all is taken, and its stream is done |
| Reset | Over | the session is over |
| Let go | Settled | its stream is done, and the application asks to learn |
| Let go | Gone | its stream is done, or the peer resets it |
| Let go, reset | Gone | its stream is done |
| Settled | Gone | the application has learned |

It counts against its kind's limit from when it is open, with a stream or without, until it is *Gone*.

## What follows from a change

A conversation's moves are the methods of `Conversation`, and nothing outside that file can change one otherwise. The
engine makes them in one way, `Conversations::change`. That compares the conversation before and after,
and works out:

- **what there is to do for it.** `Conversation::owes` says which of these are due, and `transmit` does them in this
  order: reset its stream, make its stream, tell the peer of credit, let go of it, write a frame.
- **whether others see it differently,** by `Conversation::seen`. If they do, it is on the list of those that changed.

So the lists can't fall behind the conversations, and no one is told where nothing differs.

## Changing it

- **A new thing that a conversation can have** goes in the values of `Now` or `Place` that have it.
- **A new move** is a method of `Conversation`, and goes in `MOVES` and in the table above.
- **Something new to do** goes in `Due`, in the order that it is done, with its condition in `owes`. `transmit` doesn't
  build until it does it.
- **Something new that others decide by** goes in `seen`, and in `answers` in the explorer, which is how a mistake there
  shows.
- **A new reason for the runner to look at a conversation** puts it in the runner's `due`.

## How it is checked

- With debug assertions, as in tests, each change is checked against `MOVES`.
- [The explorer](../contracts/tests/explore.rs) goes through every order of events for two sides of small contracts. It
  checks each one, and that each of `MOVES` comes up in some order. Where the engine answers a question about a
  conversation differently after an event, it checks that the conversation is on the list of those that changed.
- A test compares `MOVES` with the table above.
- [The runner's model](../model/Runner.tla) goes through a conversation only when it is due, and checks that each still
  comes to its end.
- Tests count how many streams are read, and how many conversations a step goes through, for a change in one of many.
