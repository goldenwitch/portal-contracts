# Writing contracts

A contract is written in a notation, a small grammar, in a file such as
`store.contract`. The notation is a tool: the contract is its one
[encoding](../spec/encoding.md), which the notation compiles to, and two
writings with one meaning give one contract. This page covers the notation;
[the spec](../spec/index.md) holds the rules the contract follows.

## Kinds and rules

```text
# A comment runs to the end of its line.
kind run_command = desk:Run(argv bytes 4096) running
running = output running / outcome
output  = rescue:Stdout(data bytes 65536) / rescue:Stderr(data bytes 65536)
outcome = rescue:Exited(code u64) / rescue:Failed(reason text 256)
limit run_command 8
```

- A **rule** is a name, `=`, and an expression. A rule starts at the beginning
  of a line; a line that starts with white space continues the rule above it.
- `kind` marks a rule as a **kind** of conversation. Every conversation is of
  one kind, and starts in the kind's rule.
- A **message** is a side, a colon, a label, and its fields in parentheses,
  which a message without fields leaves out: `desk:Run(argv bytes 4096)`,
  `server:Listed`. A label names one message across the contract: each time a
  label appears, it is the same side and the same fields.
- Expressions: sequence is juxtaposition (`a:One b:Two`); alternatives are
  separated by `/`; `*`, `+` and `?` repeat or make optional what they follow;
  parentheses group. Right after a message, `(` begins its fields, so a group
  that follows a message without fields goes in a rule of its own:
  `x = b:B more` and `more = b:D more / b:Stop`, not `x = b:B (b:D)* b:Stop`.
- A rule can name itself only as the last thing it does, and only after a
  message, as `running` does above: the contract is a finite machine.
- Names are letters, digits, and `_`. A label begins with a capital letter
  (`Put`); a rule, a kind, a side, and a field begin with a lower-case one
  (`storing`, `put`, `server`, `key`).
- `kind`, `end`, `pace`, `cancel`, `limit`, and `include` are reserved.

A contract has two sides, named by the messages they send (`desk` and
`rescue` above). A side that only cancels, and sends nothing, is named in its
`cancel` line.

## States

Each point in a conversation is a **state**, and one side sends in each: the
state's messages all come from one side. A state that a rule begins is named
by the rule; the state a conversation finishes in is `end`.

The checker refuses a contract where:

- a state allows messages from both sides;
- a state allows one label twice;
- a conversation can reach a point from which it cannot end;
- a kind has no `limit`.

The generator (`contracts-build`) names each state in code by its rule, so it
needs every state other than the end to be the whole of a rule. Here
`running`, `output running`, and `outcome` are reached; `running` is a rule,
and each message of `output` and `outcome` leads back to `running` or to the
end. Where a state is part of a rule, the build fails and names it, and the fix
is to give it a rule:

```text
kind x = a:A b:B a:C          # the states after A and after B have no name
kind x = a:A asked            # each state is a rule
asked = b:B answered
answered = a:C
```

## Fields

A field is a name, a type, and a size: `key text 256`. The type says which
values a field carries, and how a side reads a value's bytes:

| Type | Size | A value that matches | In Rust |
| --- | --- | --- | --- |
| `bytes N` | 1 and up | at most N bytes | `Vec<u8>` |
| `exact N` | 1 and up | exactly N bytes | `[u8; N]` up to 64, `Box<[u8; N]>` past it |
| `text N` | 1 and up | at most N bytes of UTF-8 | `String` |
| `u64` | 8, which can be left out | 8 bytes, the first least significant | `u64` |
| `bool` | 1, which can be left out | the byte 0 or 1 | `bool` |

A size is a maximum: set it past what a value will be, such as a path to
4096 bytes. Sizes bound what a side holds, so the checker needs one for each
field.

A side refuses to send a value that does not match its field, and treats one
the peer sends as a violation, which ends the conversation. With typed
bindings, a value the types cannot carry does not compile; a `String` or a
`Vec<u8>` past its size is refused when it is sent.

