// SPDX-License-Identifier: BUSL-1.1
//! Bounded proofs, with [Kani](https://github.com/model-checking/kani), of a contract's encoding
//! (`spec/encoding.md`). `cargo kani -p contracts-check` runs them, and CI runs them on each
//! change. Each holds for every input within the bound stated beside it.
//!
//! The encoding is a sequence of parts, each a count, a `U8`, a `U32`, a name, an `Opt`, a side,
//! or a field, and the reader reads them one after another from where the last one ended. The
//! proofs show, for each part, that reading it does not panic, overflow, or index out of bounds
//! from any position in any input, and that the part has one encoding for each value and one
//! value for each encoding: reading bytes the reader accepts, then writing the value, gives the
//! bytes it read; writing a value, then reading it, gives the value. The encoding tests
//! (`tests/encoding.rs`) check that whole contracts round-trip, and that the reader refuses what
//! breaks each of the encoding's rules.

use alloc::vec::Vec;

use crate::encoding::{self, Reader};
use crate::{Field, FieldType, Side};

/// The longest input each part is read from, at any position in it.
const INPUT: usize = 10;

/// The longest name, in bytes, the name's round trips are proved for.
const NAME: usize = 3;

/// An input of at most [`INPUT`] bytes, every one arbitrary, and an arbitrary position in it.
fn anywhere(bytes: &[u8; INPUT]) -> Reader<'_> {
    let length: usize = kani::any_where(|&n| n <= INPUT);
    let at: usize = kani::any_where(|&at| at <= length);
    Reader {
        bytes: &bytes[..length],
        at,
    }
}

/// Reading a part either refuses or ends within the input, past where it began.
fn advanced(reader: &Reader<'_>, began: usize, read: bool) {
    assert!(reader.at <= reader.bytes.len());
    if read {
        assert!(reader.at > began);
    }
}

/// The bytes a part was read from, from `began` to where the reader stopped.
fn consumed<'b>(reader: &Reader<'b>, began: usize) -> &'b [u8] {
    &reader.bytes[began..reader.at]
}

/// Reading a `U8` or a `U32` from any position in any input of at most [`INPUT`] bytes does not
/// panic, and ends within the input.
#[kani::proof]
#[kani::unwind(11)]
fn reading_a_number_never_panics() {
    let bytes: [u8; INPUT] = kani::any();
    let mut reader = anywhere(&bytes);
    let began = reader.at;
    let read = if kani::any() {
        reader.u8().is_ok()
    } else {
        reader.u32().is_ok()
    };
    advanced(&reader, began, read);
}

/// Reading a count of items at least `least` bytes long, for any `least` up to the most the
/// reader asks for, or an index below any bound, from any position in any input of at most
/// [`INPUT`] bytes, does not panic. A count it accepts is one the rest of the input can hold,
/// and an index it accepts is below its bound.
#[kani::proof]
#[kani::unwind(11)]
fn reading_a_count_or_an_index_never_panics() {
    let bytes: [u8; INPUT] = kani::any();
    let mut reader = anywhere(&bytes);
    let began = reader.at;
    if kani::any() {
        let least: usize = kani::any_where(|&least| least <= 20);
        let count = reader.count(least);
        advanced(&reader, began, count.is_ok());
        if let Ok(n) = count {
            assert!(n * least <= reader.bytes.len() - reader.at);
        }
    } else {
        let below: usize = kani::any();
        let index = reader.index(below);
        advanced(&reader, began, index.is_ok());
        if let Ok(i) = index {
            assert!(i < below);
        }
    }
}

/// Reading a flag, an `Opt(U32)`, a side, or a field from any position in any input of at most
/// [`INPUT`] bytes does not panic, and ends within the input.
#[kani::proof]
#[kani::unwind(11)]
fn reading_a_flag_an_option_a_side_or_a_field_never_panics() {
    let bytes: [u8; INPUT] = kani::any();
    let mut reader = anywhere(&bytes);
    let began = reader.at;
    let read = match kani::any::<u8>() {
        0 => reader.flag().is_ok(),
        1 => reader.opt().is_ok(),
        2 => reader.side().is_ok(),
        _ => reader.field().is_ok(),
    };
    advanced(&reader, began, read);
}

