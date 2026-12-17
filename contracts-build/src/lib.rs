// SPDX-License-Identifier: BUSL-1.1
//! Generates typed bindings from a contract file, in a build script, as `prost-build` does for
//! protobuf. The proposal's *Decisions* (`proposals/behaviors.md`) say what is generated:
//!
//! - the contract's encoding, `ENCODING`, which `contract()` reads, so that the contract an
//!   application runs is the one its types were generated from;
//! - a struct for each message with fields, and a unit struct for each message without;
//! - for each kind, a module with an enum for each state's messages, named by the state, and
//!   `Received`, the messages the side that opens the kind receives in it;
//! - for each kind and each side, the side's bindings of the kind: a constructor that takes a
//!   source for each of the side's sending states, by name, and behaviors added after it;
//! - for each side, a module with `Bindings`, which has a field for each kind, and `Running`.
//!
//! ```text
//! // build.rs
//! contracts_build::compile("rescue.contract").expect("the rescue contract");
//!
//! // src/lib.rs
//! contracts_behaviors::include_contract!(rescue);
//! ```
//!
//! The generated code reads the notation's names: of sides, states, and fields. Names do not
//! cross the wire, so they are not part of the contract; each state named in the notation must
//! stay one state of the contract, and each state of the contract other than its end must have
//! a name, so that a name in code stands for one state.
//!
//! A source's parameters need no types written: the sources struct names them. On the side
//! that takes a kind, it names the context's type from `context`, which derives it; on the side
//! that opens it, the context is given when a conversation opens, and `context` is a marker,
//! `Given<C>`, that names its type, since Rust does not let a struct take a type parameter that
//! none of its fields uses.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::path::{Path, PathBuf};

use contracts_check::notation;
use contracts_check::{Contract, DraftField, DraftKind, FieldType, Machine, Side};

