#!/bin/bash
# Builds web/willitprint.wasm, then the program (which holds the page and the wasm).
set -e; cd "$(dirname "$0")"
# Use the release speed optimization level for the G-code parser and checker.
cargo rustc -q --release --lib --target wasm32-unknown-unknown --crate-type cdylib
cp target/wasm32-unknown-unknown/release/willitprint.wasm web/
cargo build -q --release
ls -la web/willitprint.wasm target/release/willitprint* | grep -E "wasm|exe$|willitprint$" | awk '{print $5, $NF}'
