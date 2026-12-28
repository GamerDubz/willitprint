# Contributing

The most useful thing to send is a print or model it judged wrongly: attach the file (sliced or not), and say what really happened on the printer. Remove anything private first: issues are public.

To change the code you need Rust 1.99 or newer, Node 24 and bash (Git Bash on Windows).

```
bash build.sh                                   # the WASM, then the program that holds it
cargo test
cargo clippy --all-targets -- -D warnings
node tests/web.mjs                              # the program and the WASM must say the same
node bench/bench.mjs                            # speed, and whether any result changed
```

- Keep it free of dependencies.
- A bug fix comes with a test that fails without it.
- `web/willitprint.wasm` is part of the repository, so that `cargo install` works. Commit it when `build.sh` changes it.
- `AGENTS.md` says which source file does what.

By contributing you agree that your work is under the MIT license.
