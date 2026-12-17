// SPDX-License-Identifier: BUSL-1.1
//! The encoding: one for each contract, and nothing else read as one.

use contracts_check::{FieldType, Problem, Side, notation, read};

/// The contract of `spec/encoding.md`'s test vector.
const VECTOR: &str = "\
kind ask = asker:Request(q text 64) answer
answer = answerer:Part(chunk bytes 1024) answer / answerer:Done / answerer:Refuse
cancel ask asker 32
cancel ask answerer 32
limit ask 4
pace ask answerer 2
";

/// The test vector's encoding, as `spec/encoding.md` writes it.
fn vector_hex() -> &'static str {
    let spec = include_str!("../../spec/encoding.md");
    let section = &spec[spec.find("## Test vector").expect("the section")..];
    let start = section.find("```text\n").expect("the block") + "```text\n".len();
    let end = start + section[start..].find("```").expect("its end");
    &section[start..end]
}

fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).expect("ascii"), 16).expect("hex"))
        .collect()
}

#[test]
fn the_test_vector() {
    let compiled = notation::compile(VECTOR).expect("contract");
    assert_eq!(compiled.contract().bytes(), hex(vector_hex()));
    assert_eq!(compiled.side("answerer"), Some(Side::Zero));
    let read = read(&hex(vector_hex())).expect("reads");
    assert_eq!(&read, compiled.contract());
    let ask = read.kind("ask").expect("ask");
    assert_eq!(ask.end(), 2);
    assert_eq!(ask.pace(Side::Zero), Some(2));
    assert_eq!(ask.cancel(Side::One), Some(32));
    assert_eq!(ask.limit(), 4);
}

/// Writes contracts by hand, so that each rule can be broken alone.
#[derive(Default)]
struct Bytes(Vec<u8>);

impl Bytes {
    fn u8(mut self, n: u8) -> Self {
        self.0.push(n);
        self
    }
    fn u32(mut self, n: u32) -> Self {
        self.0.extend_from_slice(&n.to_be_bytes());
        self
    }
    fn text(self, s: &str) -> Self {
        let mut b = self.u32(s.len() as u32);
        b.0.extend_from_slice(s.as_bytes());
        b
    }
    /// A message with no fields.
    fn message(self, label: &str, side: u8) -> Self {
        self.text(label).u8(side).u32(0)
    }
    fn state(self, moves: &[(u32, u32)]) -> Self {
        let mut b = self.u32(moves.len() as u32);
        for &(m, to) in moves {
            b = b.u32(m).u32(to);
        }
        b
    }
    /// No cancellation or pacing, a limit of 1, and nothing below.
    fn plain(self) -> Self {
        self.u8(0).u8(0).u8(0).u8(0).u32(1).u32(0)
    }
}

/// `A` from side 0 then `B` from side 1, in a kind named `k`, with each kind's tail given.
fn ask_answer(tail: impl FnOnce(Bytes) -> Bytes) -> Vec<u8> {
    let b = Bytes::default()
        .u32(2)
        .message("A", 0)
        .message("B", 1)
        .u32(1)
        .text("k")
        .u32(3)
        .state(&[(0, 1)])
        .state(&[(1, 2)])
        .state(&[]);
    tail(b).0
}

fn refused(bytes: &[u8]) -> &'static str {
    match read(bytes) {
        Ok(contract) => panic!("accepted: {contract:?}"),
        Err(error) => match error.problem {
            Problem::Encoding(rule) => rule,
            other => panic!("not an encoding problem: {other:?}"),
        },
    }
}

#[test]
fn a_hand_written_contract_reads() {
    let contract = read(&ask_answer(Bytes::plain)).expect("reads");
    let k = contract.kind("k").expect("k");
    assert_eq!(k.states()[0].sender(), Some(Side::Zero));
    assert_eq!(k.states()[1].sender(), Some(Side::One));
    assert_eq!(k.end(), 2);
}

#[test]
fn the_input_is_read_whole_and_no_further() {
    let good = ask_answer(Bytes::plain);
    for end in 0..good.len() {
        assert_eq!(
            refused(&good[..end]),
            "the input ends early",
            "prefix of {end}"
        );
    }
    // Bytes after the kinds are read as a version, and must be one.
    let mut longer = good.clone();
    longer.push(0);
    assert_eq!(refused(&longer), "the input ends early");
    let versioned = ask_answer(|b| b.plain().text("1.0.0"));
    let mut longer = versioned.clone();
    longer.push(0);
    assert_eq!(refused(&longer), "bytes follow the contract");
}

