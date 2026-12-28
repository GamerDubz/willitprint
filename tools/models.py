"""Makes the test models and slices them with CuraEngine. The names say what should be found:
ok_*, or <finding>_*. Needs Cura; set CURA to its folder. Run: python tools/models.py OUTDIR"""
import concurrent.futures, json, math, os, struct, subprocess, sys

def prism(pts, z0, z1, top=None):
    """A convex outline from z0 to z1; `top` is the outline up there, if another."""
    top = top or pts; n = len(pts); t = []
    a = [(x, y, z0) for x, y in pts]; b = [(x, y, z1) for x, y in top]
    for i in range(1, n - 1): t += [(a[0], a[i + 1], a[i]), (b[0], b[i], b[i + 1])]
    for i in range(n): j = (i + 1) % n; t += [(a[i], a[j], b[j]), (a[i], b[j], b[i])]
    return t
def box(x, y, z, w, d, h): return prism([(x, y), (x + w, y), (x + w, y + d), (x, y + d)], z, z + h)
def ring(r, n=64, x=0, y=0): return [(x + r * math.cos(2 * math.pi * i / n), y + r * math.sin(2 * math.pi * i / n)) for i in range(n)]
def cyl(r, z0, z1, x=0, y=0, r2=None, x2=None): return prism(ring(r, 64, x, y), z0, z1, ring(r if r2 is None else r2, 64, x if x2 is None else x2, y))

SUP = {"support_enable": "true"}
MODELS = {
    "ok_cube": (box(0, 0, 0, 20, 20, 20), {}),
    "ok_cylinder": (cyl(12, 0, 50), {}),
    "ok_cone45": (cyl(5, 0, 20, r2=24), {}),
    "ok_bridge20": (box(0, 0, 0, 10, 12, 20) + box(30, 0, 0, 10, 12, 20) + box(0, 0, 18, 40, 12, 4), {}),
    "ok_plate": (box(0, 0, 0, 120, 80, 3), {}),
    "ok_two": (box(0, 0, 0, 15, 15, 15) + box(40, 0, 0, 15, 15, 25), {}),
    "ok_vase": (cyl(25, 0, 60, r2=32), {"magic_spiralize": "true", "infill_line_distance": "0", "wall_line_count": "1", "top_layers": "0"}),
    "ok_tshape_supported": (box(0, 0, 0, 12, 20, 40) + box(-25, 0, 35, 62, 20, 6), SUP),
    "ok_hook_supported": (box(0, 0, 0, 14, 20, 50) + box(0, 0, 44, 50, 20, 6) + box(40, 0, 25, 10, 20, 25), SUP),
    "ok_raft": (box(0, 0, 0, 20, 20, 20), {"adhesion_type": "raft"}),
    "overhang_tshape": (box(0, 0, 0, 12, 20, 40) + box(-25, 0, 35, 62, 20, 6), {}),
    "overhang_shelf": (box(0, 0, 0, 20, 30, 30) + box(0, 0, 15, 45, 30, 4), {}),
    "floating_hook": (box(0, 0, 0, 14, 20, 50) + box(0, 0, 44, 50, 20, 6) + box(40, 0, 25, 10, 20, 25), {}),
    "floating_ball": (box(0, 0, 0, 40, 12, 10) + box(0, 0, 10, 8, 12, 30) + box(0, 0, 34, 40, 12, 6) + cyl(1, 22, 27, 30, 6, r2=6) + cyl(6, 27, 36, 30, 6), {}),
    "tips-over_leaning": (cyl(8, 0, 70, x2=45), {}),
    "tips-over_flag": (box(0, 0, 0, 8, 10, 60) + prism([(0, 0), (8, 0), (8, 10), (0, 10)], 60, 100, [(0, 0), (70, 0), (70, 10), (0, 10)]), {}),
    "weak-grip_pole": (cyl(2.5, 0, 100), {}),
    "weak-grip_fin": (box(0, 0, 0, 40, 1.6, 90), {}),
    "long-bridge_120": (box(0, 0, 0, 10, 20, 20) + box(130, 0, 0, 10, 20, 20) + box(0, 0, 18, 140, 20, 4), {}),
    "too-quick_needle": (cyl(10, 0, 5) + cyl(3, 5, 40, r2=0.8), {"cool_min_layer_time": "0"}),
}
BASE = {"machine_width": 220, "machine_depth": 220, "machine_height": 250, "machine_center_is_zero": "false", "layer_height": 0.2, "layer_height_0": 0.2,
        "infill_sparse_density": 20, "infill_line_distance": 4, "wall_line_count": 2, "wall_thickness": 0.8, "top_layers": 4, "bottom_layers": 4, "roofing_layer_count": 0, "flooring_layer_count": 0,
        "speed_print": 50, "speed_travel": 150, "cool_min_layer_time": 6, "adhesion_type": "skirt", "support_enable": "false", "support_z_distance": 0.2, "support_top_distance": 0.2, "support_bottom_distance": 0.2,
        "support_type": "buildplate", "support_line_distance": 2.5, "support_angle": 50, "material_print_temperature": 205, "material_print_temperature_layer_0": 205, "mesh_position_x": 0, "mesh_position_y": 0, "center_object": "true",
        "machine_start_gcode": "M104 S205\\nM109 S205\\nG28\\nG92 E0"}

def main(out):
    cura = os.environ.get("CURA", r"C:\Program Files\UltiMaker Cura 5.4.0")
    defs = os.path.join(cura, r"share\cura\resources\definitions")
    os.makedirs(out, exist_ok=True)
    # Cura works some settings out from others; on its own the engine needs a value for each.
    empty = {"cool_min_temperature": 205, "roofing_monotonic": "true"}
    def walk(d):
        for k, v in d.items():
            if v.get("type") != "category" and "default_value" not in v and k not in BASE:
                empty.setdefault(k, {"bool": "false", "int": 0, "float": 0}.get(v.get("type"), ""))
            walk(v.get("children", {}))
    walk(json.load(open(os.path.join(defs, "fdmprinter.def.json"), encoding="utf8"))["settings"])
    def one(name):
        tris, extra = MODELS[name]; stl = os.path.join(out, name + ".stl")
        with open(stl, "wb") as f:
            f.write(bytes(80) + struct.pack("<I", len(tris)))
            for t in tris: f.write(struct.pack("<12fH", 0, 0, 0, *[c for v in t for c in v], 0))
        cmd = [os.path.join(cura, "CuraEngine.exe"), "slice", "-m1", "-j", os.path.join(defs, "fdmprinter.def.json")]
        given = [x for k, v in {**empty, **BASE, **extra}.items() for x in ("-s", f"{k}={v}")]
        r = subprocess.run(cmd + given + ["-l", stl] + given + ["-o", os.path.join(out, name + ".gcode")], capture_output=True, text=True, env={**os.environ, "CURA_ENGINE_SEARCH_PATH": defs}, timeout=60)
        return name, r.returncode, [l for l in (r.stdout + r.stderr).splitlines() if "[error]" in l or "rror:" in l][:3]
    with concurrent.futures.ThreadPoolExecutor(6) as ex:
        for name, code, err in ex.map(one, MODELS): print(name, "sliced" if not code else f"FAILED {code} {err}")
if __name__ == "__main__": main(sys.argv[1])
