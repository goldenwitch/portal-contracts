// SPDX-License-Identifier: BUSL-1.1
fn main() {
    for contract in ["talk.contract", "edge.contract"] {
        if let Err(error) = contracts_build::compile(contract) {
            panic!("{error}");
        }
    }
}
