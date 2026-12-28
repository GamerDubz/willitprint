# For agents

- `willitprint FILE --json` takes G-code (.gcode, .bgcode, sliced .3mf), or a model that is not sliced yet (.stl, .3mf, .obj, .glb). Check the model first: it is quicker to fix.
- It prints one JSON object: `verdict` (ok, risky, fail) and `findings` (code, level, layer, z, x, y, value, unit, text, fix).
- Exit code 0: nothing or only warnings; 1: it will fail; 2: could not be read.
- To fix a finding, change the model or the slicer settings, slice again, and check again. Do not raise limits to make a finding go away.
- For a model there is also `support_cm3` and `best_way_up` (`turn_x`, then `turn_y`, in degrees, or null). `--turned OUT.stl` saves it that way up; with `--each`, `--turned FOLDER/` saves every part so.
- A model with several parts: findings have `part`, and `model_parts` lists them. `--each` checks every part alone; use it for assemblies, whose parts are not printed where they stand.
- `--printer KEY` checks plate, height, nozzle and layers. `--fit A,B=slide` measures a gap. `--model MODEL` on a sliced file tells whether it is that model. `willitprint spec` has all codes.
- `src/gcode.rs` reads sliced files, `src/bgcode.rs` unpacks binary ones, `src/model.rs` models, `src/shape.rs` cuts a model into layers and looks for thin walls, gaps and the best way up, `src/check.rs` checks, `src/job.rs` does what is asked besides (parts, printer, fits, comparing), `src/near.rs` measures surfaces and gaps, `src/printer.rs` knows printers and clearances, `src/view.rs` draws, `src/main.rs` is the command line and MCP server, `web/index.html` the page.
- After a change: `bash build.sh`, `cargo test`, `cargo clippy --all-targets`, and `node tests/web.mjs` to compare the native and WASM builds.
