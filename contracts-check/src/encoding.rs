// SPDX-License-Identifier: BUSL-1.1
//! A contract's one encoding, as `spec/encoding.md` gives it: reading it, refusing anything
//! else, and writing it.

use alloc::{string::String, vec, vec::Vec};

use crate::{
    Contract, Error, Field, FieldType, Machine, Message, Problem, Side, State, Transition, graph,
    is_name, is_semver,
};

fn refuse<T>(rule: &'static str) -> Result<T, Error> {
    Err(Error::anywhere(Problem::Encoding(rule)))
}

/// Reads the encoding's parts from bytes, from `at` on.
pub(crate) struct Reader<'b> {
    pub(crate) bytes: &'b [u8],
    pub(crate) at: usize,
}

impl Reader<'_> {
    pub(crate) fn take(&mut self, n: usize) -> Result<&[u8], Error> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&end| end <= self.bytes.len());
        let Some(end) = end else {
            return refuse("the input ends early");
        };
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }

    pub(crate) fn u32(&mut self) -> Result<u32, Error> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// A count of items each at least `least` bytes long, so that a count the input cannot
    /// hold is refused before anything is allocated for it.
    pub(crate) fn count(&mut self, least: usize) -> Result<usize, Error> {
        let n = self.u32()? as usize;
        if n.saturating_mul(least) > self.bytes.len() - self.at {
            return refuse("the input ends early");
        }
        Ok(n)
    }

    pub(crate) fn index(&mut self, below: usize) -> Result<usize, Error> {
        let i = self.u32()? as usize;
        if i >= below {
            return refuse("an index is out of range");
        }
        Ok(i)
    }

    pub(crate) fn name(&mut self) -> Result<String, Error> {
        let n = self.count(1)?;
        let bytes = self.take(n)?;
        // A name is ASCII, so it is UTF-8 as it is.
        match core::str::from_utf8(bytes) {
            Ok(name) if is_name(bytes) => Ok(name.into()),
            _ => refuse("a name is not one or more ASCII letters, digits, or `_`"),
        }
    }

    fn version(&mut self) -> Result<String, Error> {
        let n = self.count(1)?;
        let bytes = self.take(n)?;
        if !is_semver(bytes) {
            return refuse("a version is not a SemVer 2.0.0 version in its one spelling");
        }
        Ok(bytes.iter().map(|&b| char::from(b)).collect())
    }

    pub(crate) fn flag(&mut self) -> Result<bool, Error> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => refuse("a flag is neither 0 nor 1"),
        }
    }

    pub(crate) fn opt(&mut self) -> Result<Option<u32>, Error> {
        Ok(if self.flag()? {
            Some(self.u32()?)
        } else {
            None
        })
    }

    pub(crate) fn side(&mut self) -> Result<Side, Error> {
        match self.u8()? {
            0 => Ok(Side::Zero),
            1 => Ok(Side::One),
            _ => refuse("a side is neither 0 nor 1"),
        }
    }

    pub(crate) fn field(&mut self) -> Result<Field, Error> {
        let Some(ty) = FieldType::of_code(self.u8()?) else {
            return refuse("a field's type is not one the encoding has");
        };
        let size = self.u32()?;
        if !ty.allows_size(size) {
            return refuse("a field's size is not one its type allows");
        }
        Ok(Field { ty, size })
    }
}

/// A kind as read, before its rules are checked.
struct RawKind {
    name: String,
    states: Vec<graph::Moves>,
    cancel: [Option<u32>; 2],
    pace: [Option<u32>; 2],
    limit: u32,
    below: Vec<usize>,
}