#[test]
fn a_version_follows_the_kinds_and_its_absence_is_no_bytes() {
    let plain = read(&ask_answer(Bytes::plain)).expect("reads");
    assert_eq!(plain.version(), None);
    let versioned = read(&ask_answer(|b| b.plain().text("1.2.0-rc.1+build.5"))).expect("reads");
    assert_eq!(versioned.version(), Some("1.2.0-rc.1+build.5"));
    assert_eq!(versioned.kinds(), plain.kinds());
    assert_eq!(versioned.messages(), plain.messages());
    assert_ne!(versioned, plain, "a contract's identity is its encoding");
    // Build metadata is part of the encoding too.
    let built = read(&ask_answer(|b| b.plain().text("1.2.0-rc.1+build.6"))).expect("reads");
    assert_ne!(built, versioned);
}

#[test]
fn a_version_is_semver_in_its_one_spelling() {
    for good in [
        "0.0.0",
        "1.2.3",
        "10.20.30",
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0-0.3.7",
        "1.0.0-x.7.z.92",
        "1.0.0-x-y-z.--",
        "1.0.0-alpha+001",
        "1.0.0+20130313144700",
        "1.0.0-beta+exp.sha.5114f85",
        "1.0.0+21AF26D3----117B344092BD",
    ] {
        let contract = read(&ask_answer(|b| b.plain().text(good))).expect(good);
        assert_eq!(contract.version(), Some(good));
    }
    for bad in [
        "",
        "1",
        "1.2",
        "1.2.3.4",
        "01.2.3",
        "1.02.3",
        "1.2.03",
        "v1.2.3",
        "1.2.3-",
        "1.2.3+",
        "1.2.3-01",
        "1.2.3-alpha..1",
        "1.2.3-alpha_1",
        "1.2.3+build..1",
        "1.2.3 ",
        " 1.2.3",
        "1.2.3-é",
        "-1.2.3",
        "1.-2.3",
    ] {
        assert_eq!(
            refused(&ask_answer(|b| b.plain().text(bad))),
            "a version is not a SemVer 2.0.0 version in its one spelling",
            "{bad:?}"
        );
    }
}

#[test]
fn fields_have_a_type_the_encoding_has_and_a_size_it_allows() {
    let with_field = |ty: u8, size: u32| {
        let b = Bytes::default()
            .u32(2)
            .text("A")
            .u8(0)
            .u32(1)
            .u8(ty)
            .u32(size)
            .message("B", 1)
            .u32(1)
            .text("k")
            .u32(3)
            .state(&[(0, 1)])
            .state(&[(1, 2)])
            .state(&[]);
        b.plain().0
    };
    for (ty, size) in [(0, 1), (1, 1), (2, 1), (3, 8), (4, 1)] {
        read(&with_field(ty, size)).expect("a field the encoding allows");
    }
    assert_eq!(
        refused(&with_field(5, 1)),
        "a field's type is not one the encoding has"
    );
    for (ty, size) in [(0, 0), (1, 0), (2, 0), (3, 4), (4, 2)] {
        assert_eq!(
            refused(&with_field(ty, size)),
            "a field's size is not one its type allows",
            "type {ty}, size {size}"
        );
    }
}

#[test]
fn flags_sides_and_indices_are_in_range() {
    assert_eq!(
        refused(&ask_answer(|b| b.u8(2).u8(0).u8(0).u8(0).u32(1).u32(0))),
        "a flag is neither 0 nor 1"
    );
    let side = Bytes::default().u32(1).message("A", 2).0;
    assert_eq!(refused(&side), "a side is neither 0 nor 1");
    let index = Bytes::default()
        .u32(1)
        .message("A", 0)
        .u32(1)
        .text("k")
        .u32(2)
        .state(&[(1, 1)])
        .state(&[])
        .plain()
        .0;
    assert_eq!(refused(&index), "an index is out of range");
}

