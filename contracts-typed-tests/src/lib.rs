// SPDX-License-Identifier: BUSL-1.1
//! Typed bindings generated from `talk.contract`, `edge.contract`, and, including libraries'
//! contracts, `rescue.contract`, `surfaces.contract` and `kiosk.contract`, for the tests to run.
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
//!
//! An included contract is a field of a side's bindings, and one left out does not compile:
//!
//! ```compile_fail,E0063
//! use contracts_typed_tests::rescue;
//! let _ = rescue::desk::Bindings::<(), (), (), ()> {
//!     input: rescue::input::Desk::new(),
//! };
//! ```
//!
//! What opens a side's conversations does not close the side:
//!
//! ```compile_fail,E0599
//! use contracts_typed_tests::rescue;
//! fn done<S: contracts_behaviors::Session>(running: &rescue::desk::Running<S>) {
//!     running.kinds().close();
//! }
//! ```

contracts_behaviors::include_contract!(talk);
contracts_behaviors::include_contract!(edge);
contracts_behaviors::include_contract!(rescue);
contracts_behaviors::include_contract!(kiosk);
contracts_behaviors::include_contract!(surfaces);
