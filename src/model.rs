//! Reads 3D models that have not been sliced yet: STL, 3MF, OBJ and GLB, as named parts of triangles in mm standing on the plate.

use crate::json::Json;
use crate::zip;
use std::collections::HashMap;

pub type V = [f32; 3];
pub type Tri = [V; 3];

/// A part of a model, as the file names it.
#[derive(Clone, Debug, Default)]
pub struct Part {
    pub name: String,
    pub tris: Vec<Tri>,
}

pub fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Is this a model, and not a sliced file?
pub fn is_model(d: &[u8]) -> bool {
    if d.starts_with(b"PK") {
        return !zip::has(d, |n| n.ends_with(".gcode")) && zip::has(d, |n| n.ends_with(".model"));
    }
    let head = &d[..d.len().min(1 << 16)];
    d.starts_with(b"glTF")
        || head.trim_ascii_start().starts_with(b"{") && head.windows(7).any(|w| w == b"\"asset\"")
        || binary(d).is_some()
        || head.trim_ascii_start().starts_with(b"solid") && head.windows(5).any(|w| w == b"facet")
        || head.split(|&c| c == b'\n').any(|l| l.starts_with(b"v "))
}

/// The triangles of a model, lowest point on the plate.
pub fn load(d: &[u8]) -> Result<Vec<Tri>, String> {
    Ok(load_parts(d)?.into_iter().flat_map(|p| p.tris).collect())
}

/// The parts of a model where the file has them, the lowest point of all on the plate.
pub fn load_parts(d: &[u8]) -> Result<Vec<Part>, String> {
    let one = |tris: Vec<Tri>| vec![Part { name: String::new(), tris }];
    let mut parts = if d.starts_with(b"glTF") {
        glb(d)?
    } else if d.trim_ascii_start().starts_with(b"{") {
        gltf(d, vec![])?
    } else if d.starts_with(b"PK") {
        three_mf(d)?
    } else if let Some(n) = binary(d) {
        let f = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        one(d[84..84 + n * 50].as_chunks::<50>().0.iter().map(|c| std::array::from_fn(|i| std::array::from_fn(|k| f(&c[12 + i * 12 + k * 4..])))).collect())
    } else if d.trim_ascii_start().starts_with(b"solid") {
        let t = String::from_utf8_lossy(d);
        let v: Vec<V> = t.lines().filter_map(|l| l.trim_start().strip_prefix("vertex")).map(|l| three(l).ok_or("a corner needs three numbers")).collect::<Result<_, _>>()?;
        one(v.as_chunks::<3>().0.to_vec())
    } else {
        obj(d)?
    };
    parts.retain(|p| !p.tris.is_empty());
    if parts.is_empty() {
        return Err("no surfaces found in this model".into());
    }
    if parts.iter().flat_map(|p| &p.tris).flatten().flatten().any(|v| !v.is_finite() || v.abs() > 1e6) {
        return Err("the model has corners that are not numbers or are far too large".into());
    }
    let [low, high] = around(&parts);
    let size = sub(high, low);
    let most = size.iter().fold(0f32, |a, &b| a.max(b));
    if most > 1000.0 {
        return Err(format!("the model is {most:.0} mm long, larger than any plate this can check: was it exported in the wrong unit?"));
    }
    if most < 1.0 || size[2] < 0.1 {
        return Err(format!("the model is only {:.2} x {:.2} x {:.2} mm: was it exported in metres or inches?", size[0], size[1], size[2]));
    }
    for p in &mut parts {
        p.name = p.name.trim().to_string();
    }
    // Inside out: turn every face around. Told from all parts together, as slicers take them.
    let inside_out = parts.iter().flat_map(|p| &p.tris).map(|t| dot(sub(t[0], low), cross(sub(t[1], low), sub(t[2], low))) as f64).sum::<f64>() < 0.0;
    for t in parts.iter_mut().flat_map(|p| &mut p.tris) {
        if inside_out {
            t.swap(1, 2);
        }
        t.iter_mut().for_each(|v| v[2] -= low[2]);
    }
    Ok(parts)
}

pub fn around(p: &[Part]) -> [V; 2] {
    p.iter().map(|p| bounds(&p.tris)).fold([[f32::MAX; 3], [f32::MIN; 3]], |a, b| [std::array::from_fn(|k| a[0][k].min(b[0][k])), std::array::from_fn(|k| a[1][k].max(b[1][k]))])
}

