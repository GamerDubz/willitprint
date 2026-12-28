//! Reads 3D models that have not been sliced yet: STL, 3MF and OBJ, as triangles in mm standing on the plate.

use crate::zip;
use std::collections::HashMap;

pub type V = [f32; 3];
pub type Tri = [V; 3];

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
    binary(d).is_some()
        || head.trim_ascii_start().starts_with(b"solid") && head.windows(5).any(|w| w == b"facet")
        || head.split(|&c| c == b'\n').any(|l| l.starts_with(b"v "))
}

/// The triangles of a model, lowest point on the plate.
pub fn load(d: &[u8]) -> Result<Vec<Tri>, String> {
    let mut tris = if d.starts_with(b"PK") {
        three_mf(d)?
    } else if let Some(n) = binary(d) {
        let f = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        d[84..84 + n * 50].as_chunks::<50>().0.iter().map(|c| std::array::from_fn(|i| std::array::from_fn(|k| f(&c[12 + i * 12 + k * 4..])))).collect()
    } else if d.trim_ascii_start().starts_with(b"solid") {
        let t = String::from_utf8_lossy(d);
        let v: Vec<V> = t.lines().filter_map(|l| l.trim_start().strip_prefix("vertex")).map(|l| three(l).ok_or("a corner needs three numbers")).collect::<Result<_, _>>()?;
        v.as_chunks::<3>().0.to_vec()
    } else {
        obj(d)?
    };
    if tris.is_empty() {
        return Err("no surfaces found in this model".into());
    }
    if tris.iter().flatten().flatten().any(|v| !v.is_finite() || v.abs() > 1e6) {
        return Err("the model has corners that are not numbers or are far too large".into());
    }
    let [low, high] = bounds(&tris);
    let size = sub(high, low);
    let most = size.iter().fold(0f32, |a, &b| a.max(b));
    if most > 1000.0 {
        return Err(format!("the model is {most:.0} mm long, larger than any plate this can check: was it exported in the wrong unit?"));
    }
    if most < 1.0 || size[2] < 0.1 {
        return Err(format!("the model is only {:.2} x {:.2} x {:.2} mm: was it exported in metres or inches?", size[0], size[1], size[2]));
    }
    // Inside out: turn every face around.
    let inside_out = tris.iter().map(|t| dot(sub(t[0], low), cross(sub(t[1], low), sub(t[2], low))) as f64).sum::<f64>() < 0.0;
    for t in &mut tris {
        if inside_out {
            t.swap(1, 2);
        }
        t.iter_mut().for_each(|v| v[2] -= low[2]);
    }
    Ok(tris)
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

fn obj(d: &[u8]) -> Result<Vec<Tri>, String> {
    let t = String::from_utf8_lossy(d);
    let (mut v, mut tris): (Vec<V>, Vec<Tri>) = (vec![], vec![]);
    for (n, l) in t.lines().enumerate() {
        match l.trim().split_once([' ', '\t']) {
            Some(("v", rest)) => v.push(three(rest).ok_or(format!("line {}: a corner needs three numbers", n + 1))?),
            Some(("f", rest)) => {
                let mut f = vec![];
                for c in rest.split_ascii_whitespace() {
                    let i: i64 = c.split('/').next().unwrap_or("").parse().unwrap_or(0);
                    let i = if i < 0 { v.len() as i64 + i } else { i - 1 };
                    f.push(*usize::try_from(i).ok().and_then(|i| v.get(i)).ok_or(format!("line {}: a face names a corner that is not there", n + 1))?);
                }
                tris.extend((2..f.len()).map(|i| [f[0], f[i - 1], f[i]]));
            }
            _ => {}
        }
    }
    Ok(tris)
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
    tris: Vec<Tri>,
    /// Others it is made of: file, number, place.
    of: Vec<(String, String, M)>,
}

fn three_mf(d: &[u8]) -> Result<Vec<Tri>, String> {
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
                    o = Object::default();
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
    let (mut tris, mut open, mut steps) = (vec![], items.into_iter().map(|(f, i, m)| (f, i, m, 0)).collect::<Vec<_>>(), 0);
    while let Some((file, id, m, deep)) = open.pop() {
        steps += 1;
        let Some(o) = all.get(&(file, id)).filter(|_| deep < 16) else { continue };
        if steps > 100_000 || tris.len() + o.tris.len() > 50_000_000 {
            return Err("the 3MF holds too many copies of its parts".into());
        }
        // A mirrored copy would be inside out.
        let flip = dot(cross(m[0], m[1]), m[2]) < 0.0;
        tris.extend(o.tris.iter().map(|t| t.map(|v| put(&m, v).map(|c| c * unit))).map(|t| if flip { [t[0], t[2], t[1]] } else { t }));
        open.extend(o.of.iter().map(|(f, i, k)| (f.clone(), i.clone(), [turn(&m, k[0]), turn(&m, k[1]), turn(&m, k[2]), put(&m, k[3])], deep + 1)));
    }
    Ok(tris)
}
