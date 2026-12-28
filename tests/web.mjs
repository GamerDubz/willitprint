// Compare the WASM findings and viewer data with the native CLI export.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmdirSync, unlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const name = process.platform === "win32" ? "willitprint.exe" : "willitprint";
const binary = process.argv[2] ?? fileURLToPath(new URL(`../target/release/${name}`, import.meta.url));
const wasm = readFileSync(new URL("../web/willitprint.wasm", import.meta.url));
const { instance: { exports: runtime } } = await WebAssembly.instantiate(wasm);

function printFixture(floating) {
  const lines = [";Generated with Cura_SteamEngine 5.4.0", "M104 S200", "M83"];
  for (let layer = 1; layer <= 10; layer++) {
    lines.push(`;LAYER:${layer - 1}`, `G0 Z${(layer / 5).toFixed(2)}`);
    const startsInAir = floating && layer > 5;
    for (let row = 0; row < 47; row++) {
      const x = startsInAir ? 140 : 100;
      lines.push(`G0 X${x} Y${(100.2 + row * 0.42).toFixed(2)} F9000`, `G1 X${x + 19.6} E0.6846 F1800`);
    }
  }
  return Buffer.from(lines.join("\n") + "\n");
}

function wasmOutput(input, wish) {
  if (wish) {
    const text = Buffer.from(JSON.stringify(wish));
    new Uint8Array(runtime.memory.buffer, runtime.wish(text.length), text.length).set(text);
  }
  const address = runtime.room(input.length);
  new Uint8Array(runtime.memory.buffer, address, input.length).set(input);
  runtime.check();
  return [0, 1].map((slot) => Buffer.from(new Uint8Array(runtime.memory.buffer, runtime.out(slot), runtime.len(slot))));
}

/** Boxes as a binary STL: x, y, z, width, depth, height. */
function modelFixture(...boxes) {
  const faces = [[0, 2, 3], [0, 3, 1], [4, 5, 7], [4, 7, 6], [0, 1, 5], [0, 5, 4], [2, 6, 7], [2, 7, 3], [0, 4, 6], [0, 6, 2], [1, 3, 7], [1, 7, 5]];
  const stl = Buffer.alloc(84 + boxes.length * 600);
  stl.writeUInt32LE(boxes.length * 12, 80);
  let at = 84;
  for (const box of boxes) for (const face of faces) {
    at += 12;
    for (const corner of face) for (let k = 0; k < 3; k++) at = stl.writeFloatLE(box[k] + (corner >> k & 1 ? box[k + 3] : 0), at);
    at += 2;
  }
  return stl;
}

/** The same boxes as named objects. */
function namedFixture(...boxes) {
  const stl = modelFixture(...boxes);
  let text = "", n = 0;
  boxes.forEach((_, i) => {
    text += `o Part ${i + 1}\n`;
    for (let t = 0; t < 12; t++) {
      const at = 84 + (i * 12 + t) * 50 + 12;
      for (let k = 0; k < 9; k += 3) text += `v ${[0, 1, 2].map((c) => stl.readFloatLE(at + (k + c) * 4)).join(" ")}\n`;
      text += `f ${n + 1} ${n + 2} ${n + 3}\n`;
      n += 3;
    }
  });
  return Buffer.from(text);
}

const pair = namedFixture([0, 0, 0, 20, 20, 5], [5, 5, 12, 8, 8, 20], [5, 20.15, 0, 9, 9, 9]);
const cases = [
  { label: "named parts", input: pair, exit: 1, verdict: "fail" },
  { label: "parts one by one", input: pair, exit: 0, verdict: "ok", args: ["--each", "--printer", "a1"], wish: { each: true, printer: "a1" } },
  { label: "a fit", input: pair, exit: 0, verdict: "risky", args: ["--each", "--fit", "Part 1,Part 3=free", "--clearance", "free=0.35"], wish: { each: true, fits: ["Part 1,Part 3=free"] } },
  { label: "too large for the printer", input: modelFixture([0, 0, 0, 260, 30, 10]), exit: 1, verdict: "fail", args: ["--printer", "prusa-mini"], wish: { printer: "prusa-mini" } },
  { label: "plain model", input: modelFixture([0, 0, 0, 20, 30, 10]), exit: 0, verdict: "ok" },
  { label: "model to turn", input: modelFixture([0, 0, 0, 12, 20, 40], [-25, 0, 35, 62, 20, 6]), exit: 1, verdict: "fail" },
  { label: "thin wall and narrow gap", input: modelFixture([0, 0, 0, 20, 20, 2], [5, 10, 1, 10, 0.3, 10], [20.1, 0, 0, 9, 20, 2]), exit: 0, verdict: "risky" },
  { label: "supported print", input: printFixture(false), exit: 0, verdict: "ok" },
  { label: "floating print", input: printFixture(true), exit: 1, verdict: "fail" },
  { label: "invalid G-code", input: Buffer.from("not G-code\n"), exit: 2 },
];
const directory = mkdtempSync(join(tmpdir(), "willitprint-web-parity-"));
const output = join(directory, "report.html");
try {
  for (const { label, input, exit, verdict, args = [], wish } of cases) {
    const result = spawnSync(binary, ["-", "--json", "--html", output, ...args], { input, encoding: "utf8", timeout: 15000 });
    if (result.error) throw result.error;
    assert.equal(result.status, exit, `${label}: ${result.stderr || result.stdout}`);
    const { file: _file, ...nativeReport } = JSON.parse(result.stdout);
    const [report, lines] = wasmOutput(input, wish);
    assert.deepStrictEqual(JSON.parse(report), nativeReport, label);
    if (verdict) {
      assert.equal(nativeReport.verdict, verdict, label);
      const packed = readFileSync(output, "utf8").match(/,lines:"([A-Za-z0-9+/=]+)"\}/);
      assert.ok(packed, `${label}: missing viewer data in the HTML export`);
      assert.ok(lines.equals(Buffer.from(packed[1], "base64")), `${label}: viewer data differ`);
      unlinkSync(output);
    } else {
      assert.ok(nativeReport.error, label);
      assert.equal(lines.length, 0, label);
    }
  }
} finally {
  if (existsSync(output)) unlinkSync(output);
  rmdirSync(directory);
}
console.log(`Native CLI and WASM matched for all ${cases.length} cases.`);
