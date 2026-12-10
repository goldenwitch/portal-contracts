# Portal Contracts

Contracts let two peers exchange typed messages in conversations that a
protocol defines, over a Portal session, with both peers holding the same
protocol. Each conversation travels on a stream of the session's own, and a
protocol says how its conversations proceed, are paced, share the session, and
end; the library judges a protocol before it is used and holds both peers to it
while it runs.

Contracts build on [Portal](https://github.com/goldenwitch/portal), whose
groups agree on their contracts through
[extensions](https://github.com/goldenwitch/portal/blob/main/spec/extensions.md),
and the Portal adapter is the crate that knows Portal: the checker and the
runtime depend on ordered, reliable streams that a session carries.

The proposals say what contracts must do, and the implementation is being
built against them. Start with
[the protocol layer's proposal](proposals/contracts.md).

## Repository map

- Proposals: the intentions and outcomes contracts are to meet, grounded in
  prior art, before the mechanism. [Contracts](proposals/contracts.md) is the
  protocol layer, which writes protocols down, judges them, and holds both
  sides to them; [behaviors](proposals/behaviors.md) is the layer where
  developers connect their application to it, in both directions.
- [Specifications](spec/index.md): the normative documents, which follow from
  the proposals.
- [Research](research/): surveys of the session-types literature behind the
  proposals, with their notes. The
  [full-text survey](research/reports/multiparty-session-types-survey-2.md) is
  the one the protocol layer's proposal cites.
- [`contracts-check`](contracts-check/src/lib.rs): the checker, a library of
  its own with no I/O, which reads a contract in its one
  [encoding](spec/encoding.md) and refuses input that is not that encoding,
  and produces that encoding from machines not in canonical form, including
  ones written in a notation for tests and tools.
- [`contracts`](contracts/src/lib.rs): the runtime, which holds a session to a
  contract; its engine holds one side, with no I/O, and its wire module puts
  frames on a conversation's stream.
- [`contracts-portal`](contracts-portal/src/lib.rs): the Portal adapter, the
  one crate that knows Portal: it runs the side the application chooses of
  its group's contract over a portal's session, a stream for each
  conversation. Its `memory` module is a session in memory, for tests.
- [`contracts-behaviors`](contracts-behaviors/src/lib.rs): the behavior
  layer, untyped so far: behaviors bound to messages, ends, and settling,
  sources bound to sending states, and a context for each conversation, run
  over a side the adapter started
  ([proposal](proposals/behaviors.md)).

## Development

The acceptance gate:

```sh
bash ci/spdx.sh
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets
cargo build -p contracts-check --target thumbv7em-none-eabi
bash ci/math.sh
```

## Licensing

**Dual-license (BUSL-1.1 + Commercial):**

- **Community**: Business Source License 1.1 (BUSL-1.1) with an Additional Use
	Grant permitting Production Use if you and your affiliates made **less than
	100 million US dollars** in combined gross revenue in the prior fiscal year.
	See [`LICENSE`](LICENSE).
- **Commercial/Enterprise**: available under a separate agreement. See
	[`COMMERCIAL-TERMS.md`](COMMERCIAL-TERMS.md).

*Change Date/License*: [`LICENSE`](LICENSE) specifies a Change License of
**MIT** on **2030-11-28**.

Every source file opens with `SPDX-License-Identifier: BUSL-1.1`, which
[`ci/spdx.sh`](ci/spdx.sh) checks; `ci/spdx.sh --fix` adds it to new files.