## Version

A line `version 1.2.0` gives the contract a version, as
[SemVer 2.0.0](https://semver.org/spec/v2.0.0.html) writes one, pre-release
and build metadata included (`version 2.0.0-rc.1+build.7`). A contract has at
most one, anywhere among its lines. The version is part of the contract's
[encoding](../spec/encoding.md#version), so two contracts that differ only in
their versions are different contracts, and members holding them never meet.
Raise it for a change the machines do not show, such as a new meaning for a
value. `Contract::version` reads it, and the generated bindings carry it as
`VERSION`.

## Declarations

Three kinds of line declare more about a kind:

- `limit kind most`: at most `most` conversations of `kind` are open at once.
  Every kind has one.
- `cancel kind side reason`: `side` may cancel conversations of `kind`, with a
  reason of at most `reason` bytes of text, or of none with `reason` 0. A side
  without one may not cancel them.
- `pace kind side credit`: `side`'s messages in conversations of `kind` are
  paced. The peer starts by granting `credit` messages, and grants one more as
  it takes each, so `side` is never more than `credit` messages ahead of what
  the peer has taken. A paced side needs a message that leaves the
  conversation open, or pacing would have no effect.

## Room for what it sends

A contract is run in a community whose settings have a stream for each
conversation that its limits allow, and room in the session window for all that
each side can send in them before the other takes any of it
([conversations](../spec/conversations.md#room)). `contracts_portal::session`
gives the least settings that have both.

A kind in which a side can send as long as it likes takes the most: each
conversation of it counts as a whole `stream_window_bytes`. A lower `limit`
makes that less. So does a `pace` line, where the messages it lets be on their way
come to less than that window: `pace put client 16`, with messages of 64 KiB, still
fills one of 1 MiB.

The window is memory that each computer may need. While neither application takes
what it is sent, a computer holds what the other side has sent and what it has
sent itself, each up to the room its side needs, and QUIC has copies of some of
what is being sent.

## Including a contract

A contract can include one that a library defines, whose kinds then run beside
its own over one session:

```text
include remote desk viewer
```

- `include name side theirs` gives the included contract a name here, and says
  which of its sides one of this contract's is. That settles the other. A
  contract with an include names both its own sides.
- Each of its kinds and labels is part of this contract, qualified by the name:
  `remote.input`, `remote.Key`. So it can have names of this contract's.
- No other line or rule names an included kind.
- An include's name is not that of a kind or of another include, since each is
  a field of the bindings. One contract can be included under two names, which
  gives two separate sets of conversations.
- Each message carries its label, so an included one carries the include's name
  too.
- A contract with a `version` is not included: a contract has room for one. A
  library that changes what a value means renames its message.

What is included is a [contract](../spec/encoding.md), and not its text, so it
can have been built with includes of its own: `tools.screen.input`. Where it
comes from is the build's to say ([bindings](bindings.md#an-included-contract)).

## Names in code

`contracts-build` turns names into Rust:

| In the notation | In code |
| --- | --- |
| a label, `Put` | a struct, `store::Put`, with a field per field |
| a kind, `put` | a module, `store::put` |
| a state, `storing` | an enum of its messages, `store::put::Storing`, and a field of the sources struct, `storing` |
| a side, `server` | a module of its bindings, `store::server`; a struct per kind, `store::put::Server`; and its sources, `store::put::ServerSources` |
| a field, `key` | a struct field, `key` |
| an include, `remote` | a field of a side's `Bindings` and `Kinds`, `remote` |

A side's `Bindings` and `Running` take each kind's context type: the
contract's own kinds in order of name, and then each included contract's, in
order of the includes' names.

Names do not cross the wire: the contract numbers its sides and states, and
two sides that name them differently still hold one contract. A name that
would stand for two things in code, such as a state named `received` beside the
generated `Received`, fails the build, and the error says what clashes.