pub fn bounds(t: &[Tri]) -> [V; 2] {
    t.iter().flatten().fold([[f32::MAX; 3], [f32::MIN; 3]], |b, v| [std::array::from_fn(|k| b[0][k].min(v[k])), std::array::from_fn(|k| b[1][k].max(v[k]))])
}

/// A binary STL of the triangles.
pub fn to_stl(tris: &[Tri]) -> Vec<u8> {
    let mut o = Vec::with_capacity(84 + tris.len() * 50);
    o.extend_from_slice(b"willitprint");
    o.resize(80, 0);
    o.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for t in tris {
        let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        let long = dot(n, n).sqrt().max(1e-20);
        for v in [n.map(|c| c / long), t[0], t[1], t[2]] {
            v.iter().for_each(|c| o.extend_from_slice(&c.to_le_bytes()));
        }
        o.extend_from_slice(&[0, 0]);
    }
    o
}

/// The number of triangles, if this is a binary STL. In a text those four bytes make a number far too large.
fn binary(d: &[u8]) -> Option<usize> {
    let n = u32::from_le_bytes(d.get(80..84)?.try_into().ok()?) as usize;
    (n > 0 && n.checked_mul(50)?.checked_add(84)? <= d.len()).then_some(n)
}

fn three(s: &str) -> Option<V> {
    let mut i = s.split_ascii_whitespace().map(|v| v.parse().ok());
    Some([i.next()??, i.next()??, i.next()??])
}

fn obj(d: &[u8]) -> Result<Vec<Part>, String> {
    let t = String::from_utf8_lossy(d);
    let (mut v, mut parts): (Vec<V>, Vec<Part>) = (vec![], vec![Part::default()]);
    // A group is a part only where the file names no objects.
    let objects = t.lines().any(|l| l.starts_with("o "));
    for (n, l) in t.lines().enumerate() {
        match l.trim().split_once([' ', '\t']) {
            Some(("v", rest)) => v.push(three(rest).ok_or(format!("line {}: a corner needs three numbers", n + 1))?),
            Some((k, rest)) if k == "o" || k == "g" && !objects => parts.push(Part { name: rest.trim().into(), tris: vec![] }),
            Some(("f", rest)) => {
                let mut f = vec![];
                for c in rest.split_ascii_whitespace() {
                    let i: i64 = c.split('/').next().unwrap_or("").parse().unwrap_or(0);
                    let i = if i < 0 { v.len() as i64 + i } else { i - 1 };
                    f.push(*usize::try_from(i).ok().and_then(|i| v.get(i)).ok_or(format!("line {}: a face names a corner that is not there", n + 1))?);
                }
                parts.last_mut().unwrap().tris.extend((2..f.len()).map(|i| [f[0], f[i - 1], f[i]]));
            }
            _ => {}
        }
    }
    Ok(parts)
}

/// A turn and a move: three columns and an origin.
type M = [V; 4];
const SAME: M = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0; 3]];
fn turn(m: &M, v: V) -> V {
    std::array::from_fn(|k| m[0][k] * v[0] + m[1][k] * v[1] + m[2][k] * v[2])
}
fn put(m: &M, v: V) -> V {
    let t = turn(m, v);
    std::array::from_fn(|k| t[k] + m[3][k])
}

/// The tags of an XML text: name and attributes.
fn tags(t: &str) -> impl Iterator<Item = (&str, &str)> {
    t.split('<').skip(1).filter_map(|s| {
        let s = &s[..s.find('>')?];
        let n = s.find(|c: char| c.is_ascii_whitespace()).unwrap_or(s.len());
        Some((s[..n].trim_end_matches('/'), &s[n..]))
    })
}
fn attr<'a>(s: &'a str, k: &str) -> Option<&'a str> {
    let mut from = 0;
    loop {
        let i = from + s[from..].find(k)?;
        let rest = &s[i + k.len()..];
        let own = s[..i].ends_with(|c: char| c.is_ascii_whitespace());
        if let (true, Some(v)) = (own, rest.trim_start().strip_prefix('=')) {
            let v = v.trim_start();
            let q = v.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            return v[1..].split(q).next();
        }
        from = i + k.len();
    }
}

#[derive(Default)]
struct Object {
    name: String,
    tris: Vec<Tri>,
    /// Others it is made of: file, number, place.
    of: Vec<(String, String, M)>,
}

/// XML writes some signs as names.
fn plain(s: &str) -> String {
    ["&quot;\"", "&apos;'", "&lt;<", "&gt;>", "&amp;&"].iter().fold(s.to_string(), |s, e| s.replace(&e[..e.len() - 1], &e[e.len() - 1..]))
}

