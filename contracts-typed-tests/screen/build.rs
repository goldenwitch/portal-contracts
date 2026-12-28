// SPDX-License-Identifier: BUSL-1.1
fn main() {
    if let Err(error) = contracts_build::compile("screen.contract") {
        panic!("{error}");
    }
}
