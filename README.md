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

It reads the file your printer gets (`.gcode`, or a sliced `.3mf`) from Cura, PrusaSlicer, OrcaSlicer or Bambu Studio, and prints it
on a grid in memory, layer by layer. It also reads models that are not sliced yet (`.stl`, `.3mf`, `.obj`), and says which way up they print best. One small program, no dependencies, nothing leaves your computer.

## Install

Download the program for Windows, Linux or macOS from the [releases](https://github.com/GamerDubz/willitprint/releases), unpack it and run it.
Or install it from [crates.io](https://crates.io/crates/willitprint) with Rust 1.99 or newer:

```
cargo install willitprint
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
| off-plate, first-layer, cold, thick-layer | mistakes in the file itself |

For a model that is not sliced yet it checks the first five as well, for solid plastic in 0.2 mm layers, the way the model lies and without
supports, and also:

| Finding | Meaning |
|---|---|
| thin-wall | a wall thinner than one line of plastic (0.4 mm) |
| narrow-gap | a gap so narrow (0.25 mm) that both sides may stick together |
| open-mesh | the surface has holes, so the slicer may fill or leave out parts |
| best way up | how to turn the model so that it prints without supports, or with far fewer |

**What it cannot see:** wet filament, a dirty plate, a clogged nozzle, a badly levelled bed. "OK" means that nothing in the file
makes it fail. `weak-grip`, `too-quick` and `narrow-gap` are rules of thumb; every limit can be changed with `--set`.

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

It was tested on 39 models sliced with Cura 5.4: 20 used to set the limits, and 19 made afterwards, of which it got 18 right at first.
The miss was a bug in measuring bridges; with that fixed it is right on all 39. Those are computed models, not real prints: nobody has yet compared it with a pile of failed prints. If it is wrong about one of yours, please
send the file.

Checked before slicing, 36 of these models (without the three that are sliced with supports) gave the known answer in 34 cases. The other two print
too quickly to cool, which only the sliced file can tell. It also got through all 221 printer models that come with Cura 5.4 without a crash (one is
refused: it is over a metre long).
Cura 5.4 leaves out walls under 0.1 mm and prints those up to about 0.2 mm thicker than drawn, so walls under 0.1 mm are failures and other
thin walls are warnings.
For `narrow-gap` there is no such measurement: it is a rule of thumb.

## Benchmarks

Medians on Windows 11 with a Ryzen 5 2600. "Program" is a whole run of the command line, with starting up and reading the file. "WASM" is
the browser version, already loaded, in Node 24.

| | Program | WASM |
|---|---:|---:|
| Cylinder, sliced (1.4 MB) | 36.8 ms | 28.1 ms |
| Gyroid infill, sliced (2.7 MB) | 65.2 ms | 71.0 ms |
| Hook, model | 62.8 ms | 124.3 ms |
| Cylinder, model | 37.3 ms | 23.1 ms |
| Large plate, sliced (122 MiB) | 1,247.5 ms | 2,126.7 ms |
| Size on disk (Windows) | 772 KiB | 260 KiB |

Run `node bench/bench.mjs` after building. It also checks that no result has changed; every sample is in `bench/results.json`. The inputs are in
`bench/inputs`, except the large plate: its G-code is too large to keep here, and that case is skipped without it.
Models as large as a printer take longer: 1 to 16 seconds for the largest printer models that come with Cura.

## License

MIT. To help, see [CONTRIBUTING.md](CONTRIBUTING.md).
