# Contributing

The most useful thing to send is a print or model it judged wrongly: attach the file (sliced or not), and say what really happened on the printer. Remove anything private first: issues are public.

To change the code you need Rust 1.99 or newer, Node 24 and bash (Git Bash on Windows).

```
bash build.sh                                   # the WASM, then the program that holds it
cargo test
cargo clippy --all-targets -- -D warnings
node tests/web.mjs                              # the program and the WASM must say the same
node bench/bench.mjs                            # speed, and whether any result changed
python bench/guard.py                           # size, speed and memory against the best build so far
```

- Keep it free of dependencies.
- A bug fix comes with a test that fails without it.
- `web/willitprint.wasm` is part of the repository, so that `cargo install` works. Commit it when `build.sh` changes it.
- `AGENTS.md` says which source file does what.

## Size and speed

`bench/limits.json` has the limits. Every check on GitHub stops when the program or the web build is too large. Speed and memory can only be
compared on one computer: `python bench/guard.py` does that, and with `git config core.hooksPath .githooks` it runs before each push that
changes the program. If a slowdown is worth it, say why in the commit and take the new build with `--accept`.

## Releasing

Raise `version` in `Cargo.toml`, `.claude-plugin/plugin.json` and `.codex-plugin/plugin.json` (`node tests/plugin.mjs` checks them), run `bash build.sh`, commit, and push a tag with the same version:

```
git tag v1.0.1 && git push origin master v1.0.1
```

GitHub then builds the downloads and, when all of them are built, publishes on crates.io.

By contributing you agree that your work is under the MIT license.
