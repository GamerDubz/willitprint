// Times the release program and the warm WASM build on fixed inputs, and checks that the results never change.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { cpus, release, type } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
/** Inputs that are unpacked or fetched, and the files the program writes. */
export const work = join(root, "target", "bench");
mkdirSync(work, { recursive: true });

const sha = (data) => createHash("sha256").update(data).digest("hex");
/** The hash git gives a file, to check a download against the repository it comes from. */
const blob = (data) => createHash("sha1").update(`blob ${data.length}\0`).update(data).digest("hex");

/** A public file at a pinned revision. It is fetched once and checked; it is not part of this repository. */
export async function fetched(name, url, hash) {
  const path = join(work, name);
  if (!existsSync(path)) {
    console.log(`fetching ${url}`);
    const answer = await fetch(url);
    if (!answer.ok) throw new Error(`${url}: ${answer.status}`);
    writeFileSync(path, Buffer.from(await answer.arrayBuffer()));
  }
  if (blob(readFileSync(path)) !== hash) throw new Error(`${path} is not the file these numbers belong to: remove it and try again`);
  return path;
}

const middle = (list) => {
  const s = list.toSorted((a, b) => a - b);
  return (s[(s.length - 1) >> 1] + s[s.length >> 1]) / 2;
};

/**
 * Each case has a name, `args` for the program, `writes` (files it makes), `exit` (its exit code) and, where the page can
 * do the same, `wasm`: a function that runs the engine once and returns how many outputs to check.
 */
export async function run(app, cases) {
  const flags = process.argv.slice(2);
  if (flags.includes("--list")) {
    // For bench/guard.py.
    console.log(JSON.stringify({ cwd: work, cases: cases.map(({ name, args, writes = [], exit = 0 }) => ({ name, args, writes, exit })) }));
    return;
  }
  const value = (name) => (flags.includes(name) ? flags[flags.indexOf(name) + 1] : undefined);
  const runs = Number(value("--runs") ?? 9);
  if (!(runs >= 1)) throw new Error("--runs takes a number");
  const binary = resolve(value("--binary") ?? join(root, "target", "release", process.platform === "win32" ? `${app}.exe` : app));
  const module = resolve(value("--wasm") ?? join(root, "web", `${app}.wasm`));
  const engine = (await WebAssembly.instantiate(readFileSync(module))).instance.exports;
  const record = join(root, "bench", "results.json");
  const known = existsSync(record) ? JSON.parse(readFileSync(record, "utf8")) : { cases: {} };
  const done = {};
  let changed = 0;
  console.log(`${"".padEnd(32)}${"program".padStart(12)}${"warm WASM".padStart(12)}`);
  for (const test of cases) {
    const times = { program: [], wasm: [] };
    const out = { program: undefined, wasm: undefined };
    const keep = (kind, hash) => {
      out[kind] ??= hash;
      if (out[kind] !== hash) throw new Error(`${test.name}: the ${kind} result changed from one run to the next`);
    };
    // The first run of each is not counted.
    for (let i = 0; i <= runs; i++) {
      for (const file of test.writes ?? []) rmSync(join(work, file), { force: true });
      let start = performance.now();
      const r = spawnSync(binary, test.args, { cwd: work, maxBuffer: 1 << 28, timeout: 180_000 });
      let ms = performance.now() - start;
      if (r.error) throw r.error;
      if (r.status !== (test.exit ?? 0)) throw new Error(`${test.name}: exit code ${r.status}: ${r.stderr}`);
      keep("program", sha([r.stdout, ...(test.writes ?? []).map((f) => readFileSync(join(work, f)))].map(sha).join()));
      if (i) times.program.push(ms);
      if (test.wasm) {
        start = performance.now();
        const slots = test.wasm(engine);
        ms = performance.now() - start;
        const parts = Array.from({ length: slots }, (_, k) => new Uint8Array(engine.memory.buffer, engine.out(k), engine.len(k)));
        const error = JSON.parse(Buffer.from(parts[0])).error;
        if (error) throw new Error(`${test.name}: ${error}`);
        keep("wasm", sha(parts.map(sha).join()));
        if (i) times.wasm.push(ms);
      }
    }
    const show = (list) => (list.length ? `${middle(list).toFixed(1)} ms` : "").padStart(12);
    const same = !known.cases[test.name] || JSON.stringify(known.cases[test.name].sha256) === JSON.stringify(out);
    changed += !same;
    console.log(test.name.padEnd(32) + show(times.program) + show(times.wasm) + (same ? "" : "  results differ from bench/results.json"));
    done[test.name] = { program_ms: times.program.map((v) => +v.toFixed(2)), wasm_ms: times.wasm.map((v) => +v.toFixed(2)), sha256: out };
  }
  const size = (path) => readFileSync(path).length;
  const sizes = { program: size(binary), wasm: size(module) };
  console.log(`program ${(sizes.program / 1024).toFixed(0)} KiB, WASM ${(sizes.wasm / 1024).toFixed(0)} KiB`);
  if (flags.includes("--save")) {
    const machine = `${cpus()[0].model.trim()}, ${type()} ${release()}, Node ${process.versions.node}`;
    writeFileSync(record, JSON.stringify({ machine, runs, bytes: sizes, cases: done }, null, 1) + "\n");
  } else if (changed) {
    console.log("Results differ. That is expected after a change in what the program says; otherwise it is a bug. --save records the new ones.");
    process.exitCode = 1;
  }
}

/** Copies bytes into the engine. */
export function give(engine, data, ...slot) {
  const at = engine.room(...slot, data.length);
  new Uint8Array(engine.memory.buffer, at, data.length).set(data);
}
export { basename, join, readFileSync };
