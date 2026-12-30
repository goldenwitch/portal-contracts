// SPDX-License-Identifier: BUSL-1.1
//! Compares what each way of ordering kinds asks of a contract's author and of its community.
//!
//! `cargo run -p contracts-check --example room -- app.contract [name=library.contract ...]`
//!
//! Prints what each kind can hold unacknowledged on each side; for each alternative, the
//! smallest `session_window_bytes` it fits; and each `precede` line that does nothing, with why.

use std::{collections::BTreeMap, env, fs, process::exit};

use contracts_check::notation::{Compiled, Included, compile_including};
use contracts_check::{Contract, Session, Side};

fn load(path: &str, given: &BTreeMap<String, Included>) -> (String, Compiled) {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    match compile_including(&text, given) {
        Ok(compiled) => (text, compiled),
        Err(errors) => {
            for error in errors {
                eprintln!("{path}: {error}");
            }
            exit(1)
        }
    }
}

/// The names of the sides, side 0 first: the words before a colon that a label follows.
fn sides(text: &str, compiled: &Compiled) -> [String; 2] {
    let mut names = [String::from("side 0"), String::from("side 1")];
    for word in text
        .lines()
        .filter(|l| !l.starts_with('#'))
        .flat_map(|l| l.split([' ', '(']))
    {
        if let Some((side, label)) = word.split_once(':')
            && label.starts_with(|c: char| c.is_ascii_uppercase())
            && let Some(at) = compiled.side(side)
        {
            names[at.index()] = side.to_owned();
        }
    }
    names
}

fn mib(bytes: u64) -> String {
    format!("{:.2} MiB", bytes as f64 / f64::from(1 << 20))
}

/// The smallest session window that leaves each kind a stream's window past its reserve.
fn window(contract: &Contract, session: &Session, reserve: impl Fn(&str, Side) -> u64) -> u64 {
    let kinds = contract.kinds().iter();
    kinds
        .flat_map(|k| Side::BOTH.map(|side| reserve(k.name(), side)))
        .max()
        .unwrap_or(0)
        + session.stream_window_bytes
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut given = BTreeMap::new();
    for arg in &args[1..] {
        let (name, path) = arg.split_once('=').expect("name=path");
        let (text, compiled) = load(path, &BTreeMap::new());
        let sides = sides(&text, &compiled);
        let contract = compiled.into_contract();
        given.insert(name.to_owned(), Included { contract, sides });
    }
    let (text, compiled) = load(&args[0], &given);
    let names = sides(&text, &compiled);
    let contract = compiled.into_contract();
    let mut session = Session::default();
    if let Ok(mib) = env::var("WINDOW_MIB") {
        session.session_window_bytes = mib.parse::<u64>().expect("a number") << 20;
    }
    println!("| Kind | limit | {} | {} |", names[0], names[1]);
    println!("| --- | --- | --- | --- |");
    for k in contract.kinds() {
        let ahead = Side::BOTH.map(|s| {
            contract
                .ahead(k, s)
                .map_or("no end".into(), |n| n.to_string())
        });
        println!(
            "| {} | {} | {} | {} |",
            k.name(),
            k.limit(),
            ahead[0],
            ahead[1]
        );
    }
    let long = |k: &str, side| {
        let k = contract.kind(k).expect("a kind");
        contract.holds(k, side, &session) > 65536
    };
    let any_long = |k: &str| Side::BOTH.into_iter().any(|s| long(k, s));
    let held = |k: &str, side| {
        let k = contract.kind(k).expect("a kind");
        u64::from(k.limit()) * contract.holds(k, side, &session)
    };
    let all: Vec<&str> = contract.kinds().iter().map(|k| k.name()).collect();
    let above = |k: &str| -> Vec<&str> {
        all.iter()
            .copied()
            .filter(|a| contract.takes_precedence(a, k))
            .collect()
    };
    let written = text.lines().filter(|l| l.starts_with("precede ")).count();
    let kept: usize = contract.kinds().iter().map(|k| k.precedes().count()).sum();
    println!("\n{written} precede lines here, {kept} with the includes'");
    println!(
        "today:                 {}",
        mib(window(&contract, &session, |k, _| contract.reserve(k, &session)))
    );
    println!(
        "reserve what is sent:  {}",
        mib(window(&contract, &session, |k, s| above(k)
            .iter()
            .map(|a| held(a, s))
            .sum()))
    );
    let short: Vec<&str> = all.iter().copied().filter(|k| !any_long(k)).collect();
    println!(
        "short kinds first:     {} ({} short, {} long)",
        mib(window(&contract, &session, |k, s| if any_long(k) {
            short.iter().map(|a| held(a, s)).sum()
        } else {
            0
        })),
        short.len(),
        all.len() - short.len()
    );
    for side in Side::BOTH {
        println!(
            "room for everything:   {} for {}",
            mib(contract.room(side, &session)),
            names[side.index()]
        );
    }
    println!("streams:               {}", contract.streams());
    println!();
    for side in Side::BOTH {
        let mut kinds: Vec<_> = contract.kinds().iter().collect();
        kinds.sort_by_key(|k| std::cmp::Reverse(held(k.name(), side)));
        let most: Vec<String> = kinds
            .iter()
            .take(5)
            .map(|k| {
                format!(
                    "{} {} x {}",
                    k.name(),
                    k.limit(),
                    contract.holds(k, side, &session)
                )
            })
            .collect();
        println!(
            "most of {}'s room: {}",
            names[side.index()],
            most.join(", ")
        );
    }
    println!("\nprecede lines that do nothing:");
    let mut dead = 0;
    for (at, line) in text.lines().enumerate() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let ["precede", above, below, ..] = words[..] else {
            continue;
        };
        if let Some(why) = nothing(&contract, &session, above, below) {
            dead += 1;
            println!("line {}: {why}", at + 1);
        }
    }
    println!(
        "{dead} of {written}, in a session window of {}",
        mib(session.session_window_bytes)
    );
}

/// Why a `precede` line does nothing, if it does nothing: in any community, or in this one.
fn nothing(contract: &Contract, session: &Session, above: &str, below: &str) -> Option<String> {
    let kind = |name| contract.kind(name).expect("a kind");
    if !kind(above).precedes().any(|k| k == below) {
        return Some(format!("other lines already put {above} above {below}"));
    }
    let sends = |name, side| contract.ahead(kind(name), side) != Some(0);
    let both: Vec<Side> = Side::BOTH
        .into_iter()
        .filter(|s| sends(above, *s) && sends(below, *s))
        .collect();
    if both.is_empty() {
        return Some(format!("no side sends in both {above} and {below}"));
    }
    both.iter()
        .all(|s| contract.room(*s, session) <= session.session_window_bytes)
        .then(|| "the window has room for everything that a side sending in both can send".into())
}