/// Names that Bambu Studio, OrcaSlicer and PrusaSlicer keep in a file of their own: of an object, or of a part of it.
fn names(d: &[u8]) -> HashMap<(String, String), String> {
    let mut o = HashMap::new();
    for file in ["Metadata/model_settings.config", "Metadata/Slic3r_PE_model.config"] {
        let Some(t) = zip::find(d, |n| n == file) else { continue };
        let t = String::from_utf8_lossy(&t);
        let (mut object, mut part) = (String::new(), String::new());
        for (tag, a) in tags(&t) {
            match tag {
                "object" => (object, part) = (attr(a, "id").unwrap_or("").into(), String::new()),
                "part" => part = attr(a, "id").unwrap_or("").into(),
                "volume" => part = "volume".into(),
                "/part" | "/volume" => part.clear(),
                "metadata" if attr(a, "key") == Some("name") && !object.is_empty() => drop(o.entry((object.clone(), part.clone())).or_insert(plain(attr(a, "value").unwrap_or("")))),
                _ => {}
            }
        }
    }
    o
}

fn three_mf(d: &[u8]) -> Result<Vec<Part>, String> {
    let names = names(d);
    let get = |path: &str| zip::find(d, |n| n.trim_start_matches('/').eq_ignore_ascii_case(path.trim_start_matches('/')));
    let root = "3D/3dmodel.model";
    let main = get(root).or_else(|| zip::find(d, |n| n.ends_with(".model"))).ok_or("this ZIP holds no 3D model")?;
    let place = |s: &str| {
        let Some(t) = attr(s, "transform") else { return SAME };
        let v: Vec<f32> = t.split_ascii_whitespace().filter_map(|v| v.parse().ok()).collect();
        if v.len() == 12 { std::array::from_fn(|i| [v[i * 3], v[i * 3 + 1], v[i * 3 + 2]]) } else { SAME }
    };
    let (mut all, mut items, mut unit) = (HashMap::new(), vec![], 1.0f32);
    let (mut todo, mut seen) = (vec![(root.to_string(), String::from_utf8_lossy(&main).into_owned())], vec![root.to_string()]);
    while let Some((path, text)) = todo.pop() {
        let (mut id, mut o, mut v): (String, Object, Vec<V>) = Default::default();
        for (name, a) in tags(&text) {
            let n = |k| attr(a, k).and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(f32::NAN);
            let c = |k| attr(a, k).and_then(|v| v.trim().parse::<usize>().ok()).and_then(|i| v.get(i).copied());
            let file = || attr(a, "p:path").map_or(path.clone(), |p| p.trim_start_matches('/').to_string());
            let name = name.rsplit(':').next().unwrap_or(name);
            match name {
                "model" if path == root => {
                    unit = match attr(a, "unit") {
                        Some("micron") => 0.001,
                        Some("centimeter") => 10.0,
                        Some("inch") => 25.4,
                        Some("foot") => 304.8,
                        Some("meter") => 1000.0,
                        _ => 1.0,
                    }
                }
                "object" => {
                    id = attr(a, "id").unwrap_or("").into();
                    o = Object { name: plain(attr(a, "name").unwrap_or("")), ..Default::default() };
                    v.clear();
                }
                "vertex" => v.push([n("x"), n("y"), n("z")]),
                "triangle" => o.tris.push([c("v1"), c("v2"), c("v3")].map(|v| v.unwrap_or([f32::NAN; 3]))),
                "component" => o.of.push((file(), attr(a, "objectid").unwrap_or("").into(), place(a))),
                "/object" => drop(all.insert((path.clone(), std::mem::take(&mut id)), std::mem::take(&mut o))),
                "item" if attr(a, "printable") != Some("0") => items.push((file(), attr(a, "objectid").unwrap_or("").to_string(), place(a))),
                _ => {}
            }
            if matches!(name, "component" | "item") && !seen.contains(&file()) {
                seen.push(file());
                if let Some(t) = get(&file()) {
                    todo.push((file(), String::from_utf8_lossy(&t).into_owned()));
                }
            }
        }
    }
    let (mut parts, mut count, mut steps): (Vec<Part>, usize, usize) = (vec![], 0, 0);
    // Each with the object of the plate it belongs to, and the name of what it is part of.
    let mut open = items.into_iter().map(|(f, i, m)| (f, i.clone(), m, 0, i, String::new())).collect::<Vec<_>>();
    while let Some((file, id, m, deep, top, over)) = open.pop() {
        steps += 1;
        let Some(o) = all.get(&(file, id.clone())).filter(|_| deep < 16) else { continue };
        if steps > 100_000 || count + o.tris.len() > 50_000_000 {
            return Err("the 3MF holds too many copies of its parts".into());
        }
        // A mirrored copy would be inside out.
        let flip = dot(cross(m[0], m[1]), m[2]) < 0.0;
        let named = |k: &str| names.get(&(top.clone(), k.to_string())).filter(|n| !n.is_empty()).cloned();
        let name = if deep == 0 { named("") } else { named(&id) }.or((!o.name.is_empty()).then(|| o.name.clone())).unwrap_or(over);
        count += o.tris.len();
        let tris = o.tris.iter().map(|t| t.map(|v| put(&m, v).map(|c| c * unit))).map(|t| if flip { [t[0], t[2], t[1]] } else { t }).collect();
        parts.push(Part { name: name.clone(), tris });
        open.extend(o.of.iter().map(|(f, i, k)| (f.clone(), i.clone(), [turn(&m, k[0]), turn(&m, k[1]), turn(&m, k[2]), put(&m, k[3])], deep + 1, top.clone(), name.clone())));
    }
    // They came off the pile last first.
    parts.reverse();
    Ok(parts)
}

