// SPDX-License-Identifier: BUSL-1.1
//! The Portal adapter: the one crate here that knows Portal. It reads a group's contracts from
//! a `PortalKey`'s extensions, and hands a portal's stream to the runtime.
#![forbid(unsafe_code)]
