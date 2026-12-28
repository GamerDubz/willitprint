---
name: willitprint
description: Check a 3D model or a sliced file (G-code, sliced 3MF) for print failures before printing - parts in mid-air, overhangs, thin walls, tipping, fits between parts, wrong printer. Use before slicing, after slicing, or when asked why a print failed.
---

# willitprint

Use the MCP tools `check` and `spec`, or the program itself (`willitprint FILE --json`). If it is missing: `cargo install willitprint`, or a download from https://github.com/GamerDubz/willitprint/releases.

1. Check the model before slicing. An assembly needs `--each`, because its parts are not printed where they stand. Add `--printer KEY` when the printer is known (`willitprint printers`).
2. Fix what is level `fail` first: turn the model (`best_way_up`, `--turned OUT.stl`, or `--each --turned FOLDER/` for a file for each part), then supports, then the shape itself. Never raise a limit to make a finding go away.
3. For parts that go into each other: `--fit A,B=slide` (press, snug, slide, free). The built-in gaps are starting values; ask whether the user has printed `willitprint coupon`.
4. Slice with the user's own slicer. willitprint has none.
5. Check the sliced file with `--model MODEL --printer KEY`: it must be that model, whole, at its own size, and for that printer.
6. When `macros_not_read` is there, say that those commands were not checked. `cut-off` means: export the file again, do not repair it.
7. Look at `--png OUT.png` when a finding is not clear.

Exit code 0 means nothing or only warnings, 1 that it will fail. "OK" says nothing about wet filament or a dirty plate.

For a whole pipeline: build the parts (for example with Sculptis), check, slice, check again, then make the building manual with anymanual. Each program works alone; files are all they share.