/// Reads a contract from its encoding.
///
/// # Errors
///
/// Refuses bytes that are not a contract's one encoding, naming the first rule they break.
pub fn read(bytes: &[u8]) -> Result<Contract, Error> {
    let mut r = Reader { bytes, at: 0 };

    let m = r.count(9)?;
    let mut messages = Vec::with_capacity(m);
    for _ in 0..m {
        let label = r.name()?;
        let side = r.side()?;
        let f = r.count(5)?;
        let mut fields = Vec::with_capacity(f);
        for _ in 0..f {
            fields.push(r.field()?);
        }
        messages.push(Message {
            label,
            side,
            fields,
        });
    }

    let k = r.count(20)?;
    let mut raw = Vec::with_capacity(k);
    for _ in 0..k {
        let name = r.name()?;
        let n = r.count(4)?;
        let mut states = Vec::with_capacity(n);
        for _ in 0..n {
            let c = r.count(8)?;
            let mut moves = Vec::with_capacity(c);
            for _ in 0..c {
                moves.push((r.index(m)?, r.index(n)?));
            }
            states.push(moves);
        }
        let cancel = [r.opt()?, r.opt()?];
        let pace = [r.opt()?, r.opt()?];
        let limit = r.u32()?;
        let b = r.count(4)?;
        let mut below = Vec::with_capacity(b);
        for _ in 0..b {
            below.push(r.index(k)?);
        }
        raw.push(RawKind {
            name,
            states,
            cancel,
            pace,
            limit,
            below,
        });
    }
    let version = if r.at == bytes.len() {
        None
    } else {
        Some(r.version()?)
    };
    if r.at != bytes.len() {
        return refuse("bytes follow the contract");
    }

    if messages.is_empty() {
        return refuse("there is no message");
    }
    if messages
        .windows(2)
        .any(|pair| pair[0].label.as_bytes() >= pair[1].label.as_bytes())
    {
        return refuse("messages are not in strictly ascending order of label");
    }
    if messages[0].side != Side::Zero {
        return refuse("message 0 is not sent by side 0");
    }
    let mut used = vec![false; m];

    if raw.is_empty() {
        return refuse("there is no kind");
    }
    if raw
        .windows(2)
        .any(|pair| pair[0].name.as_bytes() >= pair[1].name.as_bytes())
    {
        return refuse("kinds are not in strictly ascending order of name");
    }
    let mut kinds = Vec::with_capacity(k);
    for (index, kind) in raw.iter().enumerate() {
        let mut states = Vec::with_capacity(kind.states.len());
        for moves in &kind.states {
            if moves.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
                return refuse("a state's moves are not in strictly ascending order of message");
            }
            let sender = moves.first().map(|&(msg, _)| messages[msg].side);
            if moves
                .iter()
                .any(|&(msg, _)| Some(messages[msg].side) != sender)
            {
                return refuse("a state's moves are messages of both sides");
            }
            for &(msg, _) in moves {
                used[msg] = true;
            }
            states.push(State {
                sender,
                transitions: moves
                    .iter()
                    .map(|&(msg, to)| Transition {
                        label: messages[msg].label.clone(),
                        to,
                    })
                    .collect(),
            });
        }
        if kind.states.is_empty() {
            return refuse("a kind has no state");
        }
        if kind.states[0].is_empty() {
            return refuse("state 0 is an end");
        }
        if graph::reaches_end(&kind.states).contains(&false) {
            return refuse("a state cannot reach an end");
        }
        let walked = graph::walk(&kind.states, 0);
        if walked.iter().enumerate().any(|(i, n)| *n != Some(i)) {
            return refuse("states are not numbered by the breadth-first walk");
        }
        if graph::classes(&kind.states).1 != kind.states.len() {
            return refuse("two states of a kind are equivalent");
        }
        let end = kind
            .states
            .iter()
            .position(Vec::is_empty)
            .expect("a state reaches an end");
        for side in Side::BOTH {
            if kind.pace[side.index()].is_some()
                && !kind.states.iter().any(|moves| {
                    moves
                        .iter()
                        .any(|&(msg, to)| messages[msg].side == side && to != end)
                })
            {
                return refuse("a paced side has no move that leaves the conversation open");
            }
        }
        if kind.pace.contains(&Some(0)) {
            return refuse("a credit window is 0");
        }
        if kind.limit == 0 {
            return refuse("a limit is 0");
        }
        if kind.below.windows(2).any(|pair| pair[0] >= pair[1]) {
            return refuse("a kind's `below` is not in strictly ascending order");
        }
        if kind.below.contains(&index) {
            return refuse("a kind is below itself");
        }
        kinds.push(Machine {
            name: kind.name.clone(),
            states,
            end,
            cancelling: kind.cancel,
            pacing: kind.pace,
            limit: kind.limit,
            below: kind.below.iter().map(|&b| raw[b].name.clone()).collect(),
        });
    }
    if used.contains(&false) {
        return refuse("a message is the message of no move");
    }
    let edges: Vec<Vec<usize>> = raw.iter().map(|kind| kind.below.clone()).collect();
    for (a, below) in edges.iter().enumerate() {
        if graph::reaches(&edges, a, a) {
            return refuse("kinds take precedence over one another in a cycle");
        }
        for &b in below {
            if below
                .iter()
                .any(|&c| c != b && graph::reaches(&edges, c, b))
            {
                return refuse("precedence is not its transitive reduction");
            }
        }
    }

    Ok(Contract {
        messages,
        kinds,
        version,
        bytes: bytes.to_vec(),
    })
}

