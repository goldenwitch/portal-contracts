// SPDX-License-Identifier: BUSL-1.1
//! Generates the store's typed bindings from `store.contract`.

fn main() {
    if let Err(error) = contracts_build::compile("store.contract") {
        panic!("{error}");
    }
}