#[test]
fn names_are_letters_digits_and_underscores() {
    for bad in ["", "A-B", "A B", "Ä"] {
        let bytes = Bytes::default()
            .u32(1)
            .message(bad, 0)
            .u32(1)
            .text("k")
            .u32(2)
            .state(&[(0, 1)])
            .state(&[])
            .plain()
            .0;
        assert_eq!(
            refused(&bytes),
            "a name is not one or more ASCII letters, digits, or `_`",
            "{bad:?}"
        );
    }
}

#[test]
fn messages_have_one_order_and_side_zero_sends_the_first() {
    let swapped = Bytes::default()
        .u32(2)
        .message("B", 1)
        .message("A", 0)
        .u32(1)
        .text("k")
        .u32(3)
        .state(&[(1, 1)])
        .state(&[(0, 2)])
        .state(&[])
        .plain()
        .0;
    assert_eq!(
        refused(&swapped),
        "messages are not in strictly ascending order of label"
    );
    let sides = Bytes::default()
        .u32(2)
        .message("A", 1)
        .message("B", 0)
        .u32(1)
        .text("k")
        .u32(3)
        .state(&[(0, 1)])
        .state(&[(1, 2)])
        .state(&[])
        .plain()
        .0;
    assert_eq!(refused(&sides), "message 0 is not sent by side 0");
    let unused = Bytes::default()
        .u32(3)
        .message("A", 0)
        .message("B", 1)
        .message("C", 1)
        .u32(1)
        .text("k")
        .u32(3)
        .state(&[(0, 1)])
        .state(&[(1, 2)])
        .state(&[])
        .plain()
        .0;
    assert_eq!(refused(&unused), "a message is the message of no move");
}

/// One kind over messages `A`, `B` (side 0) and `C` (side 1), with the states given.
fn machine(states: &[&[(u32, u32)]]) -> Vec<u8> {
    let mut b = Bytes::default()
        .u32(3)
        .message("A", 0)
        .message("B", 0)
        .message("C", 1)
        .u32(1)
        .text("k")
        .u32(states.len() as u32);
    for moves in states {
        b = b.state(moves);
    }
    b.plain().0
}

#[test]
fn machines_have_one_sender_to_a_state_and_moves_in_order() {
    assert_eq!(
        refused(&machine(&[&[(1, 1), (0, 1)], &[(2, 2)], &[]])),
        "a state's moves are not in strictly ascending order of message"
    );
    assert_eq!(
        refused(&machine(&[&[(0, 1), (0, 1)], &[(1, 2), (2, 2)], &[]])),
        "a state's moves are not in strictly ascending order of message"
    );
    assert_eq!(
        refused(&machine(&[&[(0, 1)], &[(1, 2), (2, 2)], &[]])),
        "a state's moves are messages of both sides"
    );
}

#[test]
fn machines_open_with_a_message_and_can_always_end() {
    assert_eq!(refused(&machine(&[&[], &[(0, 1)]])), "state 0 is an end");
    assert_eq!(
        refused(&machine(&[&[(0, 1), (1, 2)], &[(2, 1)], &[]])),
        "a state cannot reach an end"
    );
}

#[test]
fn states_are_numbered_by_the_walk() {
    // The same machine as `0 -A-> 1 -C-> 2`, with its last two states exchanged.
    let good = machine(&[&[(0, 1), (1, 1)], &[(2, 2)], &[]]);
    read(&good).expect("reads");
    assert_eq!(
        refused(&machine(&[&[(0, 2), (1, 2)], &[], &[(2, 1)]])),
        "states are not numbered by the breadth-first walk"
    );
    // A state the walk never meets.
    assert_eq!(
        refused(&machine(&[&[(0, 2), (1, 2)], &[(2, 2)], &[]])),
        "states are not numbered by the breadth-first walk"
    );
}

#[test]
fn equivalent_states_are_one_state() {
    // After `A` and after `B`, only `C` can follow: the two states are equivalent.
    assert_eq!(
        refused(&machine(&[&[(0, 1), (1, 2)], &[(2, 3)], &[(2, 3)], &[]])),
        "two states of a kind are equivalent"
    );
    // Two ends are equivalent too.
    assert_eq!(
        refused(&machine(&[&[(0, 1), (1, 2)], &[], &[]])),
        "two states of a kind are equivalent"
    );
}

