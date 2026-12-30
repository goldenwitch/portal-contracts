#!/bin/sh
# SPDX-License-Identifier: BUSL-1.1
# Fetches Portal and h3-quinn, patches them for the measurement (README.md), and runs it.
#
# Usage: ./run.sh [number of a table ...]
set -eu
cd "$(dirname "$0")"
if [ ! -d deps ]; then
    mkdir deps
    git clone -q https://github.com/goldenwitch/portal deps/portal
    git -C deps/portal checkout -q 86dfd52b4a8569953613db0e7737ef9dcd130726
    git -C deps/portal apply "$PWD/portal.patch"
    curl -sSfL https://static.crates.io/crates/h3-quinn/h3-quinn-0.0.10.crate | tar xz -C deps
    mv deps/h3-quinn-0.0.10 deps/h3-quinn
    patch -s -d deps/h3-quinn -p1 <h3-quinn.patch
fi
cargo build --release
exec target/release/window "$@"
