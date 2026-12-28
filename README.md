# willitprint

Tells you whether a 3D print will fail, before you print it.

```
$ willitprint hook.gcode
hook.gcode: WILL FAIL
  FAIL  layer 126 (z 25.2) at x 130 y 110: 100.4 mm2 starts in mid-air, 25.0 mm above the plate (2 places)
        turn on supports, or turn the model over
  FAIL  layer 221 (z 44.2) at x 102 y 110: the part tips over at 44 mm: its weight is 3.1 mm outside its foot
        add supports or a brim, or lay the model down
```

It reads the file your printer gets (`.gcode`, `.bgcode`, or a sliced `.3mf`) from Cura, PrusaSlicer, OrcaSlicer or Bambu Studio, and prints it
on a grid in memory, layer by layer. It also reads models that are not sliced yet (`.stl`, `.3mf`, `.obj`, `.glb`), and says which way up they print best. One small program, no dependencies, nothing leaves your computer.

## Install

Download the program for Windows or Linux from the [releases](https://github.com/GamerDubz/willitprint/releases), unpack it and run it.
Or install it, also on a Mac, from [crates.io](https://crates.io/crates/willitprint) with Rust 1.99 or newer:

```
cargo install willitprint
```

### As a plugin for Claude Code or Codex

The plugin has the MCP server and a small skill that tells an agent how to work with it. The plugin needs the program: `willitprint` must be on the PATH, as `cargo install willitprint` puts it.

```
claude plugin marketplace add GamerDubz/willitprint
claude plugin install willitprint@willitprint
```

```
codex plugin marketplace add GamerDubz/willitprint
codex plugin add willitprint@willitprint
```

## What it checks

| Finding | Meaning |
|---|---|
| floating | plastic that starts in mid-air |
| overhang | a ledge held on one side only |
| long-bridge | a long span with nothing under it |
| tips-over | the weight of the part lies outside its foot |
| weak-grip | a tall part on a small foot |
| too-quick | layers so small that they stay soft |
| stringing | many long ways through the air without pulling the plastic back |
| temperature, flow, fan | settings that do not go with the filament, when the file names it |
| hits-part, below-plate | the nozzle runs into the print or the plate |
| cut-off | the file stops early, as after a broken copy |
| changes-printer | a command that saves or resets the printer's own settings, or updates its firmware |
| off-plate, first-layer, cold, thick-layer | mistakes in the file itself |

Arc and wave overhangs, which print ledges without supports by laying each line along the one before, are recognised and not reported.
Commands such as `START_PRINT` are macros that only the printer knows; `macros_not_read` in the JSON lists them.

For a model that is not sliced yet it checks the first five as well, for solid plastic in 0.2 mm layers, the way the model lies and without
supports, and also:

| Finding | Meaning |
|---|---|
| thin-wall | a wall thinner than one line of plastic (0.4 mm) |
| narrow-gap | a gap so narrow (0.25 mm) that both sides may stick together |
| open-mesh | the surface has holes, so the slicer may fill or leave out parts |
| inside-out | a piece with its surface turned inwards, which a slicer may leave out |
| best way up | how to turn the model so that it prints without supports, or with far fewer |

**What it cannot see:** wet filament, a dirty plate, a clogged nozzle, a badly levelled bed. "OK" means that nothing in the file
makes it fail. `weak-grip`, `too-quick`, `narrow-gap`, `temperature`, `flow`, `fan` and `stringing` are rules of thumb; every limit can be changed with `--set`.

When a model has several parts, each finding names the part it is on, as the file calls it, and every part is listed with its size, volume
and surface: pieces, holes through it, open edges.

## Your printer, your fits, your slice

All of this is optional.

**Printer.** `--printer a1` also checks that the model fits the plate, turned on it if need be, and that a sliced file was made for that printer:
nozzle, plate, height, layers, and the corner that some printers keep for themselves. `willitprint printers` lists the nine it knows, all with
a 0.4 mm nozzle; for another, give a JSON file: `{"name":"Mine","bed_mm":[220,220,250],"nozzle_mm":0.4}`.

**Parts.** `--each` checks the parts of an assembly one by one, each alone on the plate, instead of as they stand in the file.

**Fits.** `--fit Lid,Box=slide` measures the gap between two parts of a model that is saved put together, and says whether it is too tight, too loose
or none at all. There are press (0.05 mm at each side), snug (0.10), slide (0.20) and free (0.35). Those are starting values. For your own
printer, print `willitprint coupon coupon.stl`, a pin with eight rings, and give what you find with `--clearance slide=0.15`. If you use
[print3d](https://github.com/mfranzon/print3d), the clearances it keeps are used by themselves.

**After slicing.** `willitprint part.gcode --model part.stl` tells whether the sliced file is that model, at its own size and with every part.
Turning or moving it on the plate is fine.

willitprint does not slice, and no slicer comes with it: use yours, and check before and after. [docs/pipeline.md](docs/pipeline.md) goes the whole
way with an example: build, check, slice, check again, and make a building manual.

```
willitprint clock.3mf --each --printer a1
willitprint clock.3mf --fit "Hand,Shaft=press"
willitprint clock.3mf --each --turned parts/       every part as a file of its own, the best way up
willitprint clock.gcode --model clock.3mf --printer a1
```

## Use

```
willitprint part.gcode                    check; exit code 1 if it will fail
willitprint part.stl --turned up.stl      check a model, and save it the best way up
willitprint *.gcode --json                one line of JSON for each file
willitprint part.gcode --png out.png      a picture with the problems ringed
willitprint part.gcode --html out.html    one page with a 3D view, to open or send
willitprint part.gcode --set overhang=5,12
willitprint serve                         the web page, on this computer
willitprint spec                          everything it checks, and the limits
```

**As a check on export:** in PrusaSlicer or OrcaSlicer, enter the path of `willitprint` under Print settings, Output options, Post-processing scripts.

**For AI agents:** `claude mcp add willitprint -- /path/to/willitprint mcp`. Tools: `check` and `spec`. Add `--local` to keep it to files in
the current folder.

**On a website:** put `web/index.html` and `web/willitprint.wasm` on any static host. Files are checked in the browser.
The local server reports its app name, version, and readiness at `GET /health`.

## Build

`bash build.sh` with Rust (made with 1.99) and the `wasm32-unknown-unknown` target. `cargo test` runs the tests.
`python tools/models.py target/models` makes 20 good and bad models and slices them with an installed Cura, and
`bash tools/check_models.sh target/models` compares the findings with what each is known to do.
Run `node tests/web.mjs` after building to compare native and WASM findings and
exported report viewer data on the same G-code.

## How well it works

`--model` was tried on real Cura 5.4 slices of the two models in `bench/inputs`, one also turned by 45 degrees and one scaled to 90%, and of the coupon: all six
answers were right. Fits are measured on computed parts, to 0.01 mm there; no printed fit has been compared yet.

It was tested on 39 models sliced with Cura 5.4: 20 used to set the limits, and 19 made afterwards, of which it got 18 right at first.
The miss was a bug in measuring bridges; with that fixed it is right on all 39. Those are computed models, not real prints: nobody has yet compared it with a pile of failed prints. If it is wrong about one of yours, please
send the file.

Checked before slicing, 36 of these models (without the three that are sliced with supports) gave the known answer in 34 cases. The other two print
too quickly to cool, which only the sliced file can tell. It also got through all 221 printer models that come with Cura 5.4 without a crash (one is
refused: it is over a metre long).
Cura 5.4 leaves out walls under 0.1 mm and prints those up to about 0.2 mm thicker than drawn, so walls under 0.1 mm are failures and other
thin walls are warnings.
For `narrow-gap` there is no such measurement: it is a rule of thumb.

Binary G-code was tried on two pairs of files from the makers of the format, once binary and once as text: the answers were the same.
The checks of temperature, flow, fan, strings and arc overhangs were tested on made-up files, and none of them says anything on the 39 good and bad
models, which print in PLA at 205 C. No print was made to test them.

## Benchmarks

Medians on Windows 11 with a Ryzen 5 2600. "Program" is a whole run of the command line, with starting up and reading the file. "WASM" is
the browser version, already loaded, in Node 24.

| | Program | WASM |
|---|---:|---:|
| Cylinder, sliced (1.4 MB) | 39.3 ms | 32.7 ms |
| Gyroid infill, sliced (2.7 MB) | 60.0 ms | 67.7 ms |
| Hook, model | 60.0 ms | 126.3 ms |
| Cylinder, model | 34.8 ms | 23.3 ms |
| Large plate, sliced (122 MiB) | 1,109.1 ms | 1,956.6 ms |
| Size on disk (Windows) | 1,210 KiB | 455 KiB |

Run `node bench/bench.mjs` after building. It also checks that no result has changed; every sample is in `bench/results.json`. The inputs are in
`bench/inputs`, except the large plate: its G-code is too large to keep here, and that case is skipped without it.
Models as large as a printer take longer: 1 to 16 seconds for the largest printer models that come with Cura.

## License

MIT. The printers' sizes and the idea of named fits come from [print3d](https://github.com/mfranzon/print3d) (MIT). To help, see [CONTRIBUTING.md](CONTRIBUTING.md).
