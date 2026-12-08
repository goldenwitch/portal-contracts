// SPDX-License-Identifier: BUSL-1.1
//! Frames on a stream. Each frame is its length, then its body; numbers are unsigned LEB128 in
//! their shortest form, and strings and byte strings are their length, then their bytes. A body
//! is a tag byte, then the frame's parts in order:
//!
//! | tag | frame           | parts                                   |
//! |-----|-----------------|-----------------------------------------|
//! | 0   | message         | label, lengths                          |
//! | 1   | opening message | kind, label, lengths                    |
//! | 2   | part            | the rest of the body: 1 to 16384 bytes  |
//! | 3   | cancel          | reason                                  |
//! | 4   | credit          | limit                                   |
//! | 5   | close           | opened                                  |
//! | 6   | fatal           |                                         |
//!
//! Lengths are their count, then each length. A decoder refuses a frame longer than its limit
//! from the frame's length alone, before it holds the body.

use std::fmt;

use contracts_check::Contract;

use crate::engine::{FRAGMENT, Frame};

const MESSAGE: u8 = 0;
const OPENING: u8 = 1;
const PART: u8 = 2;
const CANCEL: u8 = 3;
const CREDIT: u8 = 4;
const CLOSE: u8 = 5;
const FATAL: u8 = 6;

/// The most bytes a number takes.
const NUMBER: u64 = 10;

/// Why bytes are not a frame. The stream is then no longer in step, so it is read no further.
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
    match frame {
        Frame::Message {
            opens,
            label,
            lengths,
        } => {
            match opens {
                Some(kind) => {
                    body.push(OPENING);
                    bytes(&mut body, kind.as_bytes());
                }
                None => body.push(MESSAGE),
            }
            bytes(&mut body, label.as_bytes());
            number(&mut body, lengths.len() as u64);
            for &length in lengths {
                number(&mut body, length);
            }
        }
        Frame::Part(part) => {
            body.push(PART);
            body.extend_from_slice(part);
        }
        Frame::Cancel { reason } => {
            body.push(CANCEL);
            bytes(&mut body, reason);
        }
        Frame::Credit { limit } => {
            body.push(CREDIT);
            number(&mut body, *limit);
        }
        Frame::Close { opened } => {
            body.push(CLOSE);
            number(&mut body, *opened);
        }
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

/// A bound on the length of each frame a contract lets either side send, with its length: a
/// decoder's limit for it. It counts each number at its longest, each kind's name at the longest
/// kind name, and each label at the longest label, so it can exceed the longest frame.
#[must_use]
pub fn longest_frame(contract: &Contract) -> u64 {
    let string = |len: u64| NUMBER + len;
    let kind = contract
        .kinds()
        .iter()
        .map(|k| k.name().len() as u64)
        .max()
        .unwrap_or(0);
    let mut longest = 1 + FRAGMENT as u64;
    longest = longest.max(1 + NUMBER);
    for label in contract
        .kinds()
        .iter()
        .flat_map(|k| k.states())
        .flat_map(|s| s.moves())
    {
        let fields = contract
            .message(&label.label)
            .map_or(0, |message| message.fields.len() as u64);
        let message =
            1 + string(kind) + string(label.label.len() as u64) + NUMBER + fields * NUMBER;
        longest = longest.max(message);
    }
    for machine in contract.kinds() {
        for side in contracts_check::Side::BOTH {
            if let Some(reason) = machine.cancel(side) {
                longest = longest.max(1 + string(reason.into()));
            }
        }
    }
    NUMBER + longest
}

/// Reads frames from a stream, as its bytes arrive.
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
    let (&tag, rest) = bytes
        .split_first()
        .ok_or(WireError::Malformed("an empty frame"))?;
    if tag == PART {
        if rest.is_empty() || rest.len() > FRAGMENT {
            return Err(WireError::Malformed("a part of no bytes, or past 16384"));
        }
        return Ok(Frame::Part(rest.to_vec()));
    }
    let mut reader = Reader { bytes, at: 1 };
    let frame = match tag {
        CLOSE => Frame::Close {
            opened: reader.number()?,
        },
        FATAL => Frame::Fatal,
        MESSAGE | OPENING => {
            let opens = if tag == OPENING {
                Some(reader.string()?)
            } else {
                None
            };
            let label = reader.string()?;
            let count = reader.number()?;
            // Each length takes at least a byte, so a count past the bytes left is malformed.
            if count > (bytes.len() - reader.at) as u64 {
                return Err(WireError::Malformed("more lengths than bytes"));
            }
            let lengths = (0..count)
                .map(|_| reader.number())
                .collect::<Result<_, _>>()?;
            Frame::Message {
                opens,
                label,
                lengths,
            }
        }
        CANCEL => Frame::Cancel {
            reason: reader.bytes()?,
        },
        CREDIT => Frame::Credit {
            limit: reader.number()?,
        },
        _ => return Err(WireError::Malformed("an unknown tag")),
    };
    if reader.at != bytes.len() {
        return Err(WireError::Malformed("bytes past the end of a frame"));
    }
    Ok(frame)
}
