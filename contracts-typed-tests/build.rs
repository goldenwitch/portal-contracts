// SPDX-License-Identifier: BUSL-1.1
use contracts_build::Build;

fn main() {
    let contracts = [
        Build::new("talk.contract"),
        Build::new("edge.contract"),
        Build::new("rescue.contract").include("remote", "::contracts_screen_tests::screen"),
        Build::new("surfaces.contract").include("remote", "::contracts_screen_tests::screen"),
        Build::new("kiosk.contract").include("tools", "::contracts_recorder_tests::recorder"),
    ];
    for contract in contracts {
        if let Err(error) = contract.compile() {
            panic!("{error}");
        }
    }
}
