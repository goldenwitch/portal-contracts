// SPDX-License-Identifier: BUSL-1.1
//! Typed bindings generated from `talk.contract` and `edge.contract`, for the tests to run.
//!
//! A side's bindings of a kind need a source for each of its sending states, by name; one left
//! out does not compile, and the error names it:
//!
//! ```compile_fail,E0063
//! use contracts_typed_tests::talk;
//! let _ = talk::check::Asker::<()>::new(talk::check::AskerSources {
//!     context: |_| (),
//! });
//! ```
//!
//! A source answers with its state's messages, and no others:
//!
//! ```compile_fail,E0277
//! use contracts_behaviors::typed::stock;
//! use contracts_typed_tests::talk;
//! let _ = talk::check::Asker::new(talk::check::AskerSources {
//!     context: |_| (),
//!     answering: |_, _| stock::once(async { talk::check::Thanking::Thanks }),
//! });
//! ```

contracts_behaviors::include_contract!(talk);
contracts_behaviors::include_contract!(edge);