/// Why a contract file could not be turned into bindings.
#[derive(Debug)]
pub enum Error {
    /// The file, or `OUT_DIR`, could not be read or written.
    Io(PathBuf, std::io::Error),
    /// `OUT_DIR` is not set: [`compile`] runs in a build script.
    NoOutDir,
    /// The contract, or what is generated from it, has these problems.
    Contract(PathBuf, Vec<String>),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, error) => write!(f, "{}: {error}", path.display()),
            Self::NoOutDir => f.write_str("OUT_DIR is not set: compile runs in a build script"),
            Self::Contract(path, problems) => {
                write!(f, "{}:", path.display())?;
                for problem in problems {
                    write!(f, "\n  {problem}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for Error {}

/// Reads the contract file at `path`, in the notation, and writes its bindings to
/// `$OUT_DIR/<stem>.rs`, where `<stem>` is the file's name without its extension. Cargo runs the
/// build script again when the file changes.
///
/// # Errors
///
/// When the file cannot be read, when the contract has problems, or when what would be
/// generated from it does not name each of its states once.
pub fn compile(path: impl AsRef<Path>) -> Result<(), Error> {
    let path = path.as_ref();
    println!("cargo:rerun-if-changed={}", path.display());
    let text = std::fs::read_to_string(path).map_err(|e| Error::Io(path.to_owned(), e))?;
    let code = generate(&text).map_err(|problems| Error::Contract(path.to_owned(), problems))?;
    let out = std::env::var_os("OUT_DIR").ok_or(Error::NoOutDir)?;
    // `include_contract!` names the module, and the file, by the stem.
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    let mut problems = Vec::new();
    check_ident(stem, &mut problems);
    if KEYWORDS.contains(&stem)
        || stem.is_empty()
        || !stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        problems.push(format!(
            "the file's name before its extension, `{stem}`, is not a name `include_contract!` can take"
        ));
    }
    if !problems.is_empty() {
        return Err(Error::Contract(path.to_owned(), problems));
    }
    let target = Path::new(&out).join(format!("{stem}.rs"));
    std::fs::write(&target, code).map_err(|e| Error::Io(target, e))
}

/// The bindings for a contract written in the notation, as Rust source, for a module of its own.
///
/// # Errors
///
/// Returns each problem with the contract, and each name that would not stand for one thing in
/// the generated code.
pub fn generate(text: &str) -> Result<String, Vec<String>> {
    let strings = |errors: Vec<contracts_check::Error>| -> Vec<String> {
        errors.iter().map(ToString::to_string).collect()
    };
    let draft = notation::draft(text).map_err(strings)?;
    let canonical = draft.canonical().map_err(strings)?;
    let contract = &canonical.contract;

    let mut problems = Vec::new();
    // The fields of each message, by label, with their names.
    let mut fields: BTreeMap<&str, &[DraftField]> = BTreeMap::new();
    for message in &draft.messages {
        fields.entry(&message.label).or_insert(&message.fields);
    }
    let sides: Vec<(String, Side)> = {
        let mut sides: Vec<(String, Side)> = canonical
            .sides
            .iter()
            .map(|(name, side)| (name.clone(), *side))
            .collect();
        sides.sort_by_key(|(_, side)| side.index());
        sides
    };

    let mut top = Names::default();
    // `ENCODING` is a value; of the names the contract gives, only a message with no fields, a
    // unit struct, is a value too. Kinds and sides are modules, and labels begin with a capital,
    // so `contract` meets none of them.
    if contract
        .messages()
        .iter()
        .any(|m| m.label == "ENCODING" && m.fields.is_empty())
    {
        problems.push(
            "the generated code would name both its own `ENCODING` and the message `ENCODING`"
                .to_owned(),
        );
    }
    for message in contract.messages() {
        check_ident(&message.label, &mut problems);
        top.add(
            message.label.clone(),
            format!("the message `{}`", message.label),
            &mut problems,
        );
        for field in fields[message.label.as_str()] {
            check_ident(&field.name, &mut problems);
        }
    }
    let mut kinds = Vec::new();
    for machine in contract.kinds() {
        check_ident(machine.name(), &mut problems);
        top.add(
            machine.name().to_owned(),
            format!("the kind `{}`", machine.name()),
            &mut problems,
        );
        let draft_kind = draft
            .kinds
            .iter()
            .find(|kind| kind.name == machine.name())
            .expect("each kind of the contract is one of the draft's");
        let numbers = &canonical.states[machine.name()];
        if let Some(names) = state_names(machine, draft_kind, numbers, &mut problems) {
            kinds.push(Kind::new(machine, names, &sides));
        }
    }
    for (name, _) in &sides {
        check_ident(name, &mut problems);
        top.add(name.clone(), format!("the side `{name}`"), &mut problems);
    }
    // Each side's bindings are a module named by the side.
    if let [(name, _)] = &sides[..] {
        problems.push(format!(
            "the contract names one side, `{name}`, and the other has no name to give its bindings: \
             name it, as in a `cancel` line"
        ));
    }
    for kind in &kinds {
        kind.check_names(contract, &mut problems);
    }
    if !problems.is_empty() {
        return Err(problems);
    }

    let mut out = Out::default();
    out.header(contract);
    for message in contract.messages() {
        out.message(&message.label, fields[message.label.as_str()]);
    }
    for kind in &kinds {
        out.kind(contract, kind, &sides);
    }
    for (name, side) in &sides {
        out.side(name, *side, &kinds);
    }
    Ok(out.0)
}

/// The names in one module of the generated code, each for one thing.
#[derive(Default)]
struct Names(BTreeMap<String, String>);

impl Names {
    /// Notes that the generated code names `what` `name`.
    fn add(&mut self, name: String, what: String, problems: &mut Vec<String>) {
        if NOT_RAW.contains(&name.as_str()) || name.starts_with(|c: char| c.is_ascii_digit()) {
            problems.push(format!(
                "{what} would be named `{name}`, which Rust cannot use"
            ));
        } else if let Some(other) = self.0.get(&name) {
            problems.push(format!(
                "the generated code would name both {other} and {what} `{name}`"
            ));
        } else {
            self.0.insert(name, what);
        }
    }
}

/// Words Rust keeps that a raw identifier cannot stand for.
const NOT_RAW: [&str; 5] = ["self", "Self", "super", "crate", "_"];

fn check_ident(name: &str, problems: &mut Vec<String>) {
    if name.starts_with(|c: char| c.is_ascii_digit()) || NOT_RAW.contains(&name) {
        problems.push(format!("`{name}` is not a name Rust can use"));
    }
}

/// The name of each state of the machine, from the notation, or none where one is not named
/// once.
fn state_names(
    machine: &Machine,
    draft: &DraftKind,
    numbers: &[Option<usize>],
    problems: &mut Vec<String>,
) -> Option<Vec<String>> {
    let kind = machine.name();
    let before = problems.len();
    let mut names: Vec<Option<String>> = vec![None; machine.states().len()];
    let mut unnamed: BTreeMap<usize, &str> = BTreeMap::new();
    for (state, number) in draft.states.iter().zip(numbers) {
        let named = state
            .name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_');
        match (named, number) {
            (true, None) => problems.push(format!(
                "`{kind}`: the state `{}` is dropped from the contract, so it names no state",
                state.name
            )),
            (true, Some(number)) => match &names[*number] {
                _ if NOT_RAW.contains(&state.name.as_str())
                    || state.name.starts_with(|c: char| c.is_ascii_digit()) =>
                {
                    problems.push(format!(
                        "`{kind}`: the state `{}` is not a name Rust can use",
                        state.name
                    ));
                }
                Some(other) if *other != state.name => problems.push(format!(
                    "`{kind}`: the states `{other}` and `{}` are one state of the contract, so \
                     neither name stands for one state",
                    state.name
                )),
                _ => names[*number] = Some(state.name.clone()),
            },
            (false, Some(number)) => {
                unnamed.entry(*number).or_insert(&state.name);
            }
            (false, None) => {}
        }
    }
    for (number, name) in names.iter().enumerate() {
        if name.is_none() && number != machine.end() {
            problems.push(format!(
                "`{kind}`: the state `{}` has no name: write it as a rule",
                unnamed.get(&number).copied().unwrap_or("?")
            ));
        }
    }
    (problems.len() == before).then(|| {
        names
            .into_iter()
            .map(|name| name.unwrap_or_else(|| String::from("end")))
            .collect()
    })
}

/// What is generated for one kind of conversation.
struct Kind {
    name: String,
    end: usize,
    /// Each state's name, from the notation.
    states: Vec<String>,
    /// The side that sends first.
    opener: Side,
    /// Each state's labels, in the contract's order.
    labels: Vec<Vec<String>>,
    /// Where each of those labels leads.
    moves: Vec<Vec<usize>>,
    /// For each state that needs a source, the labels that lead into it from another state.
    led: BTreeMap<usize, Vec<String>>,
    /// Each side's sending states that need a source.
    sources: [Vec<usize>; 2],
    senders: Vec<Option<Side>>,
    /// The sides whose messages the other side paces.
    paced: [bool; 2],
    side_names: [Option<String>; 2],
}

impl Kind {
    fn new(machine: &Machine, states: Vec<String>, sides: &[(String, Side)]) -> Self {
        let returns_to_start = machine
            .states()
            .iter()
            .any(|s| s.transitions().iter().any(|t| t.to == 0));
        let mut sources: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
        let mut led = BTreeMap::new();
        for (number, state) in machine.states().iter().enumerate() {
            let Some(sender) = state.sender() else {
                continue;
            };
            if number == 0 && !returns_to_start {
                continue;
            }
            sources[sender.index()].push(number);
            let mut into: Vec<String> = Vec::new();
            for (from, other) in machine.states().iter().enumerate() {
                for t in other.transitions() {
                    // Opening enters the initial state, so a message that loops on it leads
                    // into it there.
                    let enters = from != number || number == 0;
                    if t.to == number && enters && !into.contains(&t.label) {
                        into.push(t.label.clone());
                    }
                }
            }
            led.insert(number, into);
        }
        let mut side_names = [None, None];
        for (name, side) in sides {
            side_names[side.index()] = Some(name.clone());
        }
        Self {
            name: machine.name().to_owned(),
            end: machine.end(),
            states,
            opener: machine.states()[0]
                .sender()
                .expect("a conversation opens with a message"),
            labels: machine
                .states()
                .iter()
                .map(|s| s.transitions().iter().map(|t| t.label.clone()).collect())
                .collect(),
            moves: machine
                .states()
                .iter()
                .map(|s| s.transitions().iter().map(|t| t.to).collect())
                .collect(),
            led,
            sources,
            senders: machine.states().iter().map(|s| s.sender()).collect(),
            paced: [
                machine.pace(Side::Zero).is_some(),
                machine.pace(Side::One).is_some(),
            ],
            side_names,
        }
    }

    /// The labels `side` sends in the kind, in the contract's order.
    fn sent_by(&self, contract: &Contract, side: Side) -> Vec<String> {
        let sent: BTreeSet<&str> = self
            .labels
            .iter()
            .zip(&self.senders)
            .filter(|(_, sender)| **sender == Some(side))
            .flat_map(|(labels, _)| labels.iter().map(String::as_str))
            .collect();
        contract
            .messages()
            .iter()
            .map(|m| m.label.clone())
            .filter(|label| sent.contains(label.as_str()))
            .collect()
    }

    fn state_type(&self, state: usize) -> String {
        pascal(&self.states[state])
    }

    /// The type a source for `state` is made from: the message that led into it, or an enum of
    /// those that can.
    fn led_type(&self, state: usize) -> String {
        match &self.led[&state][..] {
            [one] => format!("super::{}", ident(one)),
            _ => format!("{}From", self.state_type(state)),
        }
    }

    /// The type the side that takes a conversation derives its context from: the opening
    /// message, or the initial state's enum.
    fn opening_type(&self) -> String {
        match &self.labels[0][..] {
            [one] => format!("super::{}", ident(one)),
            _ => self.state_type(0),
        }
    }

    /// Checks that each name the kind's module would have stands for one thing.
    fn check_names(&self, contract: &Contract, problems: &mut Vec<String>) {
        let mut names = Names::default();
        let kind = &self.name;
        let mut add = |name: String, what: String| names.add(name, what, problems);
        add("KIND".to_owned(), "the kind's name".to_owned());
        add(
            "Received".to_owned(),
            format!("the messages the opener of `{kind}` receives"),
        );
        for (number, state) in self.states.iter().enumerate() {
            if number != self.end {
                add(
                    self.state_type(number),
                    format!("`{kind}`'s state `{state}`"),
                );
            }
        }
        for (state, _) in self.led.iter().filter(|(_, led)| led.len() > 1) {
            add(
                format!("{}From", self.state_type(*state)),
                format!("what leads into `{kind}`'s state `{}`", self.states[*state]),
            );
        }
        for (index, side) in self.side_names.iter().enumerate() {
            let Some(side) = side else { continue };
            add(pascal(side), format!("`{kind}`'s bindings for `{side}`"));
            if !self.sources[index].is_empty() {
                add(
                    format!("{}Sources", pascal(side)),
                    format!("`{kind}`'s sources for `{side}`"),
                );
            }
        }
        // Each side's bindings: their methods, and their sources' fields.
        for (index, side) in self.side_names.iter().enumerate() {
            let Some(side) = side else { continue };
            let me = if index == 0 { Side::Zero } else { Side::One };
            let mut methods = Names::default();
            for method in [
                "new",
                "with_context",
                "in_order",
                "on_end",
                "on_settled",
                "into_ops",
                "empty",
                "bind",
            ] {
                methods.add(
                    method.to_owned(),
                    format!("`{kind}`'s `{side}` method `{method}`"),
                    problems,
                );
            }
            for label in self.sent_by(contract, me.other()) {
                let method = format!("on_{}", snake(&label));
                methods.add(
                    method.clone(),
                    format!("the behavior method for `{label}` in `{kind}`"),
                    problems,
                );
                methods.add(
                    format!("window_{}", snake(&label)),
                    format!("the window method for `{label}` in `{kind}`"),
                    problems,
                );
                if self.returns_credit(me, &label) {
                    methods.add(
                        format!("{method}_returning_credit"),
                        format!("the credit-returning behavior method for `{label}` in `{kind}`"),
                        problems,
                    );
                }
            }
            let mut fields = Names::default();
            if !self.sources[me.index()].is_empty() {
                fields.add(
                    "context".to_owned(),
                    format!("the context of `{kind}`'s sources for `{side}`"),
                    problems,
                );
            }
            for state in &self.sources[me.index()] {
                fields.add(
                    self.states[*state].clone(),
                    format!("the source for `{kind}`'s state `{}`", self.states[*state]),
                    problems,
                );
            }
        }
    }

    /// Whether `side` can bind a behavior to `label` that returns its credit: it paces the
    /// peer in the kind, and some move of `label` leaves the conversation open, so credit is
    /// still owed for it.
    fn returns_credit(&self, side: Side, label: &str) -> bool {
        self.paced[side.other().index()]
            && self.labels.iter().zip(&self.moves).any(|(labels, moves)| {
                labels
                    .iter()
                    .zip(moves)
                    .any(|(l, to)| l == label && *to != self.end)
            })
    }
}

/// `write_image` as `WriteImage`.
fn pascal(name: &str) -> String {
    name.split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
                .unwrap_or_default()
        })
        .collect()
}

