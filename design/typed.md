# Design: the typed layer

This note designs the typed layer that `proposals/behaviors.md` asks for
(*Typed*, *Reading one's own conversation*, *Stock sources*, *Testable without
time*), in pseudocode, before any code. Its example is rescue
(goldenwitch/portal-rescue), whose two sides were written untyped and showed
what typed bindings must give. Where this note says how something is done, it
is a proposal for agreement.

## What it builds on

- **The architecture is established.** Toolchains from the session-type
  literature compile a protocol description into types of the host language
  (Scribble and νScr into Java, OCaml, Go and Rust; Rumpsteak into Rust). Two
  generate callbacks rather than typestate: Hu and Yoshida's endpoint APIs
  offer a callback for each branch state, which gives static safety for branch
  handling (FASE 2016, §3), and STScript generates a callback per state and a
  cancellation handler (CC 2021). Behaviors and sources are that callback
  style already; the typed layer generates typed forms of them
  ([survey notes](../research/notes/multiparty-session-types-survey-2/implementations.md)).
- **The tools themselves are not reused.** Scribble and νScr describe
  multiparty global types and have no pacing, cancellation, limits,
  precedence, or byte sizes; νScr's README says it "is not ready for
  production", and Rumpsteak's that it is not for "production applications",
  with its crate last published in 2021.
- **Rust's working solution for a schema file is `prost-build`.** A build
  script compiles the schema into a file in `OUT_DIR`, which the crate
  includes; schema errors are build errors, and the generated code is ordinary
  Rust that an editor reads. The typed layer does the same.
- **The notation compiler is the front end.** `contracts-check`'s notation
  already parses a writing, canonicalizes it, and names its sides and states.
  The contract stays its encoding; the notation stays one way to produce it.

## The one declaration

The notation gains a type for each field. A type does not cross the wire, as a
field's name does not: two writings that differ only in their types are one
contract. A type with a fixed length gives the field its size.

```text
kind write_image = desk:Write(path text 4096, serial text 1024, length u64) deciding
deciding  = machine:Refused(reason text 4096) / machine:Ready sending
sending   = desk:Chunk(offset u64, data bytes 65536) sending
          / desk:Finish(length u64, sha256 bytes =32) verifying
verifying = machine:Written / machine:Failed(reason text 4096)
```

| Type | Rust | Size | Checked on receipt |
| --- | --- | --- | --- |
| `u64` | `u64` | 8 | exactly 8 bytes, little-endian |
| `bool` | `bool` | 1 | the byte 0 or 1 |
| `text N` | `String` | N | UTF-8 |
| `bytes N` | `Vec<u8>` | N | nothing more |
| `bytes =N` | `[u8; N]` | N | exactly N bytes |

