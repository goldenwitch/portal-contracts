// SPDX-License-Identifier: BUSL-1.1
//! One contract including another: what becomes of its names, sides, states and declarations, and
//! what is refused.

use std::collections::BTreeMap;

use contracts_check::notation::{Included, compile, compile_including};
use contracts_check::{Contract, Problem, Side, read};

/// A viewer sees a screen, and types into it. Its labels put `shown` at side 0.
const REMOTE: &str = "\
kind see = viewer:See showing
showing = shown:Picture(data bytes 100) showing / shown:Gone
limit see 2
pace see shown 4
cancel see viewer 16
kind input = viewer:Key(code u64) taken
taken = shown:Taken
limit input 1
precede input see
";

/// A desk writes to a machine. Its kinds, rules and labels include some of `REMOTE`'s.
const APP: &str = "\
kind see = desk:Key(name text 8) taken
taken = machine:Taken(at u64) / machine:Afar
limit see 3
include remote desk viewer
precede remote.input see
";

fn included(text: &str, sides: [&str; 2]) -> Included {
    let compiled = compile(text).expect("the included contract");
    for (name, side) in sides.into_iter().zip(Side::BOTH) {
        assert_eq!(compiled.side(name), Some(side), "{name}");
    }
    Included {
        contract: compiled.into_contract(),
        sides: sides.map(str::to_owned),
    }
}

fn remote() -> BTreeMap<String, Included> {
    BTreeMap::from([("remote".to_owned(), included(REMOTE, ["shown", "viewer"]))])
}

fn problems(text: &str, given: &BTreeMap<String, Included>) -> Vec<Problem> {
    let errors = compile_including(text, given).expect_err(text);
    errors.into_iter().map(|error| error.problem).collect()
}

/// Checks that `whole` holds each of `part`'s kinds as it is alone, with names qualified by
/// `name` and sides exchanged or not.
fn holds(whole: &Contract, part: &Contract, name: &str, exchanged: bool) {
    let side = |side: Side| if exchanged { side.other() } else { side };
    let qualified = |inner: &str| format!("{name}.{inner}");
    for alone in part.kinds() {
        let kind = whole.kind(&qualified(alone.name())).expect("the kind");
        assert_eq!(kind.states().len(), alone.states().len());
        for (state, was) in kind.states().iter().zip(alone.states()) {
            assert_eq!(state.sender(), was.sender().map(side));
            let moves: Vec<_> = state
                .transitions()
                .iter()
                .map(|t| (t.label.clone(), t.to))
                .collect();
            let were: Vec<_> = was
                .transitions()
                .iter()
                .map(|t| (qualified(&t.label), t.to))
                .collect();
            assert_eq!(moves, were, "{}", alone.name());
        }
        assert_eq!(kind.limit(), alone.limit());
        for of in Side::BOTH {
            assert_eq!(kind.pace(side(of)), alone.pace(of));
            assert_eq!(kind.cancel(side(of)), alone.cancel(of));
        }
    }
    for was in part.messages() {
        let message = whole.message(&qualified(&was.label)).expect("the message");
        assert_eq!(message.side, side(was.side));
        assert_eq!(message.fields, was.fields);
    }
}

#[test]
fn an_included_contract_keeps_its_machines_beside_the_same_names() {
    let given = remote();
    let whole = compile_including(APP, &given).expect("the whole");
    // `Afar` puts the machine at side 0 of the whole, as `shown` is at side 0 of its own.
    assert_eq!(whole.side("machine"), Some(Side::Zero));
    holds(whole.contract(), &given["remote"].contract, "remote", false);
    // The contract's own `see` is its own still.
    let own = whole.contract().kind("see").expect("see");
    assert_eq!(own.limit(), 3);
    assert_eq!(own.states()[0].transitions()[0].label, "Key");
    // The whole is a contract like any other: it reads from its encoding.
    assert_eq!(
        read(whole.contract().bytes()).as_ref(),
        Ok(whole.contract())
    );
}

#[test]
fn a_contract_can_have_every_name_of_the_one_it_includes() {
    let given = remote();
    let alone = &given["remote"].contract;
    let text = format!("{REMOTE}include remote viewer viewer\n");
    let whole = compile_including(&text, &given).expect("the whole");
    assert_eq!(whole.contract().kinds().len(), 2 * alone.kinds().len());
    assert_eq!(
        whole.contract().messages().len(),
        2 * alone.messages().len()
    );
    holds(whole.contract(), alone, "remote", false);
    for kind in alone.kinds() {
        assert_eq!(whole.contract().kind(kind.name()), Some(kind));
    }
}

#[test]
fn the_sides_exchange_where_the_whole_numbers_them_otherwise() {
    let given = remote();
    // `Aa` puts the desk, the viewer, at side 0, where alone it is at side 1.
    let text = "kind a = desk:Aa b\nb = machine:B\nlimit a 1\ninclude remote desk viewer\n";
    let whole = compile_including(text, &given).expect("the whole");
    assert_eq!(whole.side("desk"), Some(Side::Zero));
    holds(whole.contract(), &given["remote"].contract, "remote", true);
}

#[test]
fn either_side_settles_both() {
    let given = remote();
    let one = compile_including(APP, &given).expect("by the desk");
    let other = APP.replace("remote desk viewer", "remote machine shown");
    let other = compile_including(&other, &given).expect("by the machine");
    assert_eq!(one.contract(), other.contract());
}

