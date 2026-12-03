// SPDX-License-Identifier: BUSL-1.1
//! Frames on a byte stream. Each frame is its length, then its body; numbers are unsigned
//! LEB128 in their shortest form, and strings and byte strings are their length, then their
//! bytes. A body is a tag byte, whose high bit is the conversation's `opened_by_sender` where the
//! frame names one, then the frame's parts in order:
//!
//! | tag | frame                | parts                                   |
//! |-----|----------------------|-----------------------------------------|
//! | 0   | message              | number, label, values                   |
//! | 1   | opening message      | number, kind, label, values             |
//! | 2   | cancel               | number, reason                          |
//! | 3   | violation            | number                                  |
//! | 4   | credit               | number, limit                           |
//! | 5   | close                |                                         |
//! | 6   | fatal                |                                         |
//!
//! Values are their count, then each value. A decoder refuses a frame longer than its limit from
//! the length alone, before it holds the body.

use std::fmt;

use contracts_check::Contract;

use crate::engine::{Frame, WireId};

const MESSAGE: u8 = 0;
const OPENING: u8 = 1;
const CANCEL: u8 = 2;
const VIOLATION: u8 = 3;
const CREDIT: u8 = 4;
const CLOSE: u8 = 5;
const FATAL: u8 = 6;
const OPENED_BY_SENDER: u8 = 0x80;

/// The most bytes a number takes.
const NUMBER: u64 = 10;

/// Why bytes are not a frame. The stream is then no longer in step, so the session ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireError {
    /// A frame says it is longer than the decoder's limit.
    TooLong(u64),
    /// A frame's body does not read as a frame: what was wrong.
    Malformed(&'static str),
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLong(length) => write!(f, "a frame of {length} bytes is past the limit"),
            Self::Malformed(what) => write!(f, "a malformed frame: {what}"),
        }
    }
}

impl std::error::Error for WireError {}

/// Appends a frame to `out`.
pub fn encode(frame: &Frame, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    let tagged = |body: &mut Vec<u8>, tag: u8, id: &WireId| {
        body.push(
            tag | if id.opened_by_sender {
                OPENED_BY_SENDER
            } else {
                0
            },
        );
        number(body, id.number);
    };
    match frame {
        Frame::Message {
            id,
            opens,
            label,
            values,
        } => {
            match opens {
                Some(kind) => {
                    tagged(&mut body, OPENING, id);
                    bytes(&mut body, kind.as_bytes());
                }
                None => tagged(&mut body, MESSAGE, id),
            }
            bytes(&mut body, label.as_bytes());
            number(&mut body, values.len() as u64);
            for value in values {
                bytes(&mut body, value);
            }
        }
        Frame::Cancel { id, reason } => {
            tagged(&mut body, CANCEL, id);
            bytes(&mut body, reason);
        }
        Frame::Violation { id } => tagged(&mut body, VIOLATION, id),
        Frame::Credit { id, limit } => {
            tagged(&mut body, CREDIT, id);
            number(&mut body, *limit);
        }
        Frame::Close => body.push(CLOSE),
        Frame::Fatal => body.push(FATAL),
    }
    number(out, body.len() as u64);
    out.extend_from_slice(&body);
}

fn number(out: &mut Vec<u8>, mut n: u64) {
    loop {
        let low = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            out.push(low);
            return;
        }
        out.push(low | 0x80);
    }
}

fn bytes(out: &mut Vec<u8>, b: &[u8]) {
    number(out, b.len() as u64);
    out.extend_from_slice(b);
}

/// A bound on the length of each frame a contract lets either side send, if each value and
/// reason in it has a largest size: a decoder's limit for it. It counts each number at its
/// longest and each kind's name at the longest kind name, so it can exceed the longest frame.
#[must_use]
pub fn longest_frame(contract: &Contract) -> Option<u64> {
    let kind = contract
        .kinds()
        .iter()
        .map(|k| k.name().len() as u64)
        .max()
        .unwrap_or(0);
    let string = |len: u64| NUMBER + len;
    let mut longest = 1 + NUMBER + NUMBER;
    for label in contract
        .kinds()
        .iter()
        .flat_map(|k| k.states())
        .flat_map(|s| s.moves())
    {
        let message = contract.message(&label.label)?;
        let mut body = 1 + NUMBER + string(kind) + string(message.label.len() as u64) + NUMBER;
        for field in &message.fields {
            body += string(u64::from(field.size?));
        }
        longest = longest.max(body);
    }
    for machine in contract.kinds() {
        for side in contract.sides() {
            if let Some(reason) = machine.cancel(side) {
                longest = longest.max(1 + NUMBER + string(reason.into()));
            }
        }
    }
    Some(NUMBER + longest)
}

/// Reads frames from a byte stream, as its bytes arrive.
pub struct Decoder {
    buffer: Vec<u8>,
    most: u64,
}

