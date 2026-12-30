# Proposal: a side starts from its portal

Status: proposed, and implemented with it. It builds on Portal's session API
(goldenwitch/portal#37) and on a portal showing its community's manifest
(goldenwitch/portal#38). It closes #21.

## Need

The specification said the contract a member runs is the one its group's
extensions carry, so both members of a session hold the same contract and no
frame carries it ([conversations](../spec/conversations.md#sides-and-contracts)).
Nothing in the library read them. `Contracted::start(session, contract, side,
settings)` takes the contract from its caller, and the community's
`[session]` settings with it, which every caller copies out of the manifest
by hand. So the path the specification describes is the one no application
takes, and a desk and a machine built from different contracts meet anyway,
and find out conversation by conversation.

`start` also promises more than it does. It is `async` and returns a
`Result`, so an author reads its return as the contracted session having
started. It returns once it has opened its control stream, which Portal does
at once, peer or no peer (#21). Portal Rescue's machine took it at its word,
and tells the operator the desk is there before any desk is found
(goldenwitch/portal-rescue#12).

## Decisions taken (from review)

1. **The default starts from a portal.** `Contracted::start(portal, side)`
   reads the contract and the `[session]` settings from its community's
   manifest, checks them as `start` does today,
   waits until the session has started, and starts the side. An application
   keeps `portal.state()` before it hands the portal on, to watch the session
   while it waits.
2. **The general path is `start_with`.** `Contracted::start_with(session,
   contract, side, settings)` starts a side over any `Session`, such as the
   one in memory that tests use, with a contract and settings its caller
   gives. The default takes the short name.
3. **Both keep the promise their shape makes.** `Session` gains `started()`:
   Portal's waits for its state's `started()`, and a session in memory has
   started when it is made. `start` and `start_with` return once it has. A
   session that ends first is `StartError::NotStarted`, with how it ended.
   Dropping the future stops the wait and lets the session go.
4. **The community carries the contract, under the extension `contracts`.**
   Portal has extensions at two scopes: a community's, in its manifest, which
   its community hash covers, and a group's, in its `portal.key`, which its
   `group_key` covers. The contract lives in the community's, for now: it is
   chosen once, when the community is minted, and every group minted in it
   holds it, rather than at each group's minting. A disagreement is safe in
   either scope, as its members never meet, but it is a dead portal; fewer
   mintings leave fewer chances for one. Portal advises an extension layer to
   name its extensions after itself, so it is `contracts`. Its value is the
   contract's encoding, and it is not secret. The specification names it.
5. **Minting puts it there.** `contracts_portal::extensions(&contract)` is the
   community's extensions holding the contract, for its `ManifestSettings`.
   `portal-cli mint` takes the same from a community source, written as
   `contracts = { hex = "…" }` in its `[extensions]` table.
6. **A missing or different contract is said plainly.** `start` refuses a
   portal whose community carries no contract (`StartError::NoContract`) or one
   it cannot read (`StartError::UnreadableContract`). Bindings generated from one
   contract and run on a side of another report `Unbound::OtherContract`, not
   `OtherSide`.

## API sketch

Minting, once for the community:

```rust
let manifest = Manifest::new(ManifestSettings {
    extensions: contracts_portal::extensions(&store::contract()),
    ..settings
})?;
let key = PortalKey::from_secret(manifest, "store".into(), &mut secret)?;
```

Each member:

```rust
let portal = Portal::open(portal::turn("portal.key")?, Surface::listen(&[address]))?;
let state = portal.state();                          // to watch while it waits
let side = Contracted::start(portal, store::server::SIDE).await?;
let running = serve(side, values)?;                  // Unbound::OtherContract if the community's differs
```

A test over a session in memory:

```rust
let (one, other) = memory::pair();
let side = Contracted::start_with(one, store::contract(), store::client::SIDE, &settings).await?;
```

## What does not change

- The encoding, the frames, and every rule of the conversations.
- What `start` checks: the contract's streams and its room fit the community, and
  its bound fits in 64 bits.

## Implementation outline

- `contracts-portal`: `Session::started`; `start_with`; `Contracted::<Portal>::start`;
  `EXTENSION`, `extensions`, and `settings` (a community's `[session]` table as
  the checker takes it); `StartError`'s new variants.
- `contracts-behaviors`: `Unbound::OtherContract`.
- `spec/conversations.md`: the contract in the community's extensions, its
  name, and its value.
- The quick start, the store example, and the tests follow; the tests over
  real portals mint their keys with the contract and start from the portal.