#[test]
fn precedence_joins_the_two_and_keeps_the_included_order() {
    let whole = compile_including(APP, &remote()).expect("the whole");
    let below: Vec<_> = whole
        .contract()
        .kind("remote.input")
        .expect("input")
        .precedes()
        .collect();
    assert_eq!(below, ["remote.see", "see"]);
    // The order the included contract has can be given again here, and once.
    let again = format!("{APP}precede remote.input remote.see\n");
    let same = compile_including(&again, &remote()).expect("again");
    assert_eq!(same.contract(), whole.contract());
    let twice = format!("{again}precede remote.input remote.see\n");
    assert!(matches!(
        &problems(&twice, &remote())[..],
        [Problem::DuplicateDeclaration { .. }]
    ));
    let cycle = format!("{APP}precede see remote.input\n");
    assert_eq!(
        problems(&cycle, &remote()),
        [Problem::PrecedenceCycle(vec![
            "remote.input".into(),
            "see".into()
        ])]
    );
}

#[test]
fn an_included_contract_can_have_been_built_with_includes() {
    let whole = compile_including(APP, &remote()).expect("the whole");
    let given = BTreeMap::from([(
        "app".to_owned(),
        Included {
            contract: whole.contract().clone(),
            sides: ["machine".to_owned(), "desk".to_owned()],
        },
    )]);
    // A contract can be nothing but includes, where it names both its sides.
    let text = "include app here desk\nprecede app.remote.see app.see\n";
    assert_eq!(problems(text, &given), [Problem::OneSide("here".into())]);
    let text =
        "kind z = there:Z\nlimit z 1\ninclude app here desk\nprecede app.remote.see app.see\n";
    let outer = compile_including(text, &given).expect("the outer");
    holds(
        outer.contract(),
        whole.contract(),
        "app",
        outer.side("there") != Some(Side::Zero),
    );
    assert!(outer.contract().kind("app.remote.see").is_some());
}

#[test]
fn one_contract_can_be_included_under_two_names() {
    let one = remote()["remote"].clone();
    let given = BTreeMap::from([
        ("left".to_owned(), one.clone()),
        ("right".to_owned(), one.clone()),
    ]);
    let text = "include left desk viewer\ninclude right machine viewer\n";
    let whole = compile_including(text, &given).expect("two");
    assert_eq!(whole.contract().kinds().len(), 4);
    let sender = |kind: &str| whole.contract().kind(kind).expect(kind).states()[0].sender();
    assert_ne!(sender("left.see"), sender("right.see"));
}

#[test]
fn what_cannot_be_included_is_refused() {
    let given = remote();
    let own = "kind a = desk:A b\nb = machine:B\nlimit a 1\n";
    let with = |line: &str| problems(&format!("{own}{line}\n"), &given);
    assert_eq!(
        with("include other desk viewer"),
        [Problem::NotGiven("other".into())]
    );
    assert_eq!(
        with("include remote desk watcher"),
        [Problem::IncludedSide {
            include: "remote".into(),
            side: "watcher".into(),
            sides: ["shown".into(), "viewer".into()],
        }]
    );
    assert!(matches!(
        &with("include remote tablet viewer")[..],
        [Problem::TooManySides(_)]
    ));
    assert_eq!(
        with("include remote desk viewer\ninclude remote desk viewer"),
        [Problem::IncludeName("remote".into())]
    );
    // An include and a kind are both fields of the bindings.
    let named = own
        .replace("kind a", "kind remote")
        .replace("limit a", "limit remote");
    assert_eq!(
        problems(&format!("{named}include remote desk viewer\n"), &given),
        [Problem::IncludeName("remote".into())]
    );
    let versioned = BTreeMap::from([(
        "remote".to_owned(),
        included(&format!("version 1.0.0\n{REMOTE}"), ["shown", "viewer"]),
    )]);
    assert_eq!(
        problems(&format!("{own}include remote desk viewer\n"), &versioned),
        [Problem::IncludedVersion("remote".into())]
    );
}

#[test]
fn an_included_kind_is_sealed_but_for_precede() {
    let given = remote();
    for line in [
        "limit remote.see 9",
        "cancel remote.see desk 9",
        "pace remote.see machine 9",
        "x = remote.showing",
        "x = desk:remote.Key",
    ] {
        let found = problems(&format!("{APP}{line}\n"), &given);
        assert!(
            matches!(&found[..], [Problem::Syntax(_)]),
            "{line}: {found:?}"
        );
    }
    assert_eq!(
        problems(&format!("{APP}precede remote.other see\n"), &given),
        [Problem::UnknownKind {
            declaration: "precede".into(),
            kind: "remote.other".into()
        }]
    );
}

#[test]
fn a_name_in_an_encoding_is_names_joined_by_single_dots() {
    let whole = compile_including(APP, &remote()).expect("the whole");
    let bytes = whole.contract().bytes();
    let at = bytes
        .windows(10)
        .position(|w| w == b"remote.Key")
        .expect("the label");
    for (place, byte) in [(0, b'.'), (5, b'.'), (7, b'.'), (6, b'-')] {
        let mut broken = bytes.to_vec();
        broken[at + place] = byte;
        assert!(read(&broken).is_err(), "{place}");
    }
}