impl Decoder {
    /// A decoder that refuses frames whose bodies are longer than `most` bytes.
    #[must_use]
    pub fn new(most: u64) -> Self {
        Self {
            buffer: Vec::new(),
            most,
        }
    }

    /// Takes bytes from the stream.
    pub fn push(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    /// The next whole frame, if its bytes have all arrived.
    ///
    /// # Errors
    ///
    /// Returns why the bytes are not a frame; the stream cannot be read further.
    pub fn next_frame(&mut self) -> Result<Option<Frame>, WireError> {
        let mut reader = Reader {
            bytes: &self.buffer,
            at: 0,
        };
        let Some(length) = reader.number_if_whole()? else {
            return Ok(None);
        };
        if length > self.most {
            return Err(WireError::TooLong(length));
        }
        let start = reader.at;
        let Some(end) = usize::try_from(length)
            .ok()
            .and_then(|length| start.checked_add(length))
        else {
            return Err(WireError::TooLong(length));
        };
        if self.buffer.len() < end {
            return Ok(None);
        }
        let frame = body(&self.buffer[start..end])?;
        self.buffer.drain(..end);
        Ok(Some(frame))
    }
}

struct Reader<'b> {
    bytes: &'b [u8],
    at: usize,
}

impl Reader<'_> {
    /// A number, or none if its bytes have not all arrived.
    fn number_if_whole(&mut self) -> Result<Option<u64>, WireError> {
        let mut n = 0u64;
        for shift in (0..64).step_by(7) {
            let Some(&byte) = self.bytes.get(self.at) else {
                return Ok(None);
            };
            self.at += 1;
            let low = u64::from(byte & 0x7f);
            if shift == 63 && low > 1 {
                return Err(WireError::Malformed("a number past 64 bits"));
            }
            n |= low << shift;
            if byte & 0x80 == 0 {
                if byte == 0 && shift > 0 {
                    return Err(WireError::Malformed("a number not in its shortest form"));
                }
                return Ok(Some(n));
            }
        }
        Err(WireError::Malformed("a number past 64 bits"))
    }

    fn number(&mut self) -> Result<u64, WireError> {
        self.number_if_whole()?
            .ok_or(WireError::Malformed("a frame ends within a number"))
    }

    fn bytes(&mut self) -> Result<Vec<u8>, WireError> {
        let length = self.number()?;
        let end = usize::try_from(length)
            .ok()
            .and_then(|length| self.at.checked_add(length))
            .filter(|&end| end <= self.bytes.len())
            .ok_or(WireError::Malformed("a frame ends within a string"))?;
        let out = self.bytes[self.at..end].to_vec();
        self.at = end;
        Ok(out)
    }

    fn string(&mut self) -> Result<String, WireError> {
        String::from_utf8(self.bytes()?).map_err(|_| WireError::Malformed("a string not in UTF-8"))
    }
}

fn body(bytes: &[u8]) -> Result<Frame, WireError> {
    let (&tag, _) = bytes
        .split_first()
        .ok_or(WireError::Malformed("an empty frame"))?;
    let mut reader = Reader { bytes, at: 1 };
    let opened_by_sender = tag & OPENED_BY_SENDER != 0;
    let kind = tag & !OPENED_BY_SENDER;
    let mut id = || -> Result<WireId, WireError> {
        Ok(WireId {
            opened_by_sender,
            number: reader.number()?,
        })
    };
    let frame = match kind {
        CLOSE | FATAL if opened_by_sender => {
            return Err(WireError::Malformed(
                "a session's frame names a conversation",
            ));
        }
        CLOSE => Frame::Close,
        FATAL => Frame::Fatal,
        MESSAGE | OPENING => {
            let id = id()?;
            let opens = if kind == OPENING {
                Some(reader.string()?)
            } else {
                None
            };
            let label = reader.string()?;
            let count = reader.number()?;
            // Each value takes at least a byte, so a count past the bytes left is malformed.
            if count > (bytes.len() - reader.at) as u64 {
                return Err(WireError::Malformed("more values than bytes"));
            }
            let values = (0..count)
                .map(|_| reader.bytes())
                .collect::<Result<_, _>>()?;
            Frame::Message {
                id,
                opens,
                label,
                values,
            }
        }
        CANCEL => {
            let id = id()?;
            Frame::Cancel {
                id,
                reason: reader.bytes()?,
            }
        }
        VIOLATION => Frame::Violation { id: id()? },
        CREDIT => {
            let id = id()?;
            Frame::Credit {
                id,
                limit: reader.number()?,
            }
        }
        _ => return Err(WireError::Malformed("an unknown tag")),
    };
    if reader.at != bytes.len() {
        return Err(WireError::Malformed("bytes past the end of a frame"));
    }
    Ok(frame)
}