fn mul(a: V, k: f32) -> V {
    a.map(|c| c * k)
}
fn both(a: &M, b: &M) -> M {
    [turn(a, b[0]), turn(a, b[1]), turn(a, b[2]), put(a, b[3])]
}
/// Triangles put in their place, in mm with z up. A mirrored copy would be inside out.
fn stand(m: &M, tris: &[Tri]) -> Vec<Tri> {
    let flip = dot(cross(m[0], m[1]), m[2]) < 0.0;
    let up = |v: V| [v[0] * 1000.0, -v[2] * 1000.0, v[1] * 1000.0];
    tris.iter().map(|t| t.map(|v| up(put(m, v)))).map(|t| if flip { [t[0], t[2], t[1]] } else { t }).collect()
}

/// The nodes of a GLB file, each a part. Metres with y up, as the format has it.
fn glb(d: &[u8]) -> Result<Vec<Part>, String> {
    let (mut at, mut json, mut bin) = (12, &[][..], vec![]);
    while let Some(h) = d.get(at..at + 8) {
        let n = u32::from_le_bytes(h[..4].try_into().unwrap()) as usize;
        let body = d.get(at + 8..at + 8 + n).ok_or("the GLB file is cut short")?;
        match &h[4..] {
            b"JSON" => json = body,
            b"BIN\0" if bin.is_empty() => bin = body.to_vec(),
            _ => {}
        }
        at += 8 + n;
    }
    gltf(json, bin)
}

