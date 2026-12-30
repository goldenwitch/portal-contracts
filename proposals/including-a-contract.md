# Proposal: a contract includes another

A library can define conversations of its own, and an application can run them beside its own over one session. The
library writes a contract and binds it. The application's contract includes it, and the application passes the
library's bindings along with its own.

## Need

A session has one contract, which the community carries
([conversations](../spec/conversations.md#sides-and-contracts)), and its bindings cover every kind in it. A library that
adds conversations to an application, such as Portal Remote for a computer's screen, has to be part of that one
contract. Without a way to include it, each application copies the library's kinds into its own file and binds them
by hand.

## In the notation

```text
include remote desk viewer
precede remote.input write_image
```

- `include` gives the included contract a name here, `remote`, and says which of its sides one of this contract's is:
  `desk` is its `viewer`. A contract has two sides, so that settles the other.
- Each kind and label of the included contract becomes part of this one, qualified by the name: `remote.input`,
  `remote.Key`. A contract's own names have no dot, so an included name can't clash with them.
- An include's name differs from the other includes' and from this contract's kinds, since each is a field in the
  bindings.
- `precede` is the one line that can name an included kind. The included contract's other declarations, its messages and
  its rules stay as its author wrote them.
- An included contract can have includes, whose names are qualified again: `remote.clip.copy`. Including one contract
  under two names gives two separate sets of conversations.
- A contract with an include names both its own sides.
- A contract with a `version` can't be included, since a contract has room for one version. A library that changes what a
  value means renames its message, so that the change reaches the contract of every application that includes it.

The result is one contract. The spec changes in one place: a name in the [encoding](../spec/encoding.md#names) can be
several parts joined by single dots. A contract without includes keeps its encoding.

## Why it terminates

An include takes a contract, and not the text it was written in. A contract is an [encoding](../spec/encoding.md) that a
reader accepts, and the library publishes it with its two sides' names.

- **There is nothing left to expand.** The encoding holds kinds, messages and what is declared about them, and has no
  way to write an include. A contract that was built with includes already holds their kinds. So an include leads to no
  other, and no chain or cycle of them can arise.
- **Each include is a finite copy.** Reading an encoding ends, since a reader consumes a finite input once and refuses
  what isn't a contract. Its kinds and messages are then copied with their names qualified. No rule is evaluated.
- **The rules are as finite as before.** A rule of this contract can't refer to an included rule, so the argument that
  each kind has finitely many states ([`grammar.rs`](../contracts-check/src/notation/grammar.rs)) holds as it stands.
- **The checks run over the finite result.** `precede` is what joins the two parts, and a cycle in it is refused, as now.

An included kind keeps its machine. Qualifying each label in the same way keeps their order, so the states keep their
numbers, and an end can still be reached from every state. As between any two kinds, a contract makes no promise about
an application that has one conversation wait for another
([*Composition*](contracts.md#composition)).

## In the build

The library declares `links` in its `Cargo.toml`, as its crate's name in code, and its build then publishes its contract
as metadata. The application depends on the library as on any other crate, and its own build says where the contract
comes from, by the path of the module generated from it:

```rust
contracts_build::Build::new("rescue.contract")
    .include("remote", "::portal_remote::remote")   // the crate that publishes it, and the contract
    .compile()?;
```

- Cargo runs the application's build script again when the library's contract changes, and refuses two copies of the
  library.
- The generated code checks, as it compiles, that the library's module was generated from the contract that was included.
- `notation::compile_including` takes the included contracts beside the text, and refuses an `include` it wasn't given.

## In code

An included contract is one field in the bindings of each side, and one in what running them returns:

```rust
let running = rescue::machine::Bindings {
    write_image: ..,
    remote: portal_remote::shown(displays),   // remote::shown::Bindings, made by the library
}
.run(side)?;

let viewer = portal_remote::Viewer::new(running.remote.clone());   // on the desk's side
```

- The library's types are generated once, in the library, with its own names. Every application that includes it uses
  those.
- Leaving the field out doesn't compile, as with a kind.
- The library binds its kinds without knowing its side's number or its qualifier, which depend on the whole contract.
  Running the application's bindings gives it both.
- What the library gets back is its `Kinds`, a type of its own, which opens and cancels conversations. Closing the side
  is left to `Running`, which the application keeps.
- The application's `Bindings` and `Running` take the context types of its own kinds first, as now, and then each
  include's, in order of the includes' names.
- One library can be in several of an application's contracts, with either side: a program between two others can be the
  viewer over one session and be viewed over the other.
- The library's bindings also run by themselves, over a session whose contract is the library's own.

The generated code of both crates uses `contracts-behaviors`, so both depend on it from one source, as Cargo then builds
it once.

Code generated from a contract has its own names in it. The runner qualifies them as they pass from it, and takes the
qualifier off as they pass back, so the engine, the frames and the Portal adapter see one contract like any other.

## What the application takes on

- **Room in the session window.** Each kind ranked above another reserves its limit in stream windows
  ([conversations](../spec/conversations.md#precedence)). The check a side makes as it starts covers the included kinds
  too, and names the kind left without room.
- **Longer names on the wire.** Each message carries its label, so an included one carries its qualifier too.
- **Changes in the library.** The included contract is part of the application's, so a new version of it gives the
  application a new contract, and its communities and keys have to be minted again.

## Shown by

- An application and a library, each with its own contract, hold conversations of both over one session in memory and
  over a real one.
- A contract that uses every label and kind name of the one it includes compiles, and the included kinds have the states
  and numbers they have alone.
- One library, included by two applications that number its sides differently, runs unchanged in both.
- A contract includes one that has an include of its own.
- Changing only the library's contract builds the application again, with a new contract.
