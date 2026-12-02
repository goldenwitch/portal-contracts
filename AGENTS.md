# Portal Contracts
Portal Contracts is a library that lets two peers exchange typed messages in conversations a protocol defines, over a reliable, ordered byte stream, with both peers holding the same protocol.

Prefer reading files yourself and prefer reading the whole file to guessing the line count.

The proposal in proposals/ states the outcomes contracts must meet. Change an outcome only with a human decision, and record the change in the proposal.

## Prompting
When calling agents, use the minimal prompt you can imagine. Focus on outcomes and the abstraction level, let the agents reason for themselves and review their work for places you can improve, reduce, and consolidate.

## Hard Invariants
- The checker MUST be a library of its own, with no I/O and no async.
- Only the Portal adapter MAY know Portal. The checker and the runtime MUST know only a reliable, ordered byte stream.
- Portal MUST NOT depend on this repository.
- A contract MUST have one canonical form, and peers MUST agree on a contract by the equality of its canonical form.
- Each state of a conversation's machine that is not an end MUST have exactly one side that may send, and the messages leaving a state MUST have distinct labels.
- Signals either side may send from any state, such as credit, cancellation, failure reasons, and superseding values, MUST live beside the conversations' machines, never in them.
- A machine MUST be accepted only if an end can be reached from each of its states, checked without the library's lost end.
- Each side MUST hold its peer to the contract from its own evidence, and a violation MUST end the conversation.
- Each outcome a design choice serves MUST either rest on cited prior art or be listed in the proposal under Beyond prior art, with its own correctness argument.