fn u32_of(n: usize) -> [u8; 4] {
    u32::try_from(n)
        .expect("a count within the encoding")
        .to_be_bytes()
}

pub(crate) fn text(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&u32_of(s.len()));
    out.extend_from_slice(s.as_bytes());
}

pub(crate) fn opt(out: &mut Vec<u8>, value: Option<u32>) {
    match value {
        None => out.push(0),
        Some(n) => {
            out.push(1);
            out.extend_from_slice(&n.to_be_bytes());
        }
    }
}

pub(crate) fn side(out: &mut Vec<u8>, side: Side) {
    out.push(u8::from(side == Side::One));
}

pub(crate) fn field(out: &mut Vec<u8>, field: &Field) {
    out.push(field.ty.code());
    out.extend_from_slice(&field.size.to_be_bytes());
}

/// Writes messages, machines, and a version in the encoding. They are assumed to be in canonical
/// form; reading the result checks that they are.
pub(crate) fn write(messages: &[Message], kinds: &[Machine], version: Option<&str>) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&u32_of(messages.len()));
    for message in messages {
        text(&mut out, &message.label);
        side(&mut out, message.side);
        out.extend_from_slice(&u32_of(message.fields.len()));
        for f in &message.fields {
            field(&mut out, f);
        }
    }
    let message_index = |label: &str| {
        messages
            .iter()
            .position(|m| m.label == label)
            .expect("a known message")
    };
    let kind_index = |name: &str| {
        kinds
            .iter()
            .position(|k| k.name == name)
            .expect("a known kind")
    };
    out.extend_from_slice(&u32_of(kinds.len()));
    for kind in kinds {
        text(&mut out, &kind.name);
        out.extend_from_slice(&u32_of(kind.states.len()));
        for state in &kind.states {
            out.extend_from_slice(&u32_of(state.transitions.len()));
            for m in &state.transitions {
                out.extend_from_slice(&u32_of(message_index(&m.label)));
                out.extend_from_slice(&u32_of(m.to));
            }
        }
        for value in [
            kind.cancelling[0],
            kind.cancelling[1],
            kind.pacing[0],
            kind.pacing[1],
        ] {
            opt(&mut out, value);
        }
        out.extend_from_slice(&kind.limit.to_be_bytes());
        out.extend_from_slice(&u32_of(kind.below.len()));
        for below in &kind.below {
            out.extend_from_slice(&u32_of(kind_index(below)));
        }
    }
    if let Some(version) = version {
        text(&mut out, version);
    }
    out
}