fn gltf(json: &[u8], bin: Vec<u8>) -> Result<Vec<Part>, String> {
    let j = std::str::from_utf8(json).ok().and_then(|t| Json::parse(t.trim_end_matches(['\0', ' ']))).ok_or("the glTF file is damaged")?;
    if let Some(x) = j.get("extensionsRequired").list().iter().filter_map(|x| x.str()).find(|x| x.contains("draco") || x.contains("meshopt")) {
        return Err(format!("this file is compressed with {x}: export it without compression"));
    }
    let mut bufs = vec![];
    for b in j.get("buffers").list() {
        bufs.push(match b.get("uri").str() {
            None => bin.clone(),
            Some(u) if u.starts_with("data:") => base64(u.split_once(',').map_or("", |x| x.1)),
            Some(u) => return Err(format!("the file keeps its shapes in {u}: export it as GLB, which holds all in one file")),
        });
    }
    let int = |v: &Json| v.num().map(|n| n as usize);
    // The numbers of an accessor, `w` to an entry.
    let read = |i: &Json, w: usize| -> Option<Vec<f64>> {
        let a = j.get("accessors").list().get(int(i)?)?;
        let v = j.get("bufferViews").list().get(int(a.get("bufferView"))?)?;
        let b = bufs.get(int(v.get("buffer"))?)?;
        let kind = int(a.get("componentType"))?;
        let size = match kind {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            _ => 4,
        };
        let step = int(v.get("byteStride")).unwrap_or(size * w);
        let from = int(v.get("byteOffset")).unwrap_or(0) + int(a.get("byteOffset")).unwrap_or(0);
        let whole = *a.get("normalized") == Json::Bool(true);
        let mut o = vec![];
        for i in 0..int(a.get("count"))? {
            for k in 0..w {
                let c = b.get(from + i * step + k * size..)?.get(..size)?;
                o.push(match kind {
                    5126 => f32::from_le_bytes(c.try_into().unwrap()) as f64,
                    5125 => u32::from_le_bytes(c.try_into().unwrap()) as f64,
                    5123 => u16::from_le_bytes(c.try_into().unwrap()) as f64 / if whole { 65535.0 } else { 1.0 },
                    5122 => i16::from_le_bytes(c.try_into().unwrap()) as f64 / if whole { 32767.0 } else { 1.0 },
                    5121 => c[0] as f64 / if whole { 255.0 } else { 1.0 },
                    _ => c[0] as i8 as f64 / if whole { 127.0 } else { 1.0 },
                });
            }
        }
        Some(o)
    };
    let mut meshes = vec![];
    for m in j.get("meshes").list() {
        let mut tris = vec![];
        for p in m.get("primitives").list() {
            if !matches!(int(p.get("mode")), None | Some(4)) {
                continue;
            }
            let v = read(p.get("attributes").get("POSITION"), 3).ok_or("the glTF file has a shape without readable corners")?;
            let at = |i: usize| v.get(i * 3..i * 3 + 3).map_or([f32::NAN; 3], |c| [c[0] as f32, c[1] as f32, c[2] as f32]);
            let idx: Vec<usize> = match read(p.get("indices"), 1) {
                Some(i) => i.iter().map(|&i| i as usize).collect(),
                None => (0..v.len() / 3).collect(),
            };
            tris.extend(idx.as_chunks::<3>().0.iter().map(|c| [at(c[0]), at(c[1]), at(c[2])]));
        }
        meshes.push(tris);
    }
    let nodes = j.get("nodes").list();
    let mut child = vec![false; nodes.len()];
    let kids = |n: &Json| n.get("children").list().iter().filter_map(int).filter(|&c| c < nodes.len()).collect::<Vec<_>>();
    nodes.iter().flat_map(kids).for_each(|c| child[c] = true);
    let scene = j.get("scenes").list().get(int(j.get("scene")).unwrap_or(0));
    let roots: Vec<usize> = match scene {
        Some(s) => s.get("nodes").list().iter().filter_map(int).filter(|&n| n < nodes.len()).collect(),
        None => (0..nodes.len()).filter(|&i| !child[i]).collect(),
    };
    let mut todo: Vec<_> = roots.into_iter().rev().map(|n| (n, SAME, 0)).collect();
    let mut parts = vec![];
    while let Some((i, m, deep)) = todo.pop() {
        let n = &nodes[i];
        let f = |k: &str| n.get(k).list().iter().map(|v| v.num().unwrap_or(0.0) as f32).collect::<Vec<_>>();
        let (t, r, s, x) = (f("translation"), f("rotation"), f("scale"), f("matrix"));
        let own: M = if x.len() == 16 {
            std::array::from_fn(|c| [x[c * 4], x[c * 4 + 1], x[c * 4 + 2]])
        } else {
            let (x, y, z, w) = if r.len() == 4 { (r[0], r[1], r[2], r[3]) } else { (0.0, 0.0, 0.0, 1.0) };
            let s = if s.len() == 3 { s } else { vec![1.0; 3] };
            [
                mul([1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (x * z - y * w)], s[0]),
                mul([2.0 * (x * y - z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + x * w)], s[1]),
                mul([2.0 * (x * z + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (x * x + y * y)], s[2]),
                if t.len() == 3 { [t[0], t[1], t[2]] } else { [0.0; 3] },
            ]
        };
        let m = both(&m, &own);
        if let Some(k) = int(n.get("mesh")) {
            let name = n.get("name").str().or(j.get("meshes").list().get(k).and_then(|m| m.get("name").str())).unwrap_or("");
            if parts.iter().map(|p: &Part| p.tris.len()).sum::<usize>() > 50_000_000 || parts.len() > 100_000 {
                return Err("the file is damaged or far too large".into());
            }
            parts.push(Part { name: name.into(), tris: stand(&m, meshes.get(k).ok_or("the glTF file names a shape that is not there")?) });
        }
        if deep < 64 && todo.len() < 1 << 20 {
            todo.extend(kids(n).into_iter().rev().map(|c| (c, m, deep + 1)));
        }
    }
    Ok(parts)
}

fn base64(s: &str) -> Vec<u8> {
    let (mut o, mut hold, mut n) = (vec![], 0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        hold = hold << 6 | v as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            o.push((hold >> n) as u8);
        }
    }
    o
}
