// SPDX-License-Identifier: BUSL-1.1
//! The checker: judges a contract before any member uses it, and reports which guarantees it
//! holds and, for each it does not, why. It is a library of its own, with no I/O and no async,
//! so a minter, a build, or a member loading its key can use it without a runtime.
#![no_std]
#![forbid(unsafe_code)]
