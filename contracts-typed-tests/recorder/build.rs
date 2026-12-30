// SPDX-License-Identifier: BUSL-1.1
fn main() {
    if let Err(error) = contracts_build::Build::new("recorder.contract")
        .include("screen", "::contracts_screen_tests::screen")
        .compile()
    {
        panic!("{}", error);
    }
}