/// Reading a name from any position in any input of at most [`INPUT`] bytes does not panic, and
/// ends within the input.
#[kani::proof]
#[kani::unwind(11)]
fn reading_a_name_never_panics() {
    let bytes: [u8; INPUT] = kani::any();
    let mut reader = anywhere(&bytes);
    let began = reader.at;
    let read = reader.name().is_ok();
    advanced(&reader, began, read);
}

/// An `Opt(U32)`, a side, and a field each have one encoding: reading any 5 bytes the reader
/// accepts, then writing what it read, gives the bytes it read.
#[kani::proof]
#[kani::unwind(6)]
fn reading_then_writing_an_option_a_side_or_a_field_gives_the_same_bytes() {
    let bytes: [u8; 5] = kani::any();
    let mut reader = Reader {
        bytes: &bytes,
        at: 0,
    };
    let mut written = Vec::new();
    match kani::any::<u8>() {
        0 => {
            if let Ok(value) = reader.opt() {
                encoding::opt(&mut written, value);
            }
        }
        1 => {
            if let Ok(value) = reader.side() {
                encoding::side(&mut written, value);
            }
        }
        _ => {
            if let Ok(value) = reader.field() {
                encoding::field(&mut written, &value);
            }
        }
    }
    if !written.is_empty() {
        assert!(written.as_slice() == consumed(&reader, 0));
    }
}

/// An `Opt(U32)`, a side, and a field each stand for one value: writing any of them, then
/// reading the bytes, gives the same value, and reads every byte written.
#[kani::proof]
#[kani::unwind(6)]
fn writing_then_reading_an_option_a_side_or_a_field_gives_the_same_value() {
    let mut written = Vec::new();
    match kani::any::<u8>() {
        0 => {
            let value: Option<u32> = kani::any();
            encoding::opt(&mut written, value);
            let mut reader = Reader {
                bytes: &written,
                at: 0,
            };
            assert!(reader.opt() == Ok(value));
            assert!(reader.at == written.len());
        }
        1 => {
            let value = if kani::any() { Side::One } else { Side::Zero };
            encoding::side(&mut written, value);
            let mut reader = Reader {
                bytes: &written,
                at: 0,
            };
            assert!(reader.side() == Ok(value));
            assert!(reader.at == written.len());
        }
        _ => {
            let ty = FieldType::ALL[kani::any_where(|&i: &usize| i < FieldType::ALL.len())];
            let size: u32 = kani::any_where(|&size| ty.allows_size(size));
            let value = Field { ty, size };
            encoding::field(&mut written, &value);
            let mut reader = Reader {
                bytes: &written,
                at: 0,
            };
            assert!(reader.field() == Ok(value));
            assert!(reader.at == written.len());
        }
    }
}

/// A name has one encoding: reading any input of at most [`NAME`] bytes after its count that
/// the reader accepts as a name, then writing the name, gives the bytes it read.
#[kani::proof]
#[kani::unwind(8)]
fn reading_then_writing_a_name_gives_the_same_bytes() {
    let bytes: [u8; 4 + NAME] = kani::any();
    let length: usize = kani::any_where(|&n| n <= 4 + NAME);
    let mut reader = Reader {
        bytes: &bytes[..length],
        at: 0,
    };
    if let Ok(name) = reader.name() {
        let mut written = Vec::new();
        encoding::text(&mut written, &name);
        assert!(written.as_slice() == consumed(&reader, 0));
    }
}

/// A name stands for one value: writing any name of at most [`NAME`] bytes, then reading it,
/// gives the same name, and reads every byte written.
#[kani::proof]
#[kani::unwind(8)]
fn writing_then_reading_a_name_gives_the_same_name() {
    let bytes: [u8; NAME] = kani::any();
    let length: usize = kani::any_where(|&n| n <= NAME);
    let bytes = &bytes[..length];
    kani::assume(crate::is_name(bytes));
    let Ok(name) = core::str::from_utf8(bytes) else {
        unreachable!("a name is ASCII")
    };
    let mut written = Vec::with_capacity(4 + NAME);
    encoding::text(&mut written, name);
    assert!(written.len() == 4 + length);
    // The reader reads from a copy on the stack, which is far cheaper to prove than one on the
    // heap.
    let mut copy = [0; 4 + NAME];
    copy[..written.len()].copy_from_slice(&written);
    let mut reader = Reader {
        bytes: &copy[..written.len()],
        at: 0,
    };
    assert!(matches!(reader.name(), Ok(read) if read.as_bytes() == bytes));
    assert!(reader.at == written.len());
}
