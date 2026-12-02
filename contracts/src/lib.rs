// SPDX-License-Identifier: BUSL-1.1
//! The runtime: holds a live session to a contract over a reliable, ordered byte stream,
//! carrying what the contract says and detecting what breaks it. It knows nothing of the
//! transport beyond that stream.
#![forbid(unsafe_code)]
