"""Stops a change that makes willitprint bigger, slower or hungrier. The limits are in bench/limits.json.

  python bench/guard.py            all checks, about a minute
  python bench/guard.py --size     only the sizes, at once (every check on GitHub runs this)
  python bench/guard.py --accept   take this build as the one to beat, after a slowdown that was agreed on

Speed and memory are compared with target/guard/best, both programs taking turns on this computer with the cases of
bench/bench.mjs. A build replaces it only when it is clearly better, so many small slowdowns cannot add up unseen.
The hook .githooks/pre-push runs all checks before a push that changes the program.
The idea and the method are from Sculptis (MIT), https://github.com/QromaDigital/sculptis.
"""
import argparse, gzip, hashlib, json, math, os, pathlib, shutil, statistics, subprocess, sys, time

ROOT = pathlib.Path(__file__).resolve().parent.parent
LIMITS = json.loads((ROOT / "bench/limits.json").read_text())
END = ".exe" if os.name == "nt" else ""
EXE, WEB = ROOT / f"target/release/willitprint{END}", ROOT / "web/willitprint.wasm"
BEST = ROOT / f"target/guard/best{END}"


def sizes():
    bad = []
    system = {"nt": "windows"}.get(os.name, "macos" if sys.platform == "darwin" else "linux")
    for what, path, size, most in (("program", EXE, len, LIMITS["program_bytes"][system]), ("web build, zipped", WEB, lambda b: len(gzip.compress(b, 9)), LIMITS["web_gzip_bytes"])):
        if not path.exists():
            bad.append(f"{path.relative_to(ROOT)} is missing: run bash build.sh")
            continue
        n = size(path.read_bytes())
        print(f"  {what}: {n:,} of {most:,} bytes")
        if n > most: bad.append(f"the {what} is {n - most:,} bytes over its limit")
    return bad


def run(program, case, cwd):
    """Milliseconds and peak memory of one run."""
    for name in case.get("writes", []): (pathlib.Path(cwd) / name).unlink(missing_ok=True)
    start = time.perf_counter()
    p = subprocess.Popen([program, *case["args"]], cwd=cwd, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if os.name == "nt":
        import ctypes
        from ctypes import wintypes
        code = p.wait()
        ms = (time.perf_counter() - start) * 1000

        class Counters(ctypes.Structure):
            _fields_ = [("cb", wintypes.DWORD), ("faults", wintypes.DWORD)] + [(n, ctypes.c_size_t) for n in ("peak", "now", "a", "b", "c", "d", "private", "peak_private")]
        c = Counters(cb=ctypes.sizeof(Counters))
        ctypes.WinDLL("psapi").GetProcessMemoryInfo(wintypes.HANDLE(int(p._handle)), ctypes.byref(c), c.cb)
        memory = c.peak_private
    else:
        _, status, used = os.wait4(p.pid, 0)
        ms = (time.perf_counter() - start) * 1000
        code = p.returncode = os.waitstatus_to_exitcode(status)
        memory = used.ru_maxrss * (1 if sys.platform == "darwin" else 1024)
    if code != case["exit"]: sys.exit(f"guard: {program} ends with {code} on {case['name']}")
    return ms, memory


def ratio(pair):
    """New against best, by the quickest third of the runs: what else the computer does only ever adds time."""
    a, b = (statistics.fmean(sorted(v)[:max(2, len(v) // 3)]) for v in pair)
    return b / a, b - a


def timed(cases, cwd, seconds):
    ms, memory, turn, end = {c["name"]: ([], []) for c in cases}, {c["name"]: ([], []) for c in cases}, 0, time.time() + seconds
    while time.time() < end or turn < 4:
        turn += 1
        for case in cases:
            for k in (0, 1) if turn % 2 else (1, 0):
                t, m = run((BEST, EXE)[k], case, cwd)
                ms[case["name"]][k].append(t)
                memory[case["name"]][k].append(m)
    return ms, memory


def speed():
    """What is worse than in the best build, and whether this one is clearly better."""
    plan = json.loads(subprocess.run(["node", ROOT / "bench/bench.mjs", "--list"], cwd=ROOT, capture_output=True, text=True, check=True).stdout.splitlines()[-1])
    cases, cwd, bad = plan["cases"], plan["cwd"], []
    # What only the new program can do has nothing to be compared with.
    old = []
    for case in cases:
        try:
            run(BEST, case, cwd)
            old.append(case)
        except SystemExit:
            print(f"  {case['name']}: new, not compared")
    for case in old: run(EXE, case, cwd)
    cases = old
    if not cases: return ["the best build runs none of the cases: take this one with --accept"], False
    whole, one, more = (1 + LIMITS[k] / 100 for k in ("slower_percent", "one_task_slower_percent", "more_memory_percent"))
    mean = lambda v: math.exp(statistics.fmean(map(math.log, v)))
    ms, memory = timed(cases, cwd, 35)
    times = {n: ratio(v) for n, v in ms.items()}
    kept = {n: statistics.median(b) / statistics.median(a) for n, (a, b) in memory.items()}
    # Half a megabyte and half a millisecond are what starting a program varies by.
    grown = mean([kept[n] if statistics.median(b) - statistics.median(a) > 5e5 else min(kept[n], 1) for n, (a, b) in memory.items()])
    for n in times: print(f"  {n}: time {(times[n][0] - 1) * 100:+.1f}%, memory {(kept[n] - 1) * 100:+.1f}%")
    every = lambda times: mean([t[0] if t[1] > .5 else min(t[0], 1) for t in times.values()])
    total = every(times)
    slow = lambda t: t[0] > one and t[1] > .5
    again = {n for n, t in times.items() if slow(t)}
    if again or total > whole:  # it can be chance, so it counts only if it is slower the second time too
        print("  timing the slower ones again")
        ms2, _ = timed([c for c in cases if total > whole or c["name"] in again], cwd, 25)
        second = {n: ratio(v) for n, v in ms2.items()}
        bad += [f"{n} is {(second[n][0] - 1) * 100:.0f}% slower" for n in sorted(again) if slow(second[n])]
        if total > whole:
            total = min(total, every(second))
            if total > whole: bad.append(f"it is {(total - 1) * 100:.1f}% slower overall")
    if grown > more: bad.append(f"it needs {(grown - 1) * 100:.1f}% more memory")
    return bad, total < .99 and max(kept.values()) < 1.005 and max(t[0] for t in times.values()) < 1.02


def keep():
    BEST.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(EXE, BEST)
    BEST.chmod(0o755)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for f in ("size", "accept"): p.add_argument(f"--{f}", action="store_true")
    o = p.parse_args()
    if not o.size:  # Cargo knows whether the program is that of this source
        subprocess.run(["cargo", "build", "-q", "--release", "--locked", "-p", "willitprint"], cwd=ROOT, check=True)
    if o.accept:
        keep()
        return print("guard: this build is now the one to beat")
    print("guard: sizes")
    bad, better = sizes(), False
    if not o.size and not bad:
        if not BEST.exists():
            print("guard: no earlier build here to compare the speed with; this one is now the one to beat")
            keep()
        elif hashlib.sha256(BEST.read_bytes()).digest() != hashlib.sha256(EXE.read_bytes()).digest():
            print("guard: speed and memory against the best build, about a minute")
            bad, better = speed()
    if bad: sys.exit("guard: STOPPED\n" + "\n".join(f"  - {b}" for b in bad))
    if better: keep()
    print("guard: fine")


if __name__ == "__main__":
    main()