A field with no type is `bytes N`, so untyped writings keep their meaning. The
value check the spec allows ([*Checking values*](../spec/conversations.md#checking-values))
is generated from the types, and set by the generated code.

## Generation

```text
// build.rs
contracts_build::compile("rescue.contract")    // writes rescue.rs to OUT_DIR

// src/lib.rs
contracts::include_contract!("rescue")         // a module `rescue`
```

The module holds the contract's bytes, its value check, and for each kind:

```text
rescue::write_image
    struct Write  { path: String, serial: String, length: u64 }
    struct Chunk  { offset: u64, data: Vec<u8> }
    struct Finish { length: u64, sha256: [u8; 32] }
    struct Failed { reason: String }   // and Refused
    // For each state, the messages it allows, as one enum per sender:
    enum Deciding  { Refused(Refused), Ready }       // what the machine may send there
    enum Sending   { Chunk(Chunk), Finish(Finish) }  // what the desk may send there
    enum Verifying { Written, Failed(Failed) }
```

Each side has a generated set of bindings: `rescue::machine::Bindings` and
`rescue::desk::Bindings`. The side, and each kind's states and labels, are
fixed by the generation; nothing is found by name while running.

## The machine, typed

Bindings are a struct with one field for each sending state, so a missing
source is a compile error (*Complete before running*), and a source returns
its state's enum, so a message its state does not allow cannot be written.

```text
let bindings = rescue::machine::Bindings {
    evidence: evidence::Machine {
        sections: |_, _| stock::list(world.evidence() as Section..., Collected),
    },
    inventory: inventory::Machine {
        disks: |_, _| stock::list(world.disks() as Disk..., Listed),
    },
    write_image: write_image::Machine {
        in_order: true,
        // A context type of this kind's own: what a write keeps.
        context: |write: &Write| WriteContext { target, length, opened, failed, open },
        deciding: |cx, _write| stock::once(async {
            match world.open(&cx.target, cx.length) {
                Ok(disk) => { cx.opened.set(disk); Deciding::Ready }
                Err(why) => Deciding::Refused(Refused { reason: why })
            }
        }),
        on_chunk: returning_credit(|cx, chunk: Chunk| async { write chunk.data at chunk.offset }),
        verifying: |cx, finish: Finish| stock::once(async {
            Verifying::Written or Verifying::Failed(Failed { reason })
        }),
    },
    reboot: reboot::Machine {
        answering: |_, _| stock::once(async { writes.none_open().await; Answering::Rebooting }),
        on_ack: |_, _| async { writes.none_open().await; world.reboot() },
    },
    hello: hello::Machine::default(),   // nothing to bind: the machine opens it
};
let running = bindings.run(side)?;     // the value check is set here
running.hello.open(Hello { boot }, ())?;
```

## The desk, typed

The desk reads each conversation it opens as a stream (*Reading one's own
conversation*): no behavior forwards an answer, and no channel is kept for it.

```text
let running = rescue::desk::Bindings {
    write_image: write_image::Desk {
        context: no context needed from an opening this side receives,
        sending: |cx: &Image, _ready| image chunks as Sending::Chunk..., then Sending::Finish,
    },
    reboot: reboot::Desk {
        acknowledging: |_, _| stock::once(async { Acknowledging::Ack }),
    },
    hello: hello::Desk { on_hello: |_, hello: Hello| report hello.boot },
    ..
}.run(side)?;

async fn write_image(disk, image) -> Result<Written, Interrupted> {
    let mut conversation = running.write_image.open_when_room(Write { path, serial, length }, image).await?;
    while let Some(entry) = conversation.next().await {
        match entry {
            Received::Ready => continue,
            Received::Written => return Ok(Written::Written),
            Received::Refused(r) => return Ok(Written::Refused(r.reason)),
            Received::Failed(f) => return Ok(Written::Failed(f.reason)),
            Ended(end) => return Err(Interrupted::Ended(end)),
        }
    }
}
```

`Received` holds the messages the peer sends in the kind, typed. A kind's
entries go either to behaviors or to the stream that opened it, chosen per
kind; both are ways the one runner takes entries.

## Testing without time

```text
use contracts_behaviors::test::{pair, idle, within};   // a session in memory, a paused clock

#[contracts_behaviors::test]        // a current-thread runtime with the clock paused
async fn a_disk_too_small_is_refused() {
    let (desk, machine) = pair(rescue::CONTRACT).await;
    ...
    within(desk.write_image(...)).await;   // fails only if every task waits
    idle().await;                          // returns once no task can go on
}
```

## What this leaves open

- **Several messages of one label in a kind.** A label belongs to one message
  across the contract, so a struct per label is one per message; a message
  used in several kinds is generated once, in the contract's module, and used
  from each.
- **Types beyond the table.** An application with a type of its own, such as
  a structure it serializes, gives its field `bytes N`, and converts. A
  `FieldType` trait would let it plug that conversion into the generated
  code; it is left until an application needs it.
- **Windows** take the same generated messages, and are designed after this
  layer (goldenwitch/portal-contracts#11).