#[test]
fn declarations_have_an_effect() {
    let paced = |side: u8, w: u32| {
        ask_answer(move |b| {
            let b = b.u8(0).u8(0);
            let b = if side == 0 {
                b.u8(1).u32(w).u8(0)
            } else {
                b.u8(0).u8(1).u32(w)
            };
            b.u32(1).u32(0)
        })
    };
    // Side 0's `A` leaves the conversation open; side 1's only message ends it.
    read(&paced(0, 1)).expect("reads");
    assert_eq!(refused(&paced(0, 0)), "a credit window is 0");
    // A reason of at most 0 bytes: the side may cancel, with no reason.
    read(&ask_answer(|b| {
        b.u8(1).u32(0).u8(0).u8(0).u8(0).u32(1).u32(0)
    }))
    .expect("a reason of 0");
    assert_eq!(
        refused(&paced(1, 1)),
        "a paced side has no move that leaves the conversation open"
    );
    assert_eq!(
        refused(&ask_answer(|b| b.u8(0).u8(0).u8(0).u8(0).u32(0).u32(0))),
        "a limit is 0"
    );
}

#[test]
fn a_kind_has_a_state() {
    let bytes = Bytes::default()
        .u32(1)
        .message("A", 0)
        .u32(1)
        .text("k")
        .u32(0)
        .plain()
        .0;
    assert_eq!(refused(&bytes), "a kind has no state");
}

#[test]
fn a_label_comes_before_the_longer_labels_it_begins() {
    let two = |first: &str, second: &str| {
        Bytes::default()
            .u32(2)
            .message(first, 0)
            .message(second, 1)
            .u32(1)
            .text("k")
            .u32(3)
            .state(&[(0, 1)])
            .state(&[(1, 2)])
            .state(&[])
            .plain()
            .0
    };
    read(&two("A", "AB")).expect("reads");
    read(&two("AB", "B")).expect("reads");
    assert_eq!(
        refused(&two("B", "AB")),
        "messages are not in strictly ascending order of label"
    );
}

/// Kinds `a`, `b`, `c`, each `A` then end, each with a limit of 1, and the `below` given.
fn kinds(below: [&[u32]; 3]) -> Vec<u8> {
    let mut b = Bytes::default().u32(1).message("A", 0).u32(3);
    for (name, below) in ["a", "b", "c"].into_iter().zip(below) {
        b = b
            .text(name)
            .u32(2)
            .state(&[(0, 1)])
            .state(&[])
            .u8(0)
            .u8(0)
            .u8(0)
            .u8(0)
            .u32(1)
            .u32(below.len() as u32);
        for &k in below {
            b = b.u32(k);
        }
    }
    b.0
}

#[test]
fn precedence_is_ordered_acyclic_and_reduced() {
    let contract = read(&kinds([&[1], &[2], &[]])).expect("reads");
    assert!(contract.takes_precedence("a", "c"));
    assert_eq!(
        refused(&kinds([&[2, 1], &[], &[]])),
        "a kind's `below` is not in strictly ascending order"
    );
    assert_eq!(refused(&kinds([&[0], &[], &[]])), "a kind is below itself");
    assert_eq!(
        refused(&kinds([&[1], &[2], &[0]])),
        "kinds take precedence over one another in a cycle"
    );
    assert_eq!(
        refused(&kinds([&[1, 2], &[2], &[]])),
        "precedence is not its transitive reduction"
    );
}

#[test]
fn kinds_have_one_order() {
    let mut b = Bytes::default().u32(1).message("A", 0).u32(2);
    for name in ["b", "a"] {
        b = b.text(name).u32(2).state(&[(0, 1)]).state(&[]).plain();
    }
    assert_eq!(
        refused(&b.0),
        "kinds are not in strictly ascending order of name"
    );
}

#[test]
fn arbitrary_bytes_never_panic_the_reader() {
    // A fixed generator, so that a failure can be repeated.
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let good = hex(vector_hex());
    for _ in 0..20_000 {
        let mut bytes = good.clone();
        for _ in 0..1 + next() % 4 {
            let at = (next() as usize) % bytes.len();
            bytes[at] = next() as u8;
        }
        if let Ok(contract) = read(&bytes) {
            assert_eq!(contract.bytes(), bytes.as_slice());
        }
    }
}

