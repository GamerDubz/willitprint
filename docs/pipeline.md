# From an idea to a building manual

Five steps, four programs. None of them knows of the others: they only share files, so any one can be replaced. This box was made exactly this way,
with [Sculptis](https://github.com/QromaDigital/sculptis), willitprint, CuraEngine 5.4 and [anymanual](https://github.com/GamerDubz/anymanual).

**1. Build** the parts put together, each with a name. `box.pipe`:

```
units("mm")
tray = box(60, 40, 25, z0=0) | cut(box(54, 34, 25, z0=3))
lid = box(60, 40, 3, z0=25) | add(box(53.6, 33.6, 5, z0=20.5)) | cut(cyl(3, 40, z0=10, segs=48))
knob = cyl(7, 8, z0=28, segs=48) | add(cyl(2.9, 9, z0=20, segs=48))
```

```
sculptis eval box.pipe --scene --out box.3mf
```

**2. Check** the fits, then every part alone for your printer, and save each the way up that prints best:

```
willitprint box.3mf --fit "lid,tray=slide" --fit "knob,lid=press"
willitprint box.3mf --each --printer prusa-mk4s-0.4 --turned parts/
```

The first command reports that the knob would start in mid-air. That is about the assembly as it stands; the second one looks at each part alone,
turns lid and knob over, and finds nothing worse than two ledges as they lay before.

**3. Slice** `parts/tray.stl`, `parts/lid.stl` and `parts/knob.stl` with your own slicer, or let an agent do it with
[print3d](https://github.com/mfranzon/print3d).

**4. Check again**, now what the printer will really do:

```
willitprint tray.gcode --model parts/tray.stl --printer prusa-mk4s-0.4
willitprint lid.gcode --model parts/lid.stl --printer prusa-mk4s-0.4
willitprint knob.gcode --model parts/knob.stl --printer prusa-mk4s-0.4
```

This is where the first try went wrong. The slicer had cooled the nozzle for the small knob until it could not melt plastic:

```
FAIL  layer 1 (z 0.0) at x 117 y 97: line 2121 pushes plastic with the nozzle set to 110 C
```

With a lowest temperature of 200 C in the slicer all three are OK. Giving the wrong model is noticed too: `--model parts/knob.stl` for the lid
says that the print is 7.4 mm tall and the model 16.0 mm.

**5. Make the manual** from the same file as in step 1:

```
anymanual box.3mf -o box.pdf --title "Box with a lid"
```

Each program ends with a code other than 0 when something is wrong, so a script can stop at the first step that fails.