/// `WriteImage` as `write_image`.
fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 && !out.ends_with('_') {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

const KEYWORDS: [&str; 51] = [
    "as", "break", "const", "continue", "else", "enum", "extern", "false", "fn", "for", "if",
    "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "static",
    "struct", "trait", "true", "type", "unsafe", "use", "where", "while", "async", "await", "dyn",
    "abstract", "become", "box", "do", "final", "macro", "override", "priv", "typeof", "unsized",
    "virtual", "yield", "try", "gen", "union", "raw", "safe",
];

/// A name as a Rust identifier.
fn ident(name: &str) -> String {
    if KEYWORDS.contains(&name) {
        format!("r#{name}")
    } else {
        name.to_owned()
    }
}

fn rust_type(field: &DraftField, size: u32) -> String {
    match field.ty {
        FieldType::Bytes => "::std::vec::Vec<u8>".to_owned(),
        FieldType::Exact if size <= 64 => format!("[u8; {size}]"),
        FieldType::Exact => format!("::std::boxed::Box<[u8; {size}]>"),
        FieldType::Text => "::std::string::String".to_owned(),
        FieldType::U64 => "u64".to_owned(),
        FieldType::Bool => "bool".to_owned(),
    }
}

const B: &str = "::contracts_behaviors";
const G: &str = "::contracts_behaviors::typed::generated";
const T: &str = "::contracts_behaviors::typed";

#[derive(Default)]
struct Out(String);

macro_rules! w {
    ($out:expr, $($arg:tt)*) => {
        writeln!($out.0, $($arg)*).expect("writing to a string")
    };
}

impl Out {
    fn header(&mut self, contract: &Contract) {
        w!(
            self,
            "// Generated by contracts-build from a contract file. Do not edit."
        );
        w!(self, "");
        w!(
            self,
            "/// The contract's encoding: the contract these bindings were generated from."
        );
        w!(self, "pub const ENCODING: &[u8] = &{:?};", contract.bytes());
        w!(self, "");
        w!(
            self,
            "/// The version its author gave the contract, a SemVer 2.0.0 version, if it has one."
        );
        w!(
            self,
            "pub const VERSION: Option<&str> = {:?};",
            contract.version()
        );
        w!(self, "");
        w!(self, "/// The contract these bindings were generated from.");
        w!(self, "#[must_use]");
        w!(self, "pub fn contract() -> {B}::Contract {{");
        w!(
            self,
            "    {G}::read(ENCODING).expect(\"generated from a contract\")"
        );
        w!(self, "}}");
    }

    fn message(&mut self, label: &str, fields: &[DraftField]) {
        let name = ident(label);
        w!(self, "");
        w!(self, "/// The message `{label}`.");
        if fields.is_empty() {
            w!(
                self,
                "#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]"
            );
            w!(self, "pub struct {name};");
        } else {
            w!(self, "#[derive(Clone, Debug, PartialEq, Eq, Hash)]");
            w!(self, "pub struct {name} {{");
            for field in fields {
                let size = field
                    .size
                    .or(field.ty.fixed_size())
                    .expect("a contract has a size for each field");
                match field.ty {
                    FieldType::U64 | FieldType::Bool => {
                        w!(self, "    /// `{}`.", field.ty.name());
                    }
                    FieldType::Exact => w!(self, "    /// `exact {size}`."),
                    FieldType::Bytes | FieldType::Text => w!(
                        self,
                        "    /// `{} {size}`: at most {size} bytes, and a longer value is refused when sent.",
                        field.ty.name()
                    ),
                }
                w!(
                    self,
                    "    pub {}: {},",
                    ident(&field.name),
                    rust_type(field, size)
                );
            }
            w!(self, "}}");
        }
        w!(self, "");
        w!(self, "impl {T}::Typed for {name} {{");
        w!(self, "    fn into_message(self) -> {B}::Message {{");
        let values: Vec<String> = fields
            .iter()
            .map(|f| format!("{T}::Value::encode(self.{})", ident(&f.name)))
            .collect();
        if fields.is_empty() {
            w!(
                self,
                "        {B}::Message::new({label:?}, ::std::vec::Vec::new())"
            );
        } else {
            w!(
                self,
                "        {B}::Message::new({label:?}, ::std::vec![{}])",
                values.join(", ")
            );
        }
        w!(self, "    }}");
        w!(
            self,
            "    fn from_message(message: &{B}::Message) -> ::std::option::Option<Self> {{"
        );
        w!(
            self,
            "        if message.label != {label:?} || message.values.len() != {} {{",
            fields.len()
        );
        w!(self, "            return ::std::option::Option::None;");
        w!(self, "        }}");
        if fields.is_empty() {
            w!(self, "        ::std::option::Option::Some(Self)");
        } else {
            w!(self, "        ::std::option::Option::Some(Self {{");
            for (at, field) in fields.iter().enumerate() {
                w!(
                    self,
                    "            {}: {G}::read_value(message, {at})?,",
                    ident(&field.name)
                );
            }
            w!(self, "        }})");
        }
        w!(self, "    }}");
        w!(self, "}}");
    }

    /// An enum of messages, with a variant for each, which is a unit where the message has no
    /// fields.
    fn messages_enum(&mut self, contract: &Contract, name: &str, doc: &str, labels: &[String]) {
        let unit = |label: &str| {
            contract
                .message(label)
                .is_some_and(|message| message.fields.is_empty())
        };
        w!(self, "");
        w!(self, "    /// {doc}");
        w!(self, "    #[derive(Clone, Debug, PartialEq, Eq, Hash)]");
        w!(self, "    pub enum {name} {{");
        for label in labels {
            let l = ident(label);
            if unit(label) {
                w!(self, "        {l},");
            } else {
                w!(self, "        {l}(super::{l}),");
            }
        }
        w!(self, "    }}");
        w!(self, "");
        w!(self, "    impl {T}::Typed for {name} {{");
        w!(self, "        fn into_message(self) -> {B}::Message {{");
        if labels.is_empty() {
            w!(self, "            match self {{}}");
        } else {
            w!(self, "            match self {{");
            for label in labels {
                let l = ident(label);
                if unit(label) {
                    w!(
                        self,
                        "                Self::{l} => {T}::Typed::into_message(super::{l}),"
                    );
                } else {
                    w!(
                        self,
                        "                Self::{l}(m) => {T}::Typed::into_message(m),"
                    );
                }
            }
            w!(self, "            }}");
        }
        w!(self, "        }}");
        w!(
            self,
            "        fn from_message(message: &{B}::Message) -> ::std::option::Option<Self> {{"
        );
        w!(self, "            match message.label.as_str() {{");
        for label in labels {
            let l = ident(label);
            if unit(label) {
                w!(
                    self,
                    "                {label:?} => <super::{l} as {T}::Typed>::from_message(message).map(|_| Self::{l}),"
                );
            } else {
                w!(
                    self,
                    "                {label:?} => {T}::Typed::from_message(message).map(Self::{l}),"
                );
            }
        }
        w!(self, "                _ => ::std::option::Option::None,");
        w!(self, "            }}");
        w!(self, "        }}");
        w!(self, "    }}");
        for label in labels {
            let l = ident(label);
            w!(self, "");
            w!(
                self,
                "    impl ::std::convert::From<super::{l}> for {name} {{"
            );
            if unit(label) {
                w!(self, "        fn from(_: super::{l}) -> Self {{");
                w!(self, "            Self::{l}");
            } else {
                w!(self, "        fn from(message: super::{l}) -> Self {{");
                w!(self, "            Self::{l}(message)");
            }
            w!(self, "        }}");
            w!(self, "    }}");
        }
    }

    fn kind(&mut self, contract: &Contract, kind: &Kind, sides: &[(String, Side)]) {
        let module = ident(&kind.name);
        w!(self, "");
        w!(self, "/// The kind of conversation `{}`.", kind.name);
        w!(self, "pub mod {module} {{");
        w!(self, "    /// The kind's name in the contract.");
        w!(self, "    pub const KIND: &str = {:?};", kind.name);
        for (number, state) in kind.states.iter().enumerate() {
            if number == kind.end {
                continue;
            }
            let doc = format!("The messages the state `{state}` allows.");
            self.messages_enum(
                contract,
                &kind.state_type(number),
                &doc,
                &kind.labels[number],
            );
        }
        for (state, led) in kind.led.iter().filter(|(_, led)| led.len() > 1) {
            let doc = format!(
                "The messages that lead into the state `{}`: from another state, or, for the \
                 initial state, by opening into it.",
                kind.states[*state]
            );
            let name = format!("{}From", kind.state_type(*state));
            self.messages_enum(contract, &name, &doc, led);
        }
        let received = kind.sent_by(contract, kind.opener.other());
        self.messages_enum(
            contract,
            "Received",
            "The messages the side that opens the kind receives in it.",
            &received,
        );
        for (name, side) in sides {
            self.kind_side(contract, kind, name, *side);
        }
        w!(self, "}}");
    }

    fn kind_side(&mut self, contract: &Contract, kind: &Kind, side_name: &str, side: Side) {
        let me = pascal(side_name);
        let sources = &kind.sources[side.index()];
        let opens = kind.opener == side;
        let op = format!(
            "::std::boxed::Box<dyn ::std::ops::FnOnce(&mut {G}::Bindings<{G}::Erased>) + ::std::marker::Send>"
        );
        w!(self, "");
        w!(
            self,
            "    /// The side `{side_name}`'s bindings of `{}`, with `__C` the type of each \
             conversation's context.",
            kind.name
        );
        w!(self, "    pub struct {me}<__C> {{");
        w!(self, "        ops: ::std::vec::Vec<{op}>,");
        w!(
            self,
            "        context: ::std::marker::PhantomData<fn() -> __C>,"
        );
        w!(self, "    }}");

        // The sources, by state.
        let params: Vec<String> = (0..sources.len()).map(|i| format!("__P{i}")).collect();
        let with_context = !opens && !sources.is_empty();
        // On the side that opens the kind, the context is given at opening, so the struct
        // names its type with a marker, without which the sources' parameters need their types
        // written.
        let given = opens && !sources.is_empty();
        if !sources.is_empty() {
            let mut generics = params.clone();
            if with_context {
                generics.insert(0, "__X".to_owned());
            }
            if given {
                generics.insert(0, "__C".to_owned());
            }
            w!(self, "");
            w!(
                self,
                "    /// A source for each of `{side_name}`'s sending states in `{}`, by name{}.",
                kind.name,
                if with_context {
                    ", and how a conversation's context is derived from its opening"
                } else {
                    ", and the type of a conversation's context"
                }
            );
            w!(self, "    pub struct {me}Sources<{}>", generics.join(", "));
            if with_context {
                let opening = kind.opening_type();
                w!(self, "    where");
                w!(self, "        __X: {T}::Derive<{opening}>,");
                for (state, param) in sources.iter().zip(&params) {
                    w!(
                        self,
                        "        {param}: {T}::MakeSource<<__X as {T}::Derive<{opening}>>::Context, {}, {}>,",
                        kind.led_type(*state),
                        kind.state_type(*state)
                    );
                }
            }
            if given {
                w!(self, "    where");
                for (state, param) in sources.iter().zip(&params) {
                    w!(
                        self,
                        "        {param}: {T}::MakeSource<__C, {}, {}>,",
                        kind.led_type(*state),
                        kind.state_type(*state)
                    );
                }
            }
            w!(self, "    {{");
            if given {
                w!(
                    self,
                    "        /// The type of a conversation's context, which opening gives."
                );
                w!(self, "        pub context: {T}::Given<__C>,");
            }
            if with_context {
                w!(
                    self,
                    "        /// Derives a conversation's context from its opening message."
                );
                w!(self, "        pub context: __X,");
            }
            for (state, param) in sources.iter().zip(&params) {
                w!(
                    self,
                    "        /// Makes the source for `{}`, from the context and the message that \
                     led there.",
                    kind.states[*state]
                );
                w!(
                    self,
                    "        pub {}: {param},",
                    ident(&kind.states[*state])
                );
            }
            w!(self, "    }}");
        }

        w!(self, "");
        w!(
            self,
            "    impl<__C: ::std::marker::Send + ::std::marker::Sync + 'static> {me}<__C> {{"
        );
        w!(self, "        fn empty() -> Self {{");
        w!(
            self,
            "            Self {{ ops: ::std::vec::Vec::new(), context: ::std::marker::PhantomData }}"
        );
        w!(self, "        }}");
        w!(self, "");
        w!(self, "        fn bind(mut self, op: {op}) -> Self {{");
        w!(self, "            self.ops.push(op);");
        w!(self, "            self");
        w!(self, "        }}");
        w!(self, "");
        w!(self, "        #[doc(hidden)]");
        w!(
            self,
            "        pub fn into_ops(self) -> ::std::vec::Vec<{op}> {{"
        );
        w!(self, "            self.ops");
        w!(self, "        }}");
        let opening = kind.opening_type();
        let context_bound = format!("__X: {T}::Derive<{opening}, Context = __C>");
        if sources.is_empty() {
            w!(self, "");
            if opens {
                w!(
                    self,
                    "        /// The bindings, which have no source: this side sends only the message"
                );
                w!(self, "        /// it opens a conversation with.");
                w!(self, "        #[must_use]");
                w!(self, "        pub fn new() -> Self {{");
                w!(self, "            Self::empty()");
                w!(self, "        }}");
            } else {
                w!(
                    self,
                    "        /// The bindings, with each conversation's context derived from its"
                );
                w!(self, "        /// opening message.");
                w!(self, "        #[must_use]");
                w!(
                    self,
                    "        pub fn with_context<__X>(context: __X) -> Self"
                );
                w!(self, "        where");
                w!(self, "            {context_bound},");
                w!(self, "        {{");
                w!(
                    self,
                    "            Self::empty().bind(::std::boxed::Box::new(move |b| {{"
                );
                w!(
                    self,
                    "                {G}::bind_context::<{opening}, __X>(b, KIND, context);"
                );
                w!(self, "            }}))");
                w!(self, "        }}");
            }
        } else {
            let mut generics = Vec::new();
            let mut bounds = Vec::new();
            if with_context {
                generics.push("__X".to_owned());
                bounds.push(context_bound.clone());
            }
            for (i, state) in sources.iter().enumerate() {
                generics.push(format!("__P{i}"));
                bounds.push(format!(
                    "__P{i}: {T}::MakeSource<__C, {}, {}>",
                    kind.led_type(*state),
                    kind.state_type(*state)
                ));
            }
            let mut sources_args = params.clone();
            if with_context {
                sources_args.insert(0, "__X".to_owned());
            }
            if given {
                sources_args.insert(0, "__C".to_owned());
            }
            w!(self, "");
            w!(
                self,
                "        /// The bindings, with a source for each sending state of this side's."
            );
            w!(self, "        #[must_use]");
            w!(
                self,
                "        pub fn new<{}>(sources: {me}Sources<{}>) -> Self",
                generics.join(", "),
                sources_args.join(", ")
            );
            w!(self, "        where");
            for bound in &bounds {
                w!(self, "            {bound},");
            }
            w!(self, "        {{");
            w!(self, "            let mut this = Self::empty();");
            if with_context {
                w!(self, "            let context = sources.context;");
                w!(
                    self,
                    "            this = this.bind(::std::boxed::Box::new(move |b| {{"
                );
                w!(
                    self,
                    "                {G}::bind_context::<{opening}, __X>(b, KIND, context);"
                );
                w!(self, "            }}));");
            }
            for state in sources {
                let field = ident(&kind.states[*state]);
                w!(self, "            let make = sources.{field};");
                w!(
                    self,
                    "            this = this.bind(::std::boxed::Box::new(move |b| {{"
                );
                w!(
                    self,
                    "                {G}::bind_source::<__C, {}, {}, _>(b, KIND, {state}, make);",
                    kind.led_type(*state),
                    kind.state_type(*state)
                );
                w!(self, "            }}));");
            }
            w!(self, "            this");
            w!(self, "        }}");
        }

        w!(self, "");
        w!(
            self,
            "        /// Takes each conversation in order: its next entry is taken once the"
        );
        w!(
            self,
            "        /// behaviors the previous one started, and the source it led to, have"
        );
        w!(
            self,
            "        /// finished, and its end once the behaviors of the message before it have."
        );
        w!(self, "        #[must_use]");
        w!(self, "        pub fn in_order(self) -> Self {{");
        w!(self, "            self.bind(::std::boxed::Box::new(|b| {{");
        w!(self, "                b.in_order(KIND);");
        w!(self, "            }}))");
        w!(self, "        }}");
        for label in kind.sent_by(contract, side.other()) {
            let paced = kind.returns_credit(side, &label);
            let method = snake(&label);
            let ty = format!("super::{}", ident(&label));
            let mut variants = vec![(String::new(), "false")];
            if paced {
                variants.push(("_returning_credit".to_owned(), "true"));
            }
            for (suffix, returns) in variants {
                w!(self, "");
                if returns == "true" {
                    w!(
                        self,
                        "        /// As `on_{method}`, and the message's credit returns when the"
                    );
                    w!(
                        self,
                        "        /// behavior finishes, so the peer's pace follows its work."
                    );
                } else {
                    w!(
                        self,
                        "        /// Starts `behavior` each time a conversation receives `{label}`."
                    );
                }
                w!(self, "        #[must_use]");
                w!(
                    self,
                    "        pub fn on_{method}{suffix}<__F, __Fut>(self, behavior: __F) -> Self"
                );
                w!(self, "        where");
                w!(
                    self,
                    "            __F: ::std::ops::Fn(::std::sync::Arc<__C>, {ty}) -> __Fut + ::std::marker::Send + ::std::marker::Sync + 'static,"
                );
                w!(
                    self,
                    "            __Fut: ::std::future::Future<Output = ()> + ::std::marker::Send + 'static,"
                );
                w!(self, "        {{");
                w!(
                    self,
                    "            self.bind(::std::boxed::Box::new(move |b| {{"
                );
                w!(
                    self,
                    "                {G}::bind_on::<__C, {ty}, __F, __Fut>(b, KIND, {label:?}, {returns}, behavior);"
                );
                w!(self, "            }}))");
                w!(self, "        }}");
            }
            w!(self, "");
            w!(
                self,
                "        /// Binds `behavior` to a window over the conversation's `{label}`s: it runs"
            );
            w!(
                self,
                "        /// with those the window selects, when its trigger says."
            );
            w!(self, "        #[must_use]");
            w!(
                self,
                "        pub fn window_{method}<__F, __Fut>(self, window: {B}::Window, behavior: __F) -> Self"
            );
            w!(self, "        where");
            w!(
                self,
                "            __F: ::std::ops::Fn(::std::sync::Arc<__C>, ::std::vec::Vec<{ty}>) -> __Fut + ::std::marker::Send + ::std::marker::Sync + 'static,"
            );
            w!(
                self,
                "            __Fut: ::std::future::Future<Output = ()> + ::std::marker::Send + 'static,"
            );
            w!(self, "        {{");
            w!(
                self,
                "            self.bind(::std::boxed::Box::new(move |b| {{"
            );
            w!(
                self,
                "                {G}::bind_window::<__C, {ty}, __F, __Fut>(b, KIND, {label:?}, window, behavior);"
            );
            w!(self, "            }}))");
            w!(self, "        }}");
        }
        w!(self, "");
        w!(
            self,
            "        /// Starts `behavior` when a conversation ends, however it ends."
        );
        w!(self, "        #[must_use]");
        w!(
            self,
            "        pub fn on_end<__F, __Fut>(self, behavior: __F) -> Self"
        );
        w!(self, "        where");
        w!(
            self,
            "            __F: ::std::ops::Fn(::std::sync::Arc<__C>, {T}::End) -> __Fut + ::std::marker::Send + ::std::marker::Sync + 'static,"
        );
        w!(
            self,
            "            __Fut: ::std::future::Future<Output = ()> + ::std::marker::Send + 'static,"
        );
        w!(self, "        {{");
        w!(
            self,
            "            self.bind(::std::boxed::Box::new(move |b| {{"
        );
        w!(
            self,
            "                {G}::bind_end::<__C, __F, __Fut>(b, KIND, behavior);"
        );
        w!(self, "            }}))");
        w!(self, "        }}");
        w!(self, "");
        w!(
            self,
            "        /// Starts `behavior` when a conversation settles: the peer has taken its end."
        );
        w!(self, "        #[must_use]");
        w!(
            self,
            "        pub fn on_settled<__F, __Fut>(self, behavior: __F) -> Self"
        );
        w!(self, "        where");
        w!(
            self,
            "            __F: ::std::ops::Fn(::std::sync::Arc<__C>) -> __Fut + ::std::marker::Send + ::std::marker::Sync + 'static,"
        );
        w!(
            self,
            "            __Fut: ::std::future::Future<Output = ()> + ::std::marker::Send + 'static,"
        );
        w!(self, "        {{");
        w!(
            self,
            "            self.bind(::std::boxed::Box::new(move |b| {{"
        );
        w!(
            self,
            "                {G}::bind_settled::<__C, __F, __Fut>(b, KIND, behavior);"
        );
        w!(self, "            }}))");
        w!(self, "        }}");
        w!(self, "    }}");
        if sources.is_empty() && !opens {
            w!(self, "");
            w!(self, "    impl {me}<()> {{");
            w!(self, "        /// The bindings, keeping no context.");
            w!(self, "        #[must_use]");
            w!(self, "        pub fn new() -> Self {{");
            w!(self, "            Self::with_context(|_| ())");
            w!(self, "        }}");
            w!(self, "    }}");
        }
    }

    fn side(&mut self, name: &str, side: Side, kinds: &[Kind]) {
        let module = ident(name);
        let params: Vec<String> = (0..kinds.len()).map(|i| format!("C{i}")).collect();
        let opened: Vec<(usize, &Kind)> = kinds
            .iter()
            .enumerate()
            .filter(|(_, kind)| kind.opener == side)
            .collect();
        let running_params: Vec<String> = opened.iter().map(|(i, _)| format!("C{i}")).collect();
        let bound = ": ::std::marker::Send + ::std::marker::Sync + 'static";
        let me = pascal(name);
        w!(self, "");
        w!(self, "/// The side `{name}`.");
        w!(self, "pub mod {module} {{");
        w!(self, "    /// The side's number in the contract.");
        w!(self, "    pub const SIDE: {B}::Side = {B}::Side::{side:?};");
        w!(self, "");
        w!(
            self,
            "    /// The side's bindings: a field for each kind of conversation. Each type"
        );
        w!(
            self,
            "    /// parameter is the context of one kind, in the contract's order of kinds, by name:"
        );
        for (i, kind) in kinds.iter().enumerate() {
            w!(self, "    /// `C{i}` for `{}`.", kind.name);
        }
        w!(self, "    pub struct Bindings<{}> {{", params.join(", "));
        for (i, kind) in kinds.iter().enumerate() {
            w!(self, "        /// `{}`.", kind.name);
            w!(
                self,
                "        pub {}: super::{}::{me}<C{i}>,",
                ident(&kind.name),
                ident(&kind.name)
            );
        }
        w!(self, "    }}");
        w!(self, "");
        if running_params.is_empty() {
            w!(
                self,
                "    /// The side's bindings running. The side opens no kind of conversation."
            );
        } else {
            w!(
                self,
                "    /// The side's bindings running, with a way to open each kind it opens. Its"
            );
            w!(
                self,
                "    /// type parameters after the session are the contexts of those kinds, as"
            );
            w!(
                self,
                "    /// `Bindings` numbers them, each `()` unless given."
            );
        }
        let mut running_generics = vec![format!("S: {B}::Session")];
        running_generics.extend(running_params.iter().map(|p| format!("{p} = ()")));
        w!(
            self,
            "    pub struct Running<{}> {{",
            running_generics.join(", ")
        );
        for (i, kind) in &opened {
            let k = ident(&kind.name);
            w!(self, "        /// Opens conversations of `{}`.", kind.name);
            w!(
                self,
                "        pub {k}: {T}::Opener<S, super::{k}::{}, super::{k}::Received, C{i}>,",
                kind.state_type(0)
            );
        }
        w!(
            self,
            "        __running: ::std::sync::Arc<{G}::Running<S, {G}::Erased>>,"
        );
        w!(self, "    }}");
        w!(self, "");
        let all_bounds: Vec<String> = params.iter().map(|p| format!("{p}{bound}")).collect();
        w!(
            self,
            "    impl<{}> Bindings<{}> {{",
            all_bounds.join(", "),
            params.join(", ")
        );
        w!(
            self,
            "        /// Runs the bindings over `side`, a side started with this contract as"
        );
        w!(self, "        /// `{name}`.");
        w!(self, "        ///");
        w!(self, "        /// # Errors");
        w!(self, "        ///");
        w!(
            self,
            "        /// Refuses a side that holds another contract, or the other side."
        );
        w!(
            self,
            "        pub fn run<S: {B}::Session>(self, side: {B}::Contracted<S>) -> ::std::result::Result<Running<{}>, ::std::vec::Vec<{B}::Unbound>> {{",
            {
                let mut args = vec!["S".to_owned()];
                args.extend(running_params.iter().cloned());
                args.join(", ")
            }
        );
        w!(
            self,
            "            let mut bindings = {G}::Bindings::<{G}::Erased>::new(&super::contract(), SIDE);"
        );
        for kind in kinds {
            w!(
                self,
                "            for op in self.{}.into_ops() {{",
                ident(&kind.name)
            );
            w!(self, "                op(&mut bindings);");
            w!(self, "            }}");
        }
        w!(
            self,
            "            let running = ::std::sync::Arc::new(bindings.run(side)?);"
        );
        w!(self, "            ::std::result::Result::Ok(Running {{");
        for (_, kind) in &opened {
            let k = ident(&kind.name);
            w!(
                self,
                "                {k}: {T}::Opener::new(running.clone(), super::{k}::KIND),"
            );
        }
        w!(self, "                __running: running,");
        w!(self, "            }})");
        w!(self, "        }}");
        w!(self, "    }}");
        w!(self, "");
        let mut impl_generics = vec![format!("S: {B}::Session")];
        impl_generics.extend(running_params.iter().map(|p| format!("{p}{bound}")));
        let mut type_args = vec!["S".to_owned()];
        type_args.extend(running_params.iter().cloned());
        w!(
            self,
            "    impl<{}> Running<{}> {{",
            impl_generics.join(", "),
            type_args.join(", ")
        );
        w!(
            self,
            "        /// Closes this side: it opens no more conversations, and lets those open end."
        );
        w!(self, "        pub fn close(&self) {{");
        w!(self, "            self.__running.close();");
        w!(self, "        }}");
        w!(self, "");
        w!(
            self,
            "        /// Resolves once the session has finished and every entry has been taken."
        );
        w!(self, "        pub async fn finished(&self) {{");
        w!(self, "            self.__running.finished().await;");
        w!(self, "        }}");
        w!(self, "");
        w!(
            self,
            "        /// Cancels a conversation, telling the peer why."
        );
        w!(self, "        ///");
        w!(self, "        /// # Errors");
        w!(self, "        ///");
        w!(self, "        /// As the Portal adapter's `cancel`.");
        w!(
            self,
            "        pub fn cancel(&self, id: {B}::ConversationId, reason: &str) -> ::std::result::Result<(), {B}::Refusal> {{"
        );
        w!(
            self,
            "            self.__running.cancel(id, reason.as_bytes().to_vec())"
        );
        w!(self, "        }}");
        w!(self, "");
        w!(
            self,
            "        /// The side the bindings run over, to read its state."
        );
        w!(self, "        #[must_use]");
        w!(
            self,
            "        pub fn side(&self) -> {B}::SideView<'_, S> {{"
        );
        w!(self, "            self.__running.side()");
        w!(self, "        }}");
        w!(self, "    }}");
        w!(self, "}}");
    }
}
