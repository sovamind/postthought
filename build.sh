#!/bin/sh
# Builds PostThought on Linux. Needs Rust (https://rustup.rs) and a C compiler.
set -eu
cd "$(dirname "$0")"
cargo test --locked
cargo build --release --locked
echo "Built: $(pwd)/target/release/postthought"
