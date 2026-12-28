// node bench/bench.mjs [--runs 9] [--binary FILE] [--wasm FILE] [--save]
import { existsSync, writeFileSync } from "node:fs";
import { gunzipSync } from "node:zlib";
import { give, join, readFileSync, root, run, work } from "./harness.mjs";

const inputs = join(root, "bench", "inputs");
/** The G-code is kept packed. */
function unpacked(name) {
  const path = join(work, name);
  if (!existsSync(path)) writeFileSync(path, gunzipSync(readFileSync(join(inputs, `${name}.gz`))));
  return path;
}
function check(name, path, rest = {}) {
  const data = readFileSync(path);
  const page = (engine) => (give(engine, data), engine.check(), 3);
  return { name, args: [path.startsWith(work) ? path.slice(work.length + 1) : `../../bench/inputs/${path.slice(inputs.length + 1)}`, "--json"], wasm: page, ...rest };
}
const cases = [
  check("cylinder, sliced (1.4 MB)", unpacked("cylinder.gcode")),
  check("gyroid infill, sliced (2.7 MB)", unpacked("gyroid.gcode")),
  check("hook, model", join(inputs, "hook.stl"), { exit: 1 }),
  check("cylinder, model", join(inputs, "cylinder.stl")),
];
// Too large to keep here. Any large G-code file will do, but the recorded result belongs to this one.
if (existsSync(join(work, "big.gcode"))) cases.push(check("large plate, sliced (122 MiB)", join(work, "big.gcode")));
await run("willitprint", cases);