#[test]
fn a_draft_is_made_canonical() {
    use contracts_check::{Draft, DraftKind, DraftMessage, DraftState};
    let state = |name: &str, moves: &[(&str, usize)]| DraftState {
        name: name.into(),
        transitions: moves.iter().map(|&(l, to)| (l.into(), to)).collect(),
    };
    let message = |label: &str, side: &str| DraftMessage {
        label: label.into(),
        side: side.into(),
        fields: vec![],
    };
    // Two ends, two equivalent middles, a state nothing reaches, a message no state uses,
    // and redundant precedence.
    let draft = Draft {
        messages: vec![
            message("Go", "x"),
            message("Left", "x"),
            message("Ok", "y"),
            message("Unused", "y"),
        ],
        kinds: vec![
            DraftKind {
                name: "walk".into(),
                states: vec![
                    state("start", &[("Left", 2), ("Go", 1)]),
                    state("after go", &[("Ok", 4)]),
                    state("after left", &[("Ok", 3)]),
                    state("one end", &[]),
                    state("another end", &[]),
                    state("unreached", &[("Ok", 3)]),
                ],
                cancel: vec![],
                pace: vec![],
                limit: Some(1),
                precede: vec!["a".into(), "b".into()],
            },
            DraftKind {
                name: "b".into(),
                states: vec![state("s", &[("Go", 1)]), state("e", &[])],
                cancel: vec![],
                pace: vec![],
                limit: Some(1),
                precede: vec!["a".into()],
            },
            DraftKind {
                name: "a".into(),
                states: vec![state("s", &[("Go", 1)]), state("e", &[])],
                cancel: vec![],
                pace: vec![],
                limit: Some(1),
                precede: vec![],
            },
        ],
        version: None,
    };
    let canonical = draft.canonical().expect("canonical");
    assert_eq!(
        canonical.states["walk"],
        [Some(0), Some(1), Some(1), Some(2), Some(2), None]
    );
    assert_eq!(canonical.sides["x"], Side::Zero);
    let contract = &canonical.contract;
    let labels: Vec<&str> = contract
        .messages()
        .iter()
        .map(|m| m.label.as_str())
        .collect();
    assert_eq!(labels, ["Go", "Left", "Ok"]);
    let walk = contract.kind("walk").expect("walk");
    assert_eq!(walk.states().len(), 3);
    assert_eq!(walk.precedes().collect::<Vec<_>>(), ["b"]);
    assert_eq!(read(contract.bytes()).as_ref(), Ok(contract));
}

#[test]
fn a_draft_gives_its_version_only_as_semver_writes_one() {
    use contracts_check::{Draft, DraftKind, DraftMessage, DraftState, Error};
    let draft = |version: &str| Draft {
        messages: vec![DraftMessage {
            label: "Go".into(),
            side: "x".into(),
            fields: vec![],
        }],
        kinds: vec![DraftKind {
            name: "a".into(),
            states: vec![
                DraftState {
                    name: "s".into(),
                    transitions: vec![("Go".into(), 1)],
                },
                DraftState {
                    name: "e".into(),
                    transitions: vec![],
                },
            ],
            cancel: vec![],
            pace: vec![],
            limit: Some(1),
            precede: vec![],
        }],
        version: Some(version.into()),
    };
    // A contract built from code gives its version as the notation does, and reads back.
    let canonical = draft("1.2.0+build.5").canonical().expect("canonical");
    let contract = &canonical.contract;
    assert_eq!(contract.version(), Some("1.2.0+build.5"));
    assert_eq!(read(contract.bytes()).as_ref(), Ok(contract));
    // One a reader would refuse is refused here, so no contract has bytes that do not read.
    for bad in ["1.0", "01.0.0", "1.0.0-", ""] {
        assert_eq!(
            draft(bad).canonical().map(|c| c.contract),
            Err(vec![Error {
                line: None,
                problem: Problem::BadVersion(bad.into()),
            }]),
            "{bad:?}",
        );
    }
}

#[test]
fn each_field_type_is_read_from_its_code_and_no_other() {
    for code in 0..=u8::MAX {
        let named = FieldType::ALL.into_iter().find(|ty| ty.code() == code);
        assert_eq!(FieldType::of_code(code), named, "code {code}");
    }
}
